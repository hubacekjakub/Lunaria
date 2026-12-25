//! Precalculated landmark visibility & far-horizon acceleration tables (`.lpk` section 15).
//!
//! For each configured locality landmark, bakes:
//! - A 1440-bin (`0.25°`) far-sky horizon slope table (`FAR_SKY_START_M .. 50 km`) so sky
//!   clearance queries only march the first `120 m` of the inner pyramid.
//! - A cropped per-cell minimum required `target_clearance_radius_m` map (`0.5 m` steps up to
//!   `124.0 m`, `255` = blocked / excluded / out-of-range) paired with a runtime 720-bin
//!   azimuthal CSR index (`VisibleCellEntry`, 8 bytes/cell) so inverse grid solving only
//!   visits visible cells inside active solar/lunar azimuth sectors.

use std::f32::consts::{FRAC_PI_2, TAU};

use astro_core::{azimuth_rad, GeoPoint, DEFAULT_REFRACTION_K};

use crate::{
    horizon::{line_of_sight_pyramid, march_horizon_range_pyramid, min_clearance_radius_pyramid},
    inverse::InverseParams,
    lpk::{decode_u8_med_plane, encode_u8_med_plane, section_kind, LocalityPack, LpkError},
    walk_mask,
};

/// Number of azimuth bins in the prebaked far-sky horizon table (`0.25°` spacing).
pub const SKY_HORIZON_BINS: usize = 1440;
/// Number of azimuth sectors in the runtime visible-cell CSR index (`0.5°` spacing).
pub const AZ_SECTOR_BINS: usize = 720;
/// Distance beyond the target at which the prebaked far-sky horizon table takes over (meters).
pub const FAR_SKY_START_M: f32 = 120.0;
/// Maximum prebaked `target_clearance_radius_m` (meters, quantized in `0.5 m` steps as `0..=248`).
pub const MAX_BAKED_CLEARANCE_M: f32 = 124.0;
/// Sentinel byte denoting blocked, hard-excluded, nodata, or out-of-range cells.
pub const CLEARANCE_BLOCKED: u8 = 255;

/// Compact 8-byte runtime CSR record for a visible walkable inner-grid cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct VisibleCellEntry {
    pub col: u16,
    pub row: u16,
    pub min_clear_half_m: u8,
    pub walk_mask: u8,
    pub az_q16: u16,
}

const _: () = assert!(std::mem::size_of::<VisibleCellEntry>() == 8);

/// Precalculated far-horizon + minimum-clearance visibility table for a single landmark.
#[derive(Debug, Clone)]
pub struct PrecalcLandmark {
    pub landmark_id: String,
    pub target_e_m: f32,
    pub target_n_m: f32,
    pub target_z_m: f32,
    pub eye_height_m: f32,
    pub refraction_k: f32,
    pub max_baked_dist_m: f32,
    /// `SKY_HORIZON_BINS` conservative far-sky slopes (`tan(alt)`) covering `[FAR_SKY_START_M .. 50 km]`.
    pub far_sky_slopes: Vec<f32>,
    pub col0: u16,
    pub row0: u16,
    pub width: u16,
    pub height: u16,
    /// Cropped `width * height` grid of quantized minimum clearance radii (`0..=248` = `0.0..=124.0 m`,
    /// `255` = blocked / hard-excluded / out-of-range).
    pub min_clear_half_m: Vec<u8>,
    /// Runtime CSR offsets of length `AZ_SECTOR_BINS + 1` (rebuilt on decode/build).
    pub sector_offsets: Vec<u32>,
    /// Runtime CSR entries grouped by `az_sector` (rebuilt on decode/build).
    pub visible_cells: Vec<VisibleCellEntry>,
}

