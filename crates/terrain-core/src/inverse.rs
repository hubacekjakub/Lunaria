//! Inverse shot-planning solvers:
//! - Phase 1 1D reverse-ray baseline (`azimuth + 180°`)
//! - Per-cell 2D inverse projection over a single-day horizon altitude band (`TrackSample[]`)
//!   with ZABAGED® walkability scoring, hard exclusions, trail boost, and two-segment LOS.

use astro_core::{azimuth_rad, TrackSample, DEFAULT_REFRACTION_K};
use serde::{Deserialize, Serialize};

use crate::{
    horizon::{apparent_alt_rad_f32, line_of_sight_pyramid, sky_clearance_rad_pyramid},
    lpk::LocalityPack,
    precalc::{az_to_sector, AZ_SECTOR_BINS},
    walk_mask,
};

/// Parameters controlling Inverse Mode candidate zone generation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InverseParams {
    pub target_e_m: f32,
    pub target_n_m: f32,
    pub target_z_m: f32,
    pub min_dist_m: f32,
    pub max_dist_m: f32,
    pub eye_height_m: f32,
    pub refraction_k: f32,
    /// Maximum allowed azimuth mismatch between cell→target and body track (radians).
    pub az_tol_rad: f32,
    /// Maximum allowed altitude mismatch between cell→target and body track (radians).
    pub alt_tol_rad: f32,
    /// Strict mode restricting valid ground exclusively to `ROAD_PATH` cells.
    pub trails_only: bool,
    /// Grid subsampling stride (`1` = full 5 m resolution, `2` = 10 m, etc.).
    pub stride: u32,
    /// Radius around target excluded from observer→target self-occlusion (meters).
    pub target_clearance_radius_m: f32,
    /// Maximum sky-ray march distance beyond target (meters).
    pub sky_max_range_m: f32,
}

impl InverseParams {
    pub fn for_target(target_e_m: f32, target_n_m: f32, target_z_m: f32, min_d: f32, max_d: f32) -> Self {
        Self {
            target_e_m,
            target_n_m,
            target_z_m,
            min_dist_m: min_d,
            max_dist_m: max_d,
            eye_height_m: 1.7,
            refraction_k: DEFAULT_REFRACTION_K as f32,
            az_tol_rad: 0.75_f32.to_radians(),
            alt_tol_rad: 0.75_f32.to_radians(),
            trails_only: false,
            stride: 2,
            target_clearance_radius_m: 25.0,
            sky_max_range_m: 50_000.0,
        }
    }
}

/// A single ranked candidate camera position inside the recommendation zone.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CandidateSpot {
    pub e_m: f32,
    pub n_m: f32,
    pub ground_z_m: f32,
    pub dist_m: f32,
    pub az_rad: f32,
    pub target_alt_rad: f32,
    pub t_rel_s: f32,
    pub sky_clearance_rad: f32,
    /// Normalized recommendation score in `[0.0, 1.0]`.
    pub score: f32,
    pub walk_mask: u8,
}

/// Output of the 2D per-cell inverse projection solver.
#[derive(Debug, Clone)]
pub struct InverseGridResult {
    pub width: u32,
    pub height: u32,
    pub origin_e_m: f32,
    pub origin_n_m: f32,
    pub cell_size_m: f32,
    /// Normalized score field `[0.0..1.0]` (`0.0` = invalid/masked/occluded).
    pub scores: Vec<f32>,
    /// Optimal elapsed timestamp `t_rel_s` per cell (`-1.0` if invalid).
    pub best_t_rel_s: Vec<f32>,
    /// Inclusive pixel bounding box `[min_ox, min_oy, max_ox, max_oy]` where `score >= 0.25`.
    pub dirty_rect: Option<[u32; 4]>,
    /// Ranked spatially deduplicated candidate pins.
    pub top_candidates: Vec<CandidateSpot>,
}

/// Shortest angular separation between two azimuths in `[0, π]`.
#[inline]
pub fn angular_diff_rad(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(std::f32::consts::TAU);
    if d > std::f32::consts::PI {
        std::f32::consts::TAU - d
    } else {
        d
    }
}

