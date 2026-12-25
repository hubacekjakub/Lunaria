//! Builds a complete `.lpk` v1 locality pack from ČÚZK `EPSG:3045` feeds and ZABAGED®.

use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use astro_core::EnuPoint;
use terrain_core::{
    walk_mask, GridHeader, InnerTerrain, LocalityConfig, LocalityPack, LpkWriteOptions,
    OuterTerrain, PackMetadata,
};

use crate::{
    crs::{geodetic_to_tm33n, tm33n_to_geodetic},
    cuzk::{ensure_tiles_downloaded, load_tile_zip, tiles_for_tm33n_bbox, CuzkProduct},
    zabaged::fetch_and_rasterize_walk_mask,
};

/// Build and write a zstd-compressed `.lpk` v1 locality pack for `loc`.
pub fn build_locality_pack(
    loc: &LocalityConfig,
    cache_root: &Path,
    out_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let origin = loc.enu_origin();

    // 1. Inner high-res ENU grid dimensions
    let inner_cell = loc.inner_cell_m as f32;
    let inner_w = (loc.inner_size_m / loc.inner_cell_m).round() as u32;
    let inner_h = inner_w;
    let inner_origin_e = -(loc.inner_size_m as f32) * 0.5;
    let inner_origin_n = -(loc.inner_size_m as f32) * 0.5;
    let inner_hdr = GridHeader {
        width: inner_w,
        height: inner_h,
        origin_e_m: inner_origin_e,
        origin_n_m: inner_origin_n,
        cell_size_m: inner_cell,
        z_base_m: 0.0,
        z_scale_m: 1.0,
        mip_levels: 1,
    };

    // 2. Outer coarse horizon ring dimensions
    let outer_size_m = loc.outer_radius_m * 2.0;
    let outer_cell = loc.outer_cell_m as f32;
    let outer_w = (outer_size_m / loc.outer_cell_m).round() as u32;
    let outer_h = outer_w;
    let outer_origin_e = -(outer_size_m as f32) * 0.5;
    let outer_origin_n = -(outer_size_m as f32) * 0.5;
    let outer_hdr = GridHeader {
        width: outer_w,
        height: outer_h,
        origin_e_m: outer_origin_e,
        origin_n_m: outer_origin_n,
        cell_size_m: outer_cell,
        z_base_m: 0.0,
        z_scale_m: 1.0,
        mip_levels: 1,
    };

    // 3. Compute TM33N & WGS84 bounding boxes
    let inner_bbox = enu_bbox_to_tm33n(&origin, inner_origin_e as f64, inner_origin_n as f64, loc.inner_size_m);
    let outer_bbox = enu_bbox_to_tm33n(&origin, outer_origin_e as f64, outer_origin_n as f64, outer_size_m);
    let inner_wgs_bbox = enu_bbox_to_wgs84(&origin, inner_origin_e as f64, inner_origin_n as f64, loc.inner_size_m);

    println!("=== Building locality '{}' ({}×{} inner, {}×{} outer) ===", loc.slug, inner_w, inner_h, outer_w, outer_h);

    // 4. Download tiles
    let inner_tiles = tiles_for_tm33n_bbox(inner_bbox.0, inner_bbox.1, inner_bbox.2, inner_bbox.3);
    let outer_tiles = tiles_for_tm33n_bbox(outer_bbox.0, outer_bbox.1, outer_bbox.2, outer_bbox.3);

    let dmr_outer_files = ensure_tiles_downloaded(cache_root, CuzkProduct::Dmr4g, &outer_tiles)?;
    let dmp_inner_files = ensure_tiles_downloaded(cache_root, CuzkProduct::DmpOk, &inner_tiles)?;

    // 5. Fetch & rasterize ZABAGED® walkability bitmask (inner 5 m grid)
    println!("Fetching & rasterizing ZABAGED® walkability mask...");
    let walk = fetch_and_rasterize_walk_mask(
        cache_root,
        &loc.slug,
        origin,
        inner_w as usize,
        inner_h as usize,
        inner_origin_e,
        inner_origin_n,
        inner_cell,
        inner_wgs_bbox,
    )?;

    // 6. Populate inner 5 m bare DMR 4G and outer 50 m bare DMR 4G tile-by-tile
    println!("Reprojecting DMR 4G tiles into ENU inner & outer grids...");
    let mut inner_dem = vec![f32::NAN; inner_hdr.cell_count()];
    let mut outer_dem = vec![f32::NAN; outer_hdr.cell_count()];

    // Filter which outer DMR files also overlap the inner bbox.
    for (idx, (tile, path)) in dmr_outer_files.iter().enumerate() {
        let Ok(raster) = load_tile_zip(*tile, path) else {
            eprintln!("  WARN: failed to decode DMR tile {}", tile.name());
            continue;
        };
        let t_min_e = raster.min_e_m;
        let t_max_e = raster.min_e_m + raster.width as f64 * raster.dx_m;
        let t_min_n = raster.max_n_m - raster.height as f64 * raster.dy_m;
        let t_max_n = raster.max_n_m;

        // Splat onto outer 50 m grid cells whose center falls inside this tile.
        let (oe0, oe1, on0, on1) = tile_enu_bounds(&origin, t_min_e, t_max_e, t_min_n, t_max_n);
        splat_bilinear(&outer_hdr, &mut outer_dem, &origin, &raster, oe0, oe1, on0, on1);

        // If overlapping inner bbox, also splat bilinearly onto inner 5 m grid.
        if t_max_e >= inner_bbox.0 - 50.0
            && t_min_e <= inner_bbox.1 + 50.0
            && t_max_n >= inner_bbox.2 - 50.0
            && t_min_n <= inner_bbox.3 + 50.0
        {
            splat_bilinear(&inner_hdr, &mut inner_dem, &origin, &raster, oe0, oe1, on0, on1);
        }

        if (idx + 1) % 100 == 0 || idx + 1 == dmr_outer_files.len() {
            println!("  DMR reprojected: {}/{}", idx + 1, dmr_outer_files.len());
        }
    }

    // 7. Stream DMP OK 0.5 m tiles using CONSERVATIVE MAX-POOLING into 5 m inner cells
    // Uses exact 4-corner ENU projection + bilinear interpolation per tile (< 2 cm error over 2 km).
    println!("Max-pooling DMP OK (0.5 m -> 5 m) surface elevations...");
    let mut inner_dmp_max = vec![f32::NEG_INFINITY; inner_hdr.cell_count()];
    for (idx, (tile, path)) in dmp_inner_files.iter().enumerate() {
        let Ok(raster) = load_tile_zip(*tile, path) else {
            eprintln!("  WARN: failed to decode DMPOK tile {}", tile.name());
            continue;
        };
        let t_min_e = raster.min_e_m;
        let t_max_e = raster.min_e_m + raster.width as f64 * raster.dx_m;
        let t_min_n = raster.max_n_m - raster.height as f64 * raster.dy_m;
        let t_max_n = raster.max_n_m;

        let to_enu = |tm_e: f64, tm_n: f64| -> (f64, f64) {
            let (lat, lon) = tm33n_to_geodetic(tm_e, tm_n);
            let enu = origin.geodetic_to_enu(astro_core::GeoPoint {
                lat_deg: lat,
                lon_deg: lon,
                elev_ellipsoidal_m: origin.elev_ellipsoidal_m(),
            });
            (enu.east_m, enu.north_m)
        };
        let p00 = to_enu(t_min_e, t_max_n); // top-left
        let p10 = to_enu(t_max_e, t_max_n); // top-right
        let p01 = to_enu(t_min_e, t_min_n); // bottom-left
        let p11 = to_enu(t_max_e, t_min_n); // bottom-right

        let pw = raster.width as usize;
        let ph = raster.height as usize;
        let inv_w = 1.0 / (pw as f64);
        let inv_h = 1.0 / (ph as f64);
        let oe = inner_origin_e as f64;
        let on = inner_origin_n as f64;
        let inv_cell = 1.0 / (inner_cell as f64);
        let iw = inner_w as isize;
        let ih = inner_h as isize;

        for r in 0..ph {
            let v = (r as f64 + 0.5) * inv_h;
            let row_l_e = p00.0 + (p01.0 - p00.0) * v;
            let row_l_n = p00.1 + (p01.1 - p00.1) * v;
            let row_r_e = p10.0 + (p11.0 - p10.0) * v;
            let row_r_n = p10.1 + (p11.1 - p10.1) * v;
            let de_step = (row_r_e - row_l_e) * inv_w;
            let dn_step = (row_r_n - row_l_n) * inv_w;
            let mut enu_e = row_l_e + 0.5 * de_step;
            let mut enu_n = row_l_n + 0.5 * dn_step;
            let row_slice = &raster.data[r * pw..(r + 1) * pw];

            for &z in row_slice {
                if z.is_finite() {
                    let ec = ((enu_e - oe) * inv_cell).floor() as isize;
                    let er = ((enu_n - on) * inv_cell).floor() as isize;
                    if ec >= 0 && er >= 0 && ec < iw && er < ih {
                        let dst = &mut inner_dmp_max[er as usize * inner_w as usize + ec as usize];
                        if z > *dst {
                            *dst = z;
                        }
                    }
                }
                enu_e += de_step;
                enu_n += dn_step;
            }
        }
        println!("  DMPOK max-pooled: {}/{}", idx + 1, dmp_inner_files.len());
    }

    // 8. Derive obstruction height `max(0.0, dmp_ok - dmr_4g)`, zero over ZABAGED WATER
    let mut inner_canopy = vec![0.0f32; inner_hdr.cell_count()];
    for i in 0..inner_hdr.cell_count() {
        if (walk[i] & walk_mask::WATER) != 0 {
            inner_canopy[i] = 0.0;
            continue;
        }
        let d = inner_dem[i];
        let s = inner_dmp_max[i];
        if d.is_finite() && s.is_finite() {
            inner_canopy[i] = (s - d).max(0.0).min(loc.max_canopy_cap_m);
        }
    }

    let built_unix_s = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
    let mut pack = LocalityPack {
        slug: loc.slug.clone(),
        origin,
        built_unix_s,
        metadata: PackMetadata {
            slug: loc.slug.clone(),
            name: loc.name.clone(),
            region: loc.region.clone(),
            attribution: "© ČÚZK (CC BY 4.0) — DMR 4G, DMP OK, ZABAGED®".to_string(),
            source_feeds: vec![
                "https://atom.cuzk.gov.cz/DMR4G-ETRS89-TIFF/DMR4G-ETRS89-TIFF.xml".to_string(),
                "https://atom.cuzk.gov.cz/DMPOK-ETRS89-TIFF/DMPOK-ETRS89-TIFF.xml".to_string(),
                "https://ags.cuzk.gov.cz/arcgis/rest/services/ZABAGED_POLOHOPIS/MapServer".to_string(),
            ],
            built_unix_s,
            max_canopy_cap_m: loc.max_canopy_cap_m,
            cell_pool_mode: "max".to_string(),
            landmarks: loc.landmarks.clone(),
        },
        inner: InnerTerrain::new(inner_hdr, inner_dem, inner_canopy, walk),
        outer: Some(OuterTerrain::new(outer_hdr, outer_dem)),
        precalc_landmarks: Vec::new(),
    };

    pack.build_precalc_landmarks();
    let total_vis_cells: usize = pack
        .precalc_landmarks
        .iter()
        .map(|lm| lm.visible_cells.len())
        .sum();
    println!(
        "Precalculated {} landmark viewshed(s) ({} total visible cells).",
        pack.precalc_landmarks.len(),
        total_vis_cells
    );

    let bytes = pack.to_bytes(LpkWriteOptions::default())?;
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(out_path, &bytes)?;
    println!(
        "Wrote {} ({:.2} MB zstd-compressed)",
        out_path.display(),
        bytes.len() as f64 / (1024.0 * 1024.0)
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn splat_bilinear(
    hdr: &GridHeader,
    dst: &mut [f32],
    origin: &astro_core::EnuOrigin,
    raster: &crate::cuzk::TileRaster,
    e0: f64,
    e1: f64,
    n0: f64,
    n1: f64,
) {
    let c0 = ((e0 - hdr.origin_e_m as f64) / hdr.cell_size_m as f64 - 1.0)
        .floor()
        .max(0.0) as usize;
    let c1 = ((e1 - hdr.origin_e_m as f64) / hdr.cell_size_m as f64 + 1.0)
        .ceil()
        .min(hdr.width as f64 - 1.0) as usize;
    let r0 = ((n0 - hdr.origin_n_m as f64) / hdr.cell_size_m as f64 - 1.0)
        .floor()
        .max(0.0) as usize;
    let r1 = ((n1 - hdr.origin_n_m as f64) / hdr.cell_size_m as f64 + 1.0)
        .ceil()
        .min(hdr.height as f64 - 1.0) as usize;

    let w = hdr.width as usize;
    for r in r0..=r1 {
        let n = hdr.row_to_n(r) as f64;
        for c in c0..=c1 {
            let e = hdr.col_to_e(c) as f64;
            let geo = origin.enu_to_geodetic(EnuPoint {
                east_m: e,
                north_m: n,
                up_m: 0.0,
            });
            let (tm_e, tm_n) = geodetic_to_tm33n(geo.lat_deg, geo.lon_deg);
            if let Some(z) = raster.sample_bilinear(tm_e, tm_n) {
                dst[r * w + c] = z;
            }
        }
    }
}

fn tile_enu_bounds(
    origin: &astro_core::EnuOrigin,
    t_min_e: f64,
    t_max_e: f64,
    t_min_n: f64,
    t_max_n: f64,
) -> (f64, f64, f64, f64) {
    let corners = [
        (t_min_e, t_min_n),
        (t_max_e, t_min_n),
        (t_min_e, t_max_n),
        (t_max_e, t_max_n),
    ];
    let mut e0 = f64::INFINITY;
    let mut e1 = f64::NEG_INFINITY;
    let mut n0 = f64::INFINITY;
    let mut n1 = f64::NEG_INFINITY;
    for (ce, cn) in corners {
        let (lat, lon) = tm33n_to_geodetic(ce, cn);
        let enu = origin.geodetic_to_enu(astro_core::GeoPoint {
            lat_deg: lat,
            lon_deg: lon,
            elev_ellipsoidal_m: origin.elev_ellipsoidal_m(),
        });
        e0 = e0.min(enu.east_m);
        e1 = e1.max(enu.east_m);
        n0 = n0.min(enu.north_m);
        n1 = n1.max(enu.north_m);
    }
    (e0, e1, n0, n1)
}

fn enu_bbox_to_tm33n(
    origin: &astro_core::EnuOrigin,
    origin_e: f64,
    origin_n: f64,
    size_m: f64,
) -> (f64, f64, f64, f64) {
    let corners = [
        (origin_e, origin_n),
        (origin_e + size_m, origin_n),
        (origin_e, origin_n + size_m),
        (origin_e + size_m, origin_n + size_m),
    ];
    let mut min_e = f64::INFINITY;
    let mut max_e = f64::NEG_INFINITY;
    let mut min_n = f64::INFINITY;
    let mut max_n = f64::NEG_INFINITY;
    for (e, n) in corners {
        let geo = origin.enu_to_geodetic(EnuPoint {
            east_m: e,
            north_m: n,
            up_m: 0.0,
        });
        let (te, tn) = geodetic_to_tm33n(geo.lat_deg, geo.lon_deg);
        min_e = min_e.min(te);
        max_e = max_e.max(te);
        min_n = min_n.min(tn);
        max_n = max_n.max(tn);
    }
    (min_e, max_e, min_n, max_n)
}

fn enu_bbox_to_wgs84(
    origin: &astro_core::EnuOrigin,
    origin_e: f64,
    origin_n: f64,
    size_m: f64,
) -> (f64, f64, f64, f64) {
    let corners = [
        (origin_e, origin_n),
        (origin_e + size_m, origin_n),
        (origin_e, origin_n + size_m),
        (origin_e + size_m, origin_n + size_m),
    ];
    let mut min_lon = f64::INFINITY;
    let mut max_lon = f64::NEG_INFINITY;
    let mut min_lat = f64::INFINITY;
    let mut max_lat = f64::NEG_INFINITY;
    for (e, n) in corners {
        let geo = origin.enu_to_geodetic(EnuPoint {
            east_m: e,
            north_m: n,
            up_m: 0.0,
        });
        min_lon = min_lon.min(geo.lon_deg);
        max_lon = max_lon.max(geo.lon_deg);
        min_lat = min_lat.min(geo.lat_deg);
        max_lat = max_lat.max(geo.lat_deg);
    }
    (min_lon, min_lat, max_lon, max_lat)
}
