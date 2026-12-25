use std::path::PathBuf;

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use http_body_util::BodyExt;
use planner_api::{build_router, AppState};
use terrain_core::{LocalityCatalog, LPK_MAGIC};
use tower::ServiceExt;

fn test_app() -> axum::Router {
    let raw = include_str!("../../../data/localities.toml");
    let catalog: LocalityCatalog = toml::from_str(raw).expect("valid catalog");
    let packs_dir = PathBuf::from("../../web/public/packs");
    build_router(AppState::new(catalog, packs_dir))
}

#[tokio::test]
async fn health_localities_range_pack_horizon_and_inverse_endpoints() {
    let app = test_app();

    // 1. /api/health
    let resp = app
        .clone()
        .oneshot(Request::builder().uri("/api/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // 2. /api/localities
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/localities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["localities"].as_array().unwrap().len(), 20);

    // 3. /packs/palava Range request -> 206 Partial Content starting with LUNARIA\0
    let palava_path = PathBuf::from("../../web/public/packs/palava.v1.lpk");
    if !palava_path.exists() {
        return;
    }
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/packs/palava")
                .header(header::RANGE, "bytes=0-127")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    let header_bytes = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(header_bytes.len(), 128);
    assert_eq!(&header_bytes[0..8], &LPK_MAGIC);

    // 4. POST /api/horizon
    let h_req = serde_json::json!({
        "slug": "palava",
        "obs_e_m": 2500.0,
        "obs_n_m": -1800.0,
        "bins": 36,
        "include_canopy": true
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/horizon")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(h_req.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let h_body = resp.into_body().collect().await.unwrap().to_bytes();
    let h_json: serde_json::Value = serde_json::from_slice(&h_body).unwrap();
    assert_eq!(h_json["elevations_rad"].as_array().unwrap().len(), 36);

    // 5. POST /api/inverse
    let i_req = serde_json::json!({
        "slug": "palava",
        "landmark_id": "devicky",
        "body": "moon",
        "day_start_utc_ms": 1797984000000_i64,
        "alt_min_deg": 0.0,
        "alt_max_deg": 5.0,
        "trails_only": false,
        "top_k": 5
    });
    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/inverse")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(i_req.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let i_body = resp.into_body().collect().await.unwrap().to_bytes();
    let i_json: serde_json::Value = serde_json::from_slice(&i_body).unwrap();
    assert!(!i_json["top_candidates"].as_array().unwrap().is_empty());
}