/// Phase 1 baseline: march a 1D reverse ray (`body_az_rad + π`) from the target landmark.
pub fn solve_reverse_ray_1d(
    pack: &LocalityPack,
    params: &InverseParams,
    body_az_rad: f32,
    body_alt_rad: f32,
    t_rel_s: f32,
) -> Vec<CandidateSpot> {
    let rev_az = (body_az_rad + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU);
    let (rdx, rdy) = rev_az.sin_cos();
    let step = (pack.inner.header.cell_size_m * (params.stride.max(1) as f32)).max(5.0);

    let pre = pack.find_precalc_landmark(params);

    // Check target→sky clearance once for this timestamp.
    let sky_clearance = if let Some(p) = pre {
        p.sky_clearance_rad(
            pack,
            body_az_rad,
            body_alt_rad,
            params.target_clearance_radius_m,
            params.sky_max_range_m,
        )
    } else {
        sky_clearance_rad_pyramid(
            pack,
            params.target_e_m,
            params.target_n_m,
            params.target_z_m,
            body_az_rad,
            body_alt_rad,
            params.refraction_k,
            true,
            params.target_clearance_radius_m,
            params.sky_max_range_m,
        )
    };
    if sky_clearance < -0.01 {
        return Vec::new();
    }

    let mut spots = Vec::new();
    let mut d = params.min_dist_m.max(step);
    while d <= params.max_dist_m {
        let e = params.target_e_m + d * rdx;
        let n = params.target_n_m + d * rdy;
        let mask = pack.inner.walk_mask_at(e, n);
        if is_walkable(mask, params.trails_only) {
            if let Some(ground_z) = pack.inner.sample_ground_z(e, n) {
                let obs_z = ground_z + params.eye_height_m;
                let target_alt = apparent_alt_rad_f32(params.target_z_m, obs_z, d, params.refraction_k);
                let alt_err = (target_alt - body_alt_rad).abs();
                let los_ok = if alt_err <= params.alt_tol_rad {
                    if let Some(p) = pre {
                        p.is_cell_los_clear(pack, e, n, obs_z, params)
                    } else {
                        line_of_sight_pyramid(
                            pack,
                            e,
                            n,
                            obs_z,
                            params.target_e_m,
                            params.target_n_m,
                            params.target_z_m,
                            params.refraction_k,
                            true,
                            params.target_clearance_radius_m,
                        )
                    }
                } else {
                    false
                };
                if los_ok {
                    let score = compute_spot_score(
                        0.0,
                        alt_err,
                        params.az_tol_rad,
                        params.alt_tol_rad,
                        sky_clearance,
                        d,
                        params.min_dist_m,
                        params.max_dist_m,
                        mask,
                    );
                    spots.push(CandidateSpot {
                        e_m: e,
                        n_m: n,
                        ground_z_m: ground_z,
                        dist_m: d,
                        az_rad: body_az_rad,
                        target_alt_rad: target_alt,
                        t_rel_s,
                        sky_clearance_rad: sky_clearance,
                        score,
                        walk_mask: mask,
                    });
                }
            }
        }
        d += step;
    }

    spots.sort_by(|a, b| b.score.total_cmp(&a.score));
    spots
}

/// Fast shortest angular separation for already-normalized azimuths `a, b ∈ [0, 2π)`.
#[inline]
fn angular_diff_norm_rad(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    if d > std::f32::consts::PI {
        std::f32::consts::TAU - d
    } else {
        d
    }
}

struct TrackAzIndex {
    bins: Vec<Vec<u16>>,
    min_slope: Vec<f32>,
    max_slope: Vec<f32>,
    non_empty_bins: Vec<usize>,
}

impl TrackAzIndex {
    fn build(
        track: &[TrackSample],
        sky_clearances: &[f32],
        az_tol_rad: f32,
        alt_tol_rad: f32,
    ) -> Self {
        let mut bins: Vec<Vec<u16>> = vec![Vec::new(); AZ_SECTOR_BINS];
        let mut min_slope = vec![f32::INFINITY; AZ_SECTOR_BINS];
        let mut max_slope = vec![f32::NEG_INFINITY; AZ_SECTOR_BINS];
        let bin_width_rad = std::f32::consts::TAU / (AZ_SECTOR_BINS as f32);
        let half_bins = (((az_tol_rad + 0.012) / bin_width_rad).ceil() as isize)
            .clamp(0, (AZ_SECTOR_BINS / 2) as isize);

        for (ti, sample) in track.iter().enumerate() {
            if sky_clearances[ti] < -sample.semi_diam_rad {
                continue;
            }
            let idx = ti as u16;
            let s_lo = (sample.alt_rad - alt_tol_rad).max(-1.50).tan();
            let s_hi = (sample.alt_rad + alt_tol_rad).min(1.50).tan();
            let center = az_to_sector(sample.az_rad) as isize;
            if half_bins >= (AZ_SECTOR_BINS / 2) as isize {
                for b in 0..AZ_SECTOR_BINS {
                    bins[b].push(idx);
                    if s_lo < min_slope[b] {
                        min_slope[b] = s_lo;
                    }
                    if s_hi > max_slope[b] {
                        max_slope[b] = s_hi;
                    }
                }
            } else {
                for delta in -half_bins..=half_bins {
                    let b = (center + delta).rem_euclid(AZ_SECTOR_BINS as isize) as usize;
                    bins[b].push(idx);
                    if s_lo < min_slope[b] {
                        min_slope[b] = s_lo;
                    }
                    if s_hi > max_slope[b] {
                        max_slope[b] = s_hi;
                    }
                }
            }
        }

        let mut non_empty_bins = Vec::new();
        for (b, vec) in bins.iter().enumerate() {
            if !vec.is_empty() {
                non_empty_bins.push(b);
            }
        }

        Self {
            bins,
            min_slope,
            max_slope,
            non_empty_bins,
        }
    }
}

#[inline]
fn update_dirty_rect(dirty_rect: &mut Option<[u32; 4]>, ox: u32, oy: u32) {
    match dirty_rect {
        None => *dirty_rect = Some([ox, oy, ox, oy]),
        Some(r) => {
            r[0] = r[0].min(ox);
            r[1] = r[1].min(oy);
            r[2] = r[2].max(ox);
            r[3] = r[3].max(oy);
        }
    }
}