impl PrecalcLandmark {
    /// Bake a precalculated acceleration table for one target anchor on `pack`.
    #[allow(clippy::too_many_arguments)]
    pub fn build_for_landmark(
        pack: &LocalityPack,
        landmark_id: String,
        target_e_m: f32,
        target_n_m: f32,
        target_z_m: f32,
        eye_height_m: f32,
        refraction_k: f32,
        max_baked_dist_m: f32,
    ) -> Self {
        let mut far_sky_slopes = vec![f32::NEG_INFINITY; SKY_HORIZON_BINS];
        let inner_hdr = &pack.inner.header;
        let inner_pyr = &pack.inner.surface_pyramid;
        let far_end = 50_000.0f32;

        for (bin, slot) in far_sky_slopes.iter_mut().enumerate() {
            let az = (bin as f32) * TAU / (SKY_HORIZON_BINS as f32);
            let (dx, dy) = az.sin_cos();
            let mut best_slope = f32::NEG_INFINITY;
            let mut best_dist = 0.0f32;

            let inner_exit = march_horizon_range_pyramid(
                inner_hdr,
                inner_pyr,
                target_e_m,
                target_n_m,
                target_z_m,
                dx,
                dy,
                FAR_SKY_START_M,
                far_end,
                refraction_k,
                &mut best_slope,
                &mut best_dist,
            );

            if let Some(outer) = &pack.outer {
                let outer_start = inner_exit.max(2.0 * outer.header.cell_size_m);
                if outer_start < far_end {
                    march_horizon_range_pyramid(
                        &outer.header,
                        &outer.pyramid,
                        target_e_m,
                        target_n_m,
                        target_z_m,
                        dx,
                        dy,
                        outer_start,
                        far_end,
                        refraction_k,
                        &mut best_slope,
                        &mut best_dist,
                    );
                }
            }
            *slot = best_slope;
        }

        let iw = inner_hdr.width as usize;
        let ih = inner_hdr.height as usize;
        let inv_cell = 1.0 / inner_hdr.cell_size_m;

        let min_col_f = ((target_e_m - max_baked_dist_m - inner_hdr.origin_e_m) * inv_cell).floor();
        let max_col_f = ((target_e_m + max_baked_dist_m - inner_hdr.origin_e_m) * inv_cell).ceil();
        let min_row_f = ((target_n_m - max_baked_dist_m - inner_hdr.origin_n_m) * inv_cell).floor();
        let max_row_f = ((target_n_m + max_baked_dist_m - inner_hdr.origin_n_m) * inv_cell).ceil();

        let col0 = (min_col_f.max(0.0) as usize).min(iw.saturating_sub(1));
        let col1 = (max_col_f.max(0.0) as usize).min(iw);
        let row0 = (min_row_f.max(0.0) as usize).min(ih.saturating_sub(1));
        let row1 = (max_row_f.max(0.0) as usize).min(ih);

        let width = col1.saturating_sub(col0);
        let height = row1.saturating_sub(row0);
        let mut min_clear_half_m = vec![CLEARANCE_BLOCKED; width * height];
        let max_d2 = max_baked_dist_m * max_baked_dist_m;

        for ry in 0..height {
            let row = row0 + ry;
            let n = inner_hdr.row_to_n(row);
            let dn = target_n_m - n;
            let dn2 = dn * dn;
            let src_row_off = row * iw;
            let dst_row_off = ry * width;

            for rx in 0..width {
                let col = col0 + rx;
                let idx_in = src_row_off + col;
                let mask = pack.inner.walk_mask[idx_in];
                if (mask & walk_mask::HARD_EXCLUDE_MASK) != 0 {
                    continue;
                }
                let e = inner_hdr.col_to_e(col);
                let de = target_e_m - e;
                if de * de + dn2 > max_d2 {
                    continue;
                }
                let gz = pack.inner.dem_m[idx_in];
                if !gz.is_finite() {
                    continue;
                }
                let obs_z = gz + eye_height_m;
                if let Some(r) = min_clearance_radius_pyramid(
                    pack,
                    e,
                    n,
                    obs_z,
                    target_e_m,
                    target_n_m,
                    target_z_m,
                    refraction_k,
                    true,
                    MAX_BAKED_CLEARANCE_M,
                ) {
                    min_clear_half_m[dst_row_off + rx] = (r * 2.0).ceil().clamp(0.0, 248.0) as u8;
                }
            }
        }

        let mut pre = Self {
            landmark_id,
            target_e_m,
            target_n_m,
            target_z_m,
            eye_height_m,
            refraction_k,
            max_baked_dist_m,
            far_sky_slopes,
            col0: col0 as u16,
            row0: row0 as u16,
            width: width as u16,
            height: height as u16,
            min_clear_half_m,
            sector_offsets: Vec::new(),
            visible_cells: Vec::new(),
        };
        pre.rebuild_index(pack);
        pre
    }

