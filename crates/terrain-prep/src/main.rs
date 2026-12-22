//! Offline pure-Rust CLI for ČÚZK Atom (`EPSG:3045`) ingestion and `.lpk` v1 generation.

mod builder;
mod crs;
mod cuzk;
mod zabaged;

use std::{fs, path::PathBuf};

use astro_core::{sample_horizon_track, CelestialBody, GeoPoint, ObserverGeo, SolarEphemerisProvider};
use clap::{Parser, Subcommand};
use terrain_core::{
    compute_horizon_pyramid, solve_inverse_grid, walk_mask, HorizonConfig, InverseParams,
    LocalityCatalog, LocalityPack,
};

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

    #[command(subcommand)]
    cmd: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Download ČÚZK tiles + ZABAGED® masks and build a zstd `.lpk` v1 locality pack.
    Build {
        #[arg(long)]
        locality: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value = "data/cache")]
        cache: PathBuf,
    },
    /// Inspect size, bounds, elevation range, canopy stats, and walkability coverage of an `.lpk`.
    Inspect { path: PathBuf },
    /// Run a 360° horizon and single-day inverse candidate demo on a built `.lpk` pack.
    DemoHorizon {
        path: PathBuf,
        #[arg(long, default_value = "2026-12-23")]
        date: String,
        #[arg(long, default_value = "moon")]
        body: String,
        #[arg(long, default_value_t = 0.0)]
        alt_min: f64,
        #[arg(long, default_value_t = 5.0)]
        alt_max: f64,
    },
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    match cli.cmd {
        Some(Command::Build {
            locality,
            out,
            cache,
        }) => {
            let raw = fs::read_to_string(&cli.config)?;
            let catalog: LocalityCatalog = toml::from_str(&raw)?;
            let loc = catalog
                .localities
                .iter()
                .find(|l| l.slug == locality)
                .ok_or_else(|| format!("locality '{locality}' not found in {}", cli.config.display()))?;
            builder::build_locality_pack(loc, &cache, &out)?;
        }
        Some(Command::Inspect { path }) => {
            inspect_pack(&path)?;
        }
        Some(Command::DemoHorizon {
            path,
            date,
            body,
            alt_min,
            alt_max,
        }) => {
            demo_horizon(&path, &date, &body, alt_min, alt_max)?;
        }
        None => {
            let raw = fs::read_to_string(&cli.config)?;
            let catalog: LocalityCatalog = toml::from_str(&raw)?;
            let _ = (cli.list, cli.check_config);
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
    }

    Ok(())
}

fn inspect_pack(path: &PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let bytes = fs::read(path)?;
    let pack = LocalityPack::from_bytes(&bytes)?;
    let ih = &pack.inner.header;
    let total = ih.cell_count() as f64;

    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    let mut nodata = 0usize;
    for &z in &pack.inner.dem_m {
        if z.is_finite() {
            min_z = min_z.min(z);
            max_z = max_z.max(z);
        } else {
            nodata += 1;
        }
    }
    let max_canopy = pack
        .inner
        .canopy_m
        .iter()
        .copied()
        .fold(0.0f32, f32::max);
    let canopy_gt_2 = pack.inner.canopy_m.iter().filter(|&&c| c >= 2.0).count();

    let count_bit = |bit: u8| -> usize { pack.inner.walk_mask.iter().filter(|&&m| (m & bit) != 0).count() };

    println!("=== LPK v1 Inspection: {} ===", path.display());
    println!("  slug            : {} ({})", pack.slug, pack.metadata.name);
    println!("  file size       : {:.2} MB ({} bytes)", bytes.len() as f64 / (1024.0 * 1024.0), bytes.len());
    println!("  origin          : {:.4}°N, {:.4}°E, H={:.1}m, N0={:.1}m", pack.origin.lat_deg, pack.origin.lon_deg, pack.origin.elev_orthometric_m, pack.origin.geoid_undulation_m);
    println!("  inner grid      : {}×{} @ {:.1}m (mip levels: {})", ih.width, ih.height, ih.cell_size_m, pack.inner.surface_pyramid.num_levels());
    println!("  inner elev      : {:.1} m .. {:.1} m (nodata {:.2}%)", min_z, max_z, 100.0 * nodata as f64 / total);
    println!("  inner canopy    : max {:.1} m (>=2m: {:.1}%)", max_canopy, 100.0 * canopy_gt_2 as f64 / total);
    println!("  walk mask water : {:.2}%", 100.0 * count_bit(walk_mask::WATER) as f64 / total);
    println!("  walk mask bldg  : {:.2}%", 100.0 * count_bit(walk_mask::BUILDING) as f64 / total);
    println!("  walk mask rail  : {:.2}%", 100.0 * count_bit(walk_mask::HIGHWAY_RAIL) as f64 / total);
    println!("  walk mask road  : {:.2}%", 100.0 * count_bit(walk_mask::ROAD_PATH) as f64 / total);
    println!("  walk mask forest: {:.2}%", 100.0 * count_bit(walk_mask::FOREST_DENSE) as f64 / total);
    println!("  walk mask restr : {:.2}%", 100.0 * count_bit(walk_mask::RESTRICTED) as f64 / total);

    if let Some(outer) = &pack.outer {
        let oh = &outer.header;
        let onodata = outer.dem_m.iter().filter(|z| !z.is_finite()).count();
        let (omin, omax) = outer.dem_m.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &z| {
            if z.is_finite() { (a.min(z), b.max(z)) } else { (a, b) }
        });
        println!(
            "  outer grid      : {}×{} @ {:.1}m | elev {:.1}..{:.1}m | nodata {:.1}% (out-of-country border)",
            oh.width, oh.height, oh.cell_size_m, omin, omax,
            100.0 * onodata as f64 / oh.cell_count() as f64
        );
    }

    for lm in &pack.metadata.landmarks {
        let enu = pack.origin.geodetic_to_enu(GeoPoint {
            lat_deg: lm.lat_deg,
            lon_deg: lm.lon_deg,
            elev_ellipsoidal_m: pack.origin.elev_ellipsoidal_m(),
        });
        let gz = pack.sample_ground_z(enu.east_m as f32, enu.north_m as f32);
        println!(
            "  landmark {:<8}: '{}' ENU=({:.1}, {:.1}) ground_z={:?}m ({} primitives)",
            lm.id, lm.name, enu.east_m, enu.north_m, gz, lm.primitives.len()
        );
    }
    Ok(())
}