/// Phase 1/2 2D per-cell inverse projection solver over a single-day horizon track buffer.
pub fn solve_inverse_grid(
    pack: &LocalityPack,
    params: &InverseParams,
    track: &[TrackSample],
    top_k: usize,
) -> InverseGridResult {
    let hdr = &pack.inner.header;
    let stride = params.stride.max(1) as usize;
    let out_w = (hdr.width as usize).div_ceil(stride);
    let out_h = (hdr.height as usize).div_ceil(stride);
    let out_cell = hdr.cell_size_m * (stride as f32);

    let mut scores = vec![0.0f32; out_w * out_h];
    let mut best_t_rel_s = vec![-1.0f32; out_w * out_h];
    let mut dirty_rect: Option<[u32; 4]> = None;
    let mut candidates = Vec::new();

    if track.is_empty() {
        return InverseGridResult {
            width: out_w as u32,
            height: out_h as u32,
            origin_e_m: hdr.origin_e_m,
            origin_n_m: hdr.origin_n_m,
            cell_size_m: out_cell,
            scores,
            best_t_rel_s,
            dirty_rect,
            top_candidates: candidates,
        };
    }

    let pre = pack.find_precalc_landmark(params);

    // Precompute target->sky clearance once per TrackSample.
    let sky_clearances: Vec<f32> = track
        .iter()
        .map(|s| {
            if let Some(p) = pre {
                p.sky_clearance_rad(
                    pack,
                    s.az_rad,
                    s.alt_rad,
                    params.target_clearance_radius_m,
                    params.sky_max_range_m,
                )
            } else {
                sky_clearance_rad_pyramid(
                    pack,
                    params.target_e_m,
                    params.target_n_m,
                    params.target_z_m,
                    s.az_rad,
                    s.alt_rad,
                    params.refraction_k,
                    true,
                    params.target_clearance_radius_m,
                    params.sky_max_range_m,
                )
            }
        })
        .collect();

    debug_assert!(track.len() <= u16::MAX as usize);
    let track_index =
        TrackAzIndex::build(track, &sky_clearances, params.az_tol_rad, params.alt_tol_rad);
    if track_index.non_empty_bins.is_empty() {
        return InverseGridResult {
            width: out_w as u32,
            height: out_h as u32,
            origin_e_m: hdr.origin_e_m,
            origin_n_m: hdr.origin_n_m,
            cell_size_m: out_cell,
            scores,
            best_t_rel_s,
            dirty_rect,
            top_candidates: candidates,
        };
    }

    let min_d2 = params.min_dist_m * params.min_dist_m;
    let max_d2 = params.max_dist_m * params.max_dist_m;
    let iw = hdr.width as usize;
    let ih = hdr.height as usize;
    let inv_az_tol = 1.0 / params.az_tol_rad.max(1e-5);
    let inv_alt_tol = 1.0 / params.alt_tol_rad.max(1e-5);

    if let Some(pre) = pre {
        // Precalculated fast path: visit ONLY visible cells inside active solar/lunar azimuth sectors.
        let last_ox = out_w.saturating_sub(1);
        let last_oy = out_h.saturating_sub(1);
        let last_col = (last_ox * stride).min(iw.saturating_sub(1));
        let last_row = (last_oy * stride).min(ih.saturating_sub(1));

        for &bin in &track_index.non_empty_bins {
            let bin_tracks = &track_index.bins[bin];
            let s_min = track_index.min_slope[bin];
            let s_max = track_index.max_slope[bin];
            for cell in pre.sector_cells(bin) {
                let col = cell.col as usize;
                let row = cell.row as usize;
                let ox = if col % stride == 0 {
                    col / stride
                } else if col == last_col {
                    last_ox
                } else {
                    continue;
                };
                let oy = if row % stride == 0 {
                    row / stride
                } else if row == last_row {
                    last_oy
                } else {
                    continue;
                };

                let mask = cell.walk_mask;
                if !is_walkable(mask, params.trails_only) {
                    continue;
                }

                let e = hdr.col_to_e(col);
                let n = hdr.row_to_n(row);
                let de = params.target_e_m - e;
                let dn = params.target_n_m - n;
                let d2 = de * de + dn * dn;
                if d2 < min_d2 || d2 > max_d2 {
                    continue;
                }

                let ground_z = pack.inner.dem_m[row * iw + col];
                if !ground_z.is_finite() {
                    continue;
                }

                let d = d2.sqrt();
                let obs_z = ground_z + params.eye_height_m;
                let target_slope = crate::horizon::apparent_slope_f32(
                    params.target_z_m,
                    obs_z,
                    d,
                    params.refraction_k,
                );
                if target_slope < s_min || target_slope > s_max {
                    continue;
                }

                let az = azimuth_rad(de as f64, dn as f64) as f32;
                let target_alt = target_slope.atan();

                let mut best_match: Option<(usize, f32, f32, f32)> = None;
                for &ti_u16 in bin_tracks {
                    let ti = ti_u16 as usize;
                    let sample = &track[ti];
                    let az_err = angular_diff_norm_rad(az, sample.az_rad);
                    if az_err > params.az_tol_rad {
                        continue;
                    }
                    let alt_err = (target_alt - sample.alt_rad).abs();
                    if alt_err > params.alt_tol_rad {
                        continue;
                    }
                    let err_metric =
                        (az_err * inv_az_tol).powi(2) + (alt_err * inv_alt_tol).powi(2);
                    if best_match.is_none() || best_match.is_some_and(|m| err_metric < m.3) {
                        best_match = Some((ti, az_err, alt_err, err_metric));
                    }
                }

                let Some((best_ti, az_err, alt_err, _)) = best_match else {
                    continue;
                };

                let min_r = (cell.min_clear_half_m as f32) * 0.5;
                let clear = if (min_r - params.target_clearance_radius_m).abs() <= 0.6 {
                    line_of_sight_pyramid(
                        pack,
                        e,
                        n,
                        obs_z,
                        params.target_e_m,
                        params.target_n_m,
                        params.target_z_m,
                        params.refraction_k,
                        true,
                        params.target_clearance_radius_m,
                    )
                } else {
                    min_r <= params.target_clearance_radius_m
                };
                if !clear {
                    continue;
                }

                let sky_clr = sky_clearances[best_ti];
                let score = compute_spot_score(
                    az_err,
                    alt_err,
                    params.az_tol_rad,
                    params.alt_tol_rad,
                    sky_clr,
                    d,
                    params.min_dist_m,
                    params.max_dist_m,
                    mask,
                );
                let out_idx = oy * out_w + ox;
                scores[out_idx] = score;
                best_t_rel_s[out_idx] = track[best_ti].t_rel_s;
                if score >= 0.25 {
                    update_dirty_rect(&mut dirty_rect, ox as u32, oy as u32);
                }

                if score >= 0.45 {
                    candidates.push(CandidateSpot {
                        e_m: e,
                        n_m: n,
                        ground_z_m: ground_z,
                        dist_m: d,
                        az_rad: az,
                        target_alt_rad: target_alt,
                        t_rel_s: track[best_ti].t_rel_s,
                        sky_clearance_rad: sky_clr,
                        score,
                        walk_mask: mask,
                    });
                }
            }
        }
    } else {
        // Dynamic custom-target fast path: crop tightly to target ± max_dist_m and use TrackAzIndex.
        let stride_f = stride as f32;
        let inv_cell = 1.0 / hdr.cell_size_m;
        let oy_min = ((((params.target_n_m - params.max_dist_m - hdr.origin_n_m) * inv_cell)
            / stride_f)
            .floor()
            .max(0.0) as usize)
            .min(out_h);
        let oy_max = ((((params.target_n_m + params.max_dist_m - hdr.origin_n_m) * inv_cell)
            / stride_f)
            .ceil()
            .max(0.0) as usize)
            .min(out_h);
        let ox_min = ((((params.target_e_m - params.max_dist_m - hdr.origin_e_m) * inv_cell)
            / stride_f)
            .floor()
            .max(0.0) as usize)
            .min(out_w);
        let ox_max = ((((params.target_e_m + params.max_dist_m - hdr.origin_e_m) * inv_cell)
            / stride_f)
            .ceil()
            .max(0.0) as usize)
            .min(out_w);

        for oy in oy_min..oy_max {
            let row = (oy * stride).min(ih - 1);
            let n = hdr.row_to_n(row);
            let dn = params.target_n_m - n;
            let dn2 = dn * dn;
            if dn2 > max_d2 {
                continue;
            }

            for ox in ox_min..ox_max {
                let col = (ox * stride).min(iw - 1);
                let idx_in = row * iw + col;
                let mask = pack.inner.walk_mask[idx_in];
                if !is_walkable(mask, params.trails_only) {
                    continue;
                }

                let e = hdr.col_to_e(col);
                let de = params.target_e_m - e;
                let d2 = de * de + dn2;
                if d2 < min_d2 || d2 > max_d2 {
                    continue;
                }

                let az = azimuth_rad(de as f64, dn as f64) as f32;
                let bin = az_to_sector(az);
                let bin_tracks = &track_index.bins[bin];
                if bin_tracks.is_empty() {
                    continue;
                }

                let ground_z = pack.inner.dem_m[idx_in];
                if !ground_z.is_finite() {
                    continue;
                }

                let d = d2.sqrt();
                let obs_z = ground_z + params.eye_height_m;
                let target_slope = crate::horizon::apparent_slope_f32(
                    params.target_z_m,
                    obs_z,
                    d,
                    params.refraction_k,
                );
                if target_slope < track_index.min_slope[bin]
                    || target_slope > track_index.max_slope[bin]
                {
                    continue;
                }
                let target_alt = target_slope.atan();

                // Cheap angular filter before touching the pyramid.
                let mut best_match: Option<(usize, f32, f32, f32)> = None;
                for &ti_u16 in bin_tracks {
                    let ti = ti_u16 as usize;
                    let sample = &track[ti];
                    let az_err = angular_diff_norm_rad(az, sample.az_rad);
                    if az_err > params.az_tol_rad {
                        continue;
                    }
                    let alt_err = (target_alt - sample.alt_rad).abs();
                    if alt_err > params.alt_tol_rad {
                        continue;
                    }
                    let err_metric =
                        (az_err * inv_az_tol).powi(2) + (alt_err * inv_alt_tol).powi(2);
                    if best_match.is_none() || best_match.is_some_and(|m| err_metric < m.3) {
                        best_match = Some((ti, az_err, alt_err, err_metric));
                    }
                }

                let Some((best_ti, az_err, alt_err, _)) = best_match else {
                    continue;
                };

                // Only surviving cells pay for the pyramid LOS ray-march.
                if !line_of_sight_pyramid(
                    pack,
                    e,
                    n,
                    obs_z,
                    params.target_e_m,
                    params.target_n_m,
                    params.target_z_m,
                    params.refraction_k,
                    true,
                    params.target_clearance_radius_m,
                ) {
                    continue;
                }

                let sky_clr = sky_clearances[best_ti];
                let score = compute_spot_score(
                    az_err,
                    alt_err,
                    params.az_tol_rad,
                    params.alt_tol_rad,
                    sky_clr,
                    d,
                    params.min_dist_m,
                    params.max_dist_m,
                    mask,
                );
                let out_idx = oy * out_w + ox;
                scores[out_idx] = score;
                best_t_rel_s[out_idx] = track[best_ti].t_rel_s;
                if score >= 0.25 {
                    update_dirty_rect(&mut dirty_rect, ox as u32, oy as u32);
                }

                if score >= 0.45 {
                    candidates.push(CandidateSpot {
                        e_m: e,
                        n_m: n,
                        ground_z_m: ground_z,
                        dist_m: d,
                        az_rad: az,
                        target_alt_rad: target_alt,
                        t_rel_s: track[best_ti].t_rel_s,
                        sky_clearance_rad: sky_clr,
                        score,
                        walk_mask: mask,
                    });
                }
            }
        }
    }

    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));

    // Spatially deduplicate top-K pins so markers don't pile onto one pixel.
    let mut top_candidates: Vec<CandidateSpot> = Vec::with_capacity(top_k);
    let min_sep2 = 150.0_f32 * 150.0_f32;
    for cand in candidates {
        if top_candidates.len() >= top_k {
            break;
        }
        let too_close = top_candidates
            .iter()
            .any(|p| (p.e_m - cand.e_m).powi(2) + (p.n_m - cand.n_m).powi(2) < min_sep2);
        if !too_close {
            top_candidates.push(cand);
        }
    }

    InverseGridResult {
        width: out_w as u32,
        height: out_h as u32,
        origin_e_m: hdr.origin_e_m,
        origin_n_m: hdr.origin_n_m,
        cell_size_m: out_cell,
        scores,
        best_t_rel_s,
        dirty_rect,
        top_candidates,
    }
}

