// 360° forward terrain + canopy horizon compute shader (concatenated after common.wgsl).
// Mirrors `terrain_core::horizon::compute_horizon_pyramid` across inner & outer tiers.

struct HorizonParams {
    obs_e_m: f32,
    obs_n_m: f32,
    obs_z_m: f32,
    refraction_k: f32,
    max_range_m: f32,
    bins: u32,
    has_outer: u32,
    _pad: u32,
    inner_origin_e_m: f32,
    inner_origin_n_m: f32,
    inner_cell_m: f32,
    inner_max_lvl: u32,
    inner_w: u32,
    inner_h: u32,
    _pad2: u32,
    _pad3: u32,
    outer_origin_e_m: f32,
    outer_origin_n_m: f32,
    outer_cell_m: f32,
    outer_max_lvl: u32,
    outer_w: u32,
    outer_h: u32,
    _pad4: u32,
    _pad5: u32,
}

@group(0) @binding(0) var<uniform> params: HorizonParams;
@group(0) @binding(1) var<storage, read> inner_pyr: array<f32>;
@group(0) @binding(2) var<storage, read> inner_meta: array<MipLevelMeta>;
@group(0) @binding(3) var<storage, read> outer_pyr: array<f32>;
@group(0) @binding(4) var<storage, read> outer_meta: array<MipLevelMeta>;
@group(0) @binding(5) var<storage, read_write> out_elev_rad: array<f32>;
@group(0) @binding(6) var<storage, read_write> out_dist_m: array<f32>;

fn seed_inner_probe(
    ox_c: f32,
    oy_c: f32,
    dx_c: f32,
    dy_c: f32,
    oz: f32,
    w: u32,
    h: u32,
    cell: f32,
    t_probe: f32,
    t_start_clamped: f32,
    t_end: f32,
    c_drop: f32,
    lvl0_meta: MipLevelMeta,
    best_slope: ptr<function, f32>,
    best_dist: ptr<function, f32>,
) {
    if (t_probe < t_start_clamped + 1.5 * cell || t_probe > t_end - 1.5 * cell) {
        return;
    }
    let col_f = ox_c + t_probe * dx_c;
    let row_f = oy_c + t_probe * dy_c;
    if (col_f < 0.0 || row_f < 0.0 || col_f >= f32(w) || row_f >= f32(h)) {
        return;
    }
    let col = min(u32(col_f), w - 1u);
    let row = min(u32(row_f), h - 1u);
    let z = inner_pyr[lvl0_meta.offset + row * lvl0_meta.width + col];
    if (z <= -1.0e30) {
        return;
    }
    let a = z - oz;
    var s: f32;
    if (a >= 0.0) {
        s = a / t_probe - c_drop * t_probe;
    } else {
        let t_lo = t_probe - cell;
        let t_hi = t_probe + cell;
        s = min(a / t_lo - c_drop * t_lo, a / t_hi - c_drop * t_hi);
    }
    if (s > *best_slope) {
        *best_slope = s;
        *best_dist = t_probe;
    }
}

fn seed_outer_probe(
    ox_c: f32,
    oy_c: f32,
    dx_c: f32,
    dy_c: f32,
    oz: f32,
    w: u32,
    h: u32,
    cell: f32,
    t_probe: f32,
    t_start_clamped: f32,
    t_end: f32,
    c_drop: f32,
    lvl0_meta: MipLevelMeta,
    best_slope: ptr<function, f32>,
    best_dist: ptr<function, f32>,
) {
    if (t_probe < t_start_clamped + 1.5 * cell || t_probe > t_end - 1.5 * cell) {
        return;
    }
    let col_f = ox_c + t_probe * dx_c;
    let row_f = oy_c + t_probe * dy_c;
    if (col_f < 0.0 || row_f < 0.0 || col_f >= f32(w) || row_f >= f32(h)) {
        return;
    }
    let col = min(u32(col_f), w - 1u);
    let row = min(u32(row_f), h - 1u);
    let z = outer_pyr[lvl0_meta.offset + row * lvl0_meta.width + col];
    if (z <= -1.0e30) {
        return;
    }
    let a = z - oz;
    var s: f32;
    if (a >= 0.0) {
        s = a / t_probe - c_drop * t_probe;
    } else {
        let t_lo = t_probe - cell;
        let t_hi = t_probe + cell;
        s = min(a / t_lo - c_drop * t_lo, a / t_hi - c_drop * t_hi);
    }
    if (s > *best_slope) {
        *best_slope = s;
        *best_dist = t_probe;
    }
}

