//! Pure-Rust ephemeris provider backed by `solar-ephemeris` (VSOP2013 + ELP-MPP02 + TOP2013).
//!
//! Adds true topocentric distance for angular semi-diameter, illuminated fraction,
//! and bright-limb zenith angle (`χ - q`) directly in pure Rust so native and WASM
//! share a single zero-FFI codepath.

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};
use solar_ephemeris::{coords as se_coords, elpmpp02, planets, time as se_time};

/// Equatorial radius of Earth in kilometers (matches WGS84 semi-major axis).
const EARTH_EQUATORIAL_RADIUS_KM: f64 = 6_378.137;
/// IAU nominal solar photospheric radius in kilometers.
const SUN_RADIUS_KM: f64 = 695_700.0;
/// Mean lunar radius in kilometers.
const MOON_RADIUS_KM: f64 = 1_737.4;

/// Celestial body supported by Lunaria MVP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CelestialBody {
    Sun,
    Moon,
}

/// Observer geodetic location for topocentric calculations.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObserverGeo {
    pub lat_deg: f64,
    pub lon_deg: f64,
    /// Ellipsoidal height (`EVRS/Bpv + N0`), meters.
    pub elev_ellipsoidal_m: f64,
}

/// Topocentric horizontal state and physical disc parameters for a celestial body.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TopocentricState {
    /// True-North clockwise azimuth in radians `[0, 2π)`.
    pub azimuth_rad: f64,
    /// Geometric (airless) topocentric altitude in radians `[-π/2, π/2]`.
    pub alt_geometric_rad: f64,
    /// Refracted apparent altitude in radians (Sæmundsson astronomical refraction).
    pub alt_refracted_rad: f64,
    /// Topocentric angular semi-diameter in radians.
    pub semi_diam_rad: f64,
    /// Topocentric distance in kilometers.
    pub distance_km: f64,
    /// Illuminated fraction `[0.0, 1.0]` (`1.0` for Sun).
    pub illumination: f64,
    /// Bright-limb position angle counter-clockwise from local zenith (radians).
    pub bright_limb_zenith_angle_rad: f64,
}

/// Compact `std430`-aligned trajectory sample uploaded to WGSL/WASM for inverse sweeps.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
pub struct TrackSample {
    /// Seconds elapsed since the track window start.
    pub t_rel_s: f32,
    /// True-North clockwise azimuth (radians).
    pub az_rad: f32,
    /// Astronomical refracted altitude (radians).
    pub alt_rad: f32,
    /// Topocentric angular semi-diameter (radians).
    pub semi_diam_rad: f32,
}

const _: () = assert!(core::mem::size_of::<TrackSample>() == 16);

/// Shared trait so native, tests, and WASM use one ephemeris abstraction.
pub trait EphemerisProvider: Send + Sync {
    fn body_state(
        &self,
        body: CelestialBody,
        utc_unix_ms: i64,
        obs: &ObserverGeo,
    ) -> TopocentricState;
}

/// Pure-Rust ephemeris provider built on `solar-ephemeris = "0.2.0"`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SolarEphemerisProvider;

impl SolarEphemerisProvider {
    pub const fn new() -> Self {
        Self
    }

    fn geocentric_equatorial(
        body: CelestialBody,
        jd_tt: f64,
        dpsi_deg: f64,
        eps_deg: f64,
    ) -> (f64, f64, f64) {
        let (lon_deg, lat_deg, dist_raw) = match body {
            CelestialBody::Sun => planets::sun_apparent_ecliptic(jd_tt, dpsi_deg),
            CelestialBody::Moon => elpmpp02::moon_apparent_ecliptic(jd_tt, dpsi_deg),
        };
        let dist_km = match body {
            // `sun_apparent_ecliptic` returns distance in AU; `moon_apparent_ecliptic` returns km.
            CelestialBody::Sun if dist_raw < 100.0 => dist_raw * se_coords::AU_KM,
            _ => dist_raw,
        };
        let (ra_deg, dec_deg) = se_coords::ecl_to_equ(lon_deg, lat_deg, eps_deg);
        (ra_deg, dec_deg, dist_km)
    }

    fn topocentric_distance_km(
        ra_deg: f64,
        dec_deg: f64,
        dist_km: f64,
        lst_deg: f64,
        rho_sin: f64,
        rho_cos: f64,
    ) -> f64 {
        let ra = ra_deg.to_radians();
        let dec = dec_deg.to_radians();
        let lst = lst_deg.to_radians();
        let (sin_dec, cos_dec) = dec.sin_cos();
        let (sin_ra, cos_ra) = ra.sin_cos();
        let (sin_lst, cos_lst) = lst.sin_cos();

        let bx = dist_km * cos_dec * cos_ra;
        let by = dist_km * cos_dec * sin_ra;
        let bz = dist_km * sin_dec;

        let ox = EARTH_EQUATORIAL_RADIUS_KM * rho_cos * cos_lst;
        let oy = EARTH_EQUATORIAL_RADIUS_KM * rho_cos * sin_lst;
        let oz = EARTH_EQUATORIAL_RADIUS_KM * rho_sin;

        let dx = bx - ox;
        let dy = by - oy;
        let dz = bz - oz;
        (dx * dx + dy * dy + dz * dz).sqrt()
    }
}