fn demo_horizon(
    path: &PathBuf,
    date_str: &str,
    body_str: &str,
    alt_min: f64,
    alt_max: f64,
) -> Result<(), Box<dyn std::error::Error>> {
    let bytes = fs::read(path)?;
    let pack = LocalityPack::from_bytes(&bytes)?;
    let lm = pack.metadata.landmarks.first().ok_or("no landmarks in pack")?;
    let enu = pack.origin.geodetic_to_enu(GeoPoint {
        lat_deg: lm.lat_deg,
        lon_deg: lm.lon_deg,
        elev_ellipsoidal_m: pack.origin.elev_ellipsoidal_m(),
    });
    let t_e = enu.east_m as f32;
    let t_n = enu.north_m as f32;
    let gz = pack.sample_ground_z(t_e, t_n).unwrap_or(lm.base_elev_m as f32);
    let target_z = gz + ((lm.top_elev_m - lm.base_elev_m).max(8.0) as f32) * 0.6;

    let hcfg = HorizonConfig {
        bins: 36,
        ..Default::default()
    };
    let horizon = compute_horizon_pyramid(&pack, t_e, t_n, hcfg);
    println!("=== 360° Horizon Sample from '{}' (ground {:.1} m) ===", lm.name, gz);
    for (i, (&elev, &dist)) in horizon.elevations_rad.iter().zip(horizon.distances_m.iter()).enumerate() {
        let az = i * 10;
        if az % 30 == 0 {
            println!("  Az {:>3}°: {:>+6.2}° (ridge @ {:>6.0} m)", az, elev.to_degrees(), dist);
        }
    }

    let body = match body_str.to_ascii_lowercase().as_str() {
        "sun" => CelestialBody::Sun,
        _ => CelestialBody::Moon,
    };
    let day_start_ms = parse_date_utc_ms(date_str)?;
    let obs = ObserverGeo {
        lat_deg: lm.lat_deg,
        lon_deg: lm.lon_deg,
        elev_ellipsoidal_m: gz as f64 + pack.origin.geoid_undulation_m,
    };
    let track = sample_horizon_track(&SolarEphemerisProvider::new(), body, &obs, day_start_ms, alt_min, alt_max, 60);
    println!(
        "\n=== Inverse Demo: {} on {} ({:.1}°–{:.1}° alt, {} track samples) ===",
        body_str,
        date_str,
        alt_min,
        alt_max,
        track.len()
    );

    let params = InverseParams {
        stride: 2, // 10 m grid scan
        ..InverseParams::for_target(t_e, t_n, target_z, lm.default_min_dist_m as f32, lm.default_max_dist_m as f32)
    };
    let res = solve_inverse_grid(&pack, &params, &track, 5);
    if res.top_candidates.is_empty() {
        println!("  (no candidate spots found within tolerance band)");
    } else {
        for (i, c) in res.top_candidates.iter().enumerate() {
            let hh = (c.t_rel_s as i64) / 3600;
            let mm = ((c.t_rel_s as i64) % 3600) / 60;
            let geo = pack.origin.enu_to_geodetic(astro_core::EnuPoint {
                east_m: c.e_m as f64,
                north_m: c.n_m as f64,
                up_m: 0.0,
            });
            let tag = if (c.walk_mask & walk_mask::ROAD_PATH) != 0 {
                "TRAIL/ROAD"
            } else if (c.walk_mask & walk_mask::FOREST_DENSE) != 0 {
                "FOREST"
            } else {
                "OPEN"
            };
            println!(
                "  #{}: score={:.0}% | {:02}:{:02} UTC | {:.5}°N, {:.5}°E | {:.0}m | az={:.1}° | alt={:.2}° | clr={:+.2}° | {}",
                i + 1,
                c.score * 100.0,
                hh,
                mm,
                geo.lat_deg,
                geo.lon_deg,
                c.dist_m,
                c.az_rad.to_degrees(),
                c.target_alt_rad.to_degrees(),
                c.sky_clearance_rad.to_degrees(),
                tag
            );
        }
    }
    Ok(())
}

/// Minimal pure-Rust `YYYY-MM-DD` -> UTC midnight Unix milliseconds parser (Howard Hinnant algorithm).
fn parse_date_utc_ms(s: &str) -> Result<i64, Box<dyn std::error::Error>> {
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 3 {
        return Err(format!("expected YYYY-MM-DD, got '{s}'").into());
    }
    let y: i64 = parts[0].parse()?;
    let m: i64 = parts[1].parse()?;
    let d: i64 = parts[2].parse()?;
    let y_adj = y - if m <= 2 { 1 } else { 0 };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = (y_adj - era * 400) as u64;
    let m_adj = (if m > 2 { m - 3 } else { m + 9 }) as u64;
    let doy = (153 * m_adj + 2) / 5 + (d as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468;
    Ok(days * 86_400_000)
}