fn march_inner_tier(dx: f32, dy: f32, t_start: f32, best_slope: ptr<function, f32>, best_dist: ptr<function, f32>) -> f32 {
    let ox = params.obs_e_m;
    let oy = params.obs_n_m;
    let oz = params.obs_z_m;
    let w = params.inner_w;
    let h = params.inner_h;
    let cell = params.inner_cell_m;
    let oe = params.inner_origin_e_m;
    let on = params.inner_origin_n_m;

    let hit = intersect_ray_aabb(ox, oy, dx, dy, oe, oe + f32(w) * cell, on, on + f32(h) * cell);
    let t_end = min(hit.y, params.max_range_m);
    let t_start_clamped = max(hit.x, t_start);
    var t = t_start_clamped;
    if (t >= t_end) {
        return t_start;
    }

    let x_par = abs(dx) <= 1e-9;
    let y_par = abs(dy) <= 1e-9;
    let inv_cell = 1.0 / cell;
    let ox_c = (ox - oe) * inv_cell;
    let oy_c = (oy - on) * inv_cell;
    let dx_c = dx * inv_cell;
    let dy_c = dy * inv_cell;
    let inv_dx_c = select(cell / dx, 0.0, x_par);
    let inv_dy_c = select(cell / dy, 0.0, y_par);
    let c_drop = (1.0 - params.refraction_k) / (2.0 * EARTH_RADIUS_MEAN_M);
    let max_lvl = min(params.inner_max_lvl, 9u);

    let lvl0_meta = inner_meta[0];
    seed_inner_probe(ox_c, oy_c, dx_c, dy_c, oz, w, h, cell, 30.0, t_start_clamped, t_end, c_drop, lvl0_meta, best_slope, best_dist);
    seed_inner_probe(ox_c, oy_c, dx_c, dy_c, oz, w, h, cell, 90.0, t_start_clamped, t_end, c_drop, lvl0_meta, best_slope, best_dist);
    seed_inner_probe(ox_c, oy_c, dx_c, dy_c, oz, w, h, cell, 270.0, t_start_clamped, t_end, c_drop, lvl0_meta, best_slope, best_dist);
    seed_inner_probe(ox_c, oy_c, dx_c, dy_c, oz, w, h, cell, 800.0, t_start_clamped, t_end, c_drop, lvl0_meta, best_slope, best_dist);
    seed_inner_probe(ox_c, oy_c, dx_c, dy_c, oz, w, h, cell, 2200.0, t_start_clamped, t_end, c_drop, lvl0_meta, best_slope, best_dist);
    seed_inner_probe(ox_c, oy_c, dx_c, dy_c, oz, w, h, cell, 4800.0, t_start_clamped, t_end, c_drop, lvl0_meta, best_slope, best_dist);

    var lvl = min(2u, max_lvl);

    var guard = 0u;
    while (t < t_end && guard < 16384u) {
        guard += 1u;
        let eps = max(cell * 1e-2, t * 1e-5);
        let col_f = ox_c + t * dx_c;
        let row_f = oy_c + t * dy_c;
        if (col_f < 0.0 || row_f < 0.0 || col_f >= f32(w) || row_f >= f32(h)) {
            break;
        }
        let col = min(u32(col_f), w - 1u);
        let row = min(u32(row_f), h - 1u);
        let bx = col >> lvl;
        let by = row >> lvl;
        let span = 1u << lvl;
        let c0 = bx << lvl;
        let r0 = by << lvl;
        let c1 = min(c0 + span, w);
        let r1 = min(r0 + span, h);

        let b_exit = ray_exit_t(
            ox_c, oy_c, dx_c, dy_c, inv_dx_c, inv_dy_c, x_par, y_par,
            f32(c0), f32(c1),
            f32(r0), f32(r1),
        );
        let t_next = min(b_exit, t_end);
        let lvl_meta = inner_meta[lvl];
        let z_max = inner_pyr[lvl_meta.offset + by * lvl_meta.width + bx];

        var advance = false;
        if (z_max <= -1.0e30) {
            advance = true;
        } else {
            let d0 = max(t, 0.01);
            let d1 = max(t_next, d0);
            let a = z_max - oz;
            var ub = max(a / d0 - c_drop * d0, a / d1 - c_drop * d1);
            if (a < 0.0 && c_drop > 0.0) {
                let neg_a = -a;
                if (neg_a > c_drop * d0 * d0 && neg_a < c_drop * d1 * d1) {
                    ub = max(ub, -2.0 * sqrt(neg_a * c_drop));
                }
            }
            if (ub <= *best_slope) {
                advance = true;
            } else if (lvl > 0u) {
                lvl -= 1u;
            } else {
                let t_eval = max(select(0.5 * (d0 + d1), t, a >= 0.0), 0.01);
                let s = a / t_eval - c_drop * t_eval;
                if (s > *best_slope) {
                    *best_slope = s;
                    *best_dist = t_eval;
                }
                advance = true;
            }
        }

        if (advance) {
            t = max(t_next + eps, t + eps);
            if (lvl < max_lvl && t < t_end) {
                let nc = min(u32(max(ox_c + t * dx_c, 0.0)), w - 1u);
                let nr = min(u32(max(oy_c + t * dy_c, 0.0)), h - 1u);
                let diff = (nc ^ col) | (nr ^ row);
                if (diff != 0u) {
                    let top = 31u - countLeadingZeros(diff);
                    lvl = min(max(lvl, top), max_lvl);
                }
            }
        }
    }
    return t_end;
}

