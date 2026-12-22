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
    let d0 = d_near.max(0.01);
    let d1 = d_far.max(d0);
    let a = z_max - z_obs;
    let c = (1.0 - refraction_k) / (2.0 * (EARTH_RADIUS_MEAN_M as f32));

    let slope = |d: f32| a / d - c * d;
    let mut max_slope = slope(d0).max(slope(d1));
    if a < 0.0 && c > 0.0 {
        // Unique maximum of `a/d - c*d` for `a < 0` lies at `d_crit = sqrt(-a / c)`.
        let d_crit = (-a / c).sqrt();
        if d_crit > d0 && d_crit < d1 {
            max_slope = max_slope.max(slope(d_crit));
        }
    }
    max_slope.atan()
}

/// Compute exact apparent elevation angle (radians) at distance `d`.
#[inline]
pub fn apparent_alt_rad_f32(z: f32, z_obs: f32, d: f32, refraction_k: f32) -> f32 {
    let d_safe = d.max(0.01);
    let dz = z - z_obs + curvature_drop_m_f32(d_safe, refraction_k);
    dz.atan2(d_safe)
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
        let mut best_alt = -std::f32::consts::FRAC_PI_2;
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
            &mut best_alt,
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
                    &mut best_alt,
                    &mut best_dist,
                );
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
    let target_alt = apparent_alt_rad_f32(to_z_m, from_z_m, dist, refraction_k);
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
        target_alt,
        refraction_k,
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
    let mut best_alt = -std::f32::consts::FRAC_PI_2;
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
        &mut best_alt,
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
                &mut best_alt,
                &mut best_dist,
            );
        }
    }

    body_alt_rad - best_alt
}

