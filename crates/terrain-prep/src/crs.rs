//! Pure-Rust 6th-order Krüger/Karney Transverse Mercator projection for `EPSG:3045`
//! (`ETRS89 / TM33N`, GRS80 ellipsoid, λ₀ = 15°E, k₀ = 0.9996, E₀ = 500 000 m, N₀ = 0 m).
//!
//! Sub-millimeter accuracy across all of Czechia with zero C/PROJ/GDAL dependencies.

const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_222_101;
const K0: f64 = 0.9996;
const LON0_RAD: f64 = 15.0 * std::f64::consts::PI / 180.0;
const FALSE_EASTING: f64 = 500_000.0;
const FALSE_NORTHING: f64 = 0.0;

#[inline]
fn params() -> (f64, [f64; 6], [f64; 6]) {
    let n = F / (2.0 - F);
    let n2 = n * n;
    let n3 = n2 * n;
    let n4 = n3 * n;
    let n5 = n4 * n;
    let n6 = n5 * n;

    // Meridian radius A_bar (Karney 2011 eq. 14)
    let a_bar = (A / (1.0 + n)) * (1.0 + n2 / 4.0 + n4 / 64.0 + n6 / 256.0);

    // Forward Krüger α coefficients (Karney 2011 eq. 12)
    let alpha = [
        0.5 * n - (2.0 / 3.0) * n2 + (5.0 / 16.0) * n3 + (41.0 / 180.0) * n4
            - (127.0 / 288.0) * n5
            + (7891.0 / 37800.0) * n6,
        (13.0 / 48.0) * n2 - (3.0 / 5.0) * n3 + (557.0 / 1440.0) * n4 + (281.0 / 630.0) * n5
            - (1983433.0 / 1935360.0) * n6,
        (61.0 / 240.0) * n3 - (103.0 / 140.0) * n4 + (15061.0 / 26880.0) * n5
            + (167603.0 / 181440.0) * n6,
        (49561.0 / 161280.0) * n4 - (179.0 / 168.0) * n5 + (6601661.0 / 7257600.0) * n6,
        (34729.0 / 80640.0) * n5 - (3418889.0 / 1995840.0) * n6,
        (212378941.0 / 319334400.0) * n6,
    ];

    // Inverse Krüger β coefficients (Karney 2011 eq. 13)
    let beta = [
        0.5 * n - (2.0 / 3.0) * n2 + (37.0 / 96.0) * n3 - (1.0 / 360.0) * n4
            - (81.0 / 512.0) * n5
            + (96199.0 / 604800.0) * n6,
        (1.0 / 48.0) * n2 + (1.0 / 15.0) * n3 - (437.0 / 1440.0) * n4 + (46.0 / 105.0) * n5
            - (1118711.0 / 3870720.0) * n6,
        (17.0 / 480.0) * n3 - (37.0 / 840.0) * n4 - (209.0 / 4480.0) * n5
            + (5569.0 / 90720.0) * n6,
        (4397.0 / 161280.0) * n4 - (11.0 / 504.0) * n5 - (830251.0 / 7257600.0) * n6,
        (4583.0 / 161280.0) * n5 - (108847.0 / 3991680.0) * n6,
        (20648693.0 / 638668800.0) * n6,
    ];

    (a_bar, alpha, beta)
}

