use std::{env, path::PathBuf};

use planner_api::{build_router_with_static, AppState};
use terrain_core::LocalityCatalog;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config_path = env::var("LUNARIA_CONFIG").unwrap_or_else(|_| "data/localities.toml".to_string());
    let packs_dir = PathBuf::from(
        env::var("LUNARIA_PACKS_DIR").unwrap_or_else(|_| "web/public/packs".to_string()),
    );
    let static_dir = PathBuf::from(
        env::var("LUNARIA_STATIC_DIR").unwrap_or_else(|_| "web/dist".to_string()),
    );
    let bind_addr = env::var("LUNARIA_BIND").unwrap_or_else(|_| "127.0.0.1:8080".to_string());

    let raw = std::fs::read_to_string(&config_path)?;
    let catalog: LocalityCatalog = toml::from_str(&raw)?;
    let static_opt = if static_dir.is_dir() {
        Some(static_dir.clone())
    } else {
        None
    };

    let app = build_router_with_static(AppState::new(catalog, packs_dir.clone()), static_opt);
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    println!(
        "Lunaria planner-api listening on http://{bind_addr} (packs: {}, static: {})",
        packs_dir.display(),
        if static_dir.is_dir() {
            static_dir.display().to_string()
        } else {
            "disabled".to_string()
        }
    );
    axum::serve(listener, app).await?;
    Ok(())
}
