//! Paginated ČÚZK ZABAGED® planimetry fetcher and ENU walkability bitmask rasterizer.

use std::{fs, path::Path, time::Duration};

use astro_core::{EnuOrigin, GeoPoint};
use serde_json::Value;
use terrain_core::walk_mask;

const ZABAGED_BASE: &str = "https://ags.cuzk.gov.cz/arcgis/rest/services/ZABAGED_POLOHOPIS/MapServer";

struct LayerSpec {
    id: u32,
    mask_bit: u8,
    is_polygon: bool,
    line_radius_cells: i32,
}

const LAYERS: &[LayerSpec] = &[
    LayerSpec { id: 132, mask_bit: walk_mask::WATER, is_polygon: true, line_radius_cells: 0 },
    LayerSpec { id: 93, mask_bit: walk_mask::WATER, is_polygon: false, line_radius_cells: 1 },
    LayerSpec { id: 99, mask_bit: walk_mask::BUILDING, is_polygon: true, line_radius_cells: 0 },
    LayerSpec { id: 75, mask_bit: walk_mask::HIGHWAY_RAIL, is_polygon: false, line_radius_cells: 2 },
    LayerSpec { id: 150, mask_bit: walk_mask::ROAD_PATH | walk_mask::TOURIST_TRAIL, is_polygon: false, line_radius_cells: 1 },
    LayerSpec { id: 82, mask_bit: walk_mask::ROAD_PATH, is_polygon: false, line_radius_cells: 1 },
    LayerSpec { id: 83, mask_bit: walk_mask::ROAD_PATH, is_polygon: false, line_radius_cells: 1 },
    LayerSpec { id: 84, mask_bit: walk_mask::ROAD_PATH, is_polygon: false, line_radius_cells: 1 },
    LayerSpec { id: 80, mask_bit: walk_mask::ROAD_PATH, is_polygon: false, line_radius_cells: 1 },
    LayerSpec { id: 142, mask_bit: walk_mask::FOREST_DENSE, is_polygon: true, line_radius_cells: 0 },
    LayerSpec { id: 144, mask_bit: walk_mask::FOREST_DENSE, is_polygon: true, line_radius_cells: 0 },
    LayerSpec { id: 118, mask_bit: walk_mask::RESTRICTED, is_polygon: true, line_radius_cells: 0 },
    LayerSpec { id: 117, mask_bit: walk_mask::RESTRICTED, is_polygon: true, line_radius_cells: 0 },
];

/// Fetch (with local JSON cache) and rasterize ZABAGED® layers into the inner 5 m `walk_mask`.
#[allow(clippy::too_many_arguments)]
pub fn fetch_and_rasterize_walk_mask(
    cache_root: &Path,
    slug: &str,
    origin: EnuOrigin,
    width: usize,
    height: usize,
    origin_e_m: f32,
    origin_n_m: f32,
    cell_size_m: f32,
    bbox_wgs84: (f64, f64, f64, f64), // (min_lon, min_lat, max_lon, max_lat)
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let dir = cache_root.join("zabaged").join(slug);
    fs::create_dir_all(&dir)?;

    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .build();
    let agent = ureq::Agent::new_with_config(config);

    let mut mask = vec![0u8; width * height];
    let (min_lon, min_lat, max_lon, max_lat) = bbox_wgs84;
    let geom_param = format!("{min_lon:.6},{min_lat:.6},{max_lon:.6},{max_lat:.6}");

    for spec in LAYERS {
        let cache_file = dir.join(format!("layer_{}.json", spec.id));
        let features: Vec<Value> = if cache_file.exists() {
            let txt = fs::read_to_string(&cache_file)?;
            serde_json::from_str(&txt)?
        } else {
            let fetched = fetch_layer_paginated(&agent, spec.id, &geom_param)?;
            fs::write(&cache_file, serde_json::to_string(&fetched)?)?;
            fetched
        };

        println!(
            "  ZABAGED layer {:>3} -> {} features (mask {:#04x})",
            spec.id,
            features.len(),
            spec.mask_bit
        );

        for feat in &features {
            let Some(geom) = feat.get("geometry") else {
                continue;
            };
            if spec.is_polygon {
                if let Some(rings) = geom.get("rings").and_then(|v| v.as_array()) {
                    rasterize_polygon_rings(
                        &mut mask,
                        width,
                        height,
                        origin,
                        origin_e_m,
                        origin_n_m,
                        cell_size_m,
                        rings,
                        spec.mask_bit,
                    );
                }
            } else if let Some(paths) = geom.get("paths").and_then(|v| v.as_array()) {
                for path in paths {
                    if let Some(pts) = path.as_array() {
                        rasterize_polyline(
                            &mut mask,
                            width,
                            height,
                            origin,
                            origin_e_m,
                            origin_n_m,
                            cell_size_m,
                            pts,
                            spec.mask_bit,
                            spec.line_radius_cells,
                        );
                    }
                }
            }
        }
    }

    Ok(mask)
}

