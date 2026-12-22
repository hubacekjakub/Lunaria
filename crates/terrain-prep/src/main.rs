//! Offline pure-Rust CLI for ČÚZK Atom (`EPSG:3045`) ingestion and `.lpk` v1 generation.
//! Phase 0 implements config validation and catalog inspection; Phase 1 adds ETL.

use std::path::PathBuf;

use clap::Parser;
use terrain_core::LocalityCatalog;

#[derive(Debug, Parser)]
#[command(name = "terrain-prep", about = "Lunaria offline ČÚZK locality pack builder")]
struct Cli {
    /// Path to localities catalog TOML file.
    #[arg(long, default_value = "data/localities.toml")]
    config: PathBuf,

    /// List configured localities and parametric landmark proxies.
    #[arg(long)]
    list: bool,

    /// Validate catalog configuration and exit.
    #[arg(long)]
    check_config: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let raw = std::fs::read_to_string(&cli.config)?;
    let catalog: LocalityCatalog = toml::from_str(&raw)?;

    if cli.list || cli.check_config || (!cli.list && !cli.check_config) {
        println!(
            "Loaded {} localities from {}:",
            catalog.localities.len(),
            cli.config.display()
        );
        for loc in &catalog.localities {
            println!(
                "  - {:<10} (phase {}) | {:.4}°N, {:.4}°E | inner {:.0}m @ {:.0}m | outer R={:.0}m @ {:.0}m | {} landmark(s)",
                loc.slug,
                loc.phase,
                loc.origin_lat_deg,
                loc.origin_lon_deg,
                loc.inner_size_m,
                loc.inner_cell_m,
                loc.outer_radius_m,
                loc.outer_cell_m,
                loc.landmarks.len()
            );
            for lm in &loc.landmarks {
                println!(
                    "      * {:<10} '{}' [{:.0}m..{:.0}m] | default [{:.0}m..{:.0}m] | {} proxy primitives",
                    lm.id,
                    lm.name,
                    lm.base_elev_m,
                    lm.top_elev_m,
                    lm.default_min_dist_m,
                    lm.default_max_dist_m,
                    lm.primitives.len()
                );
            }
        }
    }

    Ok(())
}