/// Convert ETRS89/WGS84 geodetic `(lat_deg, lon_deg)` to `EPSG:3045` `(easting_m, northing_m)`.
pub fn geodetic_to_tm33n(lat_deg: f64, lon_deg: f64) -> (f64, f64) {
    let (a_bar, alpha, _) = params();
    let phi = lat_deg.to_radians();
    let dlon = lon_deg.to_radians() - LON0_RAD;

    let e = (F * (2.0 - F)).sqrt();
    let sin_phi = phi.sin();
    let tau = phi.tan();
    let sigma = (e * (e * tau / (1.0 + tau * tau).sqrt()).atanh()).sinh();
    let tau_p = tau * (1.0 + sigma * sigma).sqrt() - sigma * (1.0 + tau * tau).sqrt();

    let (sin_dlon, cos_dlon) = dlon.sin_cos();
    let mut xi = tau_p.atan2(cos_dlon);
    let mut eta = (sin_dlon / (tau_p * tau_p + cos_dlon * cos_dlon).sqrt()).asinh();

    let xi0 = xi;
    let eta0 = eta;
    for (j, &a_j) in alpha.iter().enumerate() {
        let k = 2.0 * ((j + 1) as f64);
        xi += a_j * (k * xi0).sin() * (k * eta0).cosh();
        eta += a_j * (k * xi0).cos() * (k * eta0).sinh();
    }

    let _ = sin_phi;
    let easting = FALSE_EASTING + K0 * a_bar * eta;
    let northing = FALSE_NORTHING + K0 * a_bar * xi;
    (easting, northing)
}

/// Convert `EPSG:3045` `(easting_m, northing_m)` to ETRS89/WGS84 geodetic `(lat_deg, lon_deg)`.
pub fn tm33n_to_geodetic(easting_m: f64, northing_m: f64) -> (f64, f64) {
    let (a_bar, _, beta) = params();
    let xi0 = (northing_m - FALSE_NORTHING) / (K0 * a_bar);
    let eta0 = (easting_m - FALSE_EASTING) / (K0 * a_bar);

    let mut xi = xi0;
    let mut eta = eta0;
    for (j, &b_j) in beta.iter().enumerate() {
        let k = 2.0 * ((j + 1) as f64);
        xi -= b_j * (k * xi0).sin() * (k * eta0).cosh();
        eta -= b_j * (k * xi0).cos() * (k * eta0).sinh();
    }

    let sin_xi = xi.sin();
    let cos_xi = xi.cos();
    let sinh_eta = eta.sinh();
    let tau_p = sin_xi / (sinh_eta * sinh_eta + cos_xi * cos_xi).sqrt();

    // Solve τ from τ' via Newton-Raphson (Karney 2011 eq. 20)
    let e2 = F * (2.0 - F);
    let e = e2.sqrt();
    let mut tau = tau_p;
    for _ in 0..6 {
        let sigma = (e * (e * tau / (1.0 + tau * tau).sqrt()).atanh()).sinh();
        let tau_i = tau * (1.0 + sigma * sigma).sqrt() - sigma * (1.0 + tau * tau).sqrt();
        let dtau = (tau_p - tau_i)
            * (1.0 + (1.0 - e2) * tau * tau)
            / ((1.0 - e2) * ((1.0 + tau_i * tau_i) * (1.0 + tau * tau)).sqrt());
        tau += dtau;
        if dtau.abs() < 1e-15 {
            break;
        }
    }

    let lat_deg = tau.atan().to_degrees();
    let lon_deg = (LON0_RAD + sinh_eta.atan2(cos_xi)).to_degrees();
    (lat_deg, lon_deg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tm33n_roundtrip_sub_millimeter_across_czech_localities() {
        let points = [
            (48.8758, 16.6619), // Pálava
            (50.0642, 14.4194), // Prague
            (50.5167, 15.2311), // Trosky
            (49.0239, 15.2306), // Landštejn
            (50.0, 15.0),       // Central meridian
        ];
        for (lat, lon) in points {
            let (e, n) = geodetic_to_tm33n(lat, lon);
            let (lat2, lon2) = tm33n_to_geodetic(e, n);
            let dlat_m = (lat2 - lat).to_radians() * 6_371_000.0;
            let dlon_m = (lon2 - lon).to_radians() * 6_371_000.0 * lat.to_radians().cos();
            let err_m = (dlat_m * dlat_m + dlon_m * dlon_m).sqrt();
            assert!(err_m < 1e-4, "({lat}, {lon}) roundtrip err {err_m} m");
        }

        // Central meridian check: easting == 500,000 m exactly
        let (e, n) = geodetic_to_tm33n(50.0, 15.0);
        assert!((e - 500_000.0).abs() < 1e-6);
        assert!((n - 5_538_630.703).abs() < 0.05, "got northing {n}");
    }
}
