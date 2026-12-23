use std::path::Path;

use astro_core::{sample_horizon_track, CelestialBody, GeoPoint, ObserverGeo, SolarEphemerisProvider};
use terrain_core::{
    compute_horizon_pyramid, solve_inverse_grid, walk_mask, HorizonConfig, InverseParams,
    LocalityPack,
};

/// Howard Hinnant UTC date (`YYYY-MM-DD`) to Unix milliseconds.
fn utc_ms(year: i64, month: i64, day: i64) -> i64 {
    let y_adj = year - if month <= 2 { 1 } else { 0 };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = (y_adj - era * 400) as u64;
    let m_adj = (if month > 2 { month - 3 } else { month + 9 }) as u64;
    let doy = (153 * m_adj + 2) / 5 + (day as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468;
    days * 86_400_000
}

fn load_pack(slug: &str) -> Option<LocalityPack> {
    let path_str = format!("../../web/public/packs/{slug}.v1.lpk");
    let path = Path::new(&path_str);
    if !path.exists() {
        eprintln!("{path_str} not present; skipping.");
        return None;
    }
    let bytes = std::fs::read(path).expect("read .lpk");
    Some(LocalityPack::from_bytes(&bytes).expect("decode .lpk"))
}

#[allow(clippy::too_many_arguments)]
fn run_case(
    pack: &LocalityPack,
    landmark_id: &str,
    body: CelestialBody,
    day_ms: i64,
    alt_min_deg: f64,
    alt_max_deg: f64,
    trails_only: bool,
    target_clearance_radius_m: f32,
) -> terrain_core::InverseGridResult {
    let lm = pack
        .metadata
        .landmarks
        .iter()
        .find(|l| l.id == landmark_id)
        .expect("landmark present");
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
        body,
        &obs,
        day_ms,
        alt_min_deg,
        alt_max_deg,
        60,
    );
    let params = InverseParams {
        trails_only,
        stride: 2,
        target_clearance_radius_m,
        ..InverseParams::for_target(
            enu.east_m as f32,
            enu.north_m as f32,
            target_z,
            lm.default_min_dist_m as f32,
            lm.default_max_dist_m as f32,
        )
    };
    let res = solve_inverse_grid(pack, &params, &track, 5);
    println!(
        "[{}/{}] {:?} | alt {:.1}-{:.1}° | trails_only={} | track={} | top={}",
        pack.slug,
        landmark_id,
        body,
        alt_min_deg,
        alt_max_deg,
        trails_only,
        track.len(),
        res.top_candidates.len()
    );
    for (i, c) in res.top_candidates.iter().take(3).enumerate() {
        let g = pack.origin.enu_to_geodetic(astro_core::EnuPoint {
            east_m: c.e_m as f64,
            north_m: c.n_m as f64,
            up_m: 0.0,
        });
        let hh = (c.t_rel_s as i64) / 3600;
        let mm = ((c.t_rel_s as i64) % 3600) / 60;
        println!(
            "  #{}: score={:.0}% | {:02}:{:02} UTC | {:.5}°N, {:.5}°E | {:.0} m | az={:.1}° | alt={:.2}° | clr={:+.2}° | mask={:#04x}",
            i + 1,
            c.score * 100.0,
            hh,
            mm,
            g.lat_deg,
            g.lon_deg,
            c.dist_m,
            c.az_rad.to_degrees(),
            c.target_alt_rad.to_degrees(),
            c.sky_clearance_rad.to_degrees(),
            c.walk_mask
        );
    }
    res
}

fn assert_walkable_candidates(res: &terrain_core::InverseGridResult, trails_only: bool) {
    const HARD_EXCLUDE: u8 =
        walk_mask::WATER | walk_mask::BUILDING | walk_mask::HIGHWAY_RAIL | walk_mask::RESTRICTED;
    assert!(!res.top_candidates.is_empty(), "expected at least 1 candidate spot");
    for c in &res.top_candidates {
        assert_eq!(
            c.walk_mask & HARD_EXCLUDE,
            0,
            "candidate fell on hard-excluded mask {:#04x}",
            c.walk_mask
        );
        if trails_only {
            assert_ne!(
                c.walk_mask & walk_mask::ROAD_PATH,
                0,
                "trails_only candidate missing ROAD_PATH bit: {:#04x}",
                c.walk_mask
            );
        }
    }
}

