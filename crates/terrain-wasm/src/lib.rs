//! `wasm-bindgen` bindings exposing pure-Rust `astro-core` and `terrain-core` to the browser.
//! Powers both the dedicated Web Worker CPU fallback and zero-duplicate-parsing buffer export
//! for the offscreen WebGPU WGSL compute runner.

use astro_core::{
    azimuth_rad, find_next_major_moon_phase_utc_ms, CelestialBody, DayEphemerisSummary, EnuPoint,
    EphemerisProvider, FastEphemerisWindow, GeoPoint, ObserverGeo, SolarEphemerisProvider,
    TrackSample,
};
use serde::Serialize;
use terrain_core::{
    compute_horizon_pyramid, sky_clearance_rad_pyramid, snap_camera_to_walkable_trail,
    solve_inverse_grid, summarize_day_alignment, walk_mask, DayAlignmentSummary, HorizonConfig,
    InverseParams, LocalityPack, MaxMipPyramid,
};
use wasm_bindgen::prelude::*;

/// Return the Lunaria core crate version string.
#[wasm_bindgen]
pub fn lunaria_core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Find the UTC Unix ms timestamp of the next Full Moon strictly after `from_utc_ms`.
#[wasm_bindgen]
pub fn next_full_moon_utc_ms(from_utc_ms: f64) -> f64 {
    find_next_major_moon_phase_utc_ms(from_utc_ms as i64, 0.5) as f64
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
    let parsed_body = parse_body(body)?;
    let obs = ObserverGeo {
        lat_deg,
        lon_deg,
        elev_ellipsoidal_m,
    };
    let state = SolarEphemerisProvider::new().body_state(parsed_body, utc_unix_ms as i64, &obs);
    to_json(&state)
}

/// Zero-JSON topocentric Sun/Moon state returned as:
/// `[azimuth_rad, alt_geometric_rad, alt_refracted_rad, semi_diam_rad, distance_km, illumination, bright_limb_zenith_angle_rad]`.
#[wasm_bindgen]
pub fn body_state_vec(
    body: &str,
    utc_unix_ms: f64,
    lat_deg: f64,
    lon_deg: f64,
    elev_ellipsoidal_m: f64,
) -> Result<Vec<f64>, JsValue> {
    let parsed_body = parse_body(body)?;
    let obs = ObserverGeo {
        lat_deg,
        lon_deg,
        elev_ellipsoidal_m,
    };
    let s = SolarEphemerisProvider::new().body_state(parsed_body, utc_unix_ms as i64, &obs);
    Ok(vec![
        s.azimuth_rad,
        s.alt_geometric_rad,
        s.alt_refracted_rad,
        s.semi_diam_rad,
        s.distance_km,
        s.illumination,
        s.bright_limb_zenith_angle_rad,
    ])
}

#[derive(Serialize)]
struct DayEphemerisAndTrack {
    summary: DayEphemerisSummary,
    track: Vec<TrackSample>,
}

#[derive(Serialize)]
struct MonthCalendarSweep {
    ephemeris: Vec<DayEphemerisSummary>,
    alignments: Vec<DayAlignmentSummary>,
}

#[derive(Serialize)]
struct BoundsWgs84 {
    /// `[lon, lat]` corners ordered `[NW, NE, SE, SW]` for MapLibre ImageSource/CanvasSource.
    quad: [[f64; 2]; 4],
    center: [f64; 2],
    inner_width: u32,
    inner_height: u32,
    origin_e_m: f32,
    origin_n_m: f32,
    cell_size_m: f32,
}

#[derive(Serialize)]
struct InverseOutputMeta {
    width: u32,
    height: u32,
    origin_e_m: f32,
    origin_n_m: f32,
    cell_size_m: f32,
    top_candidates: Vec<terrain_core::CandidateSpot>,
}

/// Stateful browser locality engine holding one decoded `.lpk` v1 pack.
#[wasm_bindgen]
pub struct LocalityEngine {
    pack: LocalityPack,
}

#[wasm_bindgen]
impl LocalityEngine {
    /// Decode and verify a binary `.lpk` v1 pack (including pure-Rust `ruzstd` decompression).
    #[wasm_bindgen(constructor)]
    pub fn from_lpk_bytes(bytes: &[u8]) -> Result<LocalityEngine, JsValue> {
        let pack = LocalityPack::from_bytes(bytes).map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(Self { pack })
    }

    pub fn metadata_json(&self) -> Result<String, JsValue> {
        to_json(&self.pack.metadata)
    }

    pub fn origin_json(&self) -> Result<String, JsValue> {
        to_json(&self.pack.origin)
    }