    /// Rebuild the runtime 720-bin azimuthal CSR index from `min_clear_half_m`.
    pub fn rebuild_index(&mut self, pack: &LocalityPack) {
        let hdr = &pack.inner.header;
        let iw = hdr.width as usize;
        let ih = hdr.height as usize;
        let col0 = self.col0 as usize;
        let row0 = self.row0 as usize;
        let w = self.width as usize;
        let h = self.height as usize;

        let mut counts = vec![0u32; AZ_SECTOR_BINS];
        for ry in 0..h {
            let row = row0 + ry;
            if row >= ih {
                continue;
            }
            let n = hdr.row_to_n(row);
            let dn = self.target_n_m - n;
            let src_off = row * iw;
            let dst_off = ry * w;
            for rx in 0..w {
                let col = col0 + rx;
                if col >= iw {
                    continue;
                }
                let val = self.min_clear_half_m[dst_off + rx];
                if val > 248 {
                    continue;
                }
                let mask = pack.inner.walk_mask[src_off + col];
                if (mask & walk_mask::HARD_EXCLUDE_MASK) != 0 {
                    continue;
                }
                let e = hdr.col_to_e(col);
                let de = self.target_e_m - e;
                let az = azimuth_rad(de as f64, dn as f64) as f32;
                let bin = az_to_sector(az);
                counts[bin] += 1;
            }
        }

        let mut offsets = vec![0u32; AZ_SECTOR_BINS + 1];
        let mut total = 0u32;
        for bin in 0..AZ_SECTOR_BINS {
            offsets[bin] = total;
            total += counts[bin];
        }
        offsets[AZ_SECTOR_BINS] = total;

        let mut cells = vec![
            VisibleCellEntry {
                col: 0,
                row: 0,
                min_clear_half_m: CLEARANCE_BLOCKED,
                walk_mask: 0,
                az_q16: 0,
            };
            total as usize
        ];
        let mut write_ptr = offsets[..AZ_SECTOR_BINS].to_vec();

        for ry in 0..h {
            let row = row0 + ry;
            if row >= ih {
                continue;
            }
            let n = hdr.row_to_n(row);
            let dn = self.target_n_m - n;
            let src_off = row * iw;
            let dst_off = ry * w;
            for rx in 0..w {
                let col = col0 + rx;
                if col >= iw {
                    continue;
                }
                let val = self.min_clear_half_m[dst_off + rx];
                if val > 248 {
                    continue;
                }
                let mask = pack.inner.walk_mask[src_off + col];
                if (mask & walk_mask::HARD_EXCLUDE_MASK) != 0 {
                    continue;
                }
                let e = hdr.col_to_e(col);
                let de = self.target_e_m - e;
                let az = azimuth_rad(de as f64, dn as f64) as f32;
                let bin = az_to_sector(az);
                let dst = write_ptr[bin] as usize;
                write_ptr[bin] += 1;
                cells[dst] = VisibleCellEntry {
                    col: col as u16,
                    row: row as u16,
                    min_clear_half_m: val,
                    walk_mask: mask,
                    az_q16: az_to_q16(az),
                };
            }
        }

        self.sector_offsets = offsets;
        self.visible_cells = cells;
    }

    /// Borrow all visible cells falling inside azimuthal sector `bin` (`0..AZ_SECTOR_BINS`).
    #[inline]
    pub fn sector_cells(&self, bin: usize) -> &[VisibleCellEntry] {
        let s = self.sector_offsets[bin] as usize;
        let e = self.sector_offsets[bin + 1] as usize;
        &self.visible_cells[s..e]
    }

    /// Check whether `params` matches this precalculated landmark within documented tolerances.
    #[inline]
    pub fn matches_params(&self, params: &InverseParams) -> bool {
        (params.target_e_m - self.target_e_m).abs() <= 0.25
            && (params.target_n_m - self.target_n_m).abs() <= 0.25
            && (params.target_z_m - self.target_z_m).abs() <= 0.25
            && (params.eye_height_m - self.eye_height_m).abs() <= 1e-3
            && (params.refraction_k - self.refraction_k).abs() <= 1e-4
            && params.max_dist_m <= self.max_baked_dist_m
            && params.target_clearance_radius_m <= 123.5
            && params.sky_max_range_m >= 45_000.0
    }

