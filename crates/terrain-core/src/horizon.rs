//! Forward 360° terrain + canopy horizon calculation and pyramid-accelerated LOS queries.
//!
//! Provides both a naive linear reference implementation and a conservative max-mip pyramid
//! hierarchical ray-marcher sharing the exact curvature + terrestrial refraction formula
//! `Δz(d) = -(1 - k) * d^2 / (2 * R)`.

use astro_core::{curvature_drop_m_f32, DEFAULT_REFRACTION_K, EARTH_RADIUS_MEAN_M};
use serde::{Deserialize, Serialize};

use crate::{
    lpk::{GridHeader, LocalityPack},
    pyramid::MaxMipPyramid,
};

/// Configuration for 360° forward horizon queries.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HorizonConfig {
    /// Number of evenly spaced azimuth bins covering `[0, 2π)` (e.g., `360` or `720`).
    pub bins: usize,
    /// Terrestrial atmospheric refraction coefficient (`0.13` standard).
    pub refraction_k: f32,
    /// Observer eye height above local ground (meters, default `1.7`).
    pub eye_height_m: f32,
    /// Include `DMP OK` obstruction height on the inner high-res grid.
    pub include_canopy: bool,
    /// Maximum ray-march distance (meters).
    pub max_range_m: f32,
}

impl Default for HorizonConfig {
    fn default() -> Self {
        Self {
            bins: 720,
            refraction_k: DEFAULT_REFRACTION_K as f32,
            eye_height_m: 1.7,
            include_canopy: true,
            max_range_m: 50_000.0,
        }
    }
}

/// Result of a 360° forward horizon query.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HorizonProfile {
    pub obs_e_m: f32,
    pub obs_n_m: f32,
    pub obs_z_m: f32,
    pub bins: usize,
    /// Apparent horizon elevation angle per azimuth bin (radians).
    pub elevations_rad: Vec<f32>,
    /// Distance to the controlling ridge/obstruction per azimuth bin (meters).
    pub distances_m: Vec<f32>,
}

/// Conservative upper bound on apparent slope `(z_max - z_obs - c * d^2) / d` for `d ∈ [d_near, d_far]`.
///
/// Strictly monotonic-safe for both positive and negative slopes (`c = (1 - k) / (2 * R)`).
#[inline]
pub fn upper_bound_slope(
    z_max: f32,
    z_obs: f32,
    d_near: f32,
    d_far: f32,
    refraction_k: f32,
) -> f32 {
    let d0 = d_near.max(0.01);
    let d1 = d_far.max(d0);
    let a = z_max - z_obs;
    let c = (1.0 - refraction_k) / (2.0 * (EARTH_RADIUS_MEAN_M as f32));

    let s0 = a / d0 - c * d0;
    let s1 = a / d1 - c * d1;
    let mut max_slope = s0.max(s1);
    if a < 0.0 && c > 0.0 {
        let d_crit = (-a / c).sqrt();
        if d_crit > d0 && d_crit < d1 {
            max_slope = max_slope.max(a / d_crit - c * d_crit);
        }
    }
    max_slope
}

/// Conservative upper bound on `atan2(z_max - z_obs - c * d^2, d)` for `d ∈ [d_near, d_far]`.
///
/// Handles both positive and negative slopes strictly without dropping distant drops or
/// near-horizon dips (`c = (1 - k) / (2 * R)`).
#[inline]
pub fn upper_bound_apparent_alt_rad(
    z_max: f32,
    z_obs: f32,
    d_near: f32,
    d_far: f32,
    refraction_k: f32,
) -> f32 {
    upper_bound_slope(z_max, z_obs, d_near, d_far, refraction_k).atan()
}

/// Exact apparent slope `(z - z_obs + curvature_drop(d, k)) / d` (`tan(alt)`).
#[inline]
pub fn apparent_slope_f32(z: f32, z_obs: f32, d: f32, refraction_k: f32) -> f32 {
    let d_safe = d.max(0.01);
    (z - z_obs + curvature_drop_m_f32(d_safe, refraction_k)) / d_safe
}

/// Compute exact apparent elevation angle (radians) at distance `d`.
#[inline]
pub fn apparent_alt_rad_f32(z: f32, z_obs: f32, d: f32, refraction_k: f32) -> f32 {
    apparent_slope_f32(z, z_obs, d, refraction_k).atan()
}