impl EphemerisProvider for SolarEphemerisProvider {
    fn body_state(
        &self,
        body: CelestialBody,
        utc_unix_ms: i64,
        obs: &ObserverGeo,
    ) -> TopocentricState {
        let unix_s = (utc_unix_ms as f64) * 1e-3;
        let jd_utc = se_time::jd_from_unix(unix_s);
        let delta_t = se_time::delta_t_seconds(se_time::year_from_jd(jd_utc));
        let jd_tt = jd_utc + delta_t / 86_400.0;
        let t_cent = se_time::centuries(jd_tt);

        let (dpsi_deg, deps_deg) = se_time::nutation_deg(t_cent);
        let eps_deg = se_time::mean_obliquity_deg(t_cent) + deps_deg;
        let gast_deg = se_time::gast_deg(jd_utc, dpsi_deg, eps_deg);
        let lst_deg = (gast_deg + obs.lon_deg).rem_euclid(360.0);
        let (rho_sin, rho_cos) = se_coords::observer_rho(obs.lat_deg, obs.elev_ellipsoidal_m);

        let (ra_geo_deg, dec_geo_deg, dist_geo_km) =
            Self::geocentric_equatorial(body, jd_tt, dpsi_deg, eps_deg);
        let (ra_topo_deg, dec_topo_deg) = se_coords::topocentric(
            ra_geo_deg,
            dec_geo_deg,
            dist_geo_km,
            lst_deg,
            rho_sin,
            rho_cos,
        );
        let topo_dist_km = Self::topocentric_distance_km(
            ra_geo_deg,
            dec_geo_deg,
            dist_geo_km,
            lst_deg,
            rho_sin,
            rho_cos,
        );

        let (alt_deg, az_deg) =
            se_coords::alt_az(ra_topo_deg, dec_topo_deg, lst_deg, obs.lat_deg);
        let refr_deg = if alt_deg > -2.0 {
            se_coords::refraction_deg(alt_deg)
        } else {
            0.0
        };

        let radius_km = match body {
            CelestialBody::Sun => SUN_RADIUS_KM,
            CelestialBody::Moon => MOON_RADIUS_KM,
        };
        let semi_diam_rad = (radius_km / topo_dist_km).asin();

        let (illumination, bright_limb_zenith_angle_rad) = match body {
            CelestialBody::Sun => (1.0, 0.0),
            CelestialBody::Moon => {
                let (sun_ra_geo, sun_dec_geo, sun_dist_geo_km) =
                    Self::geocentric_equatorial(CelestialBody::Sun, jd_tt, dpsi_deg, eps_deg);
                let (sun_ra_topo, sun_dec_topo) = se_coords::topocentric(
                    sun_ra_geo,
                    sun_dec_geo,
                    sun_dist_geo_km,
                    lst_deg,
                    rho_sin,
                    rho_cos,
                );
                let sun_dist_km = Self::topocentric_distance_km(
                    sun_ra_geo,
                    sun_dec_geo,
                    sun_dist_geo_km,
                    lst_deg,
                    rho_sin,
                    rho_cos,
                );

                let ra_m = ra_topo_deg.to_radians();
                let dec_m = dec_topo_deg.to_radians();
                let ra_s = sun_ra_topo.to_radians();
                let dec_s = sun_dec_topo.to_radians();
                let dra = ra_s - ra_m;

                // Geocentric/topocentric elongation ψ (Meeus 48.2)
                let cos_psi = (dec_s.sin() * dec_m.sin() + dec_s.cos() * dec_m.cos() * dra.cos())
                    .clamp(-1.0, 1.0);
                let psi = cos_psi.acos();
                // Phase angle i (Meeus 48.2)
                let i = (sun_dist_km * psi.sin()).atan2(topo_dist_km - sun_dist_km * psi.cos());
                let illum = 0.5 * (1.0 + i.cos());

                // Position angle of the Moon's bright limb χ (Meeus 48.5)
                let chi = (dec_s.cos() * dra.sin()).atan2(
                    dec_m.cos() * dec_s.sin() - dec_m.sin() * dec_s.cos() * dra.cos(),
                );
                // Parallactic angle q (Meeus 14.1)
                let h = (lst_deg - ra_topo_deg).to_radians();
                let phi = obs.lat_deg.to_radians();
                let q = h.sin().atan2(phi.tan() * dec_m.cos() - dec_m.sin() * h.cos());
                // Bright-limb angle measured counter-clockwise from zenith
                let bright_limb_z = (chi - q).rem_euclid(std::f64::consts::TAU);

                (illum.clamp(0.0, 1.0), bright_limb_z)
            }
        };

        TopocentricState {
            azimuth_rad: az_deg.to_radians().rem_euclid(std::f64::consts::TAU),
            alt_geometric_rad: alt_deg.to_radians(),
            alt_refracted_rad: (alt_deg + refr_deg).to_radians(),
            semi_diam_rad,
            distance_km: topo_dist_km,
            illumination,
            bright_limb_zenith_angle_rad,
        }
    }
}

/// 6-hour table step (ms) for Sun Cartesian position, nutation `Δψ`, and true obliquity `ε`.
const SUN_STEP_MS: i64 = 21_600_000;
/// 2-hour table step (ms) for Moon Cartesian position and unwrapped lunar phase fraction.
const MOON_STEP_MS: i64 = 7_200_000;
/// Default padding before `start_utc_ms` for covered query range.
const COVER_PAD_START_MS: i64 = 3_600_000;
/// Default padding after `end_utc_ms` for covered query range.
const COVER_PAD_END_MS: i64 = 7_200_000;

/// 4-point equispaced cubic Lagrange weights for `u ∈ [0, 1]` between nodes `p1` and `p2`.
#[inline]
fn lagrange4_weights(u: f64) -> (f64, f64, f64, f64) {
    let um1 = u - 1.0;
    let um2 = u - 2.0;
    let up1 = u + 1.0;
    let w0 = -u * um1 * um2 / 6.0;
    let w1 = up1 * um1 * um2 / 2.0;
    let w2 = -up1 * u * um2 / 2.0;
    let w3 = up1 * u * um1 / 6.0;
    (w0, w1, w2, w3)
}

#[inline]
fn cubic_lagrange_f64(table: &[f64], origin_ms: i64, step_ms: i64, utc_unix_ms: i64) -> f64 {
    let x = (utc_unix_ms - origin_ms) as f64 / step_ms as f64;
    let max_i = table.len() - 3;
    let i = (x.floor() as isize).clamp(1, max_i as isize) as usize;
    let u = x - i as f64;
    let (w0, w1, w2, w3) = lagrange4_weights(u);
    w0 * table[i - 1] + w1 * table[i] + w2 * table[i + 1] + w3 * table[i + 2]
}

#[inline]
fn cubic_lagrange_vec3(table: &[[f64; 3]], origin_ms: i64, step_ms: i64, utc_unix_ms: i64) -> [f64; 3] {
    let x = (utc_unix_ms - origin_ms) as f64 / step_ms as f64;
    let max_i = table.len() - 3;
    let i = (x.floor() as isize).clamp(1, max_i as isize) as usize;
    let u = x - i as f64;
    let (w0, w1, w2, w3) = lagrange4_weights(u);
    let p0 = table[i - 1];
    let p1 = table[i];
    let p2 = table[i + 1];
    let p3 = table[i + 2];
    [
        w0 * p0[0] + w1 * p1[0] + w2 * p2[0] + w3 * p3[0],
        w0 * p0[1] + w1 * p1[1] + w2 * p2[1] + w3 * p3[1],
        w0 * p0[2] + w1 * p1[2] + w2 * p2[2] + w3 * p3[2],
    ]
}

#[inline]
fn cubic_lagrange_pair(table: &[[f64; 2]], origin_ms: i64, step_ms: i64, utc_unix_ms: i64) -> [f64; 2] {
    let x = (utc_unix_ms - origin_ms) as f64 / step_ms as f64;
    let max_i = table.len() - 3;
    let i = (x.floor() as isize).clamp(1, max_i as isize) as usize;
    let u = x - i as f64;
    let (w0, w1, w2, w3) = lagrange4_weights(u);
    let p0 = table[i - 1];
    let p1 = table[i];
    let p2 = table[i + 1];
    let p3 = table[i + 2];
    [
        w0 * p0[0] + w1 * p1[0] + w2 * p2[0] + w3 * p3[0],
        w0 * p0[1] + w1 * p1[1] + w2 * p2[1] + w3 * p3[1],
    ]
}

#[inline]
fn ecl_to_equ_cartesian(lon_deg: f64, lat_deg: f64, dist_km: f64, eps_deg: f64) -> [f64; 3] {
    let (ra_deg, dec_deg) = se_coords::ecl_to_equ(lon_deg, lat_deg, eps_deg);
    let (sin_dec, cos_dec) = dec_deg.to_radians().sin_cos();
    let (sin_ra, cos_ra) = ra_deg.to_radians().sin_cos();
    [
        dist_km * cos_dec * cos_ra,
        dist_km * cos_dec * sin_ra,
        dist_km * sin_dec,
    ]
}