#[inline]
fn is_walkable(mask: u8, trails_only: bool) -> bool {
    if (mask & walk_mask::HARD_EXCLUDE_MASK) != 0 {
        return false;
    }
    if trails_only && (mask & walk_mask::ROAD_PATH) == 0 {
        return false;
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn compute_spot_score(
    az_err: f32,
    alt_err: f32,
    az_tol: f32,
    alt_tol: f32,
    sky_clearance_rad: f32,
    dist_m: f32,
    min_dist_m: f32,
    max_dist_m: f32,
    mask: u8,
) -> f32 {
    let az_term = (1.0 - (az_err / az_tol.max(1e-5)).clamp(0.0, 1.0)).powi(2);
    let alt_term = (1.0 - (alt_err / alt_tol.max(1e-5)).clamp(0.0, 1.0)).powi(2);
    let align_score = 0.55 * az_term + 0.45 * alt_term;

    // Reward generous sky clearance above the background horizon ridge.
    let clear_deg = sky_clearance_rad.to_degrees();
    let clearance_factor = ((clear_deg + 0.25) / 1.0).clamp(0.35, 1.0);

    // Gentle bell curve favoring the mid-band telephoto distance.
    let center = 0.5 * (min_dist_m + max_dist_m);
    let half = (0.5 * (max_dist_m - min_dist_m)).max(1.0);
    let norm_d = ((dist_m - center) / half).clamp(-1.0, 1.0);
    let scale_factor = 1.0 - 0.18 * norm_d * norm_d;

    let mut score = 0.85 * align_score * clearance_factor * scale_factor;
    if (mask & walk_mask::ROAD_PATH) != 0 {
        score += 0.15;
    }
    if (mask & walk_mask::FOREST_DENSE) != 0 {
        score *= 0.65;
    }
    score.clamp(0.0, 1.0)
}

/// Summary of terrain- and walkability-aware alignment quality for one calendar day.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DayAlignmentSummary {
    pub day: u32,
    /// Best alignment score in `[0.0, 1.0]` (`0.0` if blocked or no clear spot).
    pub best_score: f32,
    /// Optimal elapsed timestamp `t_rel_s` from `day_start_utc_ms` (`-1.0` if none).
    pub best_t_rel_s: f32,
    /// Distance (meters) from best spot to target landmark (`0.0` if none).
    pub best_dist_m: f32,
    /// Number of horizon track samples with at least one viable (`>= 0.50`) spot.
    pub viable_samples: u32,
    /// Whether the best spot sits on a `ZABAGED®` trail/road (`ROAD_PATH` or `TOURIST_TRAIL`).
    pub on_trail: bool,
}

/// Fast terrain-aware daily alignment summary using precalculated CSR visibility sectors when
/// available (zero ray-marches, zero heap grid allocations), falling back to 1D reverse rays.
pub fn summarize_day_alignment(
    pack: &LocalityPack,
    params: &InverseParams,
    track: &[TrackSample],
    day: u32,
) -> DayAlignmentSummary {
    let mut best_score = 0.0f32;
    let mut best_t_rel_s = -1.0f32;
    let mut best_dist_m = 0.0f32;
    let mut viable_samples = 0u32;
    let mut on_trail = false;

    if track.is_empty() {
        return DayAlignmentSummary {
            day,
            best_score,
            best_t_rel_s,
            best_dist_m,
            viable_samples,
            on_trail,
        };
    }

    if let Some(pre) = pack.find_precalc_landmark(params) {
        let sky_clearances: Vec<f32> = track
            .iter()
            .map(|s| {
                pre.sky_clearance_rad(
                    pack,
                    s.az_rad,
                    s.alt_rad,
                    params.target_clearance_radius_m,
                    params.sky_max_range_m,
                )
            })
            .collect();
        let track_index =
            TrackAzIndex::build(track, &sky_clearances, params.az_tol_rad, params.alt_tol_rad);
        if track_index.non_empty_bins.is_empty() {
            return DayAlignmentSummary {
                day,
                best_score,
                best_t_rel_s,
                best_dist_m,
                viable_samples,
                on_trail,
            };
        }

        let hdr = &pack.inner.header;
        let iw = hdr.width as usize;
        let stride = params.stride.max(1) as usize;
        let min_d2 = params.min_dist_m * params.min_dist_m;
        let max_d2 = params.max_dist_m * params.max_dist_m;
        let inv_az_tol = 1.0 / params.az_tol_rad.max(1e-5);
        let inv_alt_tol = 1.0 / params.alt_tol_rad.max(1e-5);
        let mut viable_track = vec![false; track.len()];

        for &bin in &track_index.non_empty_bins {
            let bin_tracks = &track_index.bins[bin];
            let s_min = track_index.min_slope[bin];
            let s_max = track_index.max_slope[bin];
            for cell in pre.sector_cells(bin) {
                let col = cell.col as usize;
                let row = cell.row as usize;
                if stride > 1 && (col % stride != 0 || row % stride != 0) {
                    continue;
                }
                let mask = cell.walk_mask;
                if !is_walkable(mask, params.trails_only) {
                    continue;
                }
                let e = hdr.col_to_e(col);
                let n = hdr.row_to_n(row);
                let de = params.target_e_m - e;
                let dn = params.target_n_m - n;
                let d2 = de * de + dn * dn;
                if d2 < min_d2 || d2 > max_d2 {
                    continue;
                }
                let min_r = (cell.min_clear_half_m as f32) * 0.5;
                if min_r > params.target_clearance_radius_m + 0.6 {
                    continue;
                }
                let ground_z = pack.inner.dem_m[row * iw + col];
                if !ground_z.is_finite() {
                    continue;
                }
                let d = d2.sqrt();
                let obs_z = ground_z + params.eye_height_m;
                let target_slope = crate::horizon::apparent_slope_f32(
                    params.target_z_m,
                    obs_z,
                    d,
                    params.refraction_k,
                );
                if target_slope < s_min || target_slope > s_max {
                    continue;
                }
                let az = (cell.az_q16 as f32) * (std::f32::consts::TAU / 65536.0);
                let target_alt = target_slope.atan();

                let mut matched: Option<(usize, f32, f32, f32)> = None;
                for &ti_u16 in bin_tracks {
                    let ti = ti_u16 as usize;
                    let sample = track[ti];
                    let az_err = angular_diff_norm_rad(az, sample.az_rad);
                    if az_err > params.az_tol_rad {
                        continue;
                    }
                    let alt_err = (target_alt - sample.alt_rad).abs();
                    if alt_err > params.alt_tol_rad {
                        continue;
                    }
                    let err_metric =
                        (az_err * inv_az_tol).powi(2) + (alt_err * inv_alt_tol).powi(2);
                    if matched.is_none() || matched.is_some_and(|m| err_metric < m.3) {
                        matched = Some((ti, az_err, alt_err, err_metric));
                    }
                }
                let Some((best_ti, az_err, alt_err, _)) = matched else {
                    continue;
                };
                if (min_r - params.target_clearance_radius_m).abs() <= 0.6
                    && !line_of_sight_pyramid(
                        pack,
                        e,
                        n,
                        obs_z,
                        params.target_e_m,
                        params.target_n_m,
                        params.target_z_m,
                        params.refraction_k,
                        true,
                        params.target_clearance_radius_m,
                    )
                {
                    continue;
                }

                let score = compute_spot_score(
                    az_err,
                    alt_err,
                    params.az_tol_rad,
                    params.alt_tol_rad,
                    sky_clearances[best_ti],
                    d,
                    params.min_dist_m,
                    params.max_dist_m,
                    mask,
                );
                if score >= 0.50 {
                    viable_track[best_ti] = true;
                }
                if score > best_score {
                    best_score = score;
                    best_t_rel_s = track[best_ti].t_rel_s;
                    best_dist_m = d;
                    on_trail = (mask & (walk_mask::ROAD_PATH | walk_mask::TOURIST_TRAIL)) != 0;
                }
            }
        }
        viable_samples = viable_track.into_iter().filter(|&v| v).count() as u32;

        return DayAlignmentSummary {
            day,
            best_score,
            best_t_rel_s,
            best_dist_m,
            viable_samples,
            on_trail,
        };
    }

    for s in track {
        let spots = solve_reverse_ray_1d(pack, params, s.az_rad, s.alt_rad, s.t_rel_s);
        if let Some(top) = spots.first() {
            if top.score >= 0.50 {
                viable_samples += 1;
            }
            if top.score > best_score {
                best_score = top.score;
                best_t_rel_s = top.t_rel_s;
                best_dist_m = top.dist_m;
                on_trail = (top.walk_mask & (walk_mask::ROAD_PATH | walk_mask::TOURIST_TRAIL)) != 0;
            }
        }
    }

    DayAlignmentSummary {
        day,
        best_score,
        best_t_rel_s,
        best_dist_m,
        viable_samples,
        on_trail,
    }
}

/// Result of magnetic camera snapping onto nearby KČT tourist trails or footpaths/roads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MagneticSnapResult {
    pub snapped: bool,
    /// `"tourist_trail"`, `"path"`, or `"none"`.
    pub kind: String,
    pub e_m: f32,
    pub n_m: f32,
    pub ground_z_m: f32,
    pub dist_m: f32,
    pub walk_mask: u8,
}