/// Compute 360° horizon using naive linear stepping (reference implementation for benchmarks & tests).
pub fn compute_horizon_naive(
    pack: &LocalityPack,
    obs_e_m: f32,
    obs_n_m: f32,
    cfg: HorizonConfig,
) -> HorizonProfile {
    let ground_z = pack.sample_ground_z(obs_e_m, obs_n_m).unwrap_or(0.0);
    let obs_z = ground_z + cfg.eye_height_m;
    let mut elevations_rad = vec![-std::f32::consts::FRAC_PI_2; cfg.bins];
    let mut distances_m = vec![0.0f32; cfg.bins];

    let inner_hdr = &pack.inner.header;
    let inner_grid = if cfg.include_canopy {
        pack.inner.surface_pyramid.level_slice(0)
    } else {
        pack.inner.bare_pyramid.level_slice(0)
    };
    let inner_start = 2.0 * inner_hdr.cell_size_m;

    for bin in 0..cfg.bins {
        let az = (bin as f32) * std::f32::consts::TAU / (cfg.bins as f32);
        let (dx, dy) = az.sin_cos(); // True-North clockwise: +E = sin(az), +N = cos(az)
        let mut best_alt = -std::f32::consts::FRAC_PI_2;
        let mut best_dist = 0.0f32;

        // Tier 1: inner high-res grid
        let mut d = inner_start;
        while d <= cfg.max_range_m {
            let e = obs_e_m + d * dx;
            let n = obs_n_m + d * dy;
            if e < inner_hdr.origin_e_m
                || e >= inner_hdr.max_e_m()
                || n < inner_hdr.origin_n_m
                || n >= inner_hdr.max_n_m()
            {
                break;
            }
            let col = ((e - inner_hdr.origin_e_m) / inner_hdr.cell_size_m) as usize;
            let row = ((n - inner_hdr.origin_n_m) / inner_hdr.cell_size_m) as usize;
            let z = inner_grid[row * inner_hdr.width as usize + col];
            if z.is_finite() {
                let alt = apparent_alt_rad_f32(z, obs_z, d, cfg.refraction_k);
                if alt > best_alt {
                    best_alt = alt;
                    best_dist = d;
                }
            }
            d += inner_hdr.cell_size_m;
        }

        // Tier 2: outer coarse ring (bare terrain only)
        if let Some(outer) = &pack.outer {
            let outer_hdr = &outer.header;
            let outer_grid = outer.pyramid.level_slice(0);
            let outer_start = d.max(2.0 * outer_hdr.cell_size_m);
            let mut od = outer_start;
            while od <= cfg.max_range_m {
                let e = obs_e_m + od * dx;
                let n = obs_n_m + od * dy;
                if e < outer_hdr.origin_e_m
                    || e >= outer_hdr.max_e_m()
                    || n < outer_hdr.origin_n_m
                    || n >= outer_hdr.max_n_m()
                {
                    break;
                }
                let col = ((e - outer_hdr.origin_e_m) / outer_hdr.cell_size_m) as usize;
                let row = ((n - outer_hdr.origin_n_m) / outer_hdr.cell_size_m) as usize;
                let z = outer_grid[row * outer_hdr.width as usize + col];
                if z.is_finite() {
                    let alt = apparent_alt_rad_f32(z, obs_z, od, cfg.refraction_k);
                    if alt > best_alt {
                        best_alt = alt;
                        best_dist = od;
                    }
                }
                od += outer_hdr.cell_size_m;
            }
        }

        elevations_rad[bin] = best_alt;
        distances_m[bin] = best_dist;
    }

    HorizonProfile {
        obs_e_m,
        obs_n_m,
        obs_z_m: obs_z,
        bins: cfg.bins,
        elevations_rad,
        distances_m,
    }
}

const INNER_PROBES: [f32; 6] = [30.0, 90.0, 270.0, 800.0, 2200.0, 4800.0];
const OUTER_PROBES: [f32; 4] = [9000.0, 18000.0, 32000.0, 44000.0];

/// Compute 360° horizon using hierarchical max-mip pyramid acceleration across both terrain tiers.
pub fn compute_horizon_pyramid(
    pack: &LocalityPack,
    obs_e_m: f32,
    obs_n_m: f32,
    cfg: HorizonConfig,
) -> HorizonProfile {
    let ground_z = pack.sample_ground_z(obs_e_m, obs_n_m).unwrap_or(0.0);
    let obs_z = ground_z + cfg.eye_height_m;
    let mut elevations_rad = vec![-std::f32::consts::FRAC_PI_2; cfg.bins];
    let mut distances_m = vec![0.0f32; cfg.bins];

    let inner_hdr = &pack.inner.header;
    let inner_pyr = if cfg.include_canopy {
        &pack.inner.surface_pyramid
    } else {
        &pack.inner.bare_pyramid
    };
    let inner_start = 2.0 * inner_hdr.cell_size_m;

    for bin in 0..cfg.bins {
        let az = (bin as f32) * std::f32::consts::TAU / (cfg.bins as f32);
        let (dx, dy) = az.sin_cos();
        let mut best_slope = f32::NEG_INFINITY;
        let mut best_dist = 0.0f32;

        let inner_exit = march_horizon_pyramid(
            inner_hdr,
            inner_pyr,
            obs_e_m,
            obs_n_m,
            obs_z,
            dx,
            dy,
            inner_start,
            cfg.max_range_m,
            cfg.refraction_k,
            &INNER_PROBES,
            &mut best_slope,
            &mut best_dist,
        );

        if let Some(outer) = &pack.outer {
            let outer_start = inner_exit.max(2.0 * outer.header.cell_size_m);
            if outer_start < cfg.max_range_m {
                march_horizon_pyramid(
                    &outer.header,
                    &outer.pyramid,
                    obs_e_m,
                    obs_n_m,
                    obs_z,
                    dx,
                    dy,
                    outer_start,
                    cfg.max_range_m,
                    cfg.refraction_k,
                    &OUTER_PROBES,
                    &mut best_slope,
                    &mut best_dist,
                );
            }
        }

        elevations_rad[bin] = if best_slope == f32::NEG_INFINITY {
            -std::f32::consts::FRAC_PI_2
        } else {
            best_slope.atan()
        };
        distances_m[bin] = best_dist;
    }

    HorizonProfile {
        obs_e_m,
        obs_n_m,
        obs_z_m: obs_z,
        bins: cfg.bins,
        elevations_rad,
        distances_m,
    }
}