    pub fn bounds_wgs84_json(&self) -> Result<String, JsValue> {
        let h = &self.pack.inner.header;
        let to_lonlat = |e: f32, n: f32| {
            let g = self.pack.origin.enu_to_geodetic(EnuPoint {
                east_m: e as f64,
                north_m: n as f64,
                up_m: 0.0,
            });
            [g.lon_deg, g.lat_deg]
        };
        let bounds = BoundsWgs84 {
            quad: [
                to_lonlat(h.origin_e_m, h.max_n_m()), // NW
                to_lonlat(h.max_e_m(), h.max_n_m()),  // NE
                to_lonlat(h.max_e_m(), h.origin_n_m), // SE
                to_lonlat(h.origin_e_m, h.origin_n_m), // SW
            ],
            center: [self.pack.origin.lon_deg, self.pack.origin.lat_deg],
            inner_width: h.width,
            inner_height: h.height,
            origin_e_m: h.origin_e_m,
            origin_n_m: h.origin_n_m,
            cell_size_m: h.cell_size_m,
        };
        to_json(&bounds)
    }

    pub fn inner_width(&self) -> u32 {
        self.pack.inner.header.width
    }

    pub fn inner_height(&self) -> u32 {
        self.pack.inner.header.height
    }

    pub fn inner_origin_e_m(&self) -> f32 {
        self.pack.inner.header.origin_e_m
    }

    pub fn inner_origin_n_m(&self) -> f32 {
        self.pack.inner.header.origin_n_m
    }

    pub fn inner_cell_m(&self) -> f32 {
        self.pack.inner.header.cell_size_m
    }

    pub fn inner_surface_max_lvl(&self) -> u32 {
        self.pack.inner.surface_pyramid.max_level() as u32
    }

    pub fn has_outer(&self) -> bool {
        self.pack.outer.is_some()
    }

    pub fn outer_width(&self) -> u32 {
        self.pack.outer.as_ref().map(|o| o.header.width).unwrap_or(1)
    }

    pub fn outer_height(&self) -> u32 {
        self.pack.outer.as_ref().map(|o| o.header.height).unwrap_or(1)
    }

    pub fn outer_origin_e_m(&self) -> f32 {
        self.pack.outer.as_ref().map(|o| o.header.origin_e_m).unwrap_or(0.0)
    }

    pub fn outer_origin_n_m(&self) -> f32 {
        self.pack.outer.as_ref().map(|o| o.header.origin_n_m).unwrap_or(0.0)
    }

    pub fn outer_cell_m(&self) -> f32 {
        self.pack.outer.as_ref().map(|o| o.header.cell_size_m).unwrap_or(50.0)
    }

    pub fn outer_max_lvl(&self) -> u32 {
        self.pack.outer.as_ref().map(|o| o.pyramid.max_level() as u32).unwrap_or(0)
    }

    pub fn wgs84_to_enu_json(&self, lat_deg: f64, lon_deg: f64) -> Result<String, JsValue> {
        let pt = self.pack.origin.geodetic_to_enu(GeoPoint {
            lat_deg,
            lon_deg,
            elev_ellipsoidal_m: self.pack.origin.elev_ellipsoidal_m(),
        });
        to_json(&pt)
    }

    pub fn enu_to_wgs84_json(&self, east_m: f64, north_m: f64) -> Result<String, JsValue> {
        let g = self.pack.origin.enu_to_geodetic(EnuPoint {
            east_m,
            north_m,
            up_m: 0.0,
        });
        to_json(&g)
    }

    pub fn sample_ground_z(&self, east_m: f32, north_m: f32) -> f32 {
        self.pack.sample_ground_z(east_m, north_m).unwrap_or(f32::NAN)
    }

    pub fn walk_mask_at(&self, east_m: f32, north_m: f32) -> u8 {
        self.pack.inner.walk_mask_at(east_m, north_m)
    }

    // --- 3D Viewfinder mesh export helpers (downsampled inner/outer + local target patch) ---

    pub fn viewfinder_inner_dem_f32(&self, stride: u32) -> Vec<f32> {
        let ih = &self.pack.inner.header;
        let step = stride.max(1) as usize;
        let iw = ih.width as usize;
        let ih_len = ih.height as usize;
        let out_w = iw.div_ceil(step);
        let out_h = ih_len.div_ceil(step);
        let mut out = Vec::with_capacity(out_w * out_h);
        for oy in 0..out_h {
            let r = (oy * step).min(ih_len - 1);
            for ox in 0..out_w {
                let c = (ox * step).min(iw - 1);
                out.push(self.pack.inner.dem_m[r * iw + c]);
            }
        }
        out
    }

    pub fn viewfinder_inner_canopy_max_f32(&self, stride: u32) -> Vec<f32> {
        let ih = &self.pack.inner.header;
        let step = stride.max(1) as usize;
        let iw = ih.width as usize;
        let ih_len = ih.height as usize;
        let out_w = iw.div_ceil(step);
        let out_h = ih_len.div_ceil(step);
        let mut out = Vec::with_capacity(out_w * out_h);
        for oy in 0..out_h {
            let r0 = oy * step;
            let r1 = (r0 + step).min(ih_len);
            for ox in 0..out_w {
                let c0 = ox * step;
                let c1 = (c0 + step).min(iw);
                let mut best = 0.0f32;
                for r in r0..r1 {
                    let row_off = r * iw;
                    for c in c0..c1 {
                        let v = self.pack.inner.canopy_m[row_off + c];
                        if v.is_finite() && v > best {
                            best = v;
                        }
                    }
                }
                out.push(best);
            }
        }
        out
    }

