use std::path::Path;

use astro_core::GeoPoint;
use terrain_core::{
    compute_horizon_naive, compute_horizon_pyramid, walk_mask, HorizonConfig, LocalityPack,
};

#[test]
fn palava_pack_integrity_and_horizon_parity() {
    let path = Path::new("../../web/public/packs/palava.v1.lpk");
    if !path.exists() {
        eprintln!("palava.v1.lpk not present; skipping real-pack integration test.");
        return;
    }

    let bytes = std::fs::read(path).expect("read palava.v1.lpk");
    let pack = LocalityPack::from_bytes(&bytes).expect("decode palava.v1.lpk");
    assert_eq!(pack.slug, "palava");
    assert!(pack.outer.is_some(), "palava pack should include outer horizon ring");

    // Verify Děvičky and Děvín elevations are realistic Czech heights.
    let devicky = pack
        .metadata
        .landmarks
        .iter()
        .find(|l| l.id == "devicky")
        .expect("devicky landmark");
    let devicky_enu = pack.origin.geodetic_to_enu(GeoPoint {
        lat_deg: devicky.lat_deg,
        lon_deg: devicky.lon_deg,
        elev_ellipsoidal_m: pack.origin.elev_ellipsoidal_m(),
    });
    let devicky_z = pack
        .sample_ground_z(devicky_enu.east_m as f32, devicky_enu.north_m as f32)
        .expect("devicky ground elevation");
    assert!(
        (400.0..=445.0).contains(&devicky_z),
        "unexpected Děvičky ground_z={devicky_z}"
    );

    let devin = pack
        .metadata
        .landmarks
        .iter()
        .find(|l| l.id == "devin")
        .expect("devin landmark");
    let devin_enu = pack.origin.geodetic_to_enu(GeoPoint {
        lat_deg: devin.lat_deg,
        lon_deg: devin.lon_deg,
        elev_ellipsoidal_m: pack.origin.elev_ellipsoidal_m(),
    });
    let devin_z = pack
        .sample_ground_z(devin_enu.east_m as f32, devin_enu.north_m as f32)
        .expect("devin ground elevation");
    assert!(
        (535.0..=560.0).contains(&devin_z),
        "unexpected Děvín ground_z={devin_z}"
    );

    // Every WATER cell must have canopy zeroed out to prevent photogrammetric spikes.
    let mut water_cells = 0usize;
    for (&m, &c) in pack
        .inner
        .walk_mask
        .iter()
        .zip(pack.inner.canopy_m.iter())
    {
        if (m & walk_mask::WATER) != 0 {
            water_cells += 1;
            assert_eq!(c, 0.0, "WATER cell had non-zero canopy height {c}");
        }
    }
    assert!(water_cells > 1000, "expected Nové Mlýny water cells > 1000, got {water_cells}");

    // 1) From Děvičky: exact slab-based pyramid traversal catches close-range castle walls at 10-15 m
    // that fixed-step naive sampling can jump across diagonally, so pyramid must never under-report.
    let cfg = HorizonConfig {
        bins: 36,
        refraction_k: 0.13,
        eye_height_m: 1.7,
        include_canopy: true,
        max_range_m: 45_000.0,
    };
    let naive = compute_horizon_naive(&pack, devicky_enu.east_m as f32, devicky_enu.north_m as f32, cfg);
    let pyr = compute_horizon_pyramid(&pack, devicky_enu.east_m as f32, devicky_enu.north_m as f32, cfg);
    for i in 0..cfg.bins {
        let p_deg = pyr.elevations_rad[i].to_degrees();
        let n_deg = naive.elevations_rad[i].to_degrees();
        assert!(
            p_deg >= n_deg - 0.2,
            "devicky bin {i}: pyramid {p_deg:.4}° unexpectedly lower than naive {n_deg:.4}°"
        );
    }

    // 2) From open ground SE of Děvičky (real Moon alignment corridor, bare terrain + outer ring).
    let open_cfg = HorizonConfig {
        include_canopy: false,
        ..cfg
    };
    let naive_open = compute_horizon_naive(&pack, 2500.0, -1800.0, open_cfg);
    let pyr_open = compute_horizon_pyramid(&pack, 2500.0, -1800.0, open_cfg);
    for i in 0..open_cfg.bins {
        let p_deg = pyr_open.elevations_rad[i].to_degrees();
        let n_deg = naive_open.elevations_rad[i].to_degrees();
        assert!(
            (p_deg - n_deg).abs() <= 0.1,
            "open bare bin {i}: pyramid {p_deg:.4}° vs naive {n_deg:.4}°"
        );
    }
}