/// Fast pyramid-accelerated observer -> target line-of-sight check.
/// Returns `true` if the straight refracted ray clears all intervening terrain/canopy.
#[allow(clippy::too_many_arguments)]
pub fn line_of_sight_pyramid(
    pack: &LocalityPack,
    from_e_m: f32,
    from_n_m: f32,
    from_z_m: f32,
    to_e_m: f32,
    to_n_m: f32,
    to_z_m: f32,
    refraction_k: f32,
    include_canopy: bool,
    target_clearance_radius_m: f32,
) -> bool {
    let de = to_e_m - from_e_m;
    let dn = to_n_m - from_n_m;
    let dist = (de * de + dn * dn).sqrt();
    if dist <= 0.1 {
        return true;
    }
    let dx = de / dist;
    let dy = dn / dist;
    let t_min = (2.0 * pack.inner.header.cell_size_m).min(dist * 0.5);
    let t_max = (dist - target_clearance_radius_m).max(t_min);
    if t_max <= t_min {
        return true;
    }
    let target_slope = apparent_slope_f32(to_z_m, from_z_m, dist, refraction_k);
    let pyr = if include_canopy {
        &pack.inner.surface_pyramid
    } else {
        &pack.inner.bare_pyramid
    };
    !ray_blocked_pyramid(
        &pack.inner.header,
        pyr,
        from_e_m,
        from_n_m,
        from_z_m,
        dx,
        dy,
        t_min,
        t_max,
        target_slope,
        refraction_k,
    )
}

