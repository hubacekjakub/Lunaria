// Canonical shared constants, std430 structs, curvature math, and conservative
// non-POT max-mip pyramid traversal for Lunaria.
// Single source of truth consumed by both `crates/terrain-gpu-test` (via include_str!)
// and `web/` WebGPU compute runners (via Vite `?raw`).

const EARTH_RADIUS_MEAN_M: f32 = 6371000.0;
const DEFAULT_REFRACTION_K: f32 = 0.13;
const PI: f32 = 3.141592653589793;
const TAU: f32 = 6.283185307179586;
const NEG_INF: f32 = -3.4028234e+38;
const POS_INF: f32 = 3.4028234e+38;

const WALK_WATER: u32 = 0x01u;
const WALK_BUILDING: u32 = 0x02u;
const WALK_HIGHWAY_RAIL: u32 = 0x04u;
const WALK_ROAD_PATH: u32 = 0x08u;
const WALK_FOREST_DENSE: u32 = 0x10u;
const WALK_RESTRICTED: u32 = 0x20u;
const WALK_HARD_EXCLUDE: u32 = 0x27u; // WATER | BUILDING | HIGHWAY_RAIL | RESTRICTED

struct TrackSample {
    t_rel_s: f32,
    az_rad: f32,
    alt_rad: f32,
    semi_diam_rad: f32,
}

struct GridHeader {
    width: u32,
    height: u32,
    origin_e_m: f32,
    origin_n_m: f32,
    cell_size_m: f32,
    z_base_m: f32,
    z_scale_m: f32,
    mip_levels: u32,
}

struct MipLevelMeta {
    width: u32,
    height: u32,
    offset: u32,
    _pad: u32,
}

// Matches `astro_core::coords::curvature_drop_m_f32`:
// Δz(d) = -(1 - k) * d^2 / (2 * R)
fn curvature_drop_m(distance_m: f32, k: f32) -> f32 {
    return -(1.0 - k) * distance_m * distance_m / (2.0 * EARTH_RADIUS_MEAN_M);
}

fn apparent_slope(z: f32, z_obs: f32, distance_m: f32, refraction_k: f32) -> f32 {
    let d = max(distance_m, 0.01);
    return (z - z_obs + curvature_drop_m(d, refraction_k)) / d;
}

fn upper_bound_slope(z_max: f32, z_obs: f32, d_near: f32, d_far: f32, refraction_k: f32) -> f32 {
    let d0 = max(d_near, 0.01);
    let d1 = max(d_far, d0);
    let a = z_max - z_obs;
    let c = (1.0 - refraction_k) / (2.0 * EARTH_RADIUS_MEAN_M);
    var max_s = max(a / d0 - c * d0, a / d1 - c * d1);
    if (a < 0.0 && c > 0.0) {
        let d_crit = sqrt(-a / c);
        if (d_crit > d0 && d_crit < d1) {
            max_s = max(max_s, a / d_crit - c * d_crit);
        }
    }
    return max_s;
}

fn intersect_ray_aabb(
    ox: f32,
    oy: f32,
    dx: f32,
    dy: f32,
    min_x: f32,
    max_x: f32,
    min_y: f32,
    max_y: f32,
) -> vec2<f32> {
    var tmin_x: f32;
    var tmax_x: f32;
    if (abs(dx) <= 1e-9) {
        if (ox >= min_x && ox <= max_x) {
            tmin_x = NEG_INF;
            tmax_x = POS_INF;
        } else {
            tmin_x = POS_INF;
            tmax_x = NEG_INF;
        }
    } else {
        let inv = 1.0 / dx;
        let t1 = (min_x - ox) * inv;
        let t2 = (max_x - ox) * inv;
        tmin_x = min(t1, t2);
        tmax_x = max(t1, t2);
    }

    var tmin_y: f32;
    var tmax_y: f32;
    if (abs(dy) <= 1e-9) {
        if (oy >= min_y && oy <= max_y) {
            tmin_y = NEG_INF;
            tmax_y = POS_INF;
        } else {
            tmin_y = POS_INF;
            tmax_y = NEG_INF;
        }
    } else {
        let inv = 1.0 / dy;
        let t1 = (min_y - oy) * inv;
        let t2 = (max_y - oy) * inv;
        tmin_y = min(t1, t2);
        tmax_y = max(t1, t2);
    }

    return vec2<f32>(max(tmin_x, tmin_y), min(tmax_x, tmax_y));
}

fn ray_exit_t(
    ox: f32,
    oy: f32,
    dx: f32,
    dy: f32,
    inv_dx: f32,
    inv_dy: f32,
    x_par: bool,
    y_par: bool,
    min_x: f32,
    max_x: f32,
    min_y: f32,
    max_y: f32,
) -> f32 {
    var tx = POS_INF;
    if (!x_par) {
        tx = select((min_x - ox) * inv_dx, (max_x - ox) * inv_dx, dx > 0.0);
    }
    var ty = POS_INF;
    if (!y_par) {
        ty = select((min_y - oy) * inv_dy, (max_y - oy) * inv_dy, dy > 0.0);
    }
    return min(tx, ty);
}

fn angular_diff_rad(a: f32, b: f32) -> f32 {
    let raw = a - b;
    let wrapped = raw - floor(raw / TAU) * TAU;
    return select(wrapped, TAU - wrapped, wrapped > PI);
}

fn azimuth_true_north_cw(de: f32, dn: f32) -> f32 {
    let a = atan2(de, dn);
    return a - floor(a / TAU) * TAU;
}

// Moonlight iso-contour RGBA8 palette (cyan #38bdf8 -> lunar-silver #bae6fd -> pale gold #fef3c7).
fn moonlight_contour_rgba(score: f32, s_right: f32, s_up: f32) -> u32 {
    if (score < 0.25) {
        return 0u;
    }

    var r = 56.0;
    var g = 189.0;
    var b = 248.0;
    var a = 0.0;

    if (score >= 0.86) {
        r = 254.0; g = 243.0; b = 199.0; a = 0.48;
    } else if (score >= 0.68) {
        r = 186.0; g = 230.0; b = 253.0; a = 0.36;
    } else if (score >= 0.48) {
        r = 56.0;  g = 189.0; b = 248.0; a = 0.25;
    } else {
        r = 30.0;  g = 64.0;  b = 175.0; a = 0.14;
    }

    // Crisp luminous iso-contour edges at 0.50, 0.70, 0.90.
    let e50 = (score >= 0.50) != (s_right >= 0.50) || (score >= 0.50) != (s_up >= 0.50);
    let e70 = (score >= 0.70) != (s_right >= 0.70) || (score >= 0.70) != (s_up >= 0.70);
    let e90 = (score >= 0.90) != (s_right >= 0.90) || (score >= 0.90) != (s_up >= 0.90);

    if (e90) {
        r = 254.0; g = 249.0; b = 195.0; a = 0.98;
    } else if (e70) {
        r = 224.0; g = 242.0; b = 254.0; a = 0.95;
    } else if (e50) {
        r = 56.0;  g = 189.0; b = 248.0; a = 0.90;
    }

    let ri = u32(clamp(r, 0.0, 255.0));
    let gi = u32(clamp(g, 0.0, 255.0));
    let bi = u32(clamp(b, 0.0, 255.0));
    let ai = u32(clamp(a * 255.0, 0.0, 255.0));
    return ri | (gi << 8u) | (bi << 16u) | (ai << 24u);
}
