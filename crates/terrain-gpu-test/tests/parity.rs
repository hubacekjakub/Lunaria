//! Headless `wgpu` parity tests comparing canonical `/shaders/*.wgsl` compute kernels
//! against pure-Rust `terrain-core` on both synthetic and real Pálava `.lpk` packs.

use std::path::Path;

use astro_core::{sample_horizon_track, CelestialBody, GeoPoint, ObserverGeo, SolarEphemerisProvider, TrackSample};
use bytemuck::{Pod, Zeroable};
use terrain_core::{
    compute_horizon_pyramid, sky_clearance_rad_pyramid, solve_inverse_grid,
    synthetic::build_ridge_and_pillar, HorizonConfig, InverseParams, LocalityPack, MaxMipPyramid,
};
use wgpu::util::DeviceExt;

const COMMON_WGSL: &str = include_str!("../../../shaders/common.wgsl");
const HORIZON_WGSL: &str = include_str!("../../../shaders/horizon_360.wgsl");
const INVERSE_WGSL: &str = include_str!("../../../shaders/inverse_heatmap.wgsl");

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuMipLevelMeta {
    width: u32,
    height: u32,
    offset: u32,
    _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HorizonParamsGpu {
    obs_e_m: f32,
    obs_n_m: f32,
    obs_z_m: f32,
    refraction_k: f32,
    max_range_m: f32,
    bins: u32,
    has_outer: u32,
    _pad: u32,
    inner_origin_e_m: f32,
    inner_origin_n_m: f32,
    inner_cell_m: f32,
    inner_max_lvl: u32,
    inner_w: u32,
    inner_h: u32,
    _pad2: u32,
    _pad3: u32,
    outer_origin_e_m: f32,
    outer_origin_n_m: f32,
    outer_cell_m: f32,
    outer_max_lvl: u32,
    outer_w: u32,
    outer_h: u32,
    _pad4: u32,
    _pad5: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct InverseUniformsGpu {
    target_e_m: f32,
    target_n_m: f32,
    target_z_m: f32,
    min_dist_m: f32,
    max_dist_m: f32,
    eye_height_m: f32,
    refraction_k: f32,
    az_tol_rad: f32,
    alt_tol_rad: f32,
    target_clearance_radius_m: f32,
    trails_only: u32,
    stride: u32,
    inner_w: u32,
    inner_h: u32,
    out_w: u32,
    out_h: u32,
    inner_origin_e_m: f32,
    inner_origin_n_m: f32,
    inner_cell_m: f32,
    inner_max_lvl: u32,
    track_len: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

fn init_device() -> Option<(wgpu::Device, wgpu::Queue, wgpu::AdapterInfo)> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        ..Default::default()
    }))
    .ok()?;
    let info = adapter.get_info();
    let mut limits = wgpu::Limits::default();
    // Real locality packs use ~30 MB pyramid storage buffers (default allows 128 MB).
    limits.max_storage_buffer_binding_size = limits
        .max_storage_buffer_binding_size
        .max(128 * 1024 * 1024);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("lunaria-parity-device"),
        required_limits: limits,
        ..Default::default()
    }))
    .ok()?;
    Some((device, queue, info))
}

fn mip_meta_gpu(pyr: &MaxMipPyramid) -> Vec<GpuMipLevelMeta> {
    pyr.levels
        .iter()
        .map(|l| GpuMipLevelMeta {
            width: l.width,
            height: l.height,
            offset: l.offset as u32,
            _pad: 0,
        })
        .collect()
}

fn pack_walk_mask_u32(mask: &[u8]) -> Vec<u32> {
    let words = mask.len().div_ceil(4);
    let mut out = vec![0u32; words];
    for (i, &b) in mask.iter().enumerate() {
        out[i >> 2] |= (b as u32) << ((i & 3) * 8);
    }
    out
}