/// Compute the minimum `target_clearance_radius_m` (up to `max_radius_m`) required for the
/// observer→target ray to clear all intervening terrain/canopy.
///
/// Returns `None` if blocked outside `max_radius_m` from the target (or if minimum required
/// clearance exceeds `max_radius_m`). Returns `Some(0.0)` when completely unobstructed.
#[allow(clippy::too_many_arguments)]
pub fn min_clearance_radius_pyramid(
    pack: &LocalityPack,
    from_e_m: f32,
    from_n_m: f32,
    from_z_m: f32,
    to_e_m: f32,
    to_n_m: f32,
    to_z_m: f32,
    refraction_k: f32,
    include_canopy: bool,
    max_radius_m: f32,
) -> Option<f32> {
    let de = to_e_m - from_e_m;
    let dn = to_n_m - from_n_m;
    let dist = (de * de + dn * dn).sqrt();
    if dist <= 0.1 {
        return Some(0.0);
    }
    let dx = de / dist;
    let dy = dn / dist;
    let hdr = &pack.inner.header;
    let cell = hdr.cell_size_m;
    let t_min = (2.0 * cell).min(dist * 0.5);
    let t_outer_end = (dist - max_radius_m).max(t_min);
    let target_slope = apparent_slope_f32(to_z_m, from_z_m, dist, refraction_k);
    let pyr = if include_canopy {
        &pack.inner.surface_pyramid
    } else {
        &pack.inner.bare_pyramid
    };

    if t_outer_end > t_min
        && ray_blocked_pyramid(
            hdr,
            pyr,
            from_e_m,
            from_n_m,
            from_z_m,
            dx,
            dy,
            t_min,
            t_outer_end,
            target_slope,
            refraction_k,
        )
    {
        return None;
    }

    // Step level-0 cells strictly in `[t_outer_end .. dist]` using exact slab traversal
    // matching `ray_blocked_pyramid`'s leaf test to find the farthest blocking cell entry.
    let ray = RayInv::new(from_e_m, from_n_m, dx, dy);
    let (grid_enter, grid_exit) = ray.intersect_aabb(
        hdr.origin_e_m,
        hdr.max_e_m(),
        hdr.origin_n_m,
        hdr.max_n_m(),
    );
    let t_end = grid_exit.min(dist);
    let mut t = grid_enter.max(t_outer_end);
    if t >= t_end {
        return Some(0.0);
    }

    let inv_cell = 1.0 / cell;
    let ox_c = (from_e_m - hdr.origin_e_m) * inv_cell;
    let oy_c = (from_n_m - hdr.origin_n_m) * inv_cell;
    let dx_c = dx * inv_cell;
    let dy_c = dy * inv_cell;
    let inv_dx_c = if ray.x_axis_parallel { 0.0 } else { cell / dx };
    let inv_dy_c = if ray.y_axis_parallel { 0.0 } else { cell / dy };
    let dx_pos = dx > 0.0;
    let dy_pos = dy > 0.0;
    let c_drop = (1.0 - refraction_k) / (2.0 * (EARTH_RADIUS_MEAN_M as f32));
    let w = hdr.width as usize;
    let w_f = hdr.width as f32;
    let h_f = hdr.height as f32;
    let level0 = pyr.level_slice(0);

    let mut last_block_t: Option<f32> = None;

    while t < t_end {
        let eps = (cell * 1e-2).max(t * 1e-5);
        let col_f = ox_c + t * dx_c;
        let row_f = oy_c + t * dy_c;
        if col_f < 0.0 || row_f < 0.0 || col_f >= w_f || row_f >= h_f {
            break;
        }
        let col = (col_f as u32).min(hdr.width - 1);
        let row = (row_f as u32).min(hdr.height - 1);

        let tx = if ray.x_axis_parallel {
            f32::INFINITY
        } else {
            let c_bound = if dx_pos { col + 1 } else { col };
            (c_bound as f32 - ox_c) * inv_dx_c
        };
        let ty = if ray.y_axis_parallel {
            f32::INFINITY
        } else {
            let r_bound = if dy_pos { row + 1 } else { row };
            (r_bound as f32 - oy_c) * inv_dy_c
        };
        let t_next = tx.min(ty).min(t_end);
        let z = level0[(row as usize) * w + (col as usize)];

        if z != f32::NEG_INFINITY {
            let d0 = t.max(0.01);
            let d1 = t_next.max(d0);
            let a = z - from_z_m;
            let t_eval = (if a >= 0.0 { t } else { 0.5 * (d0 + d1) }).max(0.01);
            if a / t_eval - c_drop * t_eval > target_slope {
                last_block_t = Some(t);
            }
        }

        t = (t_next + eps).max(t + eps);
    }

    match last_block_t {
        None => Some(0.0),
        Some(tb) => {
            let min_r = (dist - tb).max(0.0);
            if min_r <= max_radius_m {
                Some(min_r)
            } else {
                None
            }
        }
    }
}

/// Exported range-limited pyramid horizon marcher updating `(best_slope, best_dist)`.
/// Returns the exit distance clipped to `t_limit`.
#[allow(clippy::too_many_arguments)]
pub fn march_horizon_range_pyramid(
    hdr: &GridHeader,
    pyr: &MaxMipPyramid,
    ox: f32,
    oy: f32,
    oz: f32,
    dx: f32,
    dy: f32,
    t_start: f32,
    t_limit: f32,
    refraction_k: f32,
    best_slope: &mut f32,
    best_dist: &mut f32,
) -> f32 {
    march_horizon_pyramid(
        hdr,
        pyr,
        ox,
        oy,
        oz,
        dx,
        dy,
        t_start,
        t_limit,
        refraction_k,
        &INNER_PROBES,
        best_slope,
        best_dist,
    )
}

/// Compute sky angular clearance margin (`body_alt_rad - max_blocking_ridge_rad`) along `az_rad`.
/// Positive values mean the ray clears terrain and canopy across both inner and outer rings.
#[allow(clippy::too_many_arguments)]
pub fn sky_clearance_rad_pyramid(
    pack: &LocalityPack,
    from_e_m: f32,
    from_n_m: f32,
    from_z_m: f32,
    az_rad: f32,
    body_alt_rad: f32,
    refraction_k: f32,
    include_canopy: bool,
    start_offset_m: f32,
    max_range_m: f32,
) -> f32 {
    let (dx, dy) = az_rad.sin_cos();
    let mut best_slope = f32::NEG_INFINITY;
    let mut best_dist = 0.0f32;
    let inner_pyr = if include_canopy {
        &pack.inner.surface_pyramid
    } else {
        &pack.inner.bare_pyramid
    };

    let inner_exit = march_horizon_pyramid(
        &pack.inner.header,
        inner_pyr,
        from_e_m,
        from_n_m,
        from_z_m,
        dx,
        dy,
        start_offset_m.max(2.0 * pack.inner.header.cell_size_m),
        max_range_m,
        refraction_k,
        &INNER_PROBES,
        &mut best_slope,
        &mut best_dist,
    );

    if let Some(outer) = &pack.outer {
        let outer_start = inner_exit.max(2.0 * outer.header.cell_size_m);
        if outer_start < max_range_m {
            march_horizon_pyramid(
                &outer.header,
                &outer.pyramid,
                from_e_m,
                from_n_m,
                from_z_m,
                dx,
                dy,
                outer_start,
                max_range_m,
                refraction_k,
                &OUTER_PROBES,
                &mut best_slope,
                &mut best_dist,
            );
        }
    }

    let best_alt = if best_slope == f32::NEG_INFINITY {
        -std::f32::consts::FRAC_PI_2
    } else {
        best_slope.atan()
    };
    body_alt_rad - best_alt
}