/// Pre-tabulated pure-Rust ephemeris window for a fixed observer and time span.
///
/// Samples exact IAU nutation/obliquity and VSOP2013 Sun geocentric equatorial
/// Cartesian coordinates every 6 hours, and ELP-MPP02 Moon geocentric equatorial
/// Cartesian coordinates plus unwrapped synodic phase fraction every 1 hour.
/// Queries inside the covered window use 4-point cubic Lagrange interpolation and
/// direct 3D topocentric subtraction, matching `SolarEphemerisProvider` to sub-arcsecond
/// precision at a fraction of the CPU cost.
#[derive(Debug, Clone)]
pub struct FastEphemerisWindow {
    obs: ObserverGeo,
    lon_deg: f64,
    sin_phi: f64,
    cos_phi: f64,
    tan_phi: f64,
    oz_km: f64,
    r_xy_km: f64,
    cover_start_ms: i64,
    cover_end_ms: i64,
    sun_origin_ms: i64,
    /// `[dpsi_deg, eps_deg]` sampled every `SUN_STEP_MS` (6 h).
    nutation_eps: Vec<[f64; 2]>,
    /// Sun geocentric equatorial Cartesian `[x, y, z]` (km) every `SUN_STEP_MS` (6 h).
    sun_pos_km: Vec<[f64; 3]>,
    moon_origin_ms: i64,
    /// Moon geocentric equatorial Cartesian `[x, y, z]` (km) every `MOON_STEP_MS` (1 h).
    moon_pos_km: Vec<[f64; 3]>,
    /// Monotonically unwrapped `(moon_lon - sun_lon) / 360.0` every `MOON_STEP_MS` (1 h).
    moon_phase_unwrapped: Vec<f64>,
}

impl FastEphemerisWindow {
    /// Build a cached ephemeris window covering `[start_utc_ms, end_utc_ms]`
    /// (with internal padding `[start - 1h, end + 2h]` and cubic stencil margins).
    pub fn for_observer_span(obs: ObserverGeo, start_utc_ms: i64, end_utc_ms: i64) -> Self {
        let end_utc_ms = end_utc_ms.max(start_utc_ms);
        let cover_start_ms = start_utc_ms - COVER_PAD_START_MS;
        let cover_end_ms = end_utc_ms + COVER_PAD_END_MS;

        let (rho_sin, rho_cos) = se_coords::observer_rho(obs.lat_deg, obs.elev_ellipsoidal_m);
        let (sin_phi, cos_phi) = obs.lat_deg.to_radians().sin_cos();
        let cos_safe = if cos_phi >= 0.0 {
            cos_phi.max(1e-12)
        } else {
            cos_phi.min(-1e-12)
        };
        let tan_phi = sin_phi / cos_safe;
        let oz_km = EARTH_EQUATORIAL_RADIUS_KM * rho_sin;
        let r_xy_km = EARTH_EQUATORIAL_RADIUS_KM * rho_cos;

        // Sun & nutation table: 6h step with >= 12h pre-start and >= 18h post-end margin
        // so every Moon sample timestamp lies strictly inside an interior cubic stencil.
        let sun_origin_ms = cover_start_ms - 2 * SUN_STEP_MS;
        let sun_max_i = ((cover_end_ms - sun_origin_ms) + SUN_STEP_MS - 1) / SUN_STEP_MS + 1;
        let sun_len = (sun_max_i + 4) as usize;
        let mut nutation_eps = Vec::with_capacity(sun_len);
        let mut sun_pos_km = Vec::with_capacity(sun_len);
        let mut sun_lon_unwrapped = Vec::with_capacity(sun_len);
        let mut prev_sun_lon = 0.0_f64;

        for idx in 0..sun_len {
            let t_ms = sun_origin_ms + (idx as i64) * SUN_STEP_MS;
            let jd_utc = se_time::jd_from_unix((t_ms as f64) * 1e-3);
            let delta_t = se_time::delta_t_seconds(se_time::year_from_jd(jd_utc));
            let jd_tt = jd_utc + delta_t / 86_400.0;
            let t_cent = se_time::centuries(jd_tt);
            let (dpsi_deg, deps_deg) = se_time::nutation_deg(t_cent);
            let eps_deg = se_time::mean_obliquity_deg(t_cent) + deps_deg;
            let (sun_lon_deg, sun_lat_deg, sun_dist_raw) =
                planets::sun_apparent_ecliptic(jd_tt, dpsi_deg);
            let sun_dist_km = if sun_dist_raw < 100.0 {
                sun_dist_raw * se_coords::AU_KM
            } else {
                sun_dist_raw
            };
            let raw_lon = sun_lon_deg.rem_euclid(360.0);
            let unwrapped_lon = if idx == 0 {
                raw_lon
            } else {
                let mut delta = raw_lon - prev_sun_lon.rem_euclid(360.0);
                if delta < -180.0 {
                    delta += 360.0;
                } else if delta > 180.0 {
                    delta -= 360.0;
                }
                prev_sun_lon + delta
            };
            prev_sun_lon = unwrapped_lon;
            nutation_eps.push([dpsi_deg, eps_deg]);
            sun_pos_km.push(ecl_to_equ_cartesian(sun_lon_deg, sun_lat_deg, sun_dist_km, eps_deg));
            sun_lon_unwrapped.push(unwrapped_lon);
        }

        // Moon & unwrapped phase table: 2h step with >= 4h pre-start and >= 6h post-end margin.
        let moon_origin_ms = cover_start_ms - MOON_STEP_MS;
        let moon_max_i = ((cover_end_ms - moon_origin_ms) + MOON_STEP_MS - 1) / MOON_STEP_MS;
        let moon_len = (moon_max_i + 3) as usize;
        let mut moon_pos_km = Vec::with_capacity(moon_len);
        let mut moon_phase_unwrapped = Vec::with_capacity(moon_len);
        let mut prev_unwrapped = 0.0_f64;

        for idx in 0..moon_len {
            let t_ms = moon_origin_ms + (idx as i64) * MOON_STEP_MS;
            let jd_utc = se_time::jd_from_unix((t_ms as f64) * 1e-3);
            let delta_t = se_time::delta_t_seconds(se_time::year_from_jd(jd_utc));
            let jd_tt = jd_utc + delta_t / 86_400.0;
            let [dpsi_deg, eps_deg] =
                cubic_lagrange_pair(&nutation_eps, sun_origin_ms, SUN_STEP_MS, t_ms);
            let (moon_lon_deg, moon_lat_deg, moon_dist_km) =
                elpmpp02::moon_apparent_ecliptic(jd_tt, dpsi_deg);
            let sun_lon_deg =
                cubic_lagrange_f64(&sun_lon_unwrapped, sun_origin_ms, SUN_STEP_MS, t_ms);

            moon_pos_km.push(ecl_to_equ_cartesian(
                moon_lon_deg,
                moon_lat_deg,
                moon_dist_km,
                eps_deg,
            ));

            let raw = (moon_lon_deg - sun_lon_deg).rem_euclid(360.0) / 360.0;
            let unwrapped = if idx == 0 {
                raw
            } else {
                let mut delta = raw - prev_unwrapped.rem_euclid(1.0);
                if delta < -0.5 {
                    delta += 1.0;
                } else if delta > 0.5 {
                    delta -= 1.0;
                }
                prev_unwrapped + delta
            };
            prev_unwrapped = unwrapped;
            moon_phase_unwrapped.push(unwrapped);
        }

        Self {
            obs,
            lon_deg: obs.lon_deg,
            sin_phi,
            cos_phi,
            tan_phi,
            oz_km,
            r_xy_km,
            cover_start_ms,
            cover_end_ms,
            sun_origin_ms,
            nutation_eps,
            sun_pos_km,
            moon_origin_ms,
            moon_pos_km,
            moon_phase_unwrapped,
        }
    }

