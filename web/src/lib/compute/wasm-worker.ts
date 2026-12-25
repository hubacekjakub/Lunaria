// Dedicated Web Worker owning the sole pure-Rust `terrain-wasm` LocalityEngine.
// ALL heavy WASM work (zstd decode, pyramid build, hillshade, ephemeris sweeps,
// sky clearances, candidate ranking, trail snapping, and CPU fallback solves)
// runs off the main thread so the UI stays 100% responsive with zero duplicate RAM.

import initWasm, { LocalityEngine } from '../wasm-pkg/terrain_wasm.js';

let engine: LocalityEngine | null = null;
let initialized = false;

self.onmessage = async (ev: MessageEvent) => {
  const { id, type, payload } = ev.data;
  try {
    if (!initialized) {
      await initWasm();
      initialized = true;
    }

    if (type === 'load') {
      const bytes = new Uint8Array(payload.bytes as ArrayBuffer);
      engine?.free();
      engine = new LocalityEngine(bytes);

      const metadata = JSON.parse(engine.metadata_json());
      const origin = JSON.parse(engine.origin_json());
      const bounds = JSON.parse(engine.bounds_wgs84_json());
      const innerCellM = engine.inner_cell_m();
      const rawStride = Number(payload.hillshadeStride ?? 0);
      const effectiveStride = rawStride > 0 ? rawStride : innerCellM >= 9.5 ? 2 : 4;

      const hillRgba = engine.compute_hillshade_rgba(effectiveStride);
      const rawIw = engine.inner_width();
      const rawIh = engine.inner_height();
      const hw = Math.ceil(rawIw / effectiveStride);
      const hh = Math.ceil(rawIh / effectiveStride);

      // Downsampled 3D viewfinder terrain buffers (computed off-thread).
      const vfInnerStride = innerCellM >= 9.5 ? 4 : 8;
      const vfOuterStride = innerCellM >= 9.5 ? 4 : 8;
      const hasOuter = engine.has_outer();
      const vfInnerDem = engine.viewfinder_inner_dem_f32(vfInnerStride);
      const vfInnerCanopy = engine.viewfinder_inner_canopy_max_f32(vfInnerStride);
      const vfInnerWalk = engine.viewfinder_inner_walk_u8(vfInnerStride);
      const vfOuterDem = hasOuter ? engine.viewfinder_outer_dem_f32(vfOuterStride) : null;

      // Always export innerDem so the main thread can do instant bilinear sampleGroundZ().
      const innerDem = engine.inner_dem_f32();
      const transfer: Transferable[] = [
        hillRgba.buffer,
        vfInnerDem.buffer,
        vfInnerCanopy.buffer,
        vfInnerWalk.buffer,
        innerDem.buffer,
      ];
      if (vfOuterDem) transfer.push(vfOuterDem.buffer);

      let gpuBuffers: Record<string, unknown> | null = null;
      if (payload.wantGpuBuffers) {
        const innerMaskU32 = engine.inner_walk_mask_u32();
        const innerPyr = engine.inner_surface_pyramid_f32();
        const innerMetaU32 = engine.inner_mip_meta_u32();
        const outerPyr = engine.outer_pyramid_f32();
        const outerMetaU32 = engine.outer_mip_meta_u32();
        transfer.push(
          innerMaskU32.buffer,
          innerPyr.buffer,
          innerMetaU32.buffer,
          outerPyr.buffer,
          outerMetaU32.buffer
        );
        gpuBuffers = {
          innerW: rawIw,
          innerH: rawIh,
          innerOriginE: engine.inner_origin_e_m(),
          innerOriginN: engine.inner_origin_n_m(),
          innerCellM,
          innerMaxLvl: engine.inner_surface_max_lvl(),
          innerMaskU32: innerMaskU32.buffer,
          innerPyr: innerPyr.buffer,
          innerMetaU32: innerMetaU32.buffer,
          hasOuter,
          outerW: engine.outer_width(),
          outerH: engine.outer_height(),
          outerOriginE: engine.outer_origin_e_m(),
          outerOriginN: engine.outer_origin_n_m(),
          outerCellM: engine.outer_cell_m(),
          outerMaxLvl: engine.outer_max_lvl(),
          outerPyr: outerPyr.buffer,
          outerMetaU32: outerMetaU32.buffer,
        };
      }

      const rawOw = engine.outer_width();
      const rawOh = engine.outer_height();
      const rawOCell = engine.outer_cell_m();

      (self as unknown as Worker).postMessage(
        {
          id,
          ok: true,
          result: {
            metadata,
            origin,
            bounds,
            hillshade: { width: hw, height: hh, rgba: hillRgba.buffer },
            innerGrid: {
              width: rawIw,
              height: rawIh,
              originE: engine.inner_origin_e_m(),
              originN: engine.inner_origin_n_m(),
              cellM: innerCellM,
              dem: innerDem.buffer,
            },
            viewfinderTerrain: {
              innerW: Math.ceil(rawIw / vfInnerStride),
              innerH: Math.ceil(rawIh / vfInnerStride),
              innerOriginE: engine.inner_origin_e_m(),
              innerOriginN: engine.inner_origin_n_m(),
              innerCellM: innerCellM * vfInnerStride,
              innerDem: vfInnerDem.buffer,
              innerCanopy: vfInnerCanopy.buffer,
              innerWalk: vfInnerWalk.buffer,
              hasOuter,
              outerW: hasOuter ? Math.ceil(rawOw / vfOuterStride) : 0,
              outerH: hasOuter ? Math.ceil(rawOh / vfOuterStride) : 0,
              outerOriginE: engine.outer_origin_e_m(),
              outerOriginN: engine.outer_origin_n_m(),
              outerCellM: hasOuter ? rawOCell * vfOuterStride : 0,
              outerDem: vfOuterDem ? vfOuterDem.buffer : null,
            },
            gpuBuffers,
          },
        },
        transfer
      );
      return;
    }

    if (!engine) throw new Error('LocalityEngine not loaded');

    if (type === 'target_patch') {
      const halfExtentM = payload.halfExtentM ?? 640;
      const stepM = payload.stepM ?? 10;
      const size = Math.round((halfExtentM * 2) / stepM) + 1;
      const dem = engine.viewfinder_target_patch_f32(
        payload.centerE,
        payload.centerN,
        halfExtentM,
        stepM
      );
      (self as unknown as Worker).postMessage(
        {
          id,
          ok: true,
          result: {
            size,
            originE: payload.centerE - halfExtentM,
            originN: payload.centerN - halfExtentM,
            stepM,
            dem: dem.buffer,
          },
        },
        [dem.buffer]
      );
      return;
    }

    if (type === 'day_ephemeris') {
      const json = engine.horizon_windows_json(
        'moon',
        payload.dayStartUtcMs,
        payload.dayDurationS,
        payload.obsLatDeg,
        payload.obsLonDeg,
        payload.obsElevOrthoM,
        payload.altMinDeg,
        payload.altMaxDeg,
        payload.stepS ?? 120
      );
      (self as unknown as Worker).postMessage({ id, ok: true, result: JSON.parse(json) });
      return;
    }

    if (type === 'day_ephemeris_and_track') {
      const json = engine.day_ephemeris_and_track_json(
        'moon',
        payload.dayStartUtcMs,
        payload.dayDurationS,
        payload.obsLatDeg,
        payload.obsLonDeg,
        payload.obsElevOrthoM,
        payload.altMinDeg,
        payload.altMaxDeg,
        payload.stepS ?? 60
      );
      (self as unknown as Worker).postMessage({ id, ok: true, result: JSON.parse(json) });
      return;
    }

    if (type === 'build_horizon_track') {
      const json = engine.build_horizon_track_json(
        'moon',
        payload.dayStartUtcMs,
        payload.obsLatDeg,
        payload.obsLonDeg,
        payload.obsElevOrthoM,
        payload.altMinDeg,
        payload.altMaxDeg,
        payload.stepS ?? 60
      );
      (self as unknown as Worker).postMessage({ id, ok: true, result: JSON.parse(json) });
      return;
    }

    if (type === 'month_ephemeris') {
      const json = engine.month_ephemeris_json(
        'moon',
        new Float64Array(payload.dayStartsUtcMs),
        new Float64Array(payload.dayDurationsS),
        payload.obsLatDeg,
        payload.obsLonDeg,
        payload.obsElevOrthoM,
        payload.altMinDeg,
        payload.altMaxDeg
      );
      (self as unknown as Worker).postMessage({ id, ok: true, result: JSON.parse(json) });
      return;
    }

    if (type === 'month_calendar_sweep') {
      const json = engine.month_calendar_sweep_json(
        'moon',
        payload.params ? JSON.stringify(payload.params) : '',
        new Float64Array(payload.dayStartsUtcMs),
        new Float64Array(payload.dayDurationsS),
        payload.obsLatDeg,
        payload.obsLonDeg,
        payload.obsElevOrthoM,
        payload.altMinDeg,
        payload.altMaxDeg
      );
      (self as unknown as Worker).postMessage({ id, ok: true, result: JSON.parse(json) });
      return;
    }

    if (type === 'score_days_alignment') {
      const json = engine.score_days_alignment_json(
        'moon',
        JSON.stringify(payload.params),
        new Uint32Array(payload.dayNumbers),
        new Float64Array(payload.dayStartsUtcMs),
        new Float64Array(payload.dayDurationsS),
        payload.obsLatDeg,
        payload.obsLonDeg,
        payload.obsElevOrthoM,
        payload.altMinDeg,
        payload.altMaxDeg
      );
      (self as unknown as Worker).postMessage({ id, ok: true, result: JSON.parse(json) });
      return;
    }

    if (type === 'snap_trail') {
      const json = engine.snap_camera_trail_json(
        payload.eastM,
        payload.northM,
        payload.maxRadiusM ?? 120
      );
      (self as unknown as Worker).postMessage({ id, ok: true, result: JSON.parse(json) });
      return;
    }

    if (type === 'precompute_sky_clearances') {
      const clearances = engine.precompute_sky_clearances_f32(
        JSON.stringify(payload.params),
        JSON.stringify(payload.track)
      );
      (self as unknown as Worker).postMessage(
        { id, ok: true, result: clearances.buffer },
        [clearances.buffer]
      );
      return;
    }

    if (type === 'rank_compact_candidates') {
      const json = engine.rank_compact_candidates_json(
        JSON.stringify(payload.params),
        new Uint32Array(payload.outIndices as ArrayBuffer),
        new Float32Array(payload.scores as ArrayBuffer),
        new Float32Array(payload.tRelS as ArrayBuffer),
        payload.outW,
        payload.topK ?? 5
      );
      (self as unknown as Worker).postMessage({ id, ok: true, result: JSON.parse(json) });
      return;
    }

    if (type === 'rank_candidates') {
      const json = engine.rank_candidates_from_buffers_json(
        JSON.stringify(payload.params),
        new Float32Array(payload.scores as ArrayBuffer),
        new Float32Array(payload.bestTRelS as ArrayBuffer),
        payload.outW,
        payload.outH,
        payload.topK ?? 5
      );
      (self as unknown as Worker).postMessage({ id, ok: true, result: JSON.parse(json) });
      return;
    }

    if (type === 'inverse') {
      const t0 = performance.now();
      const res = engine.solve_inverse_rgba(
        JSON.stringify(payload.params),
        JSON.stringify(payload.track),
        payload.topK ?? 5
      );
      const rgba = res.rgba();
      const scores = res.scores();
      const bestTRelS = res.best_t_rel_s();
      const meta = JSON.parse(res.meta_json());
      res.free();
      const dt = performance.now() - t0;
      (self as unknown as Worker).postMessage(
        {
          id,
          ok: true,
          result: {
            width: meta.width,
            height: meta.height,
            origin_e_m: meta.origin_e_m,
            origin_n_m: meta.origin_n_m,
            cell_size_m: meta.cell_size_m,
            top_candidates: meta.top_candidates,
            rgba: rgba.buffer,
            scores: scores.buffer,
            best_t_rel_s: bestTRelS.buffer,
            computeMs: dt,
          },
        },
        [rgba.buffer, scores.buffer, bestTRelS.buffer]
      );
      return;
    }

    if (type === 'horizon') {
      const json = engine.horizon_360_json(
        payload.obsE,
        payload.obsN,
        payload.bins ?? 360,
        payload.includeCanopy ?? true
      );
      (self as unknown as Worker).postMessage({ id, ok: true, result: JSON.parse(json) });
      return;
    }

    throw new Error(`Unknown worker message type: ${type}`);
  } catch (err) {
    (self as unknown as Worker).postMessage({
      id,
      ok: false,
      error: err instanceof Error ? err.message : String(err),
    });
  }
};
