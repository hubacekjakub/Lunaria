//! GRS80/WGS84 geodetic <-> ECEF <-> local metric ENU coordinate transforms
//! and Earth curvature + terrestrial refraction geometry.
//!
//! All boundary transforms execute in `f64` to preserve sub-millimeter round-trip
//! precision across locality radii up to 50 km.

use serde::{Deserialize, Serialize};

/// GRS80 / WGS84 semi-major axis (meters).
pub const GRS80_A_M: f64 = 6_378_137.0;
/// GRS80 flattening (matches ETRS89 / ČÚZK TM33N datum).
pub const GRS80_F: f64 = 1.0 / 298.257_222_101;
/// First eccentricity squared: `e^2 = f * (2 - f)`.
pub const GRS80_E2: f64 = GRS80_F * (2.0 - GRS80_F);
/// Mean spherical Earth radius used for curvature drop calculations (meters).
pub const EARTH_RADIUS_MEAN_M: f64 = 6_371_000.0;
/// Standard terrestrial atmospheric refraction coefficient.
pub const DEFAULT_REFRACTION_K: f64 = 0.13;

/// Geodetic coordinates on the WGS84/GRS80 ellipsoid.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GeoPoint {
    pub lat_deg: f64,
    pub lon_deg: f64,
    /// Ellipsoidal height above GRS80/WGS84 ellipsoid (meters).
    pub elev_ellipsoidal_m: f64,
}

/// Local metric East-North-Up tangent-plane coordinates (meters).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EnuPoint {
    pub east_m: f64,
    pub north_m: f64,
    pub up_m: f64,
}

/// Locality tangent-plane origin.
///
/// Terrain heightfields store **orthometric/normal elevations (EVRS/Bpv)**, NOT raw
/// tangent-plane `U`, so Earth curvature is applied exactly once via [`curvature_drop_m`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EnuOrigin {
    pub lat_deg: f64,
    pub lon_deg: f64,
    /// Origin orthometric/normal elevation (EVRS/Bpv meters).
    pub elev_orthometric_m: f64,
    /// Constant per-locality CR-2005 quasigeoid undulation `N0` (meters).
    pub geoid_undulation_m: f64,
}

impl EnuOrigin {
    /// Origin ellipsoidal height `h0 = H0 + N0`.
    #[inline]
    pub fn elev_ellipsoidal_m(&self) -> f64 {
        self.elev_orthometric_m + self.geoid_undulation_m
    }

    /// Convert a WGS84/ETRS89 geodetic point to local metric ENU coordinates.
    pub fn geodetic_to_enu(&self, point: GeoPoint) -> EnuPoint {
        let [x0, y0, z0] = geodetic_to_ecef(GeoPoint {
            lat_deg: self.lat_deg,
            lon_deg: self.lon_deg,
            elev_ellipsoidal_m: self.elev_ellipsoidal_m(),
        });
        let [x, y, z] = geodetic_to_ecef(point);
        let dx = x - x0;
        let dy = y - y0;
        let dz = z - z0;

        let (sin_lat, cos_lat) = self.lat_deg.to_radians().sin_cos();
        let (sin_lon, cos_lon) = self.lon_deg.to_radians().sin_cos();

        EnuPoint {
            east_m: -sin_lon * dx + cos_lon * dy,
            north_m: -sin_lat * cos_lon * dx - sin_lat * sin_lon * dy + cos_lat * dz,
            up_m: cos_lat * cos_lon * dx + cos_lat * sin_lon * dy + sin_lat * dz,
        }
    }

    /// Convert local metric ENU coordinates back to WGS84/ETRS89 geodetic coordinates.
    pub fn enu_to_geodetic(&self, enu: EnuPoint) -> GeoPoint {
        let [x0, y0, z0] = geodetic_to_ecef(GeoPoint {
            lat_deg: self.lat_deg,
            lon_deg: self.lon_deg,
            elev_ellipsoidal_m: self.elev_ellipsoidal_m(),
        });
        let (sin_lat, cos_lat) = self.lat_deg.to_radians().sin_cos();
        let (sin_lon, cos_lon) = self.lon_deg.to_radians().sin_cos();

        let dx = -sin_lon * enu.east_m - sin_lat * cos_lon * enu.north_m + cos_lat * cos_lon * enu.up_m;
        let dy = cos_lon * enu.east_m - sin_lat * sin_lon * enu.north_m + cos_lat * sin_lon * enu.up_m;
        let dz = cos_lat * enu.north_m + sin_lat * enu.up_m;

        ecef_to_geodetic([x0 + dx, y0 + dy, z0 + dz])
    }
}

/// Convert geodetic `(lat_deg, lon_deg, h_ellipsoidal_m)` to ECEF `[X, Y, Z]` (meters).
pub fn geodetic_to_ecef(point: GeoPoint) -> [f64; 3] {
    let lat = point.lat_deg.to_radians();
    let lon = point.lon_deg.to_radians();
    let (sin_lat, cos_lat) = lat.sin_cos();
    let (sin_lon, cos_lon) = lon.sin_cos();
    let n = GRS80_A_M / (1.0 - GRS80_E2 * sin_lat * sin_lat).sqrt();
    let h = point.elev_ellipsoidal_m;

    [
        (n + h) * cos_lat * cos_lon,
        (n + h) * cos_lat * sin_lon,
        (n * (1.0 - GRS80_E2) + h) * sin_lat,
    ]
}

