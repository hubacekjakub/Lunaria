// Per-cell 2D inverse alignment solver + Moonlight iso-contour RGBA8 renderer
// (concatenated after common.wgsl). Mirrors `terrain_core::inverse::solve_inverse_grid`.

struct InverseUniforms {
    target_e_m: f32,
    target_n_m: f32,
    target_z_m: f32,
    min_dist_m: f32,
    max_dist_m: f32,
    eye_height_m: f32,
    refraction_k: f32,
    az_tol_rad: f32,
    alt_tol_rad: f32,
    target_clearance_radius_m: f32,
    trails_only: u32,
    stride: u32,
    inner_w: u32,
    inner_h: u32,
    out_w: u32,
    out_h: u32,
    inner_origin_e_m: f32,
    inner_origin_n_m: f32,
    inner_cell_m: f32,
    inner_max_lvl: u32,
    track_len: u32,
    roi_x_packed: u32,
    roi_y_packed: u32,
    _pad2: u32,
}

@group(0) @binding(0) var<uniform> u: InverseUniforms;
@group(0) @binding(1) var<storage, read> inner_dem: array<f32>;
@group(0) @binding(2) var<storage, read> inner_mask: array<u32>; // packed 4× u8 per u32
@group(0) @binding(3) var<storage, read> inner_pyr: array<f32>;
@group(0) @binding(4) var<storage, read> inner_meta: array<MipLevelMeta>;
@group(0) @binding(5) var<storage, read> track: array<TrackSample>;
@group(0) @binding(6) var<storage, read> sky_clearances: array<f32>;
@group(0) @binding(7) var<storage, read_write> out_scores: array<f32>;
@group(0) @binding(8) var<storage, read_write> out_t_rel_s: array<f32>;
@group(0) @binding(9) var<storage, read_write> out_rgba: array<u32>;

fn read_walk_mask(idx: u32) -> u32 {
    let word = inner_mask[idx >> 2u];
    let shift = (idx & 3u) * 8u;
    return (word >> shift) & 0xFFu;
}

fn is_walkable(mask: u32, trails_only: u32) -> bool {
    if ((mask & WALK_HARD_EXCLUDE) != 0u) {
        return false;
    }
    if (trails_only != 0u && (mask & WALK_ROAD_PATH) == 0u) {
        return false;
    }
    return true;
}

