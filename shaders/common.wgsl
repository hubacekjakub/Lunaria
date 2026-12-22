// Canonical shared constants, std430 structs, and Earth curvature math for Lunaria.
// Single source of truth consumed by both `crates/terrain-gpu-test` (via include_str!)
// and `web/` WebGPU compute runners (via Vite `?raw`).

const EARTH_RADIUS_MEAN_M: f32 = 6371000.0;
const DEFAULT_REFRACTION_K: f32 = 0.13;
const PI: f32 = 3.141592653589793;
const TAU: f32 = 6.283185307179586;

struct TrackSample {
    t_rel_s: f32,
    az_rad: f32,
    alt_rad: f32,
    semi_diam_rad: f32,
};

struct GridHeader {
    width: u32,
    height: u32,
    origin_e_m: f32,
    origin_n_m: f32,
    cell_size_m: f32,
    z_base_m: f32,
    z_scale_m: f32,
    mip_levels: u32,
};

// Matches `astro_core::coords::curvature_drop_m_f32`:
// Δz(d) = -(1 - k) * d^2 / (2 * R)
fn curvature_drop_m(distance_m: f32, k: f32) -> f32 {
    return -(1.0 - k) * distance_m * distance_m / (2.0 * EARTH_RADIUS_MEAN_M);
}
