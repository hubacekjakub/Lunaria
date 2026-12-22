//! ČÚZK `EPSG:3045` (`ETRS89/TM33N`) 2×2 km tile fetcher and GeoTIFF decoder.
//!
//! Fetches tiles on-demand from `https://openzu.cuzk.gov.cz/opendata/{DMR4G-TIFF|DMPOK-TIFF}/epsg-3045/{e_km}_{n_km}.zip`,
//! caches them under `data/cache/cuzk/`, and records HTTP 404s (e.g., Austrian border) as `.404` markers.

use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use rayon::prelude::*;
use tiff::decoder::{Decoder, DecodingResult};
use zip::ZipArchive;

/// ČÚZK raster product kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CuzkProduct {
    Dmr4g,
    DmpOk,
}

impl CuzkProduct {
    pub fn subdir(self) -> &'static str {
        match self {
            Self::Dmr4g => "dmr4g",
            Self::DmpOk => "dmpok",
        }
    }

    pub fn url_for_tile(self, e_km: i32, n_km: i32) -> String {
        let product = match self {
            Self::Dmr4g => "DMR4G-TIFF",
            Self::DmpOk => "DMPOK-TIFF",
        };
        format!("https://openzu.cuzk.gov.cz/opendata/{product}/epsg-3045/{e_km}_{n_km}.zip")
    }
}

/// Tile identifier representing a 2×2 km `EPSG:3045` tile (`[e_km*1000, e_km*1000+2000]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileId {
    pub e_km: i32,
    pub n_km: i32,
}

impl TileId {
    pub fn name(self) -> String {
        format!("{}_{}", self.e_km, self.n_km)
    }
}

/// Decoded single tile raster stored in top-down TIFF row order.
#[derive(Debug)]
pub struct TileRaster {
    pub width: u32,
    pub height: u32,
    /// Easting of left edge of pixel `(0, 0)` (meters, `EPSG:3045`).
    pub min_e_m: f64,
    /// Northing of top edge of pixel `(0, 0)` (meters, `EPSG:3045`).
    pub max_n_m: f64,
    /// Positive horizontal pixel size (meters).
    pub dx_m: f64,
    /// Positive vertical pixel size (meters).
    pub dy_m: f64,
    /// Row-major top-down elevation values (`NaN` = nodata).
    pub data: Vec<f32>,
}

impl TileRaster {
    #[inline]
    pub fn sample_nearest(&self, e_m: f64, n_m: f64) -> Option<f32> {
        let col = ((e_m - self.min_e_m) / self.dx_m).floor() as isize;
        let row = ((self.max_n_m - n_m) / self.dy_m).floor() as isize;
        if col < 0 || row < 0 || col >= self.width as isize || row >= self.height as isize {
            return None;
        }
        let v = self.data[row as usize * self.width as usize + col as usize];
        v.is_finite().then_some(v)
    }

    #[inline]
    pub fn sample_bilinear(&self, e_m: f64, n_m: f64) -> Option<f32> {
        let fx = (e_m - self.min_e_m) / self.dx_m - 0.5;
        let fy = (self.max_n_m - n_m) / self.dy_m - 0.5;
        let max_x = (self.width - 1) as f64;
        let max_y = (self.height - 1) as f64;
        if fx < -0.5 || fy < -0.5 || fx > max_x + 0.5 || fy > max_y + 0.5 {
            return None;
        }
        let cx = fx.clamp(0.0, max_x);
        let cy = fy.clamp(0.0, max_y);
        let x0 = cx.floor() as usize;
        let y0 = cy.floor() as usize;
        let x1 = (x0 + 1).min(self.width as usize - 1);
        let y1 = (y0 + 1).min(self.height as usize - 1);
        let tx = (cx - x0 as f64) as f32;
        let ty = (cy - y0 as f64) as f32;

        let w = self.width as usize;
        let v00 = self.data[y0 * w + x0];
        let v10 = self.data[y0 * w + x1];
        let v01 = self.data[y1 * w + x0];
        let v11 = self.data[y1 * w + x1];
        if !(v00.is_finite() && v10.is_finite() && v01.is_finite() && v11.is_finite()) {
            return self.sample_nearest(e_m, n_m);
        }
        let v0 = v00 + (v10 - v00) * tx;
        let v1 = v01 + (v11 - v01) * tx;
        Some(v0 + (v1 - v0) * ty)
    }
}

