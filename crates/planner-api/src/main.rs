use std::path::PathBuf;

use planner_api::{build_router, AppState};
use terrain_core::LocalityCatalog;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let raw = std::fs::read_to_string("data/localities.toml")?;
    let catalog: LocalityCatalog = toml::from_str(&raw)?;
    let packs_dir = PathBuf::from("web/public/packs");
    let app = build_router(AppState::new(catalog, packs_dir));

    let addr = "127.0.0.1:8080";
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("Lunaria optional planner-api listening on http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}