    /// Fast sky clearance query: marches only `[start_offset_m .. FAR_SKY_START_M]` on the inner
    /// pyramid and combines conservatively with the two straddling prebaked `far_sky_slopes` bins.
    #[inline]
    pub fn sky_clearance_rad(
        &self,
        pack: &LocalityPack,
        az_rad: f32,
        body_alt_rad: f32,
        start_offset_m: f32,
        max_range_m: f32,
    ) -> f32 {
        let (dx, dy) = az_rad.sin_cos();
        let mut best_slope = f32::NEG_INFINITY;
        let mut best_dist = 0.0f32;
        let near_start = start_offset_m.max(2.0 * pack.inner.header.cell_size_m);
        let near_end = FAR_SKY_START_M.min(max_range_m);

        if near_start < near_end {
            march_horizon_range_pyramid(
                &pack.inner.header,
                &pack.inner.surface_pyramid,
                self.target_e_m,
                self.target_n_m,
                self.target_z_m,
                dx,
                dy,
                near_start,
                near_end,
                self.refraction_k,
                &mut best_slope,
                &mut best_dist,
            );
        }

        if max_range_m >= FAR_SKY_START_M && self.far_sky_slopes.len() == SKY_HORIZON_BINS {
            let f_bin = az_rad.rem_euclid(TAU) * (SKY_HORIZON_BINS as f32 / TAU);
            let b0 = (f_bin.floor() as usize) % SKY_HORIZON_BINS;
            let b1 = (b0 + 1) % SKY_HORIZON_BINS;
            best_slope = best_slope
                .max(self.far_sky_slopes[b0])
                .max(self.far_sky_slopes[b1]);
        }

        let best_alt = if best_slope == f32::NEG_INFINITY {
            -FRAC_PI_2
        } else {
            best_slope.atan()
        };
        body_alt_rad - best_alt
    }

    /// Fast observer→target LOS lookup backed by the cropped `min_clear_half_m` table, falling
    /// back to exact `line_of_sight_pyramid` when out of crop, off cell center, or within `±0.6 m`
    /// of the quantization boundary.
    pub fn is_cell_los_clear(
        &self,
        pack: &LocalityPack,
        e_m: f32,
        n_m: f32,
        obs_z_m: f32,
        params: &InverseParams,
    ) -> bool {
        let hdr = &pack.inner.header;
        let col_i = ((e_m - hdr.origin_e_m) / hdr.cell_size_m).floor() as isize;
        let row_i = ((n_m - hdr.origin_n_m) / hdr.cell_size_m).floor() as isize;

        let c0 = self.col0 as isize;
        let r0 = self.row0 as isize;
        let w = self.width as usize;
        let h = self.height as usize;

        if col_i >= c0 && col_i < c0 + w as isize && row_i >= r0 && row_i < r0 + h as isize {
            let col = col_i as usize;
            let row = row_i as usize;
            let cell_e = hdr.col_to_e(col);
            let cell_n = hdr.row_to_n(row);
            let gz = pack.inner.dem_m[row * hdr.width as usize + col];
            if gz.is_finite()
                && (e_m - cell_e).abs() <= 0.25
                && (n_m - cell_n).abs() <= 0.25
                && (obs_z_m - (gz + self.eye_height_m)).abs() <= 0.05
            {
                let v = self.min_clear_half_m[(row - self.row0 as usize) * w + (col - self.col0 as usize)];
                if v == CLEARANCE_BLOCKED {
                    return false;
                }
                let min_r = (v as f32) * 0.5;
                if (min_r - params.target_clearance_radius_m).abs() > 0.6 {
                    return min_r <= params.target_clearance_radius_m;
                }
            }
        }

        line_of_sight_pyramid(
            pack,
            e_m,
            n_m,
            obs_z_m,
            params.target_e_m,
            params.target_n_m,
            params.target_z_m,
            params.refraction_k,
            true,
            params.target_clearance_radius_m,
        )
    }
}