/// Precomputed axis-parallel-safe ray inverse direction components.
#[derive(Clone, Copy)]
struct RayInv {
    ox: f32,
    oy: f32,
    inv_dx: f32,
    inv_dy: f32,
    x_axis_parallel: bool,
    y_axis_parallel: bool,
}

impl RayInv {
    #[inline]
    fn new(ox: f32, oy: f32, dx: f32, dy: f32) -> Self {
        let x_axis_parallel = dx.abs() <= 1e-9;
        let y_axis_parallel = dy.abs() <= 1e-9;
        Self {
            ox,
            oy,
            inv_dx: if x_axis_parallel { 0.0 } else { 1.0 / dx },
            inv_dy: if y_axis_parallel { 0.0 } else { 1.0 / dy },
            x_axis_parallel,
            y_axis_parallel,
        }
    }

    #[inline]
    fn intersect_aabb(&self, min_x: f32, max_x: f32, min_y: f32, max_y: f32) -> (f32, f32) {
        let (tmin_x, tmax_x) = if self.x_axis_parallel {
            if self.ox >= min_x && self.ox <= max_x {
                (f32::NEG_INFINITY, f32::INFINITY)
            } else {
                (f32::INFINITY, f32::NEG_INFINITY)
            }
        } else {
            let t1 = (min_x - self.ox) * self.inv_dx;
            let t2 = (max_x - self.ox) * self.inv_dx;
            (t1.min(t2), t1.max(t2))
        };

        let (tmin_y, tmax_y) = if self.y_axis_parallel {
            if self.oy >= min_y && self.oy <= max_y {
                (f32::NEG_INFINITY, f32::INFINITY)
            } else {
                (f32::INFINITY, f32::NEG_INFINITY)
            }
        } else {
            let t1 = (min_y - self.oy) * self.inv_dy;
            let t2 = (max_y - self.oy) * self.inv_dy;
            (t1.min(t2), t1.max(t2))
        };

        (tmin_x.max(tmin_y), tmax_x.min(tmax_y))
    }
}