/// Ray-box intersection returning `(t_enter, t_exit)` for an axis-aligned 2D rectangle.
/// Handles axis-parallel rays without `0.0 * INF = NaN`.
#[inline]
#[allow(clippy::too_many_arguments)]
fn intersect_ray_aabb(
    ox: f32,
    oy: f32,
    dx: f32,
    dy: f32,
    min_x: f32,
    max_x: f32,
    min_y: f32,
    max_y: f32,
) -> (f32, f32) {
    let (tmin_x, tmax_x) = if dx.abs() <= 1e-9 {
        if ox >= min_x && ox <= max_x {
            (f32::NEG_INFINITY, f32::INFINITY)
        } else {
            (f32::INFINITY, f32::NEG_INFINITY)
        }
    } else {
        let inv = 1.0 / dx;
        let t1 = (min_x - ox) * inv;
        let t2 = (max_x - ox) * inv;
        (t1.min(t2), t1.max(t2))
    };

    let (tmin_y, tmax_y) = if dy.abs() <= 1e-9 {
        if oy >= min_y && oy <= max_y {
            (f32::NEG_INFINITY, f32::INFINITY)
        } else {
            (f32::INFINITY, f32::NEG_INFINITY)
        }
    } else {
        let inv = 1.0 / dy;
        let t1 = (min_y - oy) * inv;
        let t2 = (max_y - oy) * inv;
        (t1.min(t2), t1.max(t2))
    };

    (tmin_x.max(tmin_y), tmax_x.min(tmax_y))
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
    best_alt: &mut f32,
    best_dist: &mut f32,
) -> f32 {
    let (grid_enter, grid_exit) = intersect_ray_aabb(
        ox,
        oy,
        dx,
        dy,
        hdr.origin_e_m,
        hdr.max_e_m(),
        hdr.origin_n_m,
        hdr.max_n_m(),
    );
    let t_end = grid_exit.min(t_limit);
    let mut t = grid_enter.max(t_start);
    if t >= t_end {
        return t_start;
    }

    let cell = hdr.cell_size_m;
    let max_lvl = pyr.max_level().min(6); // cap starting coarse level for balanced traversal
    let mut lvl = max_lvl;

    while t < t_end {
        let eps = (cell * 1e-2).max(t * 1e-5);
        let px = ox + t * dx;
        let py = oy + t * dy;
        let col_f = (px - hdr.origin_e_m) / cell;
        let row_f = (py - hdr.origin_n_m) / cell;
        if col_f < 0.0 || row_f < 0.0 || col_f >= hdr.width as f32 || row_f >= hdr.height as f32 {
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

        let b_min_x = hdr.origin_e_m + (c0 as f32) * cell;
        let b_max_x = hdr.origin_e_m + (c1 as f32) * cell;
        let b_min_y = hdr.origin_n_m + (r0 as f32) * cell;
        let b_max_y = hdr.origin_n_m + (r1 as f32) * cell;

        let (_, b_exit) = intersect_ray_aabb(ox, oy, dx, dy, b_min_x, b_max_x, b_min_y, b_max_y);
        let t_next = b_exit.min(t_end);
        let z_max = pyr.get(lvl, bx, by);

        if z_max == f32::NEG_INFINITY {
            // Empty nodata block — skip completely.
            t = (t_next + eps).max(t + eps);
            if lvl < max_lvl {
                lvl += 1;
            }
            continue;
        }

        let ub = upper_bound_apparent_alt_rad(z_max, oz, t, t_next.max(t), refraction_k);
        if ub <= *best_alt {
            // Entire block lies below current horizon — skip completely and try stepping coarser.
            t = (t_next + eps).max(t + eps);
            if lvl < max_lvl {
                lvl += 1;
            }
        } else if lvl > 0 {
            lvl -= 1;
        } else {
            // Leaf cell (level 0): use front face (`t`) when above observer so vertical spires/walls match exactly.
            let t_eval = if z_max >= oz { t } else { 0.5 * (t + t_next.max(t)) };
            let alt = apparent_alt_rad_f32(z_max, oz, t_eval, refraction_k);
            if alt > *best_alt {
                *best_alt = alt;
                *best_dist = t_eval;
            }
            t = (t_next + eps).max(t + eps);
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
    target_alt: f32,
    refraction_k: f32,
) -> bool {
    let (grid_enter, grid_exit) = intersect_ray_aabb(
        ox,
        oy,
        dx,
        dy,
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
    let max_lvl = pyr.max_level().min(6);
    let mut lvl = max_lvl;

    while t < t_end {
        let eps = (cell * 1e-2).max(t * 1e-5);
        let px = ox + t * dx;
        let py = oy + t * dy;
        let col_f = (px - hdr.origin_e_m) / cell;
        let row_f = (py - hdr.origin_n_m) / cell;
        if col_f < 0.0 || row_f < 0.0 || col_f >= hdr.width as f32 || row_f >= hdr.height as f32 {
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

        let (_, b_exit) = intersect_ray_aabb(
            ox,
            oy,
            dx,
            dy,
            hdr.origin_e_m + (c0 as f32) * cell,
            hdr.origin_e_m + (c1 as f32) * cell,
            hdr.origin_n_m + (r0 as f32) * cell,
            hdr.origin_n_m + (r1 as f32) * cell,
        );
        let t_next = b_exit.min(t_end);
        let z_max = pyr.get(lvl, bx, by);

        if z_max == f32::NEG_INFINITY {
            t = (t_next + eps).max(t + eps);
            if lvl < max_lvl {
                lvl += 1;
            }
            continue;
        }

        let ub = upper_bound_apparent_alt_rad(z_max, oz, t, t_next.max(t), refraction_k);
        if ub <= target_alt {
            t = (t_next + eps).max(t + eps);
            if lvl < max_lvl {
                lvl += 1;
            }
        } else if lvl > 0 {
            lvl -= 1;
        } else {
            let t_eval = if z_max >= oz { t } else { 0.5 * (t + t_next.max(t)) };
            if apparent_alt_rad_f32(z_max, oz, t_eval, refraction_k) > target_alt {
                return true;
            }
            t = (t_next + eps).max(t + eps);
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
}