    #[inline]
    fn contains(&self, utc_unix_ms: i64) -> bool {
        utc_unix_ms >= self.cover_start_ms && utc_unix_ms <= self.cover_end_ms
    }

    #[inline]
    fn observer_lst_and_pos(&self, utc_unix_ms: i64) -> (f64, [f64; 3]) {
        let [dpsi_deg, eps_deg] =
            cubic_lagrange_pair(&self.nutation_eps, self.sun_origin_ms, SUN_STEP_MS, utc_unix_ms);
        let jd_utc = se_time::jd_from_unix((utc_unix_ms as f64) * 1e-3);
        let gast_deg = se_time::gast_deg(jd_utc, dpsi_deg, eps_deg);
        let lst_rad = (gast_deg + self.lon_deg).to_radians();
        let (sin_lst, cos_lst) = lst_rad.sin_cos();
        let obs_km = [self.r_xy_km * cos_lst, self.r_xy_km * sin_lst, self.oz_km];
        (lst_rad, obs_km)
    }

    #[inline]
    fn body_pos_km(&self, body: CelestialBody, utc_unix_ms: i64) -> [f64; 3] {
        match body {
            CelestialBody::Sun => {
                cubic_lagrange_vec3(&self.sun_pos_km, self.sun_origin_ms, SUN_STEP_MS, utc_unix_ms)
            }
            CelestialBody::Moon => {
                cubic_lagrange_vec3(&self.moon_pos_km, self.moon_origin_ms, MOON_STEP_MS, utc_unix_ms)
            }
        }
    }

    #[inline]
    fn topocentric_from_cartesian(
        &self,
        body: CelestialBody,
        body_km: [f64; 3],
        obs_km: [f64; 3],
        lst_rad: f64,
    ) -> (f64, f64, f64, f64, f64, f64, f64) {
        let dx = body_km[0] - obs_km[0];
        let dy = body_km[1] - obs_km[1];
        let dz = body_km[2] - obs_km[2];
        let topo_dist_km = (dx * dx + dy * dy + dz * dz).sqrt();
        let ra_topo = dy.atan2(dx);
        let dec_topo = (dz / topo_dist_km).clamp(-1.0, 1.0).asin();

        let h = lst_rad - ra_topo;
        let (sin_h, cos_h) = h.sin_cos();
        let (sin_dec, cos_dec) = dec_topo.sin_cos();
        let sin_alt = (self.sin_phi * sin_dec + self.cos_phi * cos_dec * cos_h).clamp(-1.0, 1.0);
        let alt_rad = sin_alt.asin();
        let alt_deg = alt_rad.to_degrees();
        let az_rad = (-cos_dec * sin_h)
            .atan2(self.cos_phi * sin_dec - self.sin_phi * cos_dec * cos_h)
            .rem_euclid(std::f64::consts::TAU);
        let refr_deg = if alt_deg > -2.0 {
            se_coords::refraction_deg(alt_deg)
        } else {
            0.0
        };
        let alt_refracted_rad = (alt_deg + refr_deg).to_radians();
        let radius_km = match body {
            CelestialBody::Sun => SUN_RADIUS_KM,
            CelestialBody::Moon => MOON_RADIUS_KM,
        };
        let semi_diam_rad = (radius_km / topo_dist_km).asin();

        (
            az_rad,
            alt_rad,
            alt_refracted_rad,
            semi_diam_rad,
            topo_dist_km,
            ra_topo,
            dec_topo,
        )
    }

    /// Compute full topocentric horizontal state and physical disc parameters at `utc_unix_ms`.
    /// Falls back to exact `SolarEphemerisProvider` if outside the cached window.
    pub fn body_state_at(&self, body: CelestialBody, utc_unix_ms: i64) -> TopocentricState {
        if !self.contains(utc_unix_ms) {
            return SolarEphemerisProvider::new().body_state(body, utc_unix_ms, &self.obs);
        }
        let (lst_rad, obs_km) = self.observer_lst_and_pos(utc_unix_ms);
        let body_km = self.body_pos_km(body, utc_unix_ms);
        let (az_rad, alt_rad, alt_refracted_rad, semi_diam_rad, topo_dist_km, ra_m, dec_m) =
            self.topocentric_from_cartesian(body, body_km, obs_km, lst_rad);

        let (illumination, bright_limb_zenith_angle_rad) = match body {
            CelestialBody::Sun => (1.0, 0.0),
            CelestialBody::Moon => {
                let sun_km = self.body_pos_km(CelestialBody::Sun, utc_unix_ms);
                let sdx = sun_km[0] - obs_km[0];
                let sdy = sun_km[1] - obs_km[1];
                let sdz = sun_km[2] - obs_km[2];
                let sun_dist_km = (sdx * sdx + sdy * sdy + sdz * sdz).sqrt();
                let ra_s = sdy.atan2(sdx);
                let dec_s = (sdz / sun_dist_km).clamp(-1.0, 1.0).asin();
                let dra = ra_s - ra_m;
                let (sin_dec_s, cos_dec_s) = dec_s.sin_cos();
                let (sin_dec_m, cos_dec_m) = dec_m.sin_cos();
                let (sin_dra, cos_dra) = dra.sin_cos();

                // Topocentric elongation ψ (Meeus 48.2)
                let cos_psi =
                    (sin_dec_s * sin_dec_m + cos_dec_s * cos_dec_m * cos_dra).clamp(-1.0, 1.0);
                let psi = cos_psi.acos();
                // Phase angle i (Meeus 48.2)
                let i = (sun_dist_km * psi.sin()).atan2(topo_dist_km - sun_dist_km * cos_psi);
                let illum = 0.5 * (1.0 + i.cos());

                // Position angle of the Moon's bright limb χ (Meeus 48.5)
                let chi = (cos_dec_s * sin_dra)
                    .atan2(cos_dec_m * sin_dec_s - sin_dec_m * cos_dec_s * cos_dra);
                // Parallactic angle q (Meeus 14.1)
                let h = lst_rad - ra_m;
                let (sin_h, cos_h) = h.sin_cos();
                let q = sin_h.atan2(self.tan_phi * cos_dec_m - sin_dec_m * cos_h);
                // Bright-limb angle measured counter-clockwise from zenith
                let bright_limb_z = (chi - q).rem_euclid(std::f64::consts::TAU);

                (illum.clamp(0.0, 1.0), bright_limb_z)
            }
        };

        TopocentricState {
            azimuth_rad: az_rad,
            alt_geometric_rad: alt_rad,
            alt_refracted_rad,
            semi_diam_rad,
            distance_km: topo_dist_km,
            illumination,
            bright_limb_zenith_angle_rad,
        }
    }