/// Enumerate all even-kilometer 2×2 km tiles intersecting an `EPSG:3045` bounding box.
pub fn tiles_for_tm33n_bbox(min_e: f64, max_e: f64, min_n: f64, max_n: f64) -> Vec<TileId> {
    let e0 = ((min_e / 2000.0).floor() as i32) * 2;
    let e1 = ((max_e / 2000.0).floor() as i32) * 2;
    let n0 = ((min_n / 2000.0).floor() as i32) * 2;
    let n1 = ((max_n / 2000.0).floor() as i32) * 2;

    let mut tiles = Vec::new();
    let mut n = n0;
    while n <= n1 {
        let mut e = e0;
        while e <= e1 {
            tiles.push(TileId { e_km: e, n_km: n });
            e += 2;
        }
        n += 2;
    }
    tiles
}

/// Cache directory path for a specific tile.
pub fn tile_cache_path(cache_root: &Path, product: CuzkProduct, tile: TileId) -> PathBuf {
    cache_root
        .join("cuzk")
        .join(product.subdir())
        .join(format!("{}.zip", tile.name()))
}

fn tile_404_path(cache_root: &Path, product: CuzkProduct, tile: TileId) -> PathBuf {
    cache_root
        .join("cuzk")
        .join(product.subdir())
        .join(format!("{}.404", tile.name()))
}

/// Download missing tiles concurrently into `cache_root` (caching HTTP 404s as `.404` markers).
/// Returns the list of tiles that exist locally and are ready to decode.
pub fn ensure_tiles_downloaded(
    cache_root: &Path,
    product: CuzkProduct,
    tiles: &[TileId],
) -> Result<Vec<(TileId, PathBuf)>, Box<dyn std::error::Error>> {
    let dir = cache_root.join("cuzk").join(product.subdir());
    fs::create_dir_all(&dir)?;

    let missing: Vec<TileId> = tiles
        .iter()
        .copied()
        .filter(|&t| {
            !tile_cache_path(cache_root, product, t).exists()
                && !tile_404_path(cache_root, product, t).exists()
        })
        .collect();

    if !missing.is_empty() {
        println!(
            "Downloading {} {} tiles ({} already cached)...",
            missing.len(),
            product.subdir(),
            tiles.len() - missing.len()
        );
        let done = AtomicUsize::new(0);
        let total = missing.len();

        let pool = rayon::ThreadPoolBuilder::new().num_threads(6).build()?;
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(90)))
            .http_status_as_error(false)
            .build();
        let agent = ureq::Agent::new_with_config(config);

        pool.install(|| {
            missing.par_iter().for_each(|&tile| {
                let zip_path = tile_cache_path(cache_root, product, tile);
                let marker_path = tile_404_path(cache_root, product, tile);
                let url = product.url_for_tile(tile.e_km, tile.n_km);

                for attempt in 1..=3 {
                    match agent.get(&url).call() {
                        Ok(mut resp) => {
                            let status = resp.status().as_u16();
                            if status == 404 {
                                let _ = fs::write(&marker_path, b"404");
                                break;
                            }
                            if status == 200 {
                                match resp.body_mut().with_config().limit(256 * 1024 * 1024).read_to_vec() {
                                    Ok(bytes) => {
                                        let tmp_path = zip_path.with_extension("zip.part");
                                        if fs::write(&tmp_path, &bytes).is_ok() {
                                            let _ = fs::rename(&tmp_path, &zip_path);
                                        }
                                        break;
                                    }
                                    Err(e) => {
                                        eprintln!("  [{}/3] read error {url}: {e}", attempt);
                                    }
                                }
                            } else {
                                eprintln!("  [{}/3] HTTP {status} for {url}", attempt);
                            }
                        }
                        Err(e) => {
                            eprintln!("  [{}/3] request error {url}: {e}", attempt);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(500 * attempt));
                }

                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                if n % 25 == 0 || n == total {
                    println!("  {} progress: {n}/{total}", product.subdir());
                }
            });
        });
    }

    let mut available = Vec::new();
    for &t in tiles {
        let p = tile_cache_path(cache_root, product, t);
        if p.exists() {
            available.push((t, p));
        }
    }
    println!(
        "  {} ready: {}/{} tiles present ({} outside border / missing)",
        product.subdir(),
        available.len(),
        tiles.len(),
        tiles.len() - available.len()
    );
    Ok(available)
}