#[allow(clippy::too_many_arguments)]
fn march_horizon_pyramid(
    hdr: &GridHeader,
    pyr: &MaxMipPyramid,
    ox: f32,
    oy: f32,
    oz: f32,
    dx: f32,
    dy: f32,
    t_start: f32,
    t_limit: f32,
    refraction_k: f32,
    probes: &[f32],
    best_slope: &mut f32,
    best_dist: &mut f32,
) -> f32 {
    let ray = RayInv::new(ox, oy, dx, dy);
    let (grid_enter, grid_exit) = ray.intersect_aabb(
        hdr.origin_e_m,
        hdr.max_e_m(),
        hdr.origin_n_m,
        hdr.max_n_m(),
    );
    let t_end = grid_exit.min(t_limit);
    let t_start_clamped = grid_enter.max(t_start);
    let mut t = t_start_clamped;
    if t >= t_end {
        return t_start;
    }

    let cell = hdr.cell_size_m;
    let inv_cell = 1.0 / cell;
    let ox_c = (ox - hdr.origin_e_m) * inv_cell;
    let oy_c = (oy - hdr.origin_n_m) * inv_cell;
    let dx_c = dx * inv_cell;
    let dy_c = dy * inv_cell;
    let inv_dx_c = if ray.x_axis_parallel { 0.0 } else { cell / dx };
    let inv_dy_c = if ray.y_axis_parallel { 0.0 } else { cell / dy };
    let dx_pos = dx > 0.0;
    let dy_pos = dy > 0.0;
    let c_drop = (1.0 - refraction_k) / (2.0 * (EARTH_RADIUS_MEAN_M as f32));
    let w = hdr.width as usize;
    let w_f = hdr.width as f32;
    let h_f = hdr.height as f32;

    // Concave-safe geometric probe seeding: raises `best_slope` early using strict lower bounds
    // so hierarchical traversal immediately prunes low interior terrain blocks.
    if !probes.is_empty() {
        let level0 = pyr.level_slice(0);
        let lo_bound = t_start_clamped + 1.5 * cell;
        let hi_bound = t_end - 1.5 * cell;
        for &t_probe in probes {
            if t_probe < lo_bound || t_probe > hi_bound {
                continue;
            }
            let col_f = ox_c + t_probe * dx_c;
            let row_f = oy_c + t_probe * dy_c;
            if col_f < 0.0 || row_f < 0.0 || col_f >= w_f || row_f >= h_f {
                continue;
            }
            let col = (col_f as usize).min(w - 1);
            let row = (row_f as usize).min(hdr.height as usize - 1);
            let z = level0[row * w + col];
            if z <= -1e30 {
                continue;
            }
            let a = z - oz;
            let s = if a >= 0.0 {
                a / t_probe - c_drop * t_probe
            } else {
                let t_lo = (t_probe - cell).max(0.01);
                let t_hi = t_probe + cell;
                (a / t_lo - c_drop * t_lo).min(a / t_hi - c_drop * t_hi)
            };
            if s > *best_slope {
                *best_slope = s;
                *best_dist = t_probe;
            }
        }
    }

    let max_lvl = pyr.max_level().min(9);
    let mut lvl = 2usize.min(max_lvl);

    while t < t_end {
        let eps = (cell * 1e-2).max(t * 1e-5);
        let col_f = ox_c + t * dx_c;
        let row_f = oy_c + t * dy_c;
        if col_f < 0.0 || row_f < 0.0 || col_f >= w_f || row_f >= h_f {
            break;
        }
        let col = (col_f as u32).min(hdr.width - 1);
        let row = (row_f as u32).min(hdr.height - 1);

        let bx = col >> lvl;
        let by = row >> lvl;
        let span = 1u32 << lvl;
        let c0 = bx << lvl;
        let r0 = by << lvl;
        let c1 = (c0 + span).min(hdr.width);
        let r1 = (r0 + span).min(hdr.height);

        let tx = if ray.x_axis_parallel {
            f32::INFINITY
        } else {
            let c_bound = if dx_pos { c1 } else { c0 };
            (c_bound as f32 - ox_c) * inv_dx_c
        };
        let ty = if ray.y_axis_parallel {
            f32::INFINITY
        } else {
            let r_bound = if dy_pos { r1 } else { r0 };
            (r_bound as f32 - oy_c) * inv_dy_c
        };
        let t_next = tx.min(ty).min(t_end);
        let z_max = pyr.get(lvl, bx, by);

        let mut advance_and_promote = false;
        if z_max == f32::NEG_INFINITY {
            advance_and_promote = true;
        } else {
            let d0 = t.max(0.01);
            let d1 = t_next.max(d0);
            let a = z_max - oz;
            let mut ub = (a / d0 - c_drop * d0).max(a / d1 - c_drop * d1);
            if a < 0.0 && c_drop > 0.0 {
                let neg_a = -a;
                if neg_a > c_drop * d0 * d0 && neg_a < c_drop * d1 * d1 {
                    ub = ub.max(-2.0 * (neg_a * c_drop).sqrt());
                }
            }

            if ub <= *best_slope {
                advance_and_promote = true;
            } else if lvl > 0 {
                lvl -= 1;
            } else {
                // Leaf cell: front face (`t`) when above observer matches vertical walls/spires tightly.
                let t_eval = (if a >= 0.0 { t } else { 0.5 * (d0 + d1) }).max(0.01);
                let s = a / t_eval - c_drop * t_eval;
                if s > *best_slope {
                    *best_slope = s;
                    *best_dist = t_eval;
                }
                advance_and_promote = true;
            }
        }

        if advance_and_promote {
            let next_t = (t_next + eps).max(t + eps);
            t = next_t;
            // O(1) bit-scan multi-level promotion across all newly crossed aligned boundaries.
            if lvl < max_lvl && t < t_end {
                let nc = ((ox_c + t * dx_c).max(0.0) as u32).min(hdr.width - 1);
                let nr = ((oy_c + t * dy_c).max(0.0) as u32).min(hdr.height - 1);
                let diff = (nc ^ col) | (nr ^ row);
                if diff != 0 {
                    let top = (31 - diff.leading_zeros()) as usize;
                    lvl = lvl.max(top).min(max_lvl);
                }
            }
        }
    }

    t_end
}

