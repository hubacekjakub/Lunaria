//! Deterministic synthetic terrain packs used for fast offline CI testing,
//! analytical horizon verification, and cross-target WASM/WGSL parity checks.

use astro_core::EnuOrigin;

use crate::{
    lpk::{GridHeader, InnerTerrain, LocalityPack, OuterTerrain, PackMetadata},
    walk_mask,
};

/// Flat `z = 0` plane extending to `R = 50 km` (exact analytical Earth curvature test).
pub fn build_flat_curvature_plane() -> LocalityPack {
    let inner_w = 200u32;
    let inner_h = 200u32;
    let inner_cell = 10.0f32;
    let inner_hdr = GridHeader {
        width: inner_w,
        height: inner_h,
        origin_e_m: -(inner_w as f32 * inner_cell) * 0.5,
        origin_n_m: -(inner_h as f32 * inner_cell) * 0.5,
        cell_size_m: inner_cell,
        z_base_m: 0.0,
        z_scale_m: 1.0,
        mip_levels: 1,
    };
    let inner_n = inner_hdr.cell_count();
    let inner = InnerTerrain::new(
        inner_hdr,
        vec![0.0; inner_n],
        vec![0.0; inner_n],
        vec![0; inner_n],
    );

    let outer_w = 2000u32;
    let outer_h = 2000u32;
    let outer_cell = 50.0f32;
    let outer_hdr = GridHeader {
        width: outer_w,
        height: outer_h,
        origin_e_m: -(outer_w as f32 * outer_cell) * 0.5,
        origin_n_m: -(outer_h as f32 * outer_cell) * 0.5,
        cell_size_m: outer_cell,
        z_base_m: 0.0,
        z_scale_m: 1.0,
        mip_levels: 1,
    };
    let outer_n = outer_hdr.cell_count();
    let outer = OuterTerrain::new(outer_hdr, vec![0.0; outer_n]);

    LocalityPack {
        slug: "flat_curvature_plane".to_string(),
        origin: EnuOrigin {
            lat_deg: 50.0,
            lon_deg: 15.0,
            elev_orthometric_m: 0.0,
            geoid_undulation_m: 45.0,
        },
        built_unix_s: 0,
        metadata: PackMetadata {
            slug: "flat_curvature_plane".to_string(),
            name: "Synthetic Flat Curvature Plane".to_string(),
            region: "Synthetic".to_string(),
            attribution: "Lunaria synthetic fixture".to_string(),
            source_feeds: vec![],
            built_unix_s: 0,
            max_canopy_cap_m: 100.0,
            cell_pool_mode: "max".to_string(),
            landmarks: vec![],
        },
        inner,
        outer: Some(outer),
        precalc_landmarks: Vec::new(),
    }
}

/// Synthetic `2×2 km @ 5 m` locality containing:
/// - Base elevation `100.0 m`
/// - Gaussian ridge East at `(E = +600 m, N = 0 m)`, peak `+120 m`, `σ = 90 m`
/// - Single-cell `50 m` canopy pillar North at `(E = 0 m, N = +300 m)` (tests max-mip + shadow)
/// - `WATER` band at `N ∈ [-500, -400]`
/// - `ROAD_PATH` corridor at `E ∈ [-800, -200], N ∈ [-20, 20]`
/// - `FOREST_DENSE` patch at `E ∈ [-600, -350], N ∈ [100, 300]`
/// - One `NaN` nodata cell near the SW corner (tests Q16 nodata round-trip)
pub fn build_ridge_and_pillar() -> LocalityPack {
    let w = 400u32;
    let h = 400u32;
    let cell = 5.0f32;
    let origin_e = -(w as f32 * cell) * 0.5;
    let origin_n = -(h as f32 * cell) * 0.5;
    let hdr = GridHeader {
        width: w,
        height: h,
        origin_e_m: origin_e,
        origin_n_m: origin_n,
        cell_size_m: cell,
        z_base_m: 0.0,
        z_scale_m: 1.0,
        mip_levels: 1,
    };

    let n_cells = hdr.cell_count();
    let mut dem = vec![100.0f32; n_cells];
    let mut canopy = vec![0.0f32; n_cells];
    let mut mask = vec![0u8; n_cells];

    for row in 0..h as usize {
        let n = hdr.row_to_n(row);
        for col in 0..w as usize {
            let e = hdr.col_to_e(col);
            let idx = row * w as usize + col;

            // Gaussian ridge East of origin
            let de = e - 600.0;
            let dn = n - 0.0;
            let ridge = 120.0 * (-(de * de + dn * dn * 0.25) / (2.0 * 90.0 * 90.0)).exp();
            dem[idx] = 100.0 + ridge;

            // Single 1-cell 50 m canopy pillar North of origin
            if (e - 2.5).abs() < 2.6 && (n - 302.5).abs() < 2.6 {
                canopy[idx] = 50.0;
            }

            // Walkability features
            if (-500.0..=-400.0).contains(&n) {
                mask[idx] |= walk_mask::WATER;
                canopy[idx] = 0.0;
            }
            if (-800.0..=-200.0).contains(&e) && (-20.0..=20.0).contains(&n) {
                mask[idx] |= walk_mask::ROAD_PATH;
            }
            if (-600.0..=-350.0).contains(&e) && (100.0..=300.0).contains(&n) {
                mask[idx] |= walk_mask::FOREST_DENSE;
            }
        }
    }

    // One explicit nodata pixel in the SW corner
    dem[0] = f32::NAN;

    LocalityPack {
        slug: "analytical_ridge_and_pillar".to_string(),
        origin: EnuOrigin {
            lat_deg: 49.5,
            lon_deg: 15.5,
            elev_orthometric_m: 100.0,
            geoid_undulation_m: 45.0,
        },
        built_unix_s: 0,
        metadata: PackMetadata {
            slug: "analytical_ridge_and_pillar".to_string(),
            name: "Synthetic Ridge & Canopy Pillar".to_string(),
            region: "Synthetic".to_string(),
            attribution: "Lunaria synthetic fixture".to_string(),
            source_feeds: vec![],
            built_unix_s: 0,
            max_canopy_cap_m: 120.0,
            cell_pool_mode: "max".to_string(),
            landmarks: vec![],
        },
        inner: InnerTerrain::new(hdr, dem, canopy, mask),
        outer: None,
        precalc_landmarks: Vec::new(),
    }
}