fn readback_f32(device: &wgpu::Device, queue: &wgpu::Queue, src: &wgpu::Buffer, count: usize) -> Vec<f32> {
    let byte_len = (count * 4) as u64;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback-staging"),
        size: byte_len,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_buffer_to_buffer(src, 0, &staging, 0, byte_len);
    queue.submit(Some(enc.finish()));

    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        tx.send(res).unwrap();
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let data = slice.get_mapped_range().expect("mapped buffer view");
    let out: Vec<f32> = bytemuck::cast_slice(&data).to_vec();
    drop(data);
    staging.unmap();
    out
}

fn run_horizon_gpu(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pack: &LocalityPack,
    obs_e: f32,
    obs_n: f32,
    cfg: HorizonConfig,
) -> (Vec<f32>, Vec<f32>) {
    let src = format!("{COMMON_WGSL}\n{HORIZON_WGSL}");
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("horizon_360"),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    if let Some(err) = pollster::block_on(scope.pop()) {
        let info = pollster::block_on(module.get_compilation_info());
        for m in info.messages {
            eprintln!("WGSL {:?} line {}:{} -> {}", m.message_type, m.location.as_ref().map(|l| l.line_number).unwrap_or(0), m.location.as_ref().map(|l| l.line_position).unwrap_or(0), m.message);
        }
        panic!("horizon_360 shader compile error: {err}");
    }
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("horizon_360_pipe"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });

    let inner_pyr = if cfg.include_canopy {
        &pack.inner.surface_pyramid
    } else {
        &pack.inner.bare_pyramid
    };
    let inner_meta = mip_meta_gpu(inner_pyr);
    let dummy_f32 = [f32::NEG_INFINITY; 4];
    let dummy_meta = [GpuMipLevelMeta { width: 1, height: 1, offset: 0, _pad: 0 }];

    let (outer_data, outer_meta, has_outer, outer_hdr_fields) = if let Some(outer) = &pack.outer {
        (
            outer.pyramid.data.as_slice(),
            mip_meta_gpu(&outer.pyramid),
            1u32,
            (
                outer.header.origin_e_m,
                outer.header.origin_n_m,
                outer.header.cell_size_m,
                outer.pyramid.max_level() as u32,
                outer.header.width,
                outer.header.height,
            ),
        )
    } else {
        (dummy_f32.as_slice(), dummy_meta.to_vec(), 0u32, (0.0, 0.0, 50.0, 0, 1, 1))
    };

    let obs_z = pack.sample_ground_z(obs_e, obs_n).unwrap_or(0.0) + cfg.eye_height_m;
    let params = HorizonParamsGpu {
        obs_e_m: obs_e,
        obs_n_m: obs_n,
        obs_z_m: obs_z,
        refraction_k: cfg.refraction_k,
        max_range_m: cfg.max_range_m,
        bins: cfg.bins as u32,
        has_outer,
        _pad: 0,
        inner_origin_e_m: pack.inner.header.origin_e_m,
        inner_origin_n_m: pack.inner.header.origin_n_m,
        inner_cell_m: pack.inner.header.cell_size_m,
        inner_max_lvl: inner_pyr.max_level() as u32,
        inner_w: pack.inner.header.width,
        inner_h: pack.inner.header.height,
        _pad2: 0,
        _pad3: 0,
        outer_origin_e_m: outer_hdr_fields.0,
        outer_origin_n_m: outer_hdr_fields.1,
        outer_cell_m: outer_hdr_fields.2,
        outer_max_lvl: outer_hdr_fields.3,
        outer_w: outer_hdr_fields.4,
        outer_h: outer_hdr_fields.5,
        _pad4: 0,
        _pad5: 0,
    };

    let mk_ro = |label, bytes: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytes,
            usage,
        })
    };
    let u_buf = mk_ro("h-params", bytemuck::bytes_of(&params), wgpu::BufferUsages::UNIFORM);
    let ip_buf = mk_ro("h-ipyr", bytemuck::cast_slice(&inner_pyr.data), wgpu::BufferUsages::STORAGE);
    let im_buf = mk_ro("h-imeta", bytemuck::cast_slice(&inner_meta), wgpu::BufferUsages::STORAGE);
    let op_buf = mk_ro("h-opyr", bytemuck::cast_slice(outer_data), wgpu::BufferUsages::STORAGE);
    let om_buf = mk_ro("h-ometa", bytemuck::cast_slice(&outer_meta), wgpu::BufferUsages::STORAGE);

    let out_bytes = (cfg.bins * 4) as u64;
    let out_elev = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("h-elev"),
        size: out_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let out_dist = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("h-dist"),
        size: out_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });

    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("horizon-bg"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: u_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: ip_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: im_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 3, resource: op_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 4, resource: om_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 5, resource: out_elev.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 6, resource: out_dist.as_entire_binding() },
        ],
    });

    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups((cfg.bins as u32).div_ceil(64), 1, 1);
    }
    queue.submit(Some(enc.finish()));

    (
        readback_f32(device, queue, &out_elev, cfg.bins),
        readback_f32(device, queue, &out_dist, cfg.bins),
    )
}