    pub fn viewfinder_inner_walk_u8(&self, stride: u32) -> Vec<u8> {
        let ih = &self.pack.inner.header;
        let step = stride.max(1) as usize;
        let iw = ih.width as usize;
        let ih_len = ih.height as usize;
        let out_w = iw.div_ceil(step);
        let out_h = ih_len.div_ceil(step);
        let mut out = Vec::with_capacity(out_w * out_h);
        for oy in 0..out_h {
            let r0 = oy * step;
            let r1 = (r0 + step).min(ih_len);
            for ox in 0..out_w {
                let c0 = ox * step;
                let c1 = (c0 + step).min(iw);
                let mut bits = 0u8;
                for r in r0..r1 {
                    let row_off = r * iw;
                    for c in c0..c1 {
                        bits |= self.pack.inner.walk_mask[row_off + c];
                    }
                }
                out.push(bits);
            }
        }
        out
    }

    pub fn viewfinder_outer_dem_f32(&self, stride: u32) -> Vec<f32> {
        let Some(outer) = &self.pack.outer else {
            return Vec::new();
        };
        let oh = &outer.header;
        let step = stride.max(1) as usize;
        let ow = oh.width as usize;
        let oh_len = oh.height as usize;
        let out_w = ow.div_ceil(step);
        let out_h = oh_len.div_ceil(step);
        let mut out = Vec::with_capacity(out_w * out_h);
        for oy in 0..out_h {
            let r = (oy * step).min(oh_len - 1);
            for ox in 0..out_w {
                let c = (ox * step).min(ow - 1);
                out.push(outer.dem_m[r * ow + c]);
            }
        }
        out
    }

    pub fn viewfinder_target_patch_f32(
        &self,
        center_e: f32,
        center_n: f32,
        half_extent_m: f32,
        step_m: f32,
    ) -> Vec<f32> {
        let step = step_m.max(2.0);
        let n_steps = ((half_extent_m * 2.0) / step).round() as usize + 1;
        let origin_e = center_e - half_extent_m;
        let origin_n = center_n - half_extent_m;
        let mut out = Vec::with_capacity(n_steps * n_steps);
        for r in 0..n_steps {
            let n = origin_n + r as f32 * step;
            for c in 0..n_steps {
                let e = origin_e + c as f32 * step;
                out.push(self.pack.sample_ground_z(e, n).unwrap_or(f32::NAN));
            }
        }
        out
    }

    /// Build a single-day horizon altitude band `TrackSample[]` JSON buffer.
    #[allow(clippy::too_many_arguments)]
    pub fn build_horizon_track_json(
        &self,
        body: &str,
        day_start_utc_ms: f64,
        obs_lat_deg: f64,
        obs_lon_deg: f64,
        obs_elev_ortho_m: f64,
        alt_min_deg: f64,
        alt_max_deg: f64,
        step_s: i32,
    ) -> Result<String, JsValue> {
        let b = parse_body(body)?;
        let obs = ObserverGeo {
            lat_deg: obs_lat_deg,
            lon_deg: obs_lon_deg,
            elev_ellipsoidal_m: obs_elev_ortho_m + self.pack.origin.geoid_undulation_m,
        };
        let start_ms = day_start_utc_ms as i64;
        let win = FastEphemerisWindow::for_observer_span(obs, start_ms, start_ms + 86_400_000);
        let track = win.sample_horizon_track_at(
            b,
            start_ms,
            alt_min_deg,
            alt_max_deg,
            step_s as i64,
        );
        to_json(&track)
    }

    /// Compute exact topocentric body state at a timestamp (ortho elev -> ellipsoidal internally).
    pub fn body_state_at_json(
        &self,
        body: &str,
        utc_unix_ms: f64,
        lat_deg: f64,
        lon_deg: f64,
        elev_ortho_m: f64,
    ) -> Result<String, JsValue> {
        let b = parse_body(body)?;
        let obs = ObserverGeo {
            lat_deg,
            lon_deg,
            elev_ellipsoidal_m: elev_ortho_m + self.pack.origin.geoid_undulation_m,
        };
        let st = SolarEphemerisProvider::new().body_state(b, utc_unix_ms as i64, &obs);
        to_json(&st)
    }

    /// Compute a single local day's ephemeris summary including pre-calculated horizon-proximity
    /// windows (`[alt_min_deg, alt_max_deg]`), Moon phase, and apparent rise/set times.
    #[allow(clippy::too_many_arguments)]
    pub fn horizon_windows_json(
        &self,
        body: &str,
        day_start_utc_ms: f64,
        day_duration_s: f64,
        obs_lat_deg: f64,
        obs_lon_deg: f64,
        obs_elev_ortho_m: f64,
        alt_min_deg: f64,
        alt_max_deg: f64,
        step_s: u32,
    ) -> Result<String, JsValue> {
        let b = parse_body(body)?;
        let obs = ObserverGeo {
            lat_deg: obs_lat_deg,
            lon_deg: obs_lon_deg,
            elev_ellipsoidal_m: obs_elev_ortho_m + self.pack.origin.geoid_undulation_m,
        };
        let start_ms = day_start_utc_ms as i64;
        let dur_s = day_duration_s as i64;
        let win = FastEphemerisWindow::for_observer_span(obs, start_ms, start_ms + dur_s.max(0) * 1_000);
        let (summary, _track) = win.day_summary_and_track(
            b,
            1,
            start_ms,
            dur_s,
            alt_min_deg,
            alt_max_deg,
            step_s.max(30) as i64,
        );
        to_json(&summary)
    }

