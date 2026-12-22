//! Optional self-hosted `axum = "0.8.9"` server for Lunaria.
//! Static-first deployment serves `web/dist` + committed `.lpk` packs directly with zero backend.

use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::get,
    Json, Router,
};
use serde::Serialize;
use terrain_core::LocalityCatalog;
use tower_http::cors::CorsLayer;

#[derive(Clone)]
struct AppState {
    catalog: Arc<LocalityCatalog>,
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
    localities: usize,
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

async fn get_pack(Path(slug): Path<String>) -> impl IntoResponse {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({
            "error": "Range-served .lpk streaming is wired in Phase 2",
            "slug": slug
        })),
    )
}

fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/localities", get(list_localities))
        .route("/packs/{slug}", get(get_pack))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let raw = std::fs::read_to_string("data/localities.toml")?;
    let catalog: LocalityCatalog = toml::from_str(&raw)?;
    let app = build_router(AppState {
        catalog: Arc::new(catalog),
    });

    let addr = "127.0.0.1:8080";
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("Lunaria optional planner-api listening on http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}