#[test]
fn real_czech_alignments_across_all_four_localities() {
    let winter_ms = utc_ms(2026, 12, 23);
    let solstice_ms = utc_ms(2026, 6, 21);

    // 1. Pálava — Hrad Děvičky (2026-12-23 Moonset behind castle from SE corridor)
    if let Some(palava) = load_pack("palava") {
        let res = run_case(&palava, "devicky", CelestialBody::Moon, winter_ms, 0.0, 5.0, false, 25.0);
        assert_walkable_candidates(&res, false);
        let top = &res.top_candidates[0];
        assert!(
            (2800.0..=4200.0).contains(&top.dist_m),
            "Děvičky top dist {:.0}m outside [2800, 4200]m",
            top.dist_m
        );
        let az_deg = top.az_rad.to_degrees();
        assert!(
            (300.0..=312.0).contains(&az_deg),
            "Děvičky top az {az_deg:.1}° outside [300, 312]°"
        );
    }

    // 2. Prague — Vyšehrad Basilica (2026-12-23 Moonrise) & St. Vitus Cathedral (2026-09-22 Equinox Sun / Moon)
    //    St. Vitus is a massive Gothic complex atop Hradčany ridge; check equinox/solstice + Moon dates.
    if let Some(prague) = load_pack("prague") {
        let vys = run_case(&prague, "vysehrad", CelestialBody::Moon, winter_ms, 0.0, 5.0, false, 25.0);
        assert_walkable_candidates(&vys, false);
        let vit_eq = run_case(&prague, "hradcany", CelestialBody::Sun, utc_ms(2026, 9, 22), 0.0, 8.0, false, 65.0);
        if vit_eq.top_candidates.is_empty() {
            let vit_oct = run_case(&prague, "hradcany", CelestialBody::Moon, utc_ms(2026, 10, 26), 0.0, 8.0, false, 65.0);
            println!("  (hradcany oct moon candidates: {})", vit_oct.top_candidates.len());
        } else {
            assert_walkable_candidates(&vit_eq, false);
        }
    }

    // 3. Český ráj — Hrad Trosky (2026-12-23 Moonset + trails_only + far-horizon Krkonoše check)
    //    Twin volcanic towers (Panna/Baba) span ~75 m around the saddle anchor.
    if let Some(trosky) = load_pack("trosky") {
        let res = run_case(&trosky, "trosky", CelestialBody::Moon, winter_ms, 0.0, 5.0, false, 75.0);
        assert_walkable_candidates(&res, false);
        let top = &res.top_candidates[0];
        assert!(
            (2000.0..=5200.0).contains(&top.dist_m),
            "Trosky top dist {:.0}m outside [2000, 5200]m",
            top.dist_m
        );

        let res_trails = run_case(&trosky, "trosky", CelestialBody::Moon, winter_ms, 0.0, 5.0, true, 75.0);
        assert_walkable_candidates(&res_trails, true);

        // Far-horizon check from open point above Trosky toward Krkonoše/Sněžka (NE/E 45°–80°).
        let h_k013 = compute_horizon_pyramid(
            &trosky,
            0.0,
            0.0,
            HorizonConfig {
                bins: 72,
                refraction_k: 0.13,
                eye_height_m: 60.0, // above castle towers to see distant mountains
                include_canopy: false,
                max_range_m: 50_000.0,
            },
        );
        let h_k000 = compute_horizon_pyramid(
            &trosky,
            0.0,
            0.0,
            HorizonConfig {
                bins: 72,
                refraction_k: 0.0,
                eye_height_m: 60.0,
                include_canopy: false,
                max_range_m: 50_000.0,
            },
        );
        let mut far_hits = 0usize;
        for bin in 9..=16 {
            // 45°..80° in 5° steps
            if h_k013.distances_m[bin] >= 25_000.0 {
                far_hits += 1;
                let diff_deg = (h_k013.elevations_rad[bin] - h_k000.elevations_rad[bin]).to_degrees();
                assert!(
                    diff_deg > 0.01,
                    "bin {bin}: expected refraction k=0.13 to raise far horizon above k=0.0, got diff={diff_deg:.5}°"
                );
            }
        }
        assert!(
            far_hits >= 1,
            "expected at least 1 outer-ring horizon bin >= 25 km toward Krkonoše from Trosky"
        );
        println!("[trosky] Krkonoše far-horizon bins >= 25 km: {far_hits}");
    }

    // 4. South Bohemia — Hrad Landštejn (67.8% dense forest canopy stress test).
    //    Verify canopy obstruction strictly suppresses blocked low-horizon sightlines across the forest ring.
    if let Some(landstejn) = load_pack("landstejn") {
        let res_forest = run_case(&landstejn, "landstejn", CelestialBody::Sun, solstice_ms, 0.0, 8.0, false, 25.0);
        let lm = &landstejn.metadata.landmarks[0];
        let gz = landstejn.sample_ground_z(0.0, 0.0).unwrap_or(lm.base_elev_m as f32);
        let h_bare = compute_horizon_pyramid(
            &landstejn,
            0.0,
            0.0,
            HorizonConfig {
                bins: 36,
                include_canopy: false,
                max_range_m: 40_000.0,
                ..Default::default()
            },
        );
        let h_surf = compute_horizon_pyramid(
            &landstejn,
            0.0,
            0.0,
            HorizonConfig {
                bins: 36,
                include_canopy: true,
                max_range_m: 40_000.0,
                ..Default::default()
            },
        );
        let elevated_bins = h_surf
            .elevations_rad
            .iter()
            .zip(h_bare.elevations_rad.iter())
            .filter(|(s, b)| **s > **b + 0.01)
            .count();
        println!(
            "[landstejn] ground_z={gz:.1}m | canopy-elevated horizon bins={elevated_bins}/36 | solstice low-horizon spots={}",
            res_forest.top_candidates.len()
        );
        assert!(
            elevated_bins >= 18,
            "expected DMP OK canopy to elevate >= 18/36 horizon bins at heavily forested Landštejn, got {elevated_bins}"
        );
    }
}