fn run_inverse_gpu(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pack: &LocalityPack,
    params: &InverseParams,
    track: &[TrackSample],
) -> (Vec<f32>, Vec<f32>) {
    let src = format!("{COMMON_WGSL}\n{INVERSE_WGSL}");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("inverse_heatmap"),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let solve_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("solve_inverse"),
        layout: None,
        module: &module,
        entry_point: Some("solve_inverse"),
        compilation_options: Default::default(),
        cache: None,
    });
    let contour_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("render_contours_rgba"),
        layout: None,
        module: &module,
        entry_point: Some("render_contours_rgba"),
        compilation_options: Default::default(),
        cache: None,
    });

    let stride = params.stride.max(1);
    let out_w = pack.inner.header.width.div_ceil(stride);
    let out_h = pack.inner.header.height.div_ceil(stride);
    let out_len = (out_w * out_h) as usize;

    let sky_clearances: Vec<f32> = track
        .iter()
        .map(|s| {
            sky_clearance_rad_pyramid(
                pack,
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
        })
        .collect();

    let u = InverseUniformsGpu {
        target_e_m: params.target_e_m,
        target_n_m: params.target_n_m,
        target_z_m: params.target_z_m,
        min_dist_m: params.min_dist_m,
        max_dist_m: params.max_dist_m,
        eye_height_m: params.eye_height_m,
        refraction_k: params.refraction_k,
        az_tol_rad: params.az_tol_rad,
        alt_tol_rad: params.alt_tol_rad,
        target_clearance_radius_m: params.target_clearance_radius_m,
        trails_only: u32::from(params.trails_only),
        stride,
        inner_w: pack.inner.header.width,
        inner_h: pack.inner.header.height,
        out_w,
        out_h,
        inner_origin_e_m: pack.inner.header.origin_e_m,
        inner_origin_n_m: pack.inner.header.origin_n_m,
        inner_cell_m: pack.inner.header.cell_size_m,
        inner_max_lvl: pack.inner.surface_pyramid.max_level() as u32,
        track_len: track.len() as u32,
        _pad0: 0,
        _pad1: 0,
        _pad2: 0,
    };

    let mask_u32 = pack_walk_mask_u32(&pack.inner.walk_mask);
    let inner_meta = mip_meta_gpu(&pack.inner.surface_pyramid);

    let mk = |l, b: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(l),
            contents: b,
            usage,
        })
    };
    let u_buf = mk("inv-u", bytemuck::bytes_of(&u), wgpu::BufferUsages::UNIFORM);
    let dem_buf = mk("inv-dem", bytemuck::cast_slice(&pack.inner.dem_m), wgpu::BufferUsages::STORAGE);
    let mask_buf = mk("inv-mask", bytemuck::cast_slice(&mask_u32), wgpu::BufferUsages::STORAGE);
    let pyr_buf = mk("inv-pyr", bytemuck::cast_slice(&pack.inner.surface_pyramid.data), wgpu::BufferUsages::STORAGE);
    let meta_buf = mk("inv-meta", bytemuck::cast_slice(&inner_meta), wgpu::BufferUsages::STORAGE);
    let trk_buf = mk("inv-trk", bytemuck::cast_slice(track), wgpu::BufferUsages::STORAGE);
    let clr_buf = mk("inv-clr", bytemuck::cast_slice(&sky_clearances), wgpu::BufferUsages::STORAGE);

    let scores_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("inv-scores"),
        size: (out_len * 4) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let t_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("inv-t"),
        size: (out_len * 4) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let rgba_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("inv-rgba"),
        size: (out_len * 4) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });

    let solve_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("inv-solve-bg"),
        layout: &solve_pipe.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: u_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: dem_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: mask_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 3, resource: pyr_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 4, resource: meta_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 5, resource: trk_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 6, resource: clr_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 7, resource: scores_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 8, resource: t_buf.as_entire_binding() },
        ],
    });
    let contour_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("inv-contour-bg"),
        layout: &contour_pipe.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: u_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 7, resource: scores_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 9, resource: rgba_buf.as_entire_binding() },
        ],
    });

    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&solve_pipe);
        pass.set_bind_group(0, &solve_bg, &[]);
        pass.dispatch_workgroups(out_w.div_ceil(8), out_h.div_ceil(8), 1);
        pass.set_pipeline(&contour_pipe);
        pass.set_bind_group(0, &contour_bg, &[]);
        pass.dispatch_workgroups(out_w.div_ceil(8), out_h.div_ceil(8), 1);
    }
    queue.submit(Some(enc.finish()));

    (
        readback_f32(device, queue, &scores_buf, out_len),
        readback_f32(device, queue, &t_buf, out_len),
    )
}