fn fetch_layer_paginated(
    agent: &ureq::Agent,
    layer_id: u32,
    geom_param: &str,
) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    let mut all = Vec::new();
    let mut offset = 0usize;
    let page_size = 2000usize;

    loop {
        let url = format!(
            "{ZABAGED_BASE}/{layer_id}/query?geometry={geom_param}&geometryType=esriGeometryEnvelope&inSR=4326&outSR=4326&spatialRel=esriSpatialRelIntersects&returnGeometry=true&outFields=OBJECTID&resultRecordCount={page_size}&resultOffset={offset}&f=json"
        );
        let mut resp = agent.get(&url).call()?;
        let body: Value = serde_json::from_slice(
            &resp.body_mut().with_config().limit(64 * 1024 * 1024).read_to_vec()?,
        )?;
        if let Some(err) = body.get("error") {
            return Err(format!("ZABAGED layer {layer_id} error: {err}").into());
        }
        let page_features = body
            .get("features")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let count = page_features.len();
        all.extend(page_features);

        let exceeded = body
            .get("exceededTransferLimit")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !exceeded || count == 0 {
            break;
        }
        offset += count;
    }

    Ok(all)
}

#[allow(clippy::too_many_arguments)]
fn rasterize_polygon_rings(
    mask: &mut [u8],
    width: usize,
    height: usize,
    origin: EnuOrigin,
    origin_e_m: f32,
    origin_n_m: f32,
    cell_size_m: f32,
    rings: &[Value],
    bit: u8,
) {
    let mut poly_rings: Vec<Vec<(f32, f32)>> = Vec::with_capacity(rings.len());
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for ring in rings {
        let Some(pts) = ring.as_array() else {
            continue;
        };
        let mut grid_pts = Vec::with_capacity(pts.len());
        for pt in pts {
            if let (Some(lon), Some(lat)) = (
                pt.get(0).and_then(|v| v.as_f64()),
                pt.get(1).and_then(|v| v.as_f64()),
            ) {
                let enu = origin.geodetic_to_enu(GeoPoint {
                    lat_deg: lat,
                    lon_deg: lon,
                    elev_ellipsoidal_m: origin.elev_ellipsoidal_m(),
                });
                let gx = (enu.east_m as f32 - origin_e_m) / cell_size_m;
                let gy = (enu.north_m as f32 - origin_n_m) / cell_size_m;
                min_y = min_y.min(gy);
                max_y = max_y.max(gy);
                grid_pts.push((gx, gy));
            }
        }
        if grid_pts.len() >= 3 {
            poly_rings.push(grid_pts);
        }
    }

    if poly_rings.is_empty() {
        return;
    }

    let r0 = (min_y.floor() as isize).clamp(0, height as isize - 1) as usize;
    let r1 = (max_y.ceil() as isize).clamp(0, height as isize - 1) as usize;
    let mut xs = Vec::new();

    // Even-odd scanline fill across all rings handles outer shells and island holes cleanly.
    for row in r0..=r1 {
        let yc = row as f32 + 0.5;
        xs.clear();
        for ring in &poly_rings {
            for edge in ring.windows(2) {
                let (x0, y0) = edge[0];
                let (x1, y1) = edge[1];
                if (y0 <= yc && y1 > yc) || (y1 <= yc && y0 > yc) {
                    let t = (yc - y0) / (y1 - y0);
                    xs.push(x0 + t * (x1 - x0));
                }
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.chunks_exact(2) {
            let c0 = (pair[0].floor() as isize).clamp(0, width as isize - 1) as usize;
            let c1 = (pair[1].ceil() as isize).clamp(0, width as isize - 1) as usize;
            let row_off = row * width;
            for cell in &mut mask[row_off + c0..=row_off + c1] {
                *cell |= bit;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn rasterize_polyline(
    mask: &mut [u8],
    width: usize,
    height: usize,
    origin: EnuOrigin,
    origin_e_m: f32,
    origin_n_m: f32,
    cell_size_m: f32,
    pts: &[Value],
    bit: u8,
    radius: i32,
) {
    let mut prev: Option<(i32, i32)> = None;
    for pt in pts {
        let (Some(lon), Some(lat)) = (
            pt.get(0).and_then(|v| v.as_f64()),
            pt.get(1).and_then(|v| v.as_f64()),
        ) else {
            continue;
        };
        let enu = origin.geodetic_to_enu(GeoPoint {
            lat_deg: lat,
            lon_deg: lon,
            elev_ellipsoidal_m: origin.elev_ellipsoidal_m(),
        });
        let cx = ((enu.east_m as f32 - origin_e_m) / cell_size_m).floor() as i32;
        let cy = ((enu.north_m as f32 - origin_n_m) / cell_size_m).floor() as i32;
        if let Some((px, py)) = prev {
            stamp_segment(mask, width, height, px, py, cx, cy, bit, radius);
        }
        prev = Some((cx, cy));
    }
}

#[allow(clippy::too_many_arguments)]
fn stamp_segment(
    mask: &mut [u8],
    width: usize,
    height: usize,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    bit: u8,
    radius: i32,
) {
    let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        let cx = (x0 as f32 + (x1 - x0) as f32 * t).round() as i32;
        let cy = (y0 as f32 + (y1 - y0) as f32 * t).round() as i32;
        if cx < -radius || cy < -radius || cx >= width as i32 + radius || cy >= height as i32 + radius {
            continue;
        }
        for dy in -radius..=radius {
            let ry = cy + dy;
            if ry < 0 || ry >= height as i32 {
                continue;
            }
            for dx in -radius..=radius {
                let rx = cx + dx;
                if rx < 0 || rx >= width as i32 {
                    continue;
                }
                mask[ry as usize * width + rx as usize] |= bit;
            }
        }
    }
}