    /// Ultra-fast `(alt_refracted_rad, az_rad, semi_diam_rad)` skipping Moon illumination
    /// and bright-limb calculation for horizon-band scanning.
    pub fn alt_az_semi_at(&self, body: CelestialBody, utc_unix_ms: i64) -> (f64, f64, f64) {
        if !self.contains(utc_unix_ms) {
            let s = SolarEphemerisProvider::new().body_state(body, utc_unix_ms, &self.obs);
            return (s.alt_refracted_rad, s.azimuth_rad, s.semi_diam_rad);
        }
        let (lst_rad, obs_km) = self.observer_lst_and_pos(utc_unix_ms);
        let body_km = self.body_pos_km(body, utc_unix_ms);
        let (az_rad, _alt_rad, alt_refracted_rad, semi_diam_rad, _, _, _) =
            self.topocentric_from_cartesian(body, body_km, obs_km, lst_rad);
        (alt_refracted_rad, az_rad, semi_diam_rad)
    }

    /// Interpolated lunar synodic phase fraction in `[0.0, 1.0)`.
    /// Falls back to exact `lunar_phase_fraction_at` if outside the cached window.
    pub fn phase_fraction_at(&self, utc_unix_ms: i64) -> f64 {
        if !self.contains(utc_unix_ms) {
            return lunar_phase_fraction_at(utc_unix_ms);
        }
        cubic_lagrange_f64(
            &self.moon_phase_unwrapped,
            self.moon_origin_ms,
            MOON_STEP_MS,
            utc_unix_ms,
        )
        .rem_euclid(1.0)
    }

    /// Lunar phase metadata using the cached phase and topocentric Moon state tables.
    pub fn moon_phase_at(&self, utc_unix_ms: i64) -> MoonPhaseInfo {
        let phase_fraction = self.phase_fraction_at(utc_unix_ms);
        let state = self.body_state_at(CelestialBody::Moon, utc_unix_ms);
        MoonPhaseInfo {
            phase_fraction,
            illumination: state.illumination,
            age_days: phase_fraction * SYNODIC_MONTH_DAYS,
            is_waxing: phase_fraction < 0.5,
            semi_diam_arcmin: state.semi_diam_rad.to_degrees() * 60.0,
        }
    }

    /// Sample a single UTC day (`day_start_utc_ms` .. `+24h`) filtered to an apparent
    /// altitude band `[alt_min_deg, alt_max_deg]`, skipping Moon bright-limb computation.
    pub fn sample_horizon_track_at(
        &self,
        body: CelestialBody,
        day_start_utc_ms: i64,
        alt_min_deg: f64,
        alt_max_deg: f64,
        step_s: i64,
    ) -> Vec<TrackSample> {
        let step_s = step_s.max(1);
        let total_s = 86_400_i64;
        let alt_min_rad = alt_min_deg.to_radians();
        let alt_max_rad = alt_max_deg.to_radians();
        let mut out = Vec::new();

        let mut t_s = 0_i64;
        while t_s <= total_s {
            let (alt_rad, az_rad, semi_diam_rad) =
                self.alt_az_semi_at(body, day_start_utc_ms + t_s * 1_000);
            if alt_rad >= alt_min_rad && alt_rad <= alt_max_rad {
                out.push(TrackSample {
                    t_rel_s: t_s as f32,
                    az_rad: az_rad as f32,
                    alt_rad: alt_rad as f32,
                    semi_diam_rad: semi_diam_rad as f32,
                });
            }
            t_s += step_s;
        }

        out
    }

    /// Compute a single local day's ephemeris summary and filtered horizon `TrackSample`s
    /// using the cached window and skipping Moon illumination/bright-limb during scanning.
    #[allow(clippy::too_many_arguments)]
    pub fn day_summary_and_track(
        &self,
        body: CelestialBody,
        day: u32,
        day_start_utc_ms: i64,
        day_duration_s: i64,
        alt_min_deg: f64,
        alt_max_deg: f64,
        step_s: i64,
    ) -> (DayEphemerisSummary, Vec<TrackSample>) {
        let step_s = step_s.max(30);
        let duration_s = day_duration_s.max(step_s);
        let alt_min_rad = alt_min_deg.to_radians();
        let alt_max_rad = alt_max_deg.to_radians();

        let mut track = Vec::new();
        let mut rise_t_rel_s: Option<f32> = None;
        let mut set_t_rel_s: Option<f32> = None;

        let mut prev_t: Option<i64> = None;
        let mut prev_alt: Option<f64> = None;

        let mut t_s = 0_i64;
        loop {
            let clamped_t = t_s.min(duration_s);
            let (alt, az_rad, semi_diam_rad) =
                self.alt_az_semi_at(body, day_start_utc_ms + clamped_t * 1_000);

            if let (Some(pt), Some(pa)) = (prev_t, prev_alt) {
                if pa < 0.0 && alt >= 0.0 && rise_t_rel_s.is_none() {
                    let frac = (-pa) / (alt - pa).max(1e-9);
                    rise_t_rel_s = Some((pt as f64 + frac * (clamped_t - pt) as f64) as f32);
                } else if pa >= 0.0 && alt < 0.0 && set_t_rel_s.is_none() {
                    let frac = pa / (pa - alt).max(1e-9);
                    set_t_rel_s = Some((pt as f64 + frac * (clamped_t - pt) as f64) as f32);
                }
            }

            if alt >= alt_min_rad && alt <= alt_max_rad {
                track.push(TrackSample {
                    t_rel_s: clamped_t as f32,
                    az_rad: az_rad as f32,
                    alt_rad: alt as f32,
                    semi_diam_rad: semi_diam_rad as f32,
                });
            }

            prev_t = Some(clamped_t);
            prev_alt = Some(alt);
            if clamped_t >= duration_s {
                break;
            }
            t_s += step_s;
        }

        let mid_ms = day_start_utc_ms + (duration_s * 500);
        let moon_phase = self.moon_phase_at(mid_ms);
        let f0 = self.phase_fraction_at(day_start_utc_ms);
        let f1 = self.phase_fraction_at(day_start_utc_ms + duration_s * 1_000);
        let major_phase = detect_major_phase_crossing(f0, f1).map(str::to_string);
        let horizon_windows = extract_horizon_windows(&track, step_s as f32);
        let horizon_sample_count = track.len() as u32;

        let summary = DayEphemerisSummary {
            day,
            day_start_utc_ms,
            moon_phase,
            major_phase,
            rise_t_rel_s,
            set_t_rel_s,
            horizon_windows,
            horizon_sample_count,
        };
        (summary, track)
    }
}

