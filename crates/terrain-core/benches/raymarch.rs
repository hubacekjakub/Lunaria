use astro_core::{
    day_ephemeris_summary, sample_horizon_track, CelestialBody, FastEphemerisWindow, GeoPoint,
    ObserverGeo, SolarEphemerisProvider,
};
use criterion::{criterion_group, criterion_main, Criterion};
use std::path::Path;
use terrain_core::{
    horizon::{compute_horizon_naive, compute_horizon_pyramid, HorizonConfig},
    inverse::{solve_inverse_grid, summarize_day_alignment, InverseParams},
    synthetic::build_flat_curvature_plane,
    LocalityPack,
};

fn bench_horizon_360(c: &mut Criterion) {
    let flat = build_flat_curvature_plane();
    let cfg = HorizonConfig {
        bins: 360,
        refraction_k: 0.13,
        eye_height_m: 1.7,
        include_canopy: true,
        max_range_m: 45_000.0,
    };

    let mut group = c.benchmark_group("horizon_360_flat_45km");
    group.sample_size(20);
    group.bench_function("naive", |b| {
        b.iter(|| compute_horizon_naive(&flat, 0.0, 0.0, cfg))
    });
    group.bench_function("pyramid", |b| {
        b.iter(|| compute_horizon_pyramid(&flat, 0.0, 0.0, cfg))
    });
    group.finish();

    let palava_path = Path::new("../../web/public/packs/palava.v1.lpk");
    if palava_path.exists() {
        let bytes = std::fs::read(palava_path).expect("read palava.v1.lpk");
        let palava_pre = LocalityPack::from_bytes(&bytes).expect("decode palava.v1.lpk");
        let mut palava_dyn = palava_pre.clone();
        palava_dyn.precalc_landmarks.clear();
        let mut pgroup = c.benchmark_group("horizon_360_palava_45km");
        pgroup.sample_size(20);
        pgroup.bench_function("naive", |b| {
            b.iter(|| compute_horizon_naive(&palava_dyn, 0.0, 0.0, cfg))
        });
        pgroup.bench_function("pyramid", |b| {
            b.iter(|| compute_horizon_pyramid(&palava_dyn, 0.0, 0.0, cfg))
        });
        pgroup.finish();

        // Build landmark params matching real_alignments.rs for Děvičky.
        let lm = &palava_dyn.metadata.landmarks[0];
        let enu = palava_dyn.origin.geodetic_to_enu(GeoPoint {
            lat_deg: lm.lat_deg,
            lon_deg: lm.lon_deg,
            elev_ellipsoidal_m: palava_dyn.origin.elev_ellipsoidal_m(),
        });
        let gz = palava_dyn
            .sample_ground_z(enu.east_m as f32, enu.north_m as f32)
            .unwrap_or(lm.base_elev_m as f32);
        let tz = gz + ((lm.top_elev_m - lm.base_elev_m).max(8.0) as f32) * 0.6;
        let obs = ObserverGeo {
            lat_deg: lm.lat_deg,
            lon_deg: lm.lon_deg,
            elev_ellipsoidal_m: gz as f64 + palava_dyn.origin.geoid_undulation_m,
        };
        let params = InverseParams {
            stride: 1,
            target_clearance_radius_m: 65.0,
            ..InverseParams::for_target(
                enu.east_m as f32,
                enu.north_m as f32,
                tz,
                lm.default_min_dist_m as f32,
                lm.default_max_dist_m as f32,
            )
        };

        let provider = SolarEphemerisProvider::new();
        let base_day_ms = 1_781_049_600_000i64; // 2026-06-10 00:00 UTC
        let single_track = sample_horizon_track(
            &provider,
            CelestialBody::Sun,
            &obs,
            base_day_ms,
            -1.0,
            10.0,
            60,
        );

        let mut igroup = c.benchmark_group("inverse_grid_palava_1200x1200");
        igroup.sample_size(10);
        igroup.bench_function("dynamic", |b| {
            b.iter(|| solve_inverse_grid(&palava_dyn, &params, &single_track, 10))
        });
        igroup.bench_function("precalculated", |b| {
            b.iter(|| solve_inverse_grid(&palava_pre, &params, &single_track, 10))
        });
        igroup.finish();

        // Precompute 31 daily tracks so the benchmark measures pure terrain calendar cost.
        let month_tracks: Vec<_> = (0..31u32)
            .map(|d| {
                sample_horizon_track(
                    &provider,
                    CelestialBody::Sun,
                    &obs,
                    base_day_ms + (d as i64) * 86_400_000,
                    -1.0,
                    10.0,
                    60,
                )
            })
            .collect();

        let mut cgroup = c.benchmark_group("calendar_31d_palava");
        cgroup.sample_size(10);
        cgroup.bench_function("dynamic", |b| {
            b.iter(|| {
                month_tracks
                    .iter()
                    .enumerate()
                    .map(|(i, tr)| summarize_day_alignment(&palava_dyn, &params, tr, i as u32 + 1))
                    .collect::<Vec<_>>()
            })
        });
        cgroup.bench_function("precalculated", |b| {
            b.iter(|| {
                month_tracks
                    .iter()
                    .enumerate()
                    .map(|(i, tr)| summarize_day_alignment(&palava_pre, &params, tr, i as u32 + 1))
                    .collect::<Vec<_>>()
            })
        });
        cgroup.finish();

        // Full end-to-end 31-day calendar sweep (ephemeris + terrain alignment).
        let mut egroup = c.benchmark_group("calendar_31d_e2e_palava");
        egroup.sample_size(10);
        egroup.bench_function("exact_ephem_dynamic", |b| {
            b.iter(|| {
                (0..31u32)
                    .map(|d| {
                        let start_ms = base_day_ms + (d as i64) * 86_400_000;
                        let (_sum, tr) = day_ephemeris_summary(
                            &provider,
                            CelestialBody::Moon,
                            &obs,
                            d + 1,
                            start_ms,
                            86_400,
                            0.0,
                            5.0,
                            180,
                        );
                        summarize_day_alignment(&palava_dyn, &params, &tr, d + 1)
                    })
                    .collect::<Vec<_>>()
            })
        });
        egroup.bench_function("fast_ephem_precalc", |b| {
            b.iter(|| {
                let win = FastEphemerisWindow::for_observer_span(
                    obs,
                    base_day_ms,
                    base_day_ms + 31 * 86_400_000,
                );
                (0..31u32)
                    .map(|d| {
                        let start_ms = base_day_ms + (d as i64) * 86_400_000;
                        let (_sum, tr) = win.day_summary_and_track(
                            CelestialBody::Moon,
                            d + 1,
                            start_ms,
                            86_400,
                            0.0,
                            5.0,
                            180,
                        );
                        summarize_day_alignment(&palava_pre, &params, &tr, d + 1)
                    })
                    .collect::<Vec<_>>()
            })
        });
        let params_s3 = InverseParams { stride: 3, ..params };
        egroup.bench_function("exact_ephem_dynamic_stride3", |b| {
            b.iter(|| {
                (0..31u32)
                    .map(|d| {
                        let start_ms = base_day_ms + (d as i64) * 86_400_000;
                        let (_sum, tr) = day_ephemeris_summary(
                            &provider,
                            CelestialBody::Moon,
                            &obs,
                            d + 1,
                            start_ms,
                            86_400,
                            0.0,
                            5.0,
                            180,
                        );
                        summarize_day_alignment(&palava_dyn, &params_s3, &tr, d + 1)
                    })
                    .collect::<Vec<_>>()
            })
        });
        egroup.bench_function("fast_ephem_precalc_stride3", |b| {
            b.iter(|| {
                let win = FastEphemerisWindow::for_observer_span(
                    obs,
                    base_day_ms,
                    base_day_ms + 31 * 86_400_000,
                );
                (0..31u32)
                    .map(|d| {
                        let start_ms = base_day_ms + (d as i64) * 86_400_000;
                        let (_sum, tr) = win.day_summary_and_track(
                            CelestialBody::Moon,
                            d + 1,
                            start_ms,
                            86_400,
                            0.0,
                            5.0,
                            180,
                        );
                        summarize_day_alignment(&palava_pre, &params_s3, &tr, d + 1)
                    })
                    .collect::<Vec<_>>()
            })
        });
        egroup.finish();
    }
}

criterion_group!(benches, bench_horizon_360);
criterion_main!(benches);