    /// Compute BOTH a single local day's ephemeris summary and its horizon `TrackSample[]`
    /// in a single `FastEphemerisWindow::day_summary_and_track` pass.
    #[allow(clippy::too_many_arguments)]
    pub fn day_ephemeris_and_track_json(
        &self,
        body: &str,
        day_start_utc_ms: f64,
        day_duration_s: f64,
        obs_lat_deg: f64,
        obs_lon_deg: f64,
        obs_elev_ortho_m: f64,
        alt_min_deg: f64,
        alt_max_deg: f64,
        step_s: u32,
    ) -> Result<String, JsValue> {
        let b = parse_body(body)?;
        let obs = ObserverGeo {
            lat_deg: obs_lat_deg,
            lon_deg: obs_lon_deg,
            elev_ellipsoidal_m: obs_elev_ortho_m + self.pack.origin.geoid_undulation_m,
        };
        let start_ms = day_start_utc_ms as i64;
        let dur_s = day_duration_s as i64;
        let win = FastEphemerisWindow::for_observer_span(obs, start_ms, start_ms + dur_s.max(0) * 1_000);
        let (summary, track) = win.day_summary_and_track(
            b,
            1,
            start_ms,
            dur_s,
            alt_min_deg,
            alt_max_deg,
            step_s.max(30) as i64,
        );
        to_json(&DayEphemerisAndTrack { summary, track })
    }