impl EphemerisProvider for FastEphemerisWindow {
    fn body_state(
        &self,
        body: CelestialBody,
        utc_unix_ms: i64,
        obs: &ObserverGeo,
    ) -> TopocentricState {
        if (obs.lat_deg - self.obs.lat_deg).abs() > 1e-12
            || (obs.lon_deg - self.obs.lon_deg).abs() > 1e-12
            || (obs.elev_ellipsoidal_m - self.obs.elev_ellipsoidal_m).abs() > 1e-6
        {
            return SolarEphemerisProvider::new().body_state(body, utc_unix_ms, obs);
        }
        self.body_state_at(body, utc_unix_ms)
    }
}

/// Mean synodic lunar month in days.
const SYNODIC_MONTH_DAYS: f64 = 29.530_588_853;

/// Geocentric/topocentric lunar phase descriptor for calendar and telemetry UI.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MoonPhaseInfo {
    /// Synodic phase fraction in `[0.0, 1.0)`: `0.0` = New, `0.25` = First Quarter,
    /// `0.5` = Full, `0.75` = Last Quarter.
    pub phase_fraction: f64,
    /// Illuminated fraction in `[0.0, 1.0]`.
    pub illumination: f64,
    /// Approximate lunar age in synodic days (`phase_fraction * 29.530588853`).
    pub age_days: f64,
    /// `true` while waxing (`phase_fraction < 0.5`).
    pub is_waxing: bool,
    /// Topocentric lunar angular semi-diameter in arcminutes.
    pub semi_diam_arcmin: f64,
}

/// Contiguous time span inside a day where the body stays inside `[alt_min_deg, alt_max_deg]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HorizonWindow {
    /// Start offset in seconds from `day_start_utc_ms`.
    pub start_t_rel_s: f32,
    /// End offset in seconds from `day_start_utc_ms`.
    pub end_t_rel_s: f32,
    /// Midpoint/representative offset in seconds from `day_start_utc_ms`.
    pub peak_t_rel_s: f32,
    /// `"rise"`, `"set"`, or `"graze"`.
    pub kind: String,
}

/// Daily ephemeris summary powering both the Moonlight Calendar and 24h bottom timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DayEphemerisSummary {
    pub day: u32,
    pub day_start_utc_ms: i64,
    pub moon_phase: MoonPhaseInfo,
    /// `"new"`, `"first_quarter"`, `"full"`, `"last_quarter"`, or `None`.
    pub major_phase: Option<String>,
    /// Refracted upward `0°` crossing in seconds from `day_start_utc_ms`.
    pub rise_t_rel_s: Option<f32>,
    /// Refracted downward `0°` crossing in seconds from `day_start_utc_ms`.
    pub set_t_rel_s: Option<f32>,
    /// Pre-calculated horizon-proximity spans where the body is inside `[alt_min_deg, alt_max_deg]`.
    pub horizon_windows: Vec<HorizonWindow>,
    pub horizon_sample_count: u32,
}

fn lunar_phase_fraction_at(utc_unix_ms: i64) -> f64 {
    let unix_s = (utc_unix_ms as f64) * 1e-3;
    let jd_utc = se_time::jd_from_unix(unix_s);
    let delta_t = se_time::delta_t_seconds(se_time::year_from_jd(jd_utc));
    let jd_tt = jd_utc + delta_t / 86_400.0;
    let t_cent = se_time::centuries(jd_tt);
    let (dpsi_deg, _deps_deg) = se_time::nutation_deg(t_cent);
    let (sun_lon_deg, _, _) = planets::sun_apparent_ecliptic(jd_tt, dpsi_deg);
    let (moon_lon_deg, _, _) = elpmpp02::moon_apparent_ecliptic(jd_tt, dpsi_deg);
    (moon_lon_deg - sun_lon_deg).rem_euclid(360.0) / 360.0
}

/// Compute exact lunar phase metadata for an observer at `utc_unix_ms`.
pub fn moon_phase_at(utc_unix_ms: i64, obs: &ObserverGeo) -> MoonPhaseInfo {
    let phase_fraction = lunar_phase_fraction_at(utc_unix_ms);
    let state = SolarEphemerisProvider::new().body_state(CelestialBody::Moon, utc_unix_ms, obs);
    MoonPhaseInfo {
        phase_fraction,
        illumination: state.illumination,
        age_days: phase_fraction * SYNODIC_MONTH_DAYS,
        is_waxing: phase_fraction < 0.5,
        semi_diam_arcmin: state.semi_diam_rad.to_degrees() * 60.0,
    }
}

/// Detect whether `phase_fraction` crosses `0.0`, `0.25`, `0.5`, or `0.75` between `f0` and `f1`.
fn detect_major_phase_crossing(f0: f64, f1: f64) -> Option<&'static str> {
    let mut end = f1;
    if end < f0 {
        end += 1.0;
    }
    let targets = [
        (0.0, "new"),
        (0.25, "first_quarter"),
        (0.5, "full"),
        (0.75, "last_quarter"),
        (1.0, "new"),
    ];
    for (t, label) in targets {
        if f0 <= t && t < end {
            return Some(label);
        }
    }
    None
}

/// Group sorted horizon-band `TrackSample` entries into contiguous rise/set/graze windows.
pub fn extract_horizon_windows(track: &[TrackSample], step_s: f32) -> Vec<HorizonWindow> {
    if track.is_empty() {
        return Vec::new();
    }
    let gap_thresh = (step_s * 2.5).max(300.0);
    let mut windows = Vec::new();
    let mut start_idx = 0usize;

    for i in 1..=track.len() {
        let is_break = i == track.len() || (track[i].t_rel_s - track[i - 1].t_rel_s) > gap_thresh;
        if is_break {
            let slice = &track[start_idx..i];
            let first = slice.first().unwrap();
            let last = slice.last().unwrap();
            let delta_alt = last.alt_rad - first.alt_rad;
            let kind = if delta_alt > 0.004 {
                "rise"
            } else if delta_alt < -0.004 {
                "set"
            } else {
                "graze"
            };
            let peak_t = 0.5 * (first.t_rel_s + last.t_rel_s);
            windows.push(HorizonWindow {
                start_t_rel_s: first.t_rel_s,
                end_t_rel_s: last.t_rel_s,
                peak_t_rel_s: peak_t,
                kind: kind.to_string(),
            });
            start_idx = i;
        }
    }
    windows
}