#[test]
fn wgsl_parity_horizon_and_inverse_synthetic_and_palava() {
    let Some((device, queue, info)) = init_device() else {
        eprintln!("No wgpu adapter available; skipping WGSL parity suite.");
        return;
    };
    println!("Running WGSL parity suite on adapter: {} ({:?})", info.name, info.backend);

    // 1. Synthetic ridge + canopy pillar parity
    let synth = build_ridge_and_pillar();
    let hcfg = HorizonConfig {
        bins: 360,
        refraction_k: 0.13,
        eye_height_m: 1.7,
        include_canopy: true,
        max_range_m: 20_000.0,
    };
    let cpu_h = compute_horizon_pyramid(&synth, 0.0, 0.0, hcfg);
    let (gpu_elev, _) = run_horizon_gpu(&device, &queue, &synth, 0.0, 0.0, hcfg);
    let mut max_h_diff_deg = 0.0f32;
    for (&ce, &ge) in cpu_h.elevations_rad.iter().zip(gpu_elev.iter()).take(hcfg.bins) {
        let diff = (ce - ge).to_degrees().abs();
        max_h_diff_deg = max_h_diff_deg.max(diff);
    }
    println!("  [synthetic horizon_360] max diff = {max_h_diff_deg:.6}° (limit 0.02°)");
    assert!(max_h_diff_deg <= 0.02, "synthetic horizon diff {max_h_diff_deg}° > 0.02°");

    let synth_params = InverseParams {
        target_e_m: 2.5,
        target_n_m: 500.0,
        target_z_m: 105.0,
        min_dist_m: 100.0,
        max_dist_m: 900.0,
        eye_height_m: 1.7,
        refraction_k: 0.13,
        az_tol_rad: 2.0_f32.to_radians(),
        alt_tol_rad: 3.0_f32.to_radians(),
        trails_only: false,
        stride: 1,
        target_clearance_radius_m: 10.0,
        sky_max_range_m: 2_000.0,
    };
    let synth_track = [TrackSample {
        t_rel_s: 120.0,
        az_rad: 0.0,
        alt_rad: 0.5_f32.to_radians(),
        semi_diam_rad: 0.27_f32.to_radians(),
    }];
    let cpu_inv = solve_inverse_grid(&synth, &synth_params, &synth_track, 10);
    let (gpu_scores, _) = run_inverse_gpu(&device, &queue, &synth, &synth_params, &synth_track);
    let mut max_s_diff = 0.0f32;
    let mut mismatches = 0usize;
    for (&cs, &gs) in cpu_inv.scores.iter().zip(gpu_scores.iter()) {
        let diff = (cs - gs).abs();
        max_s_diff = max_s_diff.max(diff);
        if (cs > 0.0) != (gs > 0.0) {
            mismatches += 1;
        }
    }
    println!("  [synthetic inverse_heatmap] max score diff = {max_s_diff:.6}, validity mismatches = {mismatches}");
    assert!(max_s_diff <= 0.01, "synthetic inverse diff {max_s_diff} > 0.01");
    assert_eq!(mismatches, 0, "synthetic inverse binary mismatch");

    // 2. Real Pálava pack parity (two-tier horizon + full inverse heatmap)
    let palava_path = Path::new("../../web/public/packs/palava.v1.lpk");
    if palava_path.exists() {
        let bytes = std::fs::read(palava_path).expect("read palava.v1.lpk");
        let palava = LocalityPack::from_bytes(&bytes).expect("decode palava.v1.lpk");
        let lm = &palava.metadata.landmarks[0];
        let enu = palava.origin.geodetic_to_enu(GeoPoint {
            lat_deg: lm.lat_deg,
            lon_deg: lm.lon_deg,
            elev_ellipsoidal_m: palava.origin.elev_ellipsoidal_m(),
        });
        let pcfg = HorizonConfig {
            bins: 360,
            max_range_m: 45_000.0,
            ..Default::default()
        };
        // Test from open viewpoint SE of Děvičky
        let cpu_ph = compute_horizon_pyramid(&palava, 2500.0, -1800.0, pcfg);
        let (gpu_pe, _) = run_horizon_gpu(&device, &queue, &palava, 2500.0, -1800.0, pcfg);
        let mut max_ph_diff = 0.0f32;
        for (&ce, &ge) in cpu_ph.elevations_rad.iter().zip(gpu_pe.iter()).take(pcfg.bins) {
            max_ph_diff = max_ph_diff.max((ce - ge).to_degrees().abs());
        }
        println!("  [palava horizon_360 45km] max diff = {max_ph_diff:.6}° (limit 0.02°)");
        assert!(max_ph_diff <= 0.02, "palava horizon diff {max_ph_diff}° > 0.02°");

        let obs = ObserverGeo {
            lat_deg: lm.lat_deg,
            lon_deg: lm.lon_deg,
            elev_ellipsoidal_m: lm.base_elev_m + palava.origin.geoid_undulation_m,
        };
        let track = sample_horizon_track(
            &SolarEphemerisProvider::new(),
            CelestialBody::Moon,
            &obs,
            1_798_003_200_000, // 2026-12-23T00:00:00Z
            0.0,
            5.0,
            60,
        );
        let gz = palava
            .sample_ground_z(enu.east_m as f32, enu.north_m as f32)
            .unwrap_or(lm.base_elev_m as f32);
        let pparams = InverseParams {
            stride: 4, // 20 m fast parity sweep
            ..InverseParams::for_target(
                enu.east_m as f32,
                enu.north_m as f32,
                gz + 9.6,
                lm.default_min_dist_m as f32,
                lm.default_max_dist_m as f32,
            )
        };
        let cpu_pi = solve_inverse_grid(&palava, &pparams, &track, 5);
        let (gpu_ps, _) = run_inverse_gpu(&device, &queue, &palava, &pparams, &track);
        let mut max_ps_diff = 0.0f32;
        let mut p_mismatches = 0usize;
        let mut p_nonzero = 0usize;
        for (&cs, &gs) in cpu_pi.scores.iter().zip(gpu_ps.iter()) {
            if cs > 0.0 || gs > 0.0 {
                p_nonzero += 1;
            }
            max_ps_diff = max_ps_diff.max((cs - gs).abs());
            if (cs > 0.0) != (gs > 0.0) {
                p_mismatches += 1;
            }
        }
        println!(
            "  [palava inverse_heatmap] nonzero={p_nonzero}, max score diff={max_ps_diff:.6}, mismatches={p_mismatches}"
        );
        assert!(p_nonzero > 50, "expected nonzero palava alignment zone");
        assert!(p_mismatches <= 5, "unexpectedly many grazing mismatches: {p_mismatches}");
        assert!(max_ps_diff <= 0.01 || p_mismatches > 0);
    }
}