impl LocalityPack {
    /// Bake precalculated acceleration tables for all configured landmarks in `self.metadata.landmarks`.
    pub fn build_precalc_landmarks(&mut self) {
        let mut tables = Vec::with_capacity(self.metadata.landmarks.len());
        let eye_h = 1.7f32;
        let k = DEFAULT_REFRACTION_K as f32;

        for lm in &self.metadata.landmarks {
            let enu = self.origin.geodetic_to_enu(GeoPoint {
                lat_deg: lm.lat_deg,
                lon_deg: lm.lon_deg,
                elev_ellipsoidal_m: self.origin.elev_ellipsoidal_m(),
            });
            let te = enu.east_m as f32;
            let tn = enu.north_m as f32;
            let gz = self.sample_ground_z(te, tn).unwrap_or(lm.base_elev_m as f32);
            let tz = gz + ((lm.top_elev_m - lm.base_elev_m).max(8.0) as f32) * 0.6;
            let max_d = (lm.default_max_dist_m as f32 * 1.15).max(6000.0);

            tables.push(PrecalcLandmark::build_for_landmark(
                self,
                lm.id.clone(),
                te,
                tn,
                tz,
                eye_h,
                k,
                max_d,
            ));
        }

        self.precalc_landmarks = tables;
    }

    /// Find a precalculated landmark acceleration table matching `params`.
    #[inline]
    pub fn find_precalc_landmark(&self, params: &InverseParams) -> Option<&PrecalcLandmark> {
        self.precalc_landmarks
            .iter()
            .find(|lm| lm.matches_params(params))
    }
}

/// Convert an azimuth in radians to its CSR sector index (`0..AZ_SECTOR_BINS`).
#[inline]
pub fn az_to_sector(az_rad: f32) -> usize {
    let norm = az_rad.rem_euclid(TAU);
    ((norm * (AZ_SECTOR_BINS as f32 / TAU)) as usize).min(AZ_SECTOR_BINS - 1)
}

/// Quantize an azimuth in radians into `[0, 65535]`.
#[inline]
pub fn az_to_q16(az_rad: f32) -> u16 {
    let norm = az_rad.rem_euclid(TAU);
    ((norm * (65536.0 / TAU)).round() as u32 & 0xFFFF) as u16
}

/// Encode `PRECALC_LANDMARKS` (section kind 15).
pub(crate) fn encode_precalc_landmarks(landmarks: &[PrecalcLandmark]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(landmarks.len() as u32).to_le_bytes());

    for lm in landmarks {
        let id_bytes = lm.landmark_id.as_bytes();
        let id_len = id_bytes.len().min(u16::MAX as usize) as u16;
        out.extend_from_slice(&id_len.to_le_bytes());
        out.extend_from_slice(&id_bytes[..id_len as usize]);

        out.extend_from_slice(&lm.target_e_m.to_le_bytes());
        out.extend_from_slice(&lm.target_n_m.to_le_bytes());
        out.extend_from_slice(&lm.target_z_m.to_le_bytes());
        out.extend_from_slice(&lm.eye_height_m.to_le_bytes());
        out.extend_from_slice(&lm.refraction_k.to_le_bytes());
        out.extend_from_slice(&lm.max_baked_dist_m.to_le_bytes());

        out.extend_from_slice(&lm.col0.to_le_bytes());
        out.extend_from_slice(&lm.row0.to_le_bytes());
        out.extend_from_slice(&lm.width.to_le_bytes());
        out.extend_from_slice(&lm.height.to_le_bytes());

        // Far-sky slopes: angle `atan(slope)` quantized to `1e-4 rad` `i16`, ZigZag row-delta.
        debug_assert_eq!(lm.far_sky_slopes.len(), SKY_HORIZON_BINS);
        let mut prev = 0u16;
        for i in 0..SKY_HORIZON_BINS {
            let slope = lm.far_sky_slopes.get(i).copied().unwrap_or(f32::NEG_INFINITY);
            let alt = if slope.is_finite() {
                slope.atan()
            } else if slope.is_sign_positive() {
                FRAC_PI_2
            } else {
                -FRAC_PI_2
            };
            let q = (alt * 10_000.0).round().clamp(-32_767.0, 32_767.0) as i16 as u16;
            let diff = q.wrapping_sub(prev) as i16;
            let zz = ((diff << 1) ^ (diff >> 15)) as u16;
            out.extend_from_slice(&zz.to_le_bytes());
            prev = q;
        }

        // Cropped clearance grid: 2D LOCO-I MED + ZigZag u8.
        let encoded_clear =
            encode_u8_med_plane(&lm.min_clear_half_m, lm.width as usize, lm.height as usize);
        out.extend_from_slice(&encoded_clear);
    }

    out
}