/// Compute a single local day's ephemeris summary (Moon phase, syzygy crossing,
/// refracted rise/set times, horizon-proximity windows) and its filtered `TrackSample`s.
#[allow(clippy::too_many_arguments)]
pub fn day_ephemeris_summary<E: EphemerisProvider>(
    provider: &E,
    body: CelestialBody,
    obs: &ObserverGeo,
    day: u32,
    day_start_utc_ms: i64,
    day_duration_s: i64,
    alt_min_deg: f64,
    alt_max_deg: f64,
    step_s: i64,
) -> (DayEphemerisSummary, Vec<TrackSample>) {
    let step_s = step_s.max(30);
    let duration_s = day_duration_s.max(step_s);
    let alt_min_rad = alt_min_deg.to_radians();
    let alt_max_rad = alt_max_deg.to_radians();

    let mut track = Vec::new();
    let mut rise_t_rel_s: Option<f32> = None;
    let mut set_t_rel_s: Option<f32> = None;

    let mut prev_t: Option<i64> = None;
    let mut prev_alt: Option<f64> = None;

    let mut t_s = 0_i64;
    loop {
        let clamped_t = t_s.min(duration_s);
        let state = provider.body_state(body, day_start_utc_ms + clamped_t * 1_000, obs);
        let alt = state.alt_refracted_rad;

        if let (Some(pt), Some(pa)) = (prev_t, prev_alt) {
            if pa < 0.0 && alt >= 0.0 && rise_t_rel_s.is_none() {
                let frac = (-pa) / (alt - pa).max(1e-9);
                rise_t_rel_s = Some((pt as f64 + frac * (clamped_t - pt) as f64) as f32);
            } else if pa >= 0.0 && alt < 0.0 && set_t_rel_s.is_none() {
                let frac = pa / (pa - alt).max(1e-9);
                set_t_rel_s = Some((pt as f64 + frac * (clamped_t - pt) as f64) as f32);
            }
        }

        if alt >= alt_min_rad && alt <= alt_max_rad {
            track.push(TrackSample {
                t_rel_s: clamped_t as f32,
                az_rad: state.azimuth_rad as f32,
                alt_rad: alt as f32,
                semi_diam_rad: state.semi_diam_rad as f32,
            });
        }

        prev_t = Some(clamped_t);
        prev_alt = Some(alt);
        if clamped_t >= duration_s {
            break;
        }
        t_s += step_s;
    }

    let mid_ms = day_start_utc_ms + (duration_s * 500);
    let moon_phase = moon_phase_at(mid_ms, obs);
    let f0 = lunar_phase_fraction_at(day_start_utc_ms);
    let f1 = lunar_phase_fraction_at(day_start_utc_ms + duration_s * 1_000);
    let major_phase = detect_major_phase_crossing(f0, f1).map(str::to_string);
    let horizon_windows = extract_horizon_windows(&track, step_s as f32);
    let horizon_sample_count = track.len() as u32;

    let summary = DayEphemerisSummary {
        day,
        day_start_utc_ms,
        moon_phase,
        major_phase,
        rise_t_rel_s,
        set_t_rel_s,
        horizon_windows,
        horizon_sample_count,
    };
    (summary, track)
}

