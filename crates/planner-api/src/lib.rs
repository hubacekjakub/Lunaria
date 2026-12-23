//! Optional self-hosted `axum = "0.8.9"` server library for Lunaria.
//! Static-first deployment serves `web/dist` + committed `.lpk` packs directly with zero backend.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use astro_core::{sample_horizon_track, CelestialBody, GeoPoint, ObserverGeo, SolarEphemerisProvider};
use axum::{
    extract::{Path as AxumPath, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use terrain_core::{
    compute_horizon_pyramid, solve_inverse_grid, CandidateSpot, HorizonConfig, HorizonProfile,
    InverseParams, LocalityCatalog, LocalityPack,
};
use tower::ServiceExt;
use tower_http::{cors::CorsLayer, services::{ServeDir, ServeFile}};

#[derive(Clone)]
pub struct AppState {
    pub catalog: Arc<LocalityCatalog>,
    pub packs_dir: PathBuf,
    pub loaded: Arc<tokio::sync::RwLock<HashMap<String, Arc<LocalityPack>>>>,
}

impl AppState {
    pub fn new(catalog: LocalityCatalog, packs_dir: PathBuf) -> Self {
        Self {
            catalog: Arc::new(catalog),
            packs_dir,
            loaded: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
        }
    }

    async fn get_pack(&self, slug: &str) -> Result<Arc<LocalityPack>, (StatusCode, String)> {
        if let Some(p) = self.loaded.read().await.get(slug).cloned() {
            return Ok(p);
        }
        let path = self.packs_dir.join(format!("{slug}.v1.lpk"));
        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|_| (StatusCode::NOT_FOUND, format!("pack '{slug}' not found")))?;
        let pack = Arc::new(
            LocalityPack::from_bytes(&bytes)
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?,
        );
        self.loaded.write().await.insert(slug.to_string(), pack.clone());
        Ok(pack)
    }
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
    localities: usize,
}

#[derive(Deserialize)]
pub struct HorizonRequest {
    pub slug: String,
    pub obs_e_m: f32,
    pub obs_n_m: f32,
    #[serde(default = "default_bins")]
    pub bins: usize,
    #[serde(default = "default_true")]
    pub include_canopy: bool,
}

fn default_bins() -> usize {
    360
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
pub struct InverseRequest {
    pub slug: String,
    pub landmark_id: String,
    pub body: CelestialBody,
    pub day_start_utc_ms: i64,
    #[serde(default)]
    pub alt_min_deg: f64,
    #[serde(default = "default_alt_max")]
    pub alt_max_deg: f64,
    #[serde(default)]
    pub trails_only: bool,
    #[serde(default = "default_top_k")]
    pub top_k: usize,
}

fn default_alt_max() -> f64 {
    5.0
}

fn default_top_k() -> usize {
    5
}

#[derive(Serialize)]
pub struct InverseResponse {
    pub slug: String,
    pub landmark_id: String,
    pub track_samples: usize,
    pub top_candidates: Vec<CandidateSpot>,
}

async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        localities: state.catalog.localities.len(),
    })
}

async fn list_localities(State(state): State<AppState>) -> Json<LocalityCatalog> {
    Json((*state.catalog).clone())
}

async fn serve_pack(
    State(state): State<AppState>,
    AxumPath(slug): AxumPath<String>,
    req: Request,
) -> Response {
    // Reject path traversal cleanly.
    if !slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return (StatusCode::BAD_REQUEST, "invalid locality slug").into_response();
    }
    let path = state.packs_dir.join(format!("{slug}.v1.lpk"));
    if !Path::new(&path).exists() {
        return (StatusCode::NOT_FOUND, "pack not found").into_response();
    }
    match ServeFile::new(path).oneshot(req).await {
        Ok(res) => res.into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "file serve failed").into_response(),
    }
}

async fn post_horizon(
    State(state): State<AppState>,
    Json(req): Json<HorizonRequest>,
) -> Result<Json<HorizonProfile>, (StatusCode, String)> {
    let pack = state.get_pack(&req.slug).await?;
    let cfg = HorizonConfig {
        bins: req.bins.clamp(36, 1440),
        include_canopy: req.include_canopy,
        max_range_m: 50_000.0,
        ..Default::default()
    };
    Ok(Json(compute_horizon_pyramid(&pack, req.obs_e_m, req.obs_n_m, cfg)))
}

async fn post_inverse(
    State(state): State<AppState>,
    Json(req): Json<InverseRequest>,
) -> Result<Json<InverseResponse>, (StatusCode, String)> {
    let pack = state.get_pack(&req.slug).await?;
    let lm = pack
        .metadata
        .landmarks
        .iter()
        .find(|l| l.id == req.landmark_id)
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("landmark '{}' not found", req.landmark_id)))?;
    let enu = pack.origin.geodetic_to_enu(GeoPoint {
        lat_deg: lm.lat_deg,
        lon_deg: lm.lon_deg,
        elev_ellipsoidal_m: pack.origin.elev_ellipsoidal_m(),
    });
    let gz = pack
        .sample_ground_z(enu.east_m as f32, enu.north_m as f32)
        .unwrap_or(lm.base_elev_m as f32);
    let target_z = gz + ((lm.top_elev_m - lm.base_elev_m).max(8.0) as f32) * 0.6;
    let obs = ObserverGeo {
        lat_deg: lm.lat_deg,
        lon_deg: lm.lon_deg,
        elev_ellipsoidal_m: gz as f64 + pack.origin.geoid_undulation_m,
    };
    let track = sample_horizon_track(
        &SolarEphemerisProvider::new(),
        req.body,
        &obs,
        req.day_start_utc_ms,
        req.alt_min_deg,
        req.alt_max_deg,
        60,
    );
    let params = InverseParams {
        trails_only: req.trails_only,
        stride: 2,
        ..InverseParams::for_target(
            enu.east_m as f32,
            enu.north_m as f32,
            target_z,
            lm.default_min_dist_m as f32,
            lm.default_max_dist_m as f32,
        )
    };
    let res = solve_inverse_grid(&pack, &params, &track, req.top_k.clamp(1, 20));
    Ok(Json(InverseResponse {
        slug: req.slug,
        landmark_id: req.landmark_id,
        track_samples: track.len(),
        top_candidates: res.top_candidates,
    }))
}

pub fn build_router(state: AppState) -> Router {
    build_router_with_static(state, None)
}

pub fn build_router_with_static(state: AppState, static_dir: Option<PathBuf>) -> Router {
    let router = Router::new()
        .route("/api/health", get(health))
        .route("/api/localities", get(list_localities))
        .route("/packs/{slug}", get(serve_pack))
        .route("/api/horizon", post(post_horizon))
        .route("/api/inverse", post(post_inverse))
        .layer(CorsLayer::permissive())
        .with_state(state);

    match static_dir {
        Some(dir) if dir.is_dir() => router.fallback_service(ServeDir::new(dir)),
        _ => router,
    }
}