fn ray_blocked_inner(ox: f32, oy: f32, oz: f32, dx: f32, dy: f32, t_start: f32, t_limit: f32, target_slope: f32) -> bool {
    let w = u.inner_w;
    let h = u.inner_h;
    let cell = u.inner_cell_m;
    let oe = u.inner_origin_e_m;
    let on = u.inner_origin_n_m;

    let hit = intersect_ray_aabb(ox, oy, dx, dy, oe, oe + f32(w) * cell, on, on + f32(h) * cell);
    let t_end = min(hit.y, t_limit);
    var t = max(hit.x, t_start);
    if (t >= t_end) {
        return false;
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
    let c_drop = (1.0 - u.refraction_k) / (2.0 * EARTH_RADIUS_MEAN_M);
    let max_lvl = min(u.inner_max_lvl, 9u);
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
            if (ub <= target_slope) {
                advance = true;
            } else if (lvl > 0u) {
                lvl -= 1u;
            } else {
                let t_eval = max(select(0.5 * (d0 + d1), t, a >= 0.0), 0.01);
                if (a / t_eval - c_drop * t_eval > target_slope) {
                    return true;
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
    return false;
}

@compute @workgroup_size(8, 8)
fn solve_inverse(@builtin(global_invocation_id) gid: vec3<u32>) {
    let ox = gid.x;
    let oy = gid.y;
    if (ox >= u.out_w || oy >= u.out_h) {
        return;
    }

    let out_idx = oy * u.out_w + ox;
    out_scores[out_idx] = 0.0;
    out_t_rel_s[out_idx] = -1.0;

    if (u.roi_x_packed != 0u) {
        let rx0 = u.roi_x_packed & 0xFFFFu;
        let rx1 = u.roi_x_packed >> 16u;
        if (ox < rx0 || ox >= rx1) { return; }
    }
    if (u.roi_y_packed != 0u) {
        let ry0 = u.roi_y_packed & 0xFFFFu;
        let ry1 = u.roi_y_packed >> 16u;
        if (oy < ry0 || oy >= ry1) { return; }
    }

    if (u.track_len == 0u) {
        return;
    }

    let stride = max(u.stride, 1u);
    let col = min(ox * stride, u.inner_w - 1u);
    let row = min(oy * stride, u.inner_h - 1u);
    let in_idx = row * u.inner_w + col;

    let mask = read_walk_mask(in_idx);
    if (!is_walkable(mask, u.trails_only)) {
        return;
    }

    let e = u.inner_origin_e_m + (f32(col) + 0.5) * u.inner_cell_m;
    let n = u.inner_origin_n_m + (f32(row) + 0.5) * u.inner_cell_m;
    let de = u.target_e_m - e;
    let dn = u.target_n_m - n;
    let d2 = de * de + dn * dn;
    if (d2 < u.min_dist_m * u.min_dist_m || d2 > u.max_dist_m * u.max_dist_m) {
        return;
    }

    let ground_z = inner_dem[in_idx];
    if (ground_z != ground_z || abs(ground_z) > 1.0e20) {
        return;
    }

    let d = sqrt(d2);
    let obs_z = ground_z + u.eye_height_m;
    let az = azimuth_true_north_cw(de, dn);
    let target_slope = apparent_slope(u.target_z_m, obs_z, d, u.refraction_k);
    let target_alt = atan(target_slope);

    var found = false;
    var best_ti = 0u;
    var best_az_err = 0.0;
    var best_alt_err = 0.0;
    var best_metric = POS_INF;

    for (var ti = 0u; ti < u.track_len; ti += 1u) {
        let sample = track[ti];
        let clr = sky_clearances[ti];
        if (clr < -sample.semi_diam_rad) {
            continue;
        }
        let az_err = angular_diff_rad(az, sample.az_rad);
        if (az_err > u.az_tol_rad) {
            continue;
        }
        let alt_err = abs(target_alt - sample.alt_rad);
        if (alt_err > u.alt_tol_rad) {
            continue;
        }
        let ax = az_err / u.az_tol_rad;
        let ay = alt_err / u.alt_tol_rad;
        let metric = ax * ax + ay * ay;
        if (!found || metric < best_metric) {
            found = true;
            best_ti = ti;
            best_az_err = az_err;
            best_alt_err = alt_err;
            best_metric = metric;
        }
    }

    if (!found) {
        return;
    }

    // Two-segment pyramid LOS: only surviving cells (~1–3%) hit the pyramid.
    let t_min = min(2.0 * u.inner_cell_m, d * 0.5);
    let t_max = max(d - u.target_clearance_radius_m, t_min);
    if (t_max > t_min) {
        if (ray_blocked_inner(e, n, obs_z, de / d, dn / d, t_min, t_max, target_slope)) {
            return;
        }
    }

    let az_term = pow(1.0 - clamp(best_az_err / max(u.az_tol_rad, 1e-5), 0.0, 1.0), 2.0);
    let alt_term = pow(1.0 - clamp(best_alt_err / max(u.alt_tol_rad, 1e-5), 0.0, 1.0), 2.0);
    let align_score = 0.55 * az_term + 0.45 * alt_term;

    let clear_deg = sky_clearances[best_ti] * (180.0 / PI);
    let clearance_factor = clamp((clear_deg + 0.25) / 1.0, 0.35, 1.0);

    let center = 0.5 * (u.min_dist_m + u.max_dist_m);
    let half = max(0.5 * (u.max_dist_m - u.min_dist_m), 1.0);
    let norm_d = clamp((d - center) / half, -1.0, 1.0);
    let scale_factor = 1.0 - 0.18 * norm_d * norm_d;

    var score = 0.85 * align_score * clearance_factor * scale_factor;
    if ((mask & WALK_ROAD_PATH) != 0u) {
        score += 0.15;
    }
    if ((mask & WALK_FOREST_DENSE) != 0u) {
        score *= 0.65;
    }
    score = clamp(score, 0.0, 1.0);

    out_scores[out_idx] = score;
    out_t_rel_s[out_idx] = track[best_ti].t_rel_s;
}

@compute @workgroup_size(8, 8)
fn render_contours_rgba(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= u.out_w || y >= u.out_h) {
        return;
    }
    let idx = y * u.out_w + x;
    let s = out_scores[idx];
    let sr = select(0.0, out_scores[y * u.out_w + (x + 1u)], x + 1u < u.out_w);
    let su = select(0.0, out_scores[(y + 1u) * u.out_w + x], y + 1u < u.out_h);
    // Flip Y for top-down HTML Canvas / MapLibre ImageSource orientation.
    let img_y = (u.out_h - 1u) - y;
    out_rgba[img_y * u.out_w + x] = moonlight_contour_rgba(s, sr, su);
}

struct GpuRawCandidate {
    out_idx: u32,
    best_ti: u32,
    score: f32,
    t_rel_s: f32,
}

@group(1) @binding(0) var<storage, read_write> cand_counter: atomic<u32>;
@group(1) @binding(1) var<storage, read_write> cand_out: array<GpuRawCandidate>;

@compute @workgroup_size(8, 8)
fn extract_candidates(@builtin(global_invocation_id) gid: vec3<u32>) {
    let rx0 = select(0u, u.roi_x_packed & 0xFFFFu, u.roi_x_packed != 0u);
    let rx1 = select(u.out_w, min(u.roi_x_packed >> 16u, u.out_w), u.roi_x_packed != 0u);
    let ry0 = select(0u, u.roi_y_packed & 0xFFFFu, u.roi_y_packed != 0u);
    let ry1 = select(u.out_h, min(u.roi_y_packed >> 16u, u.out_h), u.roi_y_packed != 0u);
    let ox = rx0 + gid.x;
    let oy = ry0 + gid.y;
    if (ox >= rx1 || oy >= ry1) {
        return;
    }
    let idx = oy * u.out_w + ox;
    let s = out_scores[idx];
    if (s < 0.45) {
        return;
    }
    let slot = atomicAdd(&cand_counter, 1u);
    if (slot < arrayLength(&cand_out)) {
        cand_out[slot] = GpuRawCandidate(idx, 0u, s, out_t_rel_s[idx]);
    }
}