/// Convert ECEF `[X, Y, Z]` (meters) to geodetic coordinates using Bowring initialization
/// and 3 Newton-Raphson iterations (< 1 mm residual globally).
pub fn ecef_to_geodetic(ecef: [f64; 3]) -> GeoPoint {
    let [x, y, z] = ecef;
    let p = (x * x + y * y).sqrt();
    let lon_deg = y.atan2(x).to_degrees();

    let b = GRS80_A_M * (1.0 - GRS80_F);
    let ep2 = (GRS80_A_M * GRS80_A_M - b * b) / (b * b);

    // Bowring initial estimate
    let theta = (z * GRS80_A_M).atan2(p * b);
    let (sin_t, cos_t) = theta.sin_cos();
    let mut lat = (z + ep2 * b * sin_t * sin_t * sin_t)
        .atan2(p - GRS80_E2 * GRS80_A_M * cos_t * cos_t * cos_t);

    // Refine with 3 fixed-point / Newton-Raphson iterations
    for _ in 0..3 {
        let sin_lat = lat.sin();
        let n = GRS80_A_M / (1.0 - GRS80_E2 * sin_lat * sin_lat).sqrt();
        lat = (z + GRS80_E2 * n * sin_lat).atan2(p);
    }

    let (sin_lat, cos_lat) = lat.sin_cos();
    let n = GRS80_A_M / (1.0 - GRS80_E2 * sin_lat * sin_lat).sqrt();
    let h = if cos_lat.abs() > 1e-6 {
        p / cos_lat - n
    } else {
        z / sin_lat - n * (1.0 - GRS80_E2)
    };

    GeoPoint {
        lat_deg: lat.to_degrees(),
        lon_deg,
        elev_ellipsoidal_m: h,
    }
}

/// Earth curvature + standard terrestrial refraction vertical drop (meters, negative downwards):
/// `Δz(d) = -(1 - k) * d^2 / (2 * R)`.
#[inline]
pub fn curvature_drop_m(distance_m: f64, k: f64) -> f64 {
    -(1.0 - k) * distance_m * distance_m / (2.0 * EARTH_RADIUS_MEAN_M)
}

/// `f32` parity variant matching `shaders/common.wgsl::curvature_drop_m`.
#[inline]
pub fn curvature_drop_m_f32(distance_m: f32, k: f32) -> f32 {
    -(1.0 - k) * distance_m * distance_m / (2.0 * (EARTH_RADIUS_MEAN_M as f32))
}

/// Apparent terrain elevation angle (radians) from observer to target including curvature + refraction.
#[inline]
pub fn apparent_elevation_rad(z_obs_m: f64, z_target_m: f64, distance_m: f64, k: f64) -> f64 {
    let dz = z_target_m - z_obs_m + curvature_drop_m(distance_m, k);
    dz.atan2(distance_m)
}

/// True-North clockwise azimuth (radians in `[0, 2π)`) from ENU displacement `(de, dn)`.
#[inline]
pub fn azimuth_rad(de_m: f64, dn_m: f64) -> f64 {
    de_m.atan2(dn_m).rem_euclid(std::f64::consts::TAU)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curvature_drop_at_50km_matches_spec() {
        let drop = curvature_drop_m(50_000.0, DEFAULT_REFRACTION_K);
        assert!((drop - (-170.695_338)).abs() < 0.01, "drop was {drop}");
        let drop_f32 = curvature_drop_m_f32(50_000.0, DEFAULT_REFRACTION_K as f32);
        assert!((drop - drop_f32 as f64).abs() < 0.01, "f32 delta too large: {drop} vs {drop_f32}");
    }

    #[test]
    fn geodetic_enu_roundtrip_sub_tenth_millimeter_across_localities() {
        let origins = [
            EnuOrigin { lat_deg: 48.8758, lon_deg: 16.6619, elev_orthometric_m: 428.0, geoid_undulation_m: 44.5 },
            EnuOrigin { lat_deg: 50.0642, lon_deg: 14.4194, elev_orthometric_m: 225.0, geoid_undulation_m: 45.8 },
            EnuOrigin { lat_deg: 50.5167, lon_deg: 15.2311, elev_orthometric_m: 488.0, geoid_undulation_m: 45.2 },
            EnuOrigin { lat_deg: 49.0239, lon_deg: 15.2306, elev_orthometric_m: 615.0, geoid_undulation_m: 46.1 },
        ];
        let offsets = [
            EnuPoint { east_m: 0.0, north_m: 0.0, up_m: 0.0 },
            EnuPoint { east_m: 50_000.0, north_m: 0.0, up_m: 120.0 },
            EnuPoint { east_m: -35_000.0, north_m: 35_000.0, up_m: -200.0 },
            EnuPoint { east_m: 12_345.678, north_m: -48_765.432, up_m: 850.25 },
        ];

        for origin in origins {
            for pt in offsets {
                let geo = origin.enu_to_geodetic(pt);
                let back = origin.geodetic_to_enu(geo);
                let err = ((back.east_m - pt.east_m).powi(2)
                    + (back.north_m - pt.north_m).powi(2)
                    + (back.up_m - pt.up_m).powi(2))
                .sqrt();
                assert!(err <= 1e-4, "round-trip error {err} m exceeded 1e-4 m");
            }
        }
    }

    #[test]
    fn azimuth_convention_true_north_clockwise() {
        let eps = 1e-9;
        assert!((azimuth_rad(0.0, 100.0) - 0.0).abs() < eps);
        assert!((azimuth_rad(100.0, 0.0) - std::f64::consts::FRAC_PI_2).abs() < eps);
        assert!((azimuth_rad(0.0, -100.0) - std::f64::consts::PI).abs() < eps);
        assert!((azimuth_rad(-100.0, 0.0) - 3.0 * std::f64::consts::FRAC_PI_2).abs() < eps);
    }
}