    /// Fast Stage-1 ephemeris sweep for an entire month (Moon phases, syzygy crossings, rise/set).
    #[allow(clippy::too_many_arguments)]
    pub fn month_ephemeris_json(
        &self,
        body: &str,
        day_starts_utc_ms: &[f64],
        day_durations_s: &[f64],
        obs_lat_deg: f64,
        obs_lon_deg: f64,
        obs_elev_ortho_m: f64,
        alt_min_deg: f64,
        alt_max_deg: f64,
    ) -> Result<String, JsValue> {
        let b = parse_body(body)?;
        let n = day_starts_utc_ms.len().min(day_durations_s.len());
        if n == 0 {
            return Ok("[]".to_string());
        }
        let obs = ObserverGeo {
            lat_deg: obs_lat_deg,
            lon_deg: obs_lon_deg,
            elev_ellipsoidal_m: obs_elev_ortho_m + self.pack.origin.geoid_undulation_m,
        };
        let (min_start, max_end) = span_bounds(day_starts_utc_ms, day_durations_s, n);
        let win = FastEphemerisWindow::for_observer_span(obs, min_start, max_end);
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let (summary, _track) = win.day_summary_and_track(
                b,
                (i + 1) as u32,
                day_starts_utc_ms[i] as i64,
                day_durations_s[i] as i64,
                alt_min_deg,
                alt_max_deg,
                240,
            );
            out.push(summary);
        }
        to_json(&out)
    }

    /// Chunked Stage-2 terrain-aware alignment scoring for a slice of calendar days.
    #[allow(clippy::too_many_arguments)]
    pub fn score_days_alignment_json(
        &self,
        body: &str,
        params_json: &str,
        day_numbers: &[u32],
        day_starts_utc_ms: &[f64],
        day_durations_s: &[f64],
        obs_lat_deg: f64,
        obs_lon_deg: f64,
        obs_elev_ortho_m: f64,
        alt_min_deg: f64,
        alt_max_deg: f64,
    ) -> Result<String, JsValue> {
        let b = parse_body(body)?;
        let n = day_numbers
            .len()
            .min(day_starts_utc_ms.len())
            .min(day_durations_s.len());
        if n == 0 {
            return Ok("[]".to_string());
        }
        let params: InverseParams =
            serde_json::from_str(params_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let obs = ObserverGeo {
            lat_deg: obs_lat_deg,
            lon_deg: obs_lon_deg,
            elev_ellipsoidal_m: obs_elev_ortho_m + self.pack.origin.geoid_undulation_m,
        };
        let (min_start, max_end) = span_bounds(day_starts_utc_ms, day_durations_s, n);
        let win = FastEphemerisWindow::for_observer_span(obs, min_start, max_end);
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let (_summary, track) = win.day_summary_and_track(
                b,
                day_numbers[i],
                day_starts_utc_ms[i] as i64,
                day_durations_s[i] as i64,
                alt_min_deg,
                alt_max_deg,
                180,
            );
            out.push(summarize_day_alignment(
                &self.pack,
                &params,
                &track,
                day_numbers[i],
            ));
        }
        to_json(&out)
    }

    /// Combined single-window full-month calendar sweep returning both `ephemeris` and
    /// optional `alignments` (when `params_json_opt` is non-empty) from a single `step_s = 180` pass.
    #[allow(clippy::too_many_arguments)]
    pub fn month_calendar_sweep_json(
        &self,
        body: &str,
        params_json_opt: &str,
        day_starts_utc_ms: &[f64],
        day_durations_s: &[f64],
        obs_lat_deg: f64,
        obs_lon_deg: f64,
        obs_elev_ortho_m: f64,
        alt_min_deg: f64,
        alt_max_deg: f64,
    ) -> Result<String, JsValue> {
        let b = parse_body(body)?;
        let n = day_starts_utc_ms.len().min(day_durations_s.len());
        if n == 0 {
            return to_json(&MonthCalendarSweep {
                ephemeris: Vec::new(),
                alignments: Vec::new(),
            });
        }
        let params: Option<InverseParams> = if params_json_opt.trim().is_empty() {
            None
        } else {
            Some(
                serde_json::from_str(params_json_opt)
                    .map_err(|e| JsValue::from_str(&e.to_string()))?,
            )
        };
        let obs = ObserverGeo {
            lat_deg: obs_lat_deg,
            lon_deg: obs_lon_deg,
            elev_ellipsoidal_m: obs_elev_ortho_m + self.pack.origin.geoid_undulation_m,
        };
        let (min_start, max_end) = span_bounds(day_starts_utc_ms, day_durations_s, n);
        let win = FastEphemerisWindow::for_observer_span(obs, min_start, max_end);

        let mut ephemeris = Vec::with_capacity(n);
        let mut alignments = Vec::with_capacity(if params.is_some() { n } else { 0 });
        for i in 0..n {
            let day = (i + 1) as u32;
            let (summary, track) = win.day_summary_and_track(
                b,
                day,
                day_starts_utc_ms[i] as i64,
                day_durations_s[i] as i64,
                alt_min_deg,
                alt_max_deg,
                180,
            );
            ephemeris.push(summary);
            if let Some(ref p) = params {
                alignments.push(summarize_day_alignment(&self.pack, p, &track, day));
            }
        }
        to_json(&MonthCalendarSweep {
            ephemeris,
            alignments,
        })
    }

    /// Magnetic camera snap onto nearby KČT tourist trail (`0x40`) or footpath/road (`0x08`).
    pub fn snap_camera_trail_json(
        &self,
        east_m: f32,
        north_m: f32,
        max_radius_m: f32,
    ) -> Result<String, JsValue> {
        let res = snap_camera_to_walkable_trail(&self.pack, east_m, north_m, max_radius_m);
        to_json(&res)
    }

    /// Compute a 360° horizon profile from local ENU `(obs_e, obs_n)`.
    pub fn horizon_360_json(
        &self,
        obs_e: f32,
        obs_n: f32,
        bins: u32,
        include_canopy: bool,
    ) -> Result<String, JsValue> {
        let cfg = HorizonConfig {
            bins: (bins.clamp(36, 1440)) as usize,
            include_canopy,
            max_range_m: 50_000.0,
            ..Default::default()
        };
        let prof = compute_horizon_pyramid(&self.pack, obs_e, obs_n, cfg);
        to_json(&prof)
    }

    /// Generate a subtle nocturnal moonlight hillshade RGBA8 image from the inner bare DEM.
    /// Row order is top-down (`row 0 = North`) for direct HTML `<canvas>` / MapLibre upload.
    pub fn compute_hillshade_rgba(&self, stride: u32) -> Vec<u8> {
        let ih = &self.pack.inner.header;
        let step = stride.max(1) as usize;
        let out_w = (ih.width as usize).div_ceil(step);
        let out_h = (ih.height as usize).div_ceil(step);
        let mut rgba = vec![0u8; out_w * out_h * 4];
        let iw = ih.width as usize;
        let ih_len = ih.height as usize;
        let cell = ih.cell_size_m * step as f32;

        // Moonlight illumination from NW (315°, alt 32°).
        let lx = -0.600f32;
        let ly = 0.600f32;
        let lz = 0.529f32;
        let flat_dot = lz;
        let inv_hi = 255.0 / (1.0 - flat_dot);
        let inv_sh = 255.0 / flat_dot;
        let feather_x = (out_w as f32 * 0.05).max(1.0);
        let feather_y = (out_h as f32 * 0.05).max(1.0);

        let mut hi_lut = [0u8; 256];
        let mut sh_lut = [0u8; 256];
        for i in 0..256 {
            let t = (i as f32 / 255.0).powf(0.85);
            hi_lut[i] = (t * 165.0).clamp(0.0, 165.0) as u8;
            sh_lut[i] = (t * 195.0).clamp(0.0, 195.0) as u8;
        }

        for oy in 0..out_h {
            let r = (oy * step).min(ih_len - 1);
            let r_s = r.saturating_sub(step);
            let r_n = (r + step).min(ih_len - 1);
            let img_y = (out_h - 1) - oy;
            let ey = (oy.min(out_h - 1 - oy) as f32 / feather_y).clamp(0.0, 1.0);
            for ox in 0..out_w {
                let c = (ox * step).min(iw - 1);
                let zc = self.pack.inner.dem_m[r * iw + c];
                if !zc.is_finite() {
                    continue;
                }
                let mask = self.pack.inner.walk_mask[r * iw + c];
                if (mask & walk_mask::WATER) != 0 {
                    continue;
                }

                let c_w = c.saturating_sub(step);
                let c_e = (c + step).min(iw - 1);
                let zw = self.pack.inner.dem_m[r * iw + c_w];
                let ze = self.pack.inner.dem_m[r * iw + c_e];
                let zs = self.pack.inner.dem_m[r_s * iw + c];
                let zn = self.pack.inner.dem_m[r_n * iw + c];

                let dzdx = if ze.is_finite() && zw.is_finite() {
                    (ze - zw) / (2.0 * cell)
                } else {
                    0.0
                };
                let dzdy = if zn.is_finite() && zs.is_finite() {
                    (zn - zs) / (2.0 * cell)
                } else {
                    0.0
                };

                let nx = -dzdx * 2.6;
                let ny = -dzdy * 2.6;
                let nz = 1.0f32;
                let inv_len = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt();
                let dot = ((nx * lx + ny * ly + nz * lz) * inv_len).clamp(0.0, 1.0);
                let diff = dot - flat_dot;
                if diff.abs() < 0.015 {
                    continue;
                }

                let ex = (ox.min(out_w - 1 - ox) as f32 / feather_x).clamp(0.0, 1.0);
                let edge = ex.min(ey);
                let oidx = (img_y * out_w + ox) * 4;
                if diff > 0.0 {
                    // Transparent slope-only NW moonlight highlight.
                    let lut_idx = (diff * inv_hi).clamp(0.0, 255.0) as usize;
                    let base_a = hi_lut[lut_idx];
                    rgba[oidx] = 186;
                    rgba[oidx + 1] = 230;
                    rgba[oidx + 2] = 253;
                    rgba[oidx + 3] = if edge < 1.0 { (base_a as f32 * edge) as u8 } else { base_a };
                } else {
                    // Transparent slope-only SE midnight shadow.
                    let lut_idx = (-diff * inv_sh).clamp(0.0, 255.0) as usize;
                    let base_a = sh_lut[lut_idx];
                    rgba[oidx] = 4;
                    rgba[oidx + 1] = 8;
                    rgba[oidx + 2] = 22;
                    rgba[oidx + 3] = if edge < 1.0 { (base_a as f32 * edge) as u8 } else { base_a };
                }
            }
        }
        rgba
    }

    /// CPU WASM fallback: run 2D inverse solver and render Moonlight contoured RGBA8.
    pub fn solve_inverse_rgba(
        &self,
        params_json: &str,
        track_json: &str,
        top_k: u32,
    ) -> Result<InverseWasmResult, JsValue> {
        let params: InverseParams =
            serde_json::from_str(params_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let track: Vec<TrackSample> =
            serde_json::from_str(track_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let res = solve_inverse_grid(&self.pack, &params, &track, top_k as usize);
        let rgba = render_moonlight_contours(
            &res.scores,
            res.width as usize,
            res.height as usize,
            res.dirty_rect,
        );
        let meta = InverseOutputMeta {
            width: res.width,
            height: res.height,
            origin_e_m: res.origin_e_m,
            origin_n_m: res.origin_n_m,
            cell_size_m: res.cell_size_m,
            top_candidates: res.top_candidates,
        };
        Ok(InverseWasmResult {
            rgba,
            scores: res.scores,
            best_t_rel_s: res.best_t_rel_s,
            meta_json: to_json(&meta)?,
        })
    }

    // --- WebGPU buffer export helpers (zero duplicate .lpk parsing in JS) ---

    pub fn inner_dem_f32(&self) -> Vec<f32> {
        self.pack.inner.dem_m.clone()
    }

    pub fn inner_walk_mask_u32(&self) -> Vec<u32> {
        let mask = &self.pack.inner.walk_mask;
        let mut out = vec![0u32; mask.len().div_ceil(4)];
        for (i, &b) in mask.iter().enumerate() {
            out[i >> 2] |= (b as u32) << ((i & 3) * 8);
        }
        out
    }

    pub fn inner_surface_pyramid_f32(&self) -> Vec<f32> {
        self.pack.inner.surface_pyramid.data.clone()
    }

    pub fn inner_mip_meta_u32(&self) -> Vec<u32> {
        encode_mip_meta(&self.pack.inner.surface_pyramid)
    }

    pub fn outer_pyramid_f32(&self) -> Vec<f32> {
        self.pack
            .outer
            .as_ref()
            .map(|o| o.pyramid.data.clone())
            .unwrap_or_else(|| vec![f32::NEG_INFINITY; 4])
    }

    pub fn outer_mip_meta_u32(&self) -> Vec<u32> {
        self.pack
            .outer
            .as_ref()
            .map(|o| encode_mip_meta(&o.pyramid))
            .unwrap_or_else(|| vec![1, 1, 0, 0])
    }

    pub fn precompute_sky_clearances_f32(
        &self,
        params_json: &str,
        track_json: &str,
    ) -> Result<Vec<f32>, JsValue> {
        let params: InverseParams =
            serde_json::from_str(params_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let track: Vec<TrackSample> =
            serde_json::from_str(track_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let pre = self.pack.find_precalc_landmark(&params);
        Ok(track
            .iter()
            .map(|s| {
                if let Some(p) = pre {
                    p.sky_clearance_rad(
                        &self.pack,
                        s.az_rad,
                        s.alt_rad,
                        params.target_clearance_radius_m,
                        params.sky_max_range_m,
                    )
                } else {
                    sky_clearance_rad_pyramid(
                        &self.pack,
                        params.target_e_m,
                        params.target_n_m,
                        params.target_z_m,
                        s.az_rad,
                        s.alt_rad,
                        params.refraction_k,
                        true,
                        params.target_clearance_radius_m,
                        params.sky_max_range_m,
                    )
                }
            })
            .collect())
    }

    /// Extract spatially deduplicated top-K pins from GPU-computed `scores` & `best_t_rel_s`.
    pub fn rank_candidates_from_buffers_json(
        &self,
        params_json: &str,
        scores: &[f32],
        best_t_rel_s: &[f32],
        out_w: u32,
        out_h: u32,
        top_k: u32,
    ) -> Result<String, JsValue> {
        let params: InverseParams =
            serde_json::from_str(params_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let hdr = &self.pack.inner.header;
        let stride = params.stride.max(1) as usize;
        let iw = hdr.width as usize;
        let mut cands = Vec::new();

        for oy in 0..out_h as usize {
            let row = (oy * stride).min(hdr.height as usize - 1);
            let n = hdr.row_to_n(row);
            for ox in 0..out_w as usize {
                let idx = oy * out_w as usize + ox;
                let s = scores[idx];
                if s < 0.45 {
                    continue;
                }
                let col = (ox * stride).min(iw - 1);
                let e = hdr.col_to_e(col);
                let de = params.target_e_m - e;
                let dn = params.target_n_m - n;
                let d = (de * de + dn * dn).sqrt();
                let gz = self.pack.inner.dem_m[row * iw + col];
                let mask = self.pack.inner.walk_mask[row * iw + col];
                cands.push(terrain_core::CandidateSpot {
                    e_m: e,
                    n_m: n,
                    ground_z_m: gz,
                    dist_m: d,
                    az_rad: azimuth_rad(de as f64, dn as f64) as f32,
                    target_alt_rad: terrain_core::apparent_alt_rad_f32(
                        params.target_z_m,
                        gz + params.eye_height_m,
                        d,
                        params.refraction_k,
                    ),
                    t_rel_s: best_t_rel_s[idx],
                    sky_clearance_rad: 0.0,
                    score: s,
                    walk_mask: mask,
                });
            }
        }

        cands.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut top = Vec::with_capacity(top_k as usize);
        let min_sep2 = 150.0_f32 * 150.0_f32;
        for c in cands {
            if top.len() >= top_k as usize {
                break;
            }
            if !top
                .iter()
                .any(|p: &terrain_core::CandidateSpot| (p.e_m - c.e_m).powi(2) + (p.n_m - c.n_m).powi(2) < min_sep2)
            {
                top.push(c);
            }
        }
        to_json(&top)
    }

    /// Rank and spatially deduplicate (`min_sep = 150 m`) only compacted GPU candidates
    /// (`score >= 0.45`), avoiding transferring full-grid `scores`/`best_t_rel_s` buffers.
    pub fn rank_compact_candidates_json(
        &self,
        params_json: &str,
        out_indices: &[u32],
        scores: &[f32],
        t_rel_s: &[f32],
        out_w: u32,
        top_k: u32,
    ) -> Result<String, JsValue> {
        if out_w == 0 {
            return Ok("[]".to_string());
        }
        let params: InverseParams =
            serde_json::from_str(params_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let hdr = &self.pack.inner.header;
        let stride = params.stride.max(1) as usize;
        let iw = hdr.width as usize;
        let ih = hdr.height as usize;
        let ow = out_w as usize;
        let n = out_indices.len().min(scores.len()).min(t_rel_s.len());
        let mut cands = Vec::with_capacity(n);

        for i in 0..n {
            let s = scores[i];
            if s < 0.45 {
                continue;
            }
            let idx = out_indices[i] as usize;
            let ox = idx % ow;
            let oy = idx / ow;
            let row = (oy * stride).min(ih - 1);
            let col = (ox * stride).min(iw - 1);
            let e = hdr.col_to_e(col);
            let n_m = hdr.row_to_n(row);
            let de = params.target_e_m - e;
            let dn = params.target_n_m - n_m;
            let d = (de * de + dn * dn).sqrt();
            let gz = self.pack.inner.dem_m[row * iw + col];
            let mask = self.pack.inner.walk_mask[row * iw + col];
            cands.push(terrain_core::CandidateSpot {
                e_m: e,
                n_m,
                ground_z_m: gz,
                dist_m: d,
                az_rad: azimuth_rad(de as f64, dn as f64) as f32,
                target_alt_rad: terrain_core::apparent_alt_rad_f32(
                    params.target_z_m,
                    gz + params.eye_height_m,
                    d,
                    params.refraction_k,
                ),
                t_rel_s: t_rel_s[i],
                sky_clearance_rad: 0.0,
                score: s,
                walk_mask: mask,
            });
        }

        cands.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut top = Vec::with_capacity(top_k as usize);
        let min_sep2 = 150.0_f32 * 150.0_f32;
        for c in cands {
            if top.len() >= top_k as usize {
                break;
            }
            if !top.iter().any(|p: &terrain_core::CandidateSpot| {
                (p.e_m - c.e_m).powi(2) + (p.n_m - c.n_m).powi(2) < min_sep2
            }) {
                top.push(c);
            }
        }
        to_json(&top)
    }
}

#[wasm_bindgen]
pub struct InverseWasmResult {
    rgba: Vec<u8>,
    scores: Vec<f32>,
    best_t_rel_s: Vec<f32>,
    meta_json: String,
}

#[wasm_bindgen]
impl InverseWasmResult {
    pub fn rgba(&self) -> Vec<u8> {
        self.rgba.clone()
    }
    pub fn scores(&self) -> Vec<f32> {
        self.scores.clone()
    }
    pub fn best_t_rel_s(&self) -> Vec<f32> {
        self.best_t_rel_s.clone()
    }
    pub fn meta_json(&self) -> String {
        self.meta_json.clone()
    }
}

/// CPU parity mirror of `shaders/common.wgsl::moonlight_contour_rgba`,
/// skipping empty buffers and clamping iteration to the expanded `dirty_rect`.
fn render_moonlight_contours(
    scores: &[f32],
    w: usize,
    h: usize,
    dirty_rect: Option<[u32; 4]>,
) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 4];
    let Some([rx0, ry0, rx1, ry1]) = dirty_rect else {
        return out;
    };
    if w == 0 || h == 0 {
        return out;
    }
    let x_start = (rx0.saturating_sub(1) as usize).min(w - 1);
    let x_end = (rx1 as usize).min(w - 1);
    let y_start = (ry0.saturating_sub(1) as usize).min(h - 1);
    let y_end = (ry1 as usize).min(h - 1);
    for y in y_start..=y_end {
        let img_y = (h - 1) - y;
        let row_off = y * w;
        let out_row_off = img_y * w;
        for x in x_start..=x_end {
            let s = scores[row_off + x];
            if s < 0.25 {
                continue;
            }
            let sr = if x + 1 < w { scores[row_off + x + 1] } else { 0.0 };
            let su = if y + 1 < h { scores[row_off + w + x] } else { 0.0 };

            let (mut r, mut g, mut b, mut a) = if s >= 0.86 {
                (254u8, 243u8, 199u8, 200u8) // pale moonlight gold
            } else if s >= 0.68 {
                (186u8, 230u8, 253u8, 160u8) // lunar silver-blue
            } else if s >= 0.48 {
                (56u8, 189u8, 248u8, 118u8) // indigo cyan
            } else {
                (30u8, 64u8, 175u8, 64u8) // deep twilight halo
            };

            let e50 = (s >= 0.50) != (sr >= 0.50) || (s >= 0.50) != (su >= 0.50);
            let e70 = (s >= 0.70) != (sr >= 0.70) || (s >= 0.70) != (su >= 0.70);
            let e90 = (s >= 0.90) != (sr >= 0.90) || (s >= 0.90) != (su >= 0.90);
            if e90 {
                (r, g, b, a) = (254, 240, 138, 255);
            } else if e70 {
                (r, g, b, a) = (224, 242, 254, 250);
            } else if e50 {
                (r, g, b, a) = (56, 189, 248, 242);
            }

            let o = (out_row_off + x) * 4;
            out[o] = r;
            out[o + 1] = g;
            out[o + 2] = b;
            out[o + 3] = a;
        }
    }
    out
}

fn span_bounds(day_starts_utc_ms: &[f64], day_durations_s: &[f64], n: usize) -> (i64, i64) {
    let mut min_start = i64::MAX;
    let mut max_end = i64::MIN;
    for i in 0..n {
        let s = day_starts_utc_ms[i] as i64;
        let e = s + (day_durations_s[i] as i64).max(0) * 1_000;
        if s < min_start {
            min_start = s;
        }
        if e > max_end {
            max_end = e;
        }
    }
    (min_start, max_end.max(min_start))
}

fn encode_mip_meta(pyr: &MaxMipPyramid) -> Vec<u32> {
    let mut out = Vec::with_capacity(pyr.levels.len() * 4);
    for l in &pyr.levels {
        out.push(l.width);
        out.push(l.height);
        out.push(l.offset as u32);
        out.push(0);
    }
    out
}

fn parse_body(body: &str) -> Result<CelestialBody, JsValue> {
    match body {
        "sun" => Ok(CelestialBody::Sun),
        "moon" => Ok(CelestialBody::Moon),
        other => Err(JsValue::from_str(&format!(
            "unsupported celestial body '{other}'; expected 'sun' or 'moon'"
        ))),
    }
}

fn to_json<T: Serialize>(value: &T) -> Result<String, JsValue> {
    serde_json::to_string(value).map_err(|e| JsValue::from_str(&e.to_string()))
}