fn march_outer_tier(dx: f32, dy: f32, t_start: f32, best_slope: ptr<function, f32>, best_dist: ptr<function, f32>) {
    let ox = params.obs_e_m;
    let oy = params.obs_n_m;
    let oz = params.obs_z_m;
    let w = params.outer_w;
    let h = params.outer_h;
    let cell = params.outer_cell_m;
    let oe = params.outer_origin_e_m;
    let on = params.outer_origin_n_m;

    let hit = intersect_ray_aabb(ox, oy, dx, dy, oe, oe + f32(w) * cell, on, on + f32(h) * cell);
    let t_end = min(hit.y, params.max_range_m);
    let t_start_clamped = max(hit.x, t_start);
    var t = t_start_clamped;
    if (t >= t_end) {
        return;
    }

    let x_par = abs(dx) <= 1e-9;
    let y_par = abs(dy) <= 1e-9;
    let inv_cell = 1.0 / cell;
    let ox_c = (ox - oe) * inv_cell;
    let oy_c = (oy - on) * inv_cell;
    let dx_c = dx * inv_cell;
    let dy_c = dy * inv_cell;
    let inv_dx_c = select(cell / dx, 0.0, x_par);
    let inv_dy_c = select(cell / dy, 0.0, y_par);
    let c_drop = (1.0 - params.refraction_k) / (2.0 * EARTH_RADIUS_MEAN_M);
    let max_lvl = min(params.outer_max_lvl, 9u);

    let lvl0_meta = outer_meta[0];
    seed_outer_probe(ox_c, oy_c, dx_c, dy_c, oz, w, h, cell, 9000.0, t_start_clamped, t_end, c_drop, lvl0_meta, best_slope, best_dist);
    seed_outer_probe(ox_c, oy_c, dx_c, dy_c, oz, w, h, cell, 18000.0, t_start_clamped, t_end, c_drop, lvl0_meta, best_slope, best_dist);
    seed_outer_probe(ox_c, oy_c, dx_c, dy_c, oz, w, h, cell, 32000.0, t_start_clamped, t_end, c_drop, lvl0_meta, best_slope, best_dist);
    seed_outer_probe(ox_c, oy_c, dx_c, dy_c, oz, w, h, cell, 44000.0, t_start_clamped, t_end, c_drop, lvl0_meta, best_slope, best_dist);

    var lvl = min(2u, max_lvl);

    var guard = 0u;
    while (t < t_end && guard < 16384u) {
        guard += 1u;
        let eps = max(cell * 1e-2, t * 1e-5);
        let col_f = ox_c + t * dx_c;
        let row_f = oy_c + t * dy_c;
        if (col_f < 0.0 || row_f < 0.0 || col_f >= f32(w) || row_f >= f32(h)) {
            break;
        }
        let col = min(u32(col_f), w - 1u);
        let row = min(u32(row_f), h - 1u);
        let bx = col >> lvl;
        let by = row >> lvl;
        let span = 1u << lvl;
        let c0 = bx << lvl;
        let r0 = by << lvl;
        let c1 = min(c0 + span, w);
        let r1 = min(r0 + span, h);

        let b_exit = ray_exit_t(
            ox_c, oy_c, dx_c, dy_c, inv_dx_c, inv_dy_c, x_par, y_par,
            f32(c0), f32(c1),
            f32(r0), f32(r1),
        );
        let t_next = min(b_exit, t_end);
        let lvl_meta = outer_meta[lvl];
        let z_max = outer_pyr[lvl_meta.offset + by * lvl_meta.width + bx];

        var advance = false;
        if (z_max <= -1.0e30) {
            advance = true;
        } else {
            let d0 = max(t, 0.01);
            let d1 = max(t_next, d0);
            let a = z_max - oz;
            var ub = max(a / d0 - c_drop * d0, a / d1 - c_drop * d1);
            if (a < 0.0 && c_drop > 0.0) {
                let neg_a = -a;
                if (neg_a > c_drop * d0 * d0 && neg_a < c_drop * d1 * d1) {
                    ub = max(ub, -2.0 * sqrt(neg_a * c_drop));
                }
            }
            if (ub <= *best_slope) {
                advance = true;
            } else if (lvl > 0u) {
                lvl -= 1u;
            } else {
                let t_eval = max(select(0.5 * (d0 + d1), t, a >= 0.0), 0.01);
                let s = a / t_eval - c_drop * t_eval;
                if (s > *best_slope) {
                    *best_slope = s;
                    *best_dist = t_eval;
                }
                advance = true;
            }
        }

        if (advance) {
            t = max(t_next + eps, t + eps);
            if (lvl < max_lvl && t < t_end) {
                let nc = min(u32(max(ox_c + t * dx_c, 0.0)), w - 1u);
                let nr = min(u32(max(oy_c + t * dy_c, 0.0)), h - 1u);
                let diff = (nc ^ col) | (nr ^ row);
                if (diff != 0u) {
                    let top = 31u - countLeadingZeros(diff);
                    lvl = min(max(lvl, top), max_lvl);
                }
            }
        }
    }
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let bin = gid.x;
    if (bin >= params.bins) {
        return;
    }
    let az = f32(bin) * TAU / f32(params.bins);
    let dx = sin(az);
    let dy = cos(az);
    var best_slope = -1.0e30;
    var best_dist = 0.0;

    let inner_exit = march_inner_tier(dx, dy, 2.0 * params.inner_cell_m, &best_slope, &best_dist);
    if (params.has_outer != 0u) {
        let outer_start = max(inner_exit, 2.0 * params.outer_cell_m);
        if (outer_start < params.max_range_m) {
            march_outer_tier(dx, dy, outer_start, &best_slope, &best_dist);
        }
    }

    if (best_slope <= -1.0e29) {
        out_elev_rad[bin] = -0.5 * PI;
    } else {
        out_elev_rad[bin] = atan(best_slope);
    }
    out_dist_m[bin] = best_dist;
}