#[allow(clippy::too_many_arguments)]
fn ray_blocked_pyramid(
    hdr: &GridHeader,
    pyr: &MaxMipPyramid,
    ox: f32,
    oy: f32,
    oz: f32,
    dx: f32,
    dy: f32,
    t_start: f32,
    t_limit: f32,
    target_slope: f32,
    refraction_k: f32,
) -> bool {
    let ray = RayInv::new(ox, oy, dx, dy);
    let (grid_enter, grid_exit) = ray.intersect_aabb(
        hdr.origin_e_m,
        hdr.max_e_m(),
        hdr.origin_n_m,
        hdr.max_n_m(),
    );
    let t_end = grid_exit.min(t_limit);
    let mut t = grid_enter.max(t_start);
    if t >= t_end {
        return false;
    }

    let cell = hdr.cell_size_m;
    let inv_cell = 1.0 / cell;
    let ox_c = (ox - hdr.origin_e_m) * inv_cell;
    let oy_c = (oy - hdr.origin_n_m) * inv_cell;
    let dx_c = dx * inv_cell;
    let dy_c = dy * inv_cell;
    let inv_dx_c = if ray.x_axis_parallel { 0.0 } else { cell / dx };
    let inv_dy_c = if ray.y_axis_parallel { 0.0 } else { cell / dy };
    let dx_pos = dx > 0.0;
    let dy_pos = dy > 0.0;
    let c_drop = (1.0 - refraction_k) / (2.0 * (EARTH_RADIUS_MEAN_M as f32));
    let max_lvl = pyr.max_level().min(9);
    let mut lvl = 2usize.min(max_lvl);
    let w_f = hdr.width as f32;
    let h_f = hdr.height as f32;

    while t < t_end {
        let eps = (cell * 1e-2).max(t * 1e-5);
        let col_f = ox_c + t * dx_c;
        let row_f = oy_c + t * dy_c;
        if col_f < 0.0 || row_f < 0.0 || col_f >= w_f || row_f >= h_f {
            break;
        }
        let col = (col_f as u32).min(hdr.width - 1);
        let row = (row_f as u32).min(hdr.height - 1);

        let bx = col >> lvl;
        let by = row >> lvl;
        let span = 1u32 << lvl;
        let c0 = bx << lvl;
        let r0 = by << lvl;
        let c1 = (c0 + span).min(hdr.width);
        let r1 = (r0 + span).min(hdr.height);

        let tx = if ray.x_axis_parallel {
            f32::INFINITY
        } else {
            let c_bound = if dx_pos { c1 } else { c0 };
            (c_bound as f32 - ox_c) * inv_dx_c
        };
        let ty = if ray.y_axis_parallel {
            f32::INFINITY
        } else {
            let r_bound = if dy_pos { r1 } else { r0 };
            (r_bound as f32 - oy_c) * inv_dy_c
        };
        let t_next = tx.min(ty).min(t_end);
        let z_max = pyr.get(lvl, bx, by);

        let mut advance_and_promote = false;
        if z_max == f32::NEG_INFINITY {
            advance_and_promote = true;
        } else {
            let d0 = t.max(0.01);
            let d1 = t_next.max(d0);
            let a = z_max - oz;
            let mut ub = (a / d0 - c_drop * d0).max(a / d1 - c_drop * d1);
            if a < 0.0 && c_drop > 0.0 {
                let neg_a = -a;
                if neg_a > c_drop * d0 * d0 && neg_a < c_drop * d1 * d1 {
                    ub = ub.max(-2.0 * (neg_a * c_drop).sqrt());
                }
            }

            if ub <= target_slope {
                advance_and_promote = true;
            } else if lvl > 0 {
                lvl -= 1;
            } else {
                let t_eval = (if a >= 0.0 { t } else { 0.5 * (d0 + d1) }).max(0.01);
                if a / t_eval - c_drop * t_eval > target_slope {
                    return true;
                }
                advance_and_promote = true;
            }
        }

        if advance_and_promote {
            t = (t_next + eps).max(t + eps);
            if lvl < max_lvl && t < t_end {
                let nc = ((ox_c + t * dx_c).max(0.0) as u32).min(hdr.width - 1);
                let nr = ((oy_c + t * dy_c).max(0.0) as u32).min(hdr.height - 1);
                let diff = (nc ^ col) | (nr ^ row);
                if diff != 0 {
                    let top = (31 - diff.leading_zeros()) as usize;
                    lvl = lvl.max(top).min(max_lvl);
                }
            }
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::{build_flat_curvature_plane, build_ridge_and_pillar};

    #[test]
    fn flat_plane_matches_analytical_curvature_depression() {
        let pack = build_flat_curvature_plane();
        let cfg = HorizonConfig {
            bins: 72,
            refraction_k: 0.13,
            eye_height_m: 1.7,
            include_canopy: false,
            max_range_m: 45_000.0,
        };
        let naive = compute_horizon_naive(&pack, 0.0, 0.0, cfg);
        let pyr = compute_horizon_pyramid(&pack, 0.0, 0.0, cfg);

        // At 45 km with eye 1.7 m, apparent alt is atan2(-1.7 - (1-0.13)*45000^2/(2*6371000), 45000)
        // WAIT: maximum apparent elevation on a flat sphere with eye height > 0 occurs at the horizon tangent
        // d_h = sqrt(2 * R_eff * h) ≈ 4.4 km, NOT 45 km!
        let r_eff = (EARTH_RADIUS_MEAN_M as f32) / (1.0 - cfg.refraction_k);
        let expected_dip_deg = -((2.0 * cfg.eye_height_m / r_eff).sqrt()).to_degrees();

        for i in 0..cfg.bins {
            let n_deg = naive.elevations_rad[i].to_degrees();
            let p_deg = pyr.elevations_rad[i].to_degrees();
            assert!(
                (p_deg - n_deg).abs() <= 0.01,
                "bin {i}: pyramid {p_deg:.4}° vs naive {n_deg:.4}°"
            );
            assert!(
                (p_deg - expected_dip_deg).abs() <= 0.05,
                "bin {i}: got {p_deg:.4}° vs analytical dip {expected_dip_deg:.4}°"
            );
        }
    }

    #[test]
    fn pyramid_matches_naive_and_captures_single_cell_canopy_pillar() {
        let pack = build_ridge_and_pillar();
        let cfg_on = HorizonConfig {
            bins: 360,
            include_canopy: true,
            ..Default::default()
        };
        let cfg_off = HorizonConfig {
            include_canopy: false,
            ..cfg_on
        };

        let naive = compute_horizon_naive(&pack, 0.0, 0.0, cfg_on);
        let pyr_on = compute_horizon_pyramid(&pack, 0.0, 0.0, cfg_on);
        let pyr_off = compute_horizon_pyramid(&pack, 0.0, 0.0, cfg_off);

        for i in 0..cfg_on.bins {
            let p_deg = pyr_on.elevations_rad[i].to_degrees();
            let n_deg = naive.elevations_rad[i].to_degrees();
            // Exact slab traversal never misses cells that fixed-step naive stepping clips across corners.
            assert!(
                p_deg >= n_deg - 0.02,
                "bin {i}: pyramid {p_deg:.4}° unexpectedly lower than naive {n_deg:.4}°"
            );
            assert!(
                (p_deg - n_deg).abs() <= 0.2,
                "bin {i}: pyr {p_deg:.4}° vs naive {n_deg:.4}° (diff {:.4}°)",
                (p_deg - n_deg).abs()
            );
        }

        // East (bin 90): bare ridge peaks ~+120 m at 600 m -> ~11.1°
        let east_deg = pyr_on.elevations_rad[90].to_degrees();
        assert!((east_deg - 11.1).abs() < 0.8, "east ridge got {east_deg:.2}°");

        // North (bin 0): single-cell 50 m canopy pillar at 300 m -> ~9.1° with canopy, ~-0.3° without!
        let north_on = pyr_on.elevations_rad[0].to_degrees();
        let north_off = pyr_off.elevations_rad[0].to_degrees();
        assert!(north_on > 8.0, "canopy pillar missed: {north_on:.2}°");
        assert!(north_off < 0.5, "bare north should be flat: {north_off:.2}°");
    }

    #[test]
    fn min_clearance_radius_predicts_line_of_sight_accurately() {
        let pack = build_ridge_and_pillar();
        let target_e = 2.5f32;
        let target_n = 390.0f32;
        let target_z = 105.0f32;
        let max_r = 124.0f32;
        let radii = [25.0f32, 65.0, 85.0, 110.0];

        // Deterministic grid of observer points across open, pillar-occluded, and ridge-occluded regions.
        let observers: &[(f32, f32)] = &[
            (2.5, 0.0),     // blocked by canopy pillar at N=302.5 -> ~87.5 m from target
            (2.5, 100.0),   // blocked by canopy pillar at N=302.5 -> ~87.5 m
            (2.5, 250.0),   // blocked by canopy pillar right in front of target
            (2.5, 340.0),   // past pillar -> clear (0.0)
            (-120.0, 100.0), // diagonal clear
            (180.0, 120.0),  // diagonal clear
            (850.0, 0.0),    // blocked behind East ridge at (600, 0) -> blocked (>124m)
            (700.0, 200.0),  // behind partial flank of East ridge
            (0.0, -300.0),   // straight South looking through pillar
            (-300.0, 390.0), // straight West clear
            (300.0, 390.0),  // straight East clear
            (2.5, 300.0),    // right next to pillar
        ];

        for &(oe, on) in observers {
            let gz = pack.inner.sample_ground_z(oe, on).unwrap_or(100.0);
            let oz = gz + 1.7;
            let min_r = min_clearance_radius_pyramid(
                &pack, oe, on, oz, target_e, target_n, target_z, 0.13, true, max_r,
            );
            for &r in &radii {
                let exact = line_of_sight_pyramid(
                    &pack, oe, on, oz, target_e, target_n, target_z, 0.13, true, r,
                );
                let predicted = min_r.is_some_and(|mr| mr <= r);
                assert_eq!(
                    predicted, exact,
                    "obs=({oe},{on}) R={r}: min_r={min_r:?}, predicted={predicted}, exact={exact}"
                );
            }
        }
    }
}
