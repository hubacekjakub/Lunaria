use criterion::{criterion_group, criterion_main, Criterion};
use std::path::Path;
use terrain_core::{
    horizon::{compute_horizon_naive, compute_horizon_pyramid, HorizonConfig},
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
        let palava = LocalityPack::from_bytes(&bytes).expect("decode palava.v1.lpk");
        let mut pgroup = c.benchmark_group("horizon_360_palava_45km");
        pgroup.sample_size(20);
        pgroup.bench_function("naive", |b| {
            b.iter(|| compute_horizon_naive(&palava, 0.0, 0.0, cfg))
        });
        pgroup.bench_function("pyramid", |b| {
            b.iter(|| compute_horizon_pyramid(&palava, 0.0, 0.0, cfg))
        });
        pgroup.finish();
    }
}

criterion_group!(benches, bench_horizon_360);
criterion_main!(benches);