/// Decode `PRECALC_LANDMARKS` (section kind 15). CSR indices are rebuilt by the caller once
/// `inner` terrain is available.
pub(crate) fn decode_precalc_landmarks(raw: &[u8]) -> Result<Vec<PrecalcLandmark>, LpkError> {
    let kind = section_kind::PRECALC_LANDMARKS;
    let mut pos = 0usize;
    if raw.len() < 4 {
        return Err(LpkError::InvalidPayloadLen {
            kind,
            expected: 4,
            actual: raw.len(),
        });
    }
    let count = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
    pos += 4;

    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if pos + 2 > raw.len() {
            return Err(LpkError::Truncated {
                expected: pos + 2,
                actual: raw.len(),
            });
        }
        let id_len = u16::from_le_bytes([raw[pos], raw[pos + 1]]) as usize;
        pos += 2;
        if pos + id_len > raw.len() {
            return Err(LpkError::Truncated {
                expected: pos + id_len,
                actual: raw.len(),
            });
        }
        let landmark_id = std::str::from_utf8(&raw[pos..pos + id_len])?.to_string();
        pos += id_len;

        let fixed_len = 6 * 4 + 4 * 2 + SKY_HORIZON_BINS * 2;
        if pos + fixed_len > raw.len() {
            return Err(LpkError::Truncated {
                expected: pos + fixed_len,
                actual: raw.len(),
            });
        }

        let target_e_m = read_f32_at(raw, &mut pos);
        let target_n_m = read_f32_at(raw, &mut pos);
        let target_z_m = read_f32_at(raw, &mut pos);
        let eye_height_m = read_f32_at(raw, &mut pos);
        let refraction_k = read_f32_at(raw, &mut pos);
        let max_baked_dist_m = read_f32_at(raw, &mut pos);

        let col0 = read_u16_at(raw, &mut pos);
        let row0 = read_u16_at(raw, &mut pos);
        let width = read_u16_at(raw, &mut pos);
        let height = read_u16_at(raw, &mut pos);

        let mut far_sky_slopes = Vec::with_capacity(SKY_HORIZON_BINS);
        let mut prev = 0u16;
        for _ in 0..SKY_HORIZON_BINS {
            let zz = read_u16_at(raw, &mut pos);
            let diff = ((zz >> 1) as i16) ^ -((zz & 1) as i16);
            let q = prev.wrapping_add(diff as u16);
            prev = q;
            let alt = (q as i16 as f32) * 1e-4;
            far_sky_slopes.push(alt.tan());
        }

        let cell_count = (width as usize) * (height as usize);
        if pos + cell_count > raw.len() {
            return Err(LpkError::Truncated {
                expected: pos + cell_count,
                actual: raw.len(),
            });
        }
        let min_clear_half_m = decode_u8_med_plane(
            kind,
            &raw[pos..pos + cell_count],
            width as usize,
            height as usize,
        )?;
        pos += cell_count;

        out.push(PrecalcLandmark {
            landmark_id,
            target_e_m,
            target_n_m,
            target_z_m,
            eye_height_m,
            refraction_k,
            max_baked_dist_m,
            far_sky_slopes,
            col0,
            row0,
            width,
            height,
            min_clear_half_m,
            sector_offsets: Vec::new(),
            visible_cells: Vec::new(),
        });
    }

    if pos != raw.len() {
        return Err(LpkError::InvalidPayloadLen {
            kind,
            expected: pos,
            actual: raw.len(),
        });
    }

    Ok(out)
}

#[inline]
fn read_u16_at(raw: &[u8], pos: &mut usize) -> u16 {
    let v = u16::from_le_bytes([raw[*pos], raw[*pos + 1]]);
    *pos += 2;
    v
}

#[inline]
fn read_f32_at(raw: &[u8], pos: &mut usize) -> f32 {
    let v = f32::from_le_bytes([raw[*pos], raw[*pos + 1], raw[*pos + 2], raw[*pos + 3]]);
    *pos += 4;
    v
}