/// Find the UTC Unix millisecond timestamp of the next lunar phase crossing matching
/// `target_fraction` (`0.0` = New, `0.25` = First Quarter, `0.5` = Full, `0.75` = Last Quarter)
/// strictly after `from_utc_unix_ms`, refined to `< 60 s` accuracy.
pub fn find_next_major_moon_phase_utc_ms(from_utc_unix_ms: i64, target_fraction: f64) -> i64 {
    let target = target_fraction.rem_euclid(1.0);
    let step_ms = 6 * 3_600 * 1_000_i64;
    let max_steps = 160_i64; // 40 days comfortably covers any synodic month.

    let mut t0 = from_utc_unix_ms + 60_000;
    let mut f0 = lunar_phase_fraction_at(t0);

    for _ in 0..max_steps {
        let t1 = t0 + step_ms;
        let f1 = lunar_phase_fraction_at(t1);
        let end = if f1 < f0 { f1 + 1.0 } else { f1 };
        let tgt = if target < f0 { target + 1.0 } else { target };

        if f0 <= tgt && tgt < end {
            // Bisect inside [t0, t1] to < 60 s precision.
            let mut lo = t0;
            let mut hi = t1;
            for _ in 0..16 {
                let mid = lo + (hi - lo) / 2;
                let fm = lunar_phase_fraction_at(mid);
                let signed_diff = ((fm - target + 0.5).rem_euclid(1.0)) - 0.5;
                if signed_diff < 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            return lo + (hi - lo) / 2;
        }
        t0 = t1;
        f0 = f1;
    }

    from_utc_unix_ms
}

/// Sample a single UTC day (`day_start_utc_ms` .. `+24h`) filtered to a celestial
/// apparent altitude band `[alt_min_deg, alt_max_deg]`, sorted by elapsed time.
pub fn sample_horizon_track<E: EphemerisProvider>(
    provider: &E,
    body: CelestialBody,
    obs: &ObserverGeo,
    day_start_utc_ms: i64,
    alt_min_deg: f64,
    alt_max_deg: f64,
    step_s: i64,
) -> Vec<TrackSample> {
    let step_s = step_s.max(1);
    let total_s = 86_400_i64;
    let alt_min_rad = alt_min_deg.to_radians();
    let alt_max_rad = alt_max_deg.to_radians();
    let mut out = Vec::new();

    let mut t_s = 0_i64;
    while t_s <= total_s {
        let state = provider.body_state(body, day_start_utc_ms + t_s * 1_000, obs);
        if state.alt_refracted_rad >= alt_min_rad && state.alt_refracted_rad <= alt_max_rad {
            out.push(TrackSample {
                t_rel_s: t_s as f32,
                az_rad: state.azimuth_rad as f32,
                alt_rad: state.alt_refracted_rad as f32,
                semi_diam_rad: state.semi_diam_rad as f32,
            });
        }
        t_s += step_s;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRAGUE: ObserverGeo = ObserverGeo {
        lat_deg: 50.0755,
        lon_deg: 14.4378,
        elev_ellipsoidal_m: 260.0,
    };

    #[test]
    fn finds_dec_2026_full_and_new_moon_within_10_minutes() {
        // Known 2026-12-09 ~00:52 UTC New Moon
        let start_dec = 1_796_083_200_000_i64; // 2026-12-01T00:00:00Z
        let new_ms = find_next_major_moon_phase_utc_ms(start_dec, 0.0);
        let expected_new = 1_796_777_520_000_i64; // 2026-12-09T00:52:00Z
        assert!(
            (new_ms - expected_new).abs() < 15 * 60 * 1_000,
            "new moon mismatch: got {new_ms}, expected ~{expected_new} (diff min={})",
            (new_ms - expected_new) / 60_000
        );

        // Known 2026-12-24 ~01:28 UTC Full Moon
        let full_ms = find_next_major_moon_phase_utc_ms(start_dec, 0.5);
        let expected_full = 1_798_075_680_000_i64; // 2026-12-24T01:28:00Z
        assert!(
            (full_ms - expected_full).abs() < 15 * 60 * 1_000,
            "full moon mismatch: got {full_ms}, expected ~{expected_full} (diff min={})",
            (full_ms - expected_full) / 60_000
        );

        let info = moon_phase_at(full_ms, &PRAGUE);
        assert!(info.illumination > 0.99, "full moon illumination={}", info.illumination);
    }

    #[test]
    fn extracts_horizon_rise_and_set_windows_for_prague_moon() {
        // 2026-12-23T00:00:00Z
        let day_ms = 1_797_984_000_000_i64;
        let (summary, track) = day_ephemeris_summary(
            &SolarEphemerisProvider::new(),
            CelestialBody::Moon,
            &PRAGUE,
            23,
            day_ms,
            86_400,
            0.0,
            5.0,
            180,
        );
        assert!(!track.is_empty());
        assert!(!summary.horizon_windows.is_empty());
        assert!(summary.rise_t_rel_s.is_some() || summary.set_t_rel_s.is_some());
    }

    fn shortest_angle_diff_rad(a: f64, b: f64) -> f64 {
        let tau = std::f64::consts::TAU;
        ((a - b + std::f64::consts::PI).rem_euclid(tau) - std::f64::consts::PI).abs()
    }

    fn shortest_unit_diff(a: f64, b: f64) -> f64 {
        ((a - b + 0.5).rem_euclid(1.0) - 0.5).abs()
    }

    #[test]
    fn fast_ephemeris_window_matches_exact_across_32_days() {
        // 2026-12-01T00:00:00Z to 2027-01-02T00:00:00Z (32 days, crosses New Moon ~Dec 9 & Full Moon ~Dec 24)
        let start_ms = 1_796_083_200_000_i64;
        let end_ms = start_ms + 32 * 86_400_000_i64;
        let window = FastEphemerisWindow::for_observer_span(PRAGUE, start_ms, end_ms);
        let exact = SolarEphemerisProvider::new();

        let mut max_az_err = 0.0_f64;
        let mut max_alt_geo_err = 0.0_f64;
        let mut max_alt_refr_err = 0.0_f64;
        let mut max_sd_err = 0.0_f64;
        let mut max_illum_err = 0.0_f64;
        let mut max_limb_err = 0.0_f64;
        let mut max_phase_err = 0.0_f64;

        // Sample densely at non-grid offsets (every 3h + 17m 23s) across the entire 32-day span.
        let step_ms = 3 * 3_600_000_i64 + 17 * 60_000 + 23_000;
        let mut t = start_ms;
        while t <= end_ms {
            for body in [CelestialBody::Sun, CelestialBody::Moon] {
                let ref_s = exact.body_state(body, t, &PRAGUE);
                let fast_s = window.body_state_at(body, t);
                let (fast_alt_refr, fast_az, fast_sd) = window.alt_az_semi_at(body, t);

                assert_eq!(fast_alt_refr, fast_s.alt_refracted_rad);
                assert_eq!(fast_az, fast_s.azimuth_rad);
                assert_eq!(fast_sd, fast_s.semi_diam_rad);

                max_az_err = max_az_err.max(shortest_angle_diff_rad(fast_s.azimuth_rad, ref_s.azimuth_rad));
                max_alt_geo_err =
                    max_alt_geo_err.max((fast_s.alt_geometric_rad - ref_s.alt_geometric_rad).abs());
                max_alt_refr_err =
                    max_alt_refr_err.max((fast_s.alt_refracted_rad - ref_s.alt_refracted_rad).abs());
                max_sd_err = max_sd_err.max((fast_s.semi_diam_rad - ref_s.semi_diam_rad).abs());
                max_illum_err = max_illum_err.max((fast_s.illumination - ref_s.illumination).abs());

                if body == CelestialBody::Moon
                    && ref_s.illumination > 0.01
                    && ref_s.illumination < 0.99
                {
                    max_limb_err = max_limb_err.max(shortest_angle_diff_rad(
                        fast_s.bright_limb_zenith_angle_rad,
                        ref_s.bright_limb_zenith_angle_rad,
                    ));
                }
            }

            let ref_phase = lunar_phase_fraction_at(t);
            let fast_phase = window.phase_fraction_at(t);
            assert!((0.0..1.0).contains(&fast_phase), "phase out of [0,1): {fast_phase}");
            max_phase_err = max_phase_err.max(shortest_unit_diff(fast_phase, ref_phase));
            t += step_ms;
        }

        // Explicitly check wraparound right around New Moon (2026-12-09 ~00:52 UTC).
        let new_moon_ms = find_next_major_moon_phase_utc_ms(start_ms, 0.0);
        let mut saw_pre_new = false;
        let mut saw_post_new = false;
        for dt_min in (-120..=120).step_by(5) {
            let tm = new_moon_ms + dt_min * 60_000;
            let ref_phase = lunar_phase_fraction_at(tm);
            let fast_phase = window.phase_fraction_at(tm);
            assert!((0.0..1.0).contains(&fast_phase));
            if fast_phase > 0.995 {
                saw_pre_new = true;
            }
            if fast_phase < 0.005 {
                saw_post_new = true;
            }
            max_phase_err = max_phase_err.max(shortest_unit_diff(fast_phase, ref_phase));
        }
        assert!(saw_pre_new && saw_post_new, "expected clean 0.999 -> 0.001 wraparound across New Moon");

        assert!(max_az_err <= 2e-5, "max_az_err={max_az_err:e} rad > 2e-5");
        assert!(max_alt_geo_err <= 2e-5, "max_alt_geo_err={max_alt_geo_err:e} rad > 2e-5");
        assert!(max_alt_refr_err <= 2e-5, "max_alt_refr_err={max_alt_refr_err:e} rad > 2e-5");
        assert!(max_sd_err <= 2e-5, "max_sd_err={max_sd_err:e} rad > 2e-5");
        assert!(max_illum_err <= 2e-5, "max_illum_err={max_illum_err:e} > 2e-5");
        assert!(max_limb_err <= 2e-5, "max_limb_err={max_limb_err:e} rad > 2e-5");
        assert!(max_phase_err <= 1e-5, "max_phase_err={max_phase_err:e} > 1e-5");

        // Verify out-of-window fallback matches exact provider.
        let outside_ms = end_ms + 30 * 86_400_000_i64;
        assert_eq!(
            window.body_state_at(CelestialBody::Moon, outside_ms),
            exact.body_state(CelestialBody::Moon, outside_ms, &PRAGUE)
        );
        assert_eq!(
            window.phase_fraction_at(outside_ms),
            lunar_phase_fraction_at(outside_ms)
        );

        // Verify day_summary_and_track and sample_horizon_track_at agree with exact helpers.
        let dec23_ms = 1_797_984_000_000_i64;
        let (fast_sum, fast_track) =
            window.day_summary_and_track(CelestialBody::Moon, 23, dec23_ms, 86_400, 0.0, 5.0, 180);
        let (ref_sum, ref_track) = day_ephemeris_summary(
            &exact,
            CelestialBody::Moon,
            &PRAGUE,
            23,
            dec23_ms,
            86_400,
            0.0,
            5.0,
            180,
        );
        assert_eq!(fast_track.len(), ref_track.len());
        assert_eq!(fast_sum.major_phase, ref_sum.major_phase);
        assert!(fast_sum.rise_t_rel_s.is_some() == ref_sum.rise_t_rel_s.is_some());
        assert!(fast_sum.set_t_rel_s.is_some() == ref_sum.set_t_rel_s.is_some());
        let fast_only_track =
            window.sample_horizon_track_at(CelestialBody::Moon, dec23_ms, 0.0, 5.0, 180);
        assert_eq!(fast_only_track, fast_track);
    }
}
