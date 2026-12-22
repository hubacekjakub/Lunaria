//! `wasm-bindgen` wrapper exposing pure-Rust `astro-core` and `terrain-core` to the browser.

use astro_core::{CelestialBody, EphemerisProvider, ObserverGeo, SolarEphemerisProvider};
use wasm_bindgen::prelude::*;

/// Return the Lunaria core crate version string.
#[wasm_bindgen]
pub fn lunaria_core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Compute topocentric Sun/Moon state as JSON for quick browser/parity verification.
#[wasm_bindgen]
pub fn body_state_json(
    body: &str,
    utc_unix_ms: f64,
    lat_deg: f64,
    lon_deg: f64,
    elev_ellipsoidal_m: f64,
) -> Result<String, JsValue> {
    let parsed_body = match body {
        "sun" => CelestialBody::Sun,
        "moon" => CelestialBody::Moon,
        other => {
            return Err(JsValue::from_str(&format!(
                "unsupported celestial body '{other}'; expected 'sun' or 'moon'"
            )))
        }
    };
    let obs = ObserverGeo {
        lat_deg,
        lon_deg,
        elev_ellipsoidal_m,
    };
    let state = SolarEphemerisProvider::new().body_state(parsed_body, utc_unix_ms as i64, &obs);
    serde_json::to_string(&state).map_err(|e| JsValue::from_str(&e.to_string()))
}
