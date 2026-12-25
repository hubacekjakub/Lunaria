//! Pure-Rust astronomy, coordinate-system transforms (WGS84/GRS80 <-> ECEF <-> ENU),
//! Earth curvature + terrestrial refraction helpers, and weather provider stub.

pub mod coords;
pub mod ephemeris;
pub mod weather;

pub use coords::{
    apparent_elevation_rad, azimuth_rad, curvature_drop_m, curvature_drop_m_f32, EnuOrigin,
    EnuPoint, GeoPoint, DEFAULT_REFRACTION_K, EARTH_RADIUS_MEAN_M,
};
pub use ephemeris::{
    day_ephemeris_summary, extract_horizon_windows, find_next_major_moon_phase_utc_ms,
    moon_phase_at, sample_horizon_track, CelestialBody, DayEphemerisSummary, EphemerisProvider,
    FastEphemerisWindow, HorizonWindow, MoonPhaseInfo, ObserverGeo, SolarEphemerisProvider,
    TopocentricState, TrackSample,
};
pub use weather::{ClearSkyWeatherProvider, WeatherCondition, WeatherProvider};