/// Search outward from `(e_m, n_m)` up to `max_radius_m` for the nearest walkable KČT tourist trail
/// (`TOURIST_TRAIL`) or footpath/road (`ROAD_PATH`), ignoring hard-excluded surfaces.
pub fn snap_camera_to_walkable_trail(
    pack: &LocalityPack,
    e_m: f32,
    n_m: f32,
    max_radius_m: f32,
) -> MagneticSnapResult {
    let hdr = &pack.inner.header;
    let cell = hdr.cell_size_m.max(1.0);
    let max_cells = (max_radius_m / cell).ceil() as isize;
    let c0 = ((e_m - hdr.origin_e_m) / cell).floor() as isize;
    let r0 = ((n_m - hdr.origin_n_m) / cell).floor() as isize;
    let w = hdr.width as isize;
    let h = hdr.height as isize;
    let max_r2 = max_radius_m * max_radius_m;

    let mut best_tourist: Option<(f32, f32, f32, u8)> = None;
    let mut best_path: Option<(f32, f32, f32, u8)> = None;

    for dr in -max_cells..=max_cells {
        let r = r0 + dr;
        if r < 0 || r >= h {
            continue;
        }
        let n = hdr.row_to_n(r as usize);
        let dn = n - n_m;
        if dn * dn > max_r2 {
            continue;
        }
        let row_off = (r as usize) * (w as usize);
        for dc in -max_cells..=max_cells {
            let c = c0 + dc;
            if c < 0 || c >= w {
                continue;
            }
            let mask = pack.inner.walk_mask[row_off + c as usize];
            if (mask & walk_mask::HARD_EXCLUDE_MASK) != 0 {
                continue;
            }
            let is_tourist = (mask & walk_mask::TOURIST_TRAIL) != 0;
            let is_path = (mask & walk_mask::ROAD_PATH) != 0;
            if !is_tourist && !is_path {
                continue;
            }
            let e = hdr.col_to_e(c as usize);
            let de = e - e_m;
            let d2 = de * de + dn * dn;
            if d2 > max_r2 {
                continue;
            }
            if is_tourist {
                if best_tourist.map_or(true, |b| d2 < b.0) {
                    best_tourist = Some((d2, e, n, mask));
                }
            } else if best_path.map_or(true, |b| d2 < b.0) {
                best_path = Some((d2, e, n, mask));
            }
        }
    }

    // Prefer marked KČT tourist trail when within radius or close to an ordinary path.
    let pick = match (best_tourist, best_path) {
        (Some(t), Some(p)) if t.0.sqrt() <= p.0.sqrt() + 45.0 => Some(("tourist_trail", t)),
        (Some(t), None) => Some(("tourist_trail", t)),
        (_, Some(p)) => Some(("path", p)),
        (None, None) => None,
    };

    if let Some((kind, (d2, e, n, mask))) = pick {
        let gz = pack.inner.sample_ground_z(e, n).unwrap_or(0.0);
        return MagneticSnapResult {
            snapped: true,
            kind: kind.to_string(),
            e_m: e,
            n_m: n,
            ground_z_m: gz,
            dist_m: d2.sqrt(),
            walk_mask: mask,
        };
    }

    let gz = pack.inner.sample_ground_z(e_m, n_m).unwrap_or(0.0);
    MagneticSnapResult {
        snapped: false,
        kind: "none".to_string(),
        e_m,
        n_m,
        ground_z_m: gz,
        dist_m: 0.0,
        walk_mask: pack.inner.walk_mask_at(e_m, n_m),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::build_ridge_and_pillar;

    #[test]
    fn inverse_solver_blocks_pillar_shadow_excludes_water_and_boosts_trails() {
        let pack = build_ridge_and_pillar();
        // Target sits just above the flat ground at (0, 0, 102 m).
        // A 50 m canopy pillar sits at (2.5, 302.5) -> blocks observers directly South?
        // Actually put observer West -> looking East (az = 90°) or South -> looking North (az = 0°).
        let params = InverseParams {
            target_e_m: 2.5,
            target_n_m: 500.0,
            target_z_m: 105.0,
            min_dist_m: 100.0,
            max_dist_m: 900.0,
            eye_height_m: 1.7,
            refraction_k: 0.13,
            az_tol_rad: 2.0_f32.to_radians(),
            alt_tol_rad: 3.0_f32.to_radians(),
            trails_only: false,
            stride: 1,
            target_clearance_radius_m: 10.0,
            sky_max_range_m: 2_000.0,
        };

        // Looking straight North (az = 0°) from (0, 0) to (2.5, 500) must be blocked by the 50 m pillar at (2.5, 302.5).
        assert!(!line_of_sight_pyramid(
            &pack, 2.5, 0.0, 101.7, 2.5, 500.0, 105.0, 0.13, true, 10.0
        ));
        // With canopy disabled, bare ground LOS is clear!
        assert!(line_of_sight_pyramid(
            &pack, 2.5, 0.0, 101.7, 2.5, 500.0, 105.0, 0.13, false, 10.0
        ));

        let track = [TrackSample {
            t_rel_s: 120.0,
            az_rad: 0.0,
            alt_rad: 0.5_f32.to_radians(),
            semi_diam_rad: 0.27_f32.to_radians(),
        }];
        let res = solve_inverse_grid(&pack, &params, &track, 10);
        // Check that a cell inside the WATER band (N = -450) was excluded -> score 0.0
        let water_row = ((-450.0 - res.origin_n_m) / res.cell_size_m) as usize;
        let water_col = ((0.0 - res.origin_e_m) / res.cell_size_m) as usize;
        assert_eq!(res.scores[water_row * res.width as usize + water_col], 0.0);

        // Check trail boost vs non-trail identical geometry looking East (az = 90°)
        let score_bare = compute_spot_score(0.0, 0.0, 0.02, 0.02, 0.05, 500.0, 100.0, 900.0, 0);
        let score_road = compute_spot_score(
            0.0,
            0.0,
            0.02,
            0.02,
            0.05,
            500.0,
            100.0,
            900.0,
            walk_mask::ROAD_PATH,
        );
        let score_forest = compute_spot_score(
            0.0,
            0.0,
            0.02,
            0.02,
            0.05,
            500.0,
            100.0,
            900.0,
            walk_mask::FOREST_DENSE,
        );
        assert!(score_road > score_bare);
        assert!(score_forest < score_bare);
    }

    #[test]
    fn snap_camera_prefers_tourist_trail_over_generic_path() {
        let mut pack = build_ridge_and_pillar();
        let hdr = pack.inner.header;
        let w = hdr.width as usize;
        // Put a generic ROAD_PATH cell 10 m East of (0, 0) and TOURIST_TRAIL 30 m East.
        let r = ((0.0 - hdr.origin_n_m) / hdr.cell_size_m).floor() as usize;
        let c_path = ((10.0 - hdr.origin_e_m) / hdr.cell_size_m).floor() as usize;
        let c_tourist = ((30.0 - hdr.origin_e_m) / hdr.cell_size_m).floor() as usize;
        pack.inner.walk_mask[r * w + c_path] = walk_mask::ROAD_PATH;
        pack.inner.walk_mask[r * w + c_tourist] = walk_mask::ROAD_PATH | walk_mask::TOURIST_TRAIL;

        let snapped = snap_camera_to_walkable_trail(&pack, 0.0, 0.0, 80.0);
        assert!(snapped.snapped);
        assert_eq!(snapped.kind, "tourist_trail");
        assert!((snapped.e_m - 32.5).abs() < 5.0);
    }

    #[test]
    fn precalc_inverse_grid_matches_dynamic_on_synthetic_pack() {
        use crate::precalc::PrecalcLandmark;

        let mut pack = build_ridge_and_pillar();
        let target_e = 2.5f32;
        let target_n = 0.0f32;
        let target_z = 125.0f32;
        let eye_h = 1.7f32;
        let k = DEFAULT_REFRACTION_K as f32;

        let params = InverseParams {
            target_e_m: target_e,
            target_n_m: target_n,
            target_z_m: target_z,
            min_dist_m: 150.0,
            max_dist_m: 850.0,
            eye_height_m: eye_h,
            refraction_k: k,
            az_tol_rad: 1.5_f32.to_radians(),
            alt_tol_rad: 2.0_f32.to_radians(),
            trails_only: false,
            stride: 2,
            target_clearance_radius_m: 25.0,
            sky_max_range_m: 50_000.0,
        };

        let track: Vec<TrackSample> = (0..12)
            .map(|i| TrackSample {
                t_rel_s: (i * 60) as f32,
                az_rad: (70.0 + i as f32 * 3.0).to_radians(),
                alt_rad: (1.5 + i as f32 * 0.25).to_radians(),
                semi_diam_rad: 0.27_f32.to_radians(),
            })
            .collect();

        let dyn_res = solve_inverse_grid(&pack, &params, &track, 10);

        let pre = PrecalcLandmark::build_for_landmark(
            &pack,
            "synthetic_center".to_string(),
            target_e,
            target_n,
            target_z,
            eye_h,
            k,
            1000.0,
        );
        pack.precalc_landmarks = vec![pre];
        assert!(pack.find_precalc_landmark(&params).is_some());

        let pre_res = solve_inverse_grid(&pack, &params, &track, 10);
        assert_eq!(pre_res.width, dyn_res.width);
        assert_eq!(pre_res.height, dyn_res.height);
        assert_eq!(pre_res.dirty_rect, dyn_res.dirty_rect);

        let mut max_score_diff = 0.0f32;
        for (i, (&ds, &ps)) in dyn_res.scores.iter().zip(pre_res.scores.iter()).enumerate() {
            let diff = (ds - ps).abs();
            max_score_diff = max_score_diff.max(diff);
            assert!(
                diff <= 0.02,
                "cell {i}: dyn={ds:.5} vs pre={ps:.5} (t_dyn={}, t_pre={})",
                dyn_res.best_t_rel_s[i],
                pre_res.best_t_rel_s[i]
            );
            if ds > 0.0 && ps > 0.0 {
                assert_eq!(dyn_res.best_t_rel_s[i], pre_res.best_t_rel_s[i]);
            }
        }
        assert_eq!(pre_res.top_candidates.len(), dyn_res.top_candidates.len());
        for (dc, pc) in dyn_res
            .top_candidates
            .iter()
            .zip(pre_res.top_candidates.iter())
        {
            assert!((dc.score - pc.score).abs() <= 0.02);
            assert!((dc.e_m - pc.e_m).abs() < 1e-3);
            assert!((dc.n_m - pc.n_m).abs() < 1e-3);
        }

        // Verify .lpk section 15 round-trip preserves precalc acceleration cleanly.
        let bytes = pack
            .to_bytes(crate::lpk::LpkWriteOptions::default())
            .expect("encode with precalc");
        let hdr = crate::lpk::parse_header(&bytes).expect("parse header");
        assert_ne!(hdr.flags & crate::lpk::FLAG_HAS_PRECALC_LANDMARKS, 0);
        let decoded = LocalityPack::from_bytes(&bytes).expect("decode with precalc");
        assert_eq!(decoded.precalc_landmarks.len(), 1);
        let dec_res = solve_inverse_grid(&decoded, &params, &track, 10);
        assert_eq!(dec_res.top_candidates.len(), pre_res.top_candidates.len());
        for (a, b) in pre_res.scores.iter().zip(dec_res.scores.iter()) {
            assert!((a - b).abs() <= 0.02, "roundtrip score drift: {a} vs {b}");
        }
    }
}