/// Extract and decode a cached ČÚZK tile ZIP into a `TileRaster`.
pub fn load_tile_zip(tile: TileId, path: &Path) -> Result<TileRaster, Box<dyn std::error::Error>> {
    let file = fs::File::open(path)?;
    let mut archive = ZipArchive::new(file)?;

    let mut tfw_text: Option<String> = None;
    let mut tif_bytes: Option<Vec<u8>> = None;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name()?.to_ascii_lowercase();
        if name.ends_with(".tfw") {
            let mut s = String::new();
            entry.read_to_string(&mut s)?;
            tfw_text = Some(s);
        } else if name.ends_with(".tif") || name.ends_with(".tiff") {
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf)?;
            tif_bytes = Some(buf);
        }
    }

    let tif_bytes = tif_bytes.ok_or_else(|| format!("no .tif inside {}", path.display()))?;
    let mut decoder = Decoder::new(Cursor::new(tif_bytes))?;
    let (width, height) = decoder.dimensions()?;
    let decoded = decoder.read_image()?;

    let mut data = match decoded {
        DecodingResult::F32(v) => v,
        DecodingResult::F64(v) => v.into_iter().map(|x| x as f32).collect(),
        DecodingResult::U16(v) => v.into_iter().map(|x| x as f32).collect(),
        DecodingResult::I16(v) => v.into_iter().map(|x| x as f32).collect(),
        DecodingResult::U8(v) => v.into_iter().map(|x| x as f32).collect(),
        DecodingResult::I32(v) => v.into_iter().map(|x| x as f32).collect(),
        DecodingResult::U32(v) => v.into_iter().map(|x| x as f32).collect(),
        other => {
            return Err(format!("unsupported TIFF pixel format {:?} in {}", other, path.display()).into())
        }
    };

    // Sanitize ČÚZK nodata markers (-9999, NaN, out-of-range Czech heights).
    for v in &mut data {
        if !v.is_finite() || *v < -100.0 || *v > 3000.0 {
            *v = f32::NAN;
        }
    }

    let (min_e_m, max_n_m, dx_m, dy_m) = if let Some(tfw) = tfw_text {
        parse_tfw(&tfw)?
    } else {
        // Exact 2×2 km EPSG:3045 tile bounds from filename `{e_km}_{n_km}`.
        let min_e = (tile.e_km as f64) * 1000.0;
        let max_n = (tile.n_km as f64) * 1000.0 + 2000.0;
        let dx = 2000.0 / (width as f64);
        let dy = 2000.0 / (height as f64);
        (min_e, max_n, dx, dy)
    };

    Ok(TileRaster {
        width,
        height,
        min_e_m,
        max_n_m,
        dx_m,
        dy_m,
        data,
    })
}

fn parse_tfw(text: &str) -> Result<(f64, f64, f64, f64), Box<dyn std::error::Error>> {
    let vals: Vec<f64> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(6)
        .map(str::parse::<f64>)
        .collect::<Result<Vec<_>, _>>()?;
    if vals.len() < 6 {
        return Err(format!("invalid .tfw worldfile (expected 6 lines, got {})", vals.len()).into());
    }
    let dx = vals[0].abs();
    let dy = vals[3].abs();
    // Worldfile lines 5 & 6 are the CENTER of the top-left pixel.
    let min_e = vals[4] - 0.5 * dx;
    let max_n = vals[5] + 0.5 * dy;
    Ok((min_e, max_n, dx, dy))
}
