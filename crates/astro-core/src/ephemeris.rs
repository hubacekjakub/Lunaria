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
