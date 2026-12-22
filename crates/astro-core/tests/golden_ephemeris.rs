use astro_core::{CelestialBody, EphemerisProvider, ObserverGeo, SolarEphemerisProvider};
use serde::Deserialize;

#[derive(Deserialize)]
struct GoldenFile {
    generator: String,
    vectors: Vec<GoldenVector>,
}

#[derive(Deserialize)]
struct GoldenVector {
    id: String,
    body: CelestialBody,
    utc_unix_ms: i64,
    lat_deg: f64,
    lon_deg: f64,
    elev_m: f64,
    azimuth_deg: f64,
    alt_geometric_deg: f64,
    alt_refracted_deg: f64,
    semi_diam_deg: f64,
    distance_km: f64,
    illumination: f64,
    bright_limb_zenith_angle_deg: f64,
}

fn wrap_diff_deg(a: f64, b: f64) -> f64 {
    ((a - b + 540.0).rem_euclid(360.0) - 180.0).abs()
}

#[test]
fn solar_ephemeris_matches_golden_vectors() {
    let raw = include_str!("../../../tests/fixtures/golden_ephemeris.json");
    let golden: GoldenFile = serde_json::from_str(raw).expect("valid golden_ephemeris.json");
    assert!(golden.vectors.len() >= 20);

    let provider = SolarEphemerisProvider::new();

    let mut max_az_err = 0.0_f64;
    let mut max_alt_geo_err = 0.0_f64;
    let mut max_alt_refr_err = 0.0_f64;
    let mut max_sd_err = 0.0_f64;
    let mut max_illum_err = 0.0_f64;
    let mut max_limb_err = 0.0_f64;
    let mut max_dist_rel_err = 0.0_f64;

    let mut parallax_0_alt = None;
    let mut parallax_650_alt = None;
    let mut ref_parallax_0_alt = None;
    let mut ref_parallax_650_alt = None;

    for v in &golden.vectors {
        let obs = ObserverGeo {
            lat_deg: v.lat_deg,
            lon_deg: v.lon_deg,
            elev_ellipsoidal_m: v.elev_m,
        };
        let got = provider.body_state(v.body, v.utc_unix_ms, &obs);

        let az_deg = got.azimuth_rad.to_degrees();
        let alt_geo_deg = got.alt_geometric_rad.to_degrees();
        let alt_refr_deg = got.alt_refracted_rad.to_degrees();
        let sd_deg = got.semi_diam_rad.to_degrees();
        let limb_deg = got.bright_limb_zenith_angle_rad.to_degrees();

        let az_err = wrap_diff_deg(az_deg, v.azimuth_deg);
        let alt_geo_err = (alt_geo_deg - v.alt_geometric_deg).abs();
        let sd_err = (sd_deg - v.semi_diam_deg).abs();
        let illum_err = (got.illumination - v.illumination).abs();
        let dist_rel_err = ((got.distance_km - v.distance_km) / v.distance_km).abs();

        max_az_err = max_az_err.max(az_err);
        max_alt_geo_err = max_alt_geo_err.max(alt_geo_err);
        max_sd_err = max_sd_err.max(sd_err);
        max_illum_err = max_illum_err.max(illum_err);
        max_dist_rel_err = max_dist_rel_err.max(dist_rel_err);

        if v.alt_geometric_deg >= -0.5 {
            let refr_err = (alt_refr_deg - v.alt_refracted_deg).abs();
            max_alt_refr_err = max_alt_refr_err.max(refr_err);
            assert!(
                refr_err <= 0.05,
                "[{}] refracted alt error {refr_err:.5}° > 0.05° (got {alt_refr_deg:.5}°, ref {:.5}°)",
                v.id,
                v.alt_refracted_deg
            );
        }

        if v.body == CelestialBody::Moon && v.illumination > 0.02 && v.illumination < 0.98 {
            let limb_err = wrap_diff_deg(limb_deg, v.bright_limb_zenith_angle_deg);
            max_limb_err = max_limb_err.max(limb_err);
            assert!(
                limb_err <= 1.0,
                "[{}] bright-limb error {limb_err:.4}° > 1.0° (got {limb_deg:.4}°, ref {:.4}°)",
                v.id,
                v.bright_limb_zenith_angle_deg
            );
        }

        if v.id == "parallax_pair_0m" {
            parallax_0_alt = Some(alt_geo_deg);
            ref_parallax_0_alt = Some(v.alt_geometric_deg);
        }
        if v.id == "parallax_pair_650m" {
            parallax_650_alt = Some(alt_geo_deg);
            ref_parallax_650_alt = Some(v.alt_geometric_deg);
        }

        assert!(
            az_err <= 0.01,
            "[{}] azimuth error {az_err:.5}° > 0.01° (got {az_deg:.5}°, ref {:.5}°)",
            v.id,
            v.azimuth_deg
        );
        assert!(
            alt_geo_err <= 0.01,
            "[{}] geometric alt error {alt_geo_err:.5}° > 0.01° (got {alt_geo_deg:.5}°, ref {:.5}°)",
            v.id,
            v.alt_geometric_deg
        );
        assert!(
            sd_err <= 0.005,
            "[{}] semi-diameter error {sd_err:.6}° > 0.005° (got {sd_deg:.6}°, ref {:.6}°)",
            v.id,
            v.semi_diam_deg
        );
        assert!(
            illum_err <= 0.01,
            "[{}] illumination error {illum_err:.5} > 0.01 (got {:.5}, ref {:.5})",
            v.id,
            got.illumination,
            v.illumination
        );
    }

    let got_shift = parallax_650_alt.unwrap() - parallax_0_alt.unwrap();
    let ref_shift = ref_parallax_650_alt.unwrap() - ref_parallax_0_alt.unwrap();
    let shift_err = (got_shift - ref_shift).abs();
    println!(
        "=== Golden Ephemeris Validation ({} vectors vs {}) ===\n\
         max azimuth err        : {max_az_err:.6}° (limit 0.010000°)\n\
         max geometric alt err  : {max_alt_geo_err:.6}° (limit 0.010000°)\n\
         max refracted alt err  : {max_alt_refr_err:.6}° (limit 0.050000°)\n\
         max semi-diameter err  : {max_sd_err:.6}° (limit 0.005000°)\n\
         max distance rel err   : {:.6}%\n\
         max illumination err   : {max_illum_err:.6} (limit 0.010000)\n\
         max bright-limb err    : {max_limb_err:.6}° (limit 1.000000°)\n\
         elev parallax 0->650m  : got {got_shift:.6}° vs ref {ref_shift:.6}° (err {shift_err:.6}°)",
        golden.vectors.len(),
        golden.generator,
        max_dist_rel_err * 100.0
    );
    assert!(got_shift.abs() > 0.000_01, "observer elevation parallax must be nonzero");
    assert!(shift_err <= 0.002, "parallax shift error {shift_err:.6}° > 0.002°");
}
