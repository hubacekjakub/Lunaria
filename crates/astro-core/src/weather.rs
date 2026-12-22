//! Extensibility stub for future ČHMÚ ALADIN cloud/weather forecast overlays.

use serde::{Deserialize, Serialize};

/// Minimal sky condition returned by weather providers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WeatherCondition {
    /// Total cloud cover fraction `[0.0, 1.0]`.
    pub cloud_cover: f32,
    /// Horizontal visibility estimate (km).
    pub visibility_km: f32,
}

impl Default for WeatherCondition {
    fn default() -> Self {
        Self {
            cloud_cover: 0.0,
            visibility_km: 50.0,
        }
    }
}

/// Weather forecast provider trait (stubbed to clear-sky in MVP).
pub trait WeatherProvider: Send + Sync {
    fn forecast(&self, _lat_deg: f64, _lon_deg: f64, _utc_unix_ms: i64) -> WeatherCondition;
}

/// Default MVP clear-sky provider.
#[derive(Debug, Default, Clone, Copy)]
pub struct ClearSkyWeatherProvider;

impl WeatherProvider for ClearSkyWeatherProvider {
    fn forecast(&self, _lat_deg: f64, _lon_deg: f64, _utc_unix_ms: i64) -> WeatherCondition {
        WeatherCondition::default()
    }
}
