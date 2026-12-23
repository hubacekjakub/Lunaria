// Unified browser compute facade: prefers offscreen WebGPU WGSL kernels
// and transparently falls back to `terrain-wasm` inside a dedicated Web Worker.

import initWasm, { LocalityEngine, next_full_moon_utc_ms } from '../wasm-pkg/terrain_wasm.js';
import type {
  BoundsWgs84,
  CandidateSpot,
  CelestialBody,
  ComputeBackend,
  DayAlignmentSummary,
  DayEphemerisSummary,
  EnuOrigin,
  HorizonProfile,
  InverseParams,
  InverseResult,
  LoadedLocalityInfo,
  MagneticSnapResult,
  PackMetadata,
  TargetPatchData,
  TopocentricState,
  TrackSample,
  ViewfinderTerrainData,
} from './types';
import { WebGpuComputeRunner } from './webgpu-runner';

export class LunariaComputeEngine {
  private wasmEngine: LocalityEngine | null = null;
  private gpu: WebGpuComputeRunner | null = null;
  private worker: Worker | null = null;
  private workerSeq = 0;
  private workerPending = new Map<
    number,
    { resolve: (v: unknown) => void; reject: (e: Error) => void }
  >();
  private initialized = false;
  private lastPackBuf: ArrayBuffer | null = null;
  private lastHillshadeStride = 4;
  public backend: ComputeBackend = 'WASM CPU';
  public adapterName = 'WASM CPU Worker';

  private async ensureWasm(): Promise<void> {
    if (!this.initialized) {
      await initWasm();
      this.initialized = true;
    }
  }

  private ensureWorker(): Worker {
    if (!this.worker) {
      this.worker = new Worker(new URL('./wasm-worker.ts', import.meta.url), { type: 'module' });
      this.worker.onmessage = (ev: MessageEvent) => {
        const { id, ok, result, error } = ev.data;
        const p = this.workerPending.get(id);
        if (!p) return;
        this.workerPending.delete(id);
        if (ok) p.resolve(result);
        else p.reject(new Error(error || 'Worker compute failed'));
      };
    }
    return this.worker;
  }

  private callWorker<T>(type: string, payload: unknown, transfer: Transferable[] = []): Promise<T> {
    const id = ++this.workerSeq;
    const worker = this.ensureWorker();
    return new Promise<T>((resolve, reject) => {
      this.workerPending.set(id, {
        resolve: resolve as (v: unknown) => void,
        reject,
      });
      worker.postMessage({ id, type, payload }, transfer);
    });
  }

  async loadPack(url: string, hillshadeStride = 4): Promise<LoadedLocalityInfo> {
    await this.ensureWasm();
    const resp = await fetch(url);
    if (!resp.ok) {
      throw new Error(`Failed to fetch locality pack ${url} (HTTP ${resp.status})`);
    }
    const arrayBuf = await resp.arrayBuffer();
    this.lastPackBuf = arrayBuf;
    const bytes = new Uint8Array(arrayBuf);

    // Always instantiate a local WASM engine for fast boundary math, ephemeris tracks & hillshade.
    this.wasmEngine?.free();
    this.wasmEngine = new LocalityEngine(bytes);

    const metadata = JSON.parse(this.wasmEngine.metadata_json()) as PackMetadata;
    const origin = JSON.parse(this.wasmEngine.origin_json()) as EnuOrigin;
    const bounds = JSON.parse(this.wasmEngine.bounds_wgs84_json()) as BoundsWgs84;
    const effectiveStride =
      hillshadeStride > 0 ? hillshadeStride : bounds.cell_size_m >= 9.5 ? 2 : 4;
    this.lastHillshadeStride = effectiveStride;

    const hsRgba = this.wasmEngine.compute_hillshade_rgba(effectiveStride);
    const hw = Math.ceil(bounds.inner_width / effectiveStride);
    const hh = Math.ceil(bounds.inner_height / effectiveStride);

    // Attempt WebGPU WGSL backend first.
    this.gpu?.dispose();
    this.gpu = await WebGpuComputeRunner.tryCreate({
      innerW: this.wasmEngine.inner_width(),
      innerH: this.wasmEngine.inner_height(),
      innerOriginE: this.wasmEngine.inner_origin_e_m(),
      innerOriginN: this.wasmEngine.inner_origin_n_m(),
      innerCellM: this.wasmEngine.inner_cell_m(),
      innerMaxLvl: this.wasmEngine.inner_surface_max_lvl(),
      innerDem: this.wasmEngine.inner_dem_f32(),
      innerMaskU32: this.wasmEngine.inner_walk_mask_u32(),
      innerPyr: this.wasmEngine.inner_surface_pyramid_f32(),
      innerMetaU32: this.wasmEngine.inner_mip_meta_u32(),
      hasOuter: this.wasmEngine.has_outer(),
      outerW: this.wasmEngine.outer_width(),
      outerH: this.wasmEngine.outer_height(),
      outerOriginE: this.wasmEngine.outer_origin_e_m(),
      outerOriginN: this.wasmEngine.outer_origin_n_m(),
      outerCellM: this.wasmEngine.outer_cell_m(),
      outerMaxLvl: this.wasmEngine.outer_max_lvl(),
      outerPyr: this.wasmEngine.outer_pyramid_f32(),
      outerMetaU32: this.wasmEngine.outer_mip_meta_u32(),
    });

    if (this.gpu) {
      this.backend = 'WebGPU';
      this.adapterName = this.gpu.adapterName;
    } else {
      this.backend = 'WASM CPU';
      this.adapterName = 'WASM CPU Worker';
      // Send a copy to the dedicated CPU fallback Worker.
      const copy = arrayBuf.slice(0);
      await this.callWorker('load', { bytes: copy, hillshadeStride }, [copy]);
    }

    return {
      metadata,
      origin,
      bounds,
      backend: this.backend,
      adapterName: this.adapterName,
      hillshade: { width: hw, height: hh, rgba: new Uint8ClampedArray(hsRgba) },
    };
  }

  private reqEngine(): LocalityEngine {
    if (!this.wasmEngine) throw new Error('LocalityEngine not loaded');
    return this.wasmEngine;
  }

  wgs84ToEnu(latDeg: number, lonDeg: number): { east_m: number; north_m: number; up_m: number } {
    return JSON.parse(this.reqEngine().wgs84_to_enu_json(latDeg, lonDeg));
  }

  enuToWgs84(eastM: number, northM: number): { lat_deg: number; lon_deg: number } {
    return JSON.parse(this.reqEngine().enu_to_wgs84_json(eastM, northM));
  }

  sampleGroundZ(eastM: number, northM: number): number {
    return this.reqEngine().sample_ground_z(eastM, northM);
  }

  walkMaskAt(eastM: number, northM: number): number {
    return this.reqEngine().walk_mask_at(eastM, northM);
  }

  getViewfinderTerrain(innerStride = 8, outerStride = 8): ViewfinderTerrainData {
    const e = this.reqEngine();
    const rawIw = e.inner_width();
    const rawIh = e.inner_height();
    const rawICell = e.inner_cell_m();
    const innerW = Math.ceil(rawIw / innerStride);
    const innerH = Math.ceil(rawIh / innerStride);
    const innerCellM = rawICell * innerStride;

    const hasOuter = e.has_outer();
    const rawOw = e.outer_width();
    const rawOh = e.outer_height();
    const rawOCell = e.outer_cell_m();
    const outerW = hasOuter ? Math.ceil(rawOw / outerStride) : 0;
    const outerH = hasOuter ? Math.ceil(rawOh / outerStride) : 0;
    const outerCellM = hasOuter ? rawOCell * outerStride : 0;

    return {
      innerW,
      innerH,
      innerOriginE: e.inner_origin_e_m(),
      innerOriginN: e.inner_origin_n_m(),
      innerCellM,
      innerDem: e.viewfinder_inner_dem_f32(innerStride),
      innerCanopy: e.viewfinder_inner_canopy_max_f32(innerStride),
      innerWalk: e.viewfinder_inner_walk_u8(innerStride),
      hasOuter,
      outerW,
      outerH,
      outerOriginE: e.outer_origin_e_m(),
      outerOriginN: e.outer_origin_n_m(),
      outerCellM,
      outerDem: hasOuter ? e.viewfinder_outer_dem_f32(outerStride) : null,
    };
  }

  getTargetPatch(
    centerE: number,
    centerN: number,
    halfExtentM = 640,
    stepM = 10
  ): TargetPatchData {
    const e = this.reqEngine();
    const size = Math.round((halfExtentM * 2) / stepM) + 1;
    const dem = e.viewfinder_target_patch_f32(centerE, centerN, halfExtentM, stepM);
    return {
      size,
      originE: centerE - halfExtentM,
      originN: centerN - halfExtentM,
      stepM,
      dem,
    };
  }

  buildHorizonTrack(
    body: CelestialBody,
    dayStartUtcMs: number,
    obsLatDeg: number,
    obsLonDeg: number,
    obsElevOrthoM: number,
    altMinDeg: number,
    altMaxDeg: number,
    stepS = 60
  ): TrackSample[] {
    return JSON.parse(
      this.reqEngine().build_horizon_track_json(
        body,
        dayStartUtcMs,
        obsLatDeg,
        obsLonDeg,
        obsElevOrthoM,
        altMinDeg,
        altMaxDeg,
        stepS
      )
    );
  }

  bodyStateAt(
    body: CelestialBody,
    utcUnixMs: number,
    latDeg: number,
    lonDeg: number,
    elevOrthoM: number
  ): TopocentricState {
    return JSON.parse(
      this.reqEngine().body_state_at_json(body, utcUnixMs, latDeg, lonDeg, elevOrthoM)
    );
  }

  getDayEphemeris(
    body: CelestialBody,
    dayStartUtcMs: number,
    dayDurationS: number,
    obsLatDeg: number,
    obsLonDeg: number,
    obsElevOrthoM: number,
    altMinDeg: number,
    altMaxDeg: number,
    stepS = 120
  ): DayEphemerisSummary {
    return JSON.parse(
      this.reqEngine().horizon_windows_json(
        body,
        dayStartUtcMs,
        dayDurationS,
        obsLatDeg,
        obsLonDeg,
        obsElevOrthoM,
        altMinDeg,
        altMaxDeg,
        stepS
      )
    );
  }

  getMonthEphemeris(
    body: CelestialBody,
    dayStartsUtcMs: number[],
    dayDurationsS: number[],
    obsLatDeg: number,
    obsLonDeg: number,
    obsElevOrthoM: number,
    altMinDeg: number,
    altMaxDeg: number
  ): DayEphemerisSummary[] {
    return JSON.parse(
      this.reqEngine().month_ephemeris_json(
        body,
        new Float64Array(dayStartsUtcMs),
        new Float64Array(dayDurationsS),
        obsLatDeg,
        obsLonDeg,
        obsElevOrthoM,
        altMinDeg,
        altMaxDeg
      )
    );
  }

  scoreDaysAlignment(
    body: CelestialBody,
    params: InverseParams,
    dayNumbers: number[],
    dayStartsUtcMs: number[],
    dayDurationsS: number[],
    obsLatDeg: number,
    obsLonDeg: number,
    obsElevOrthoM: number,
    altMinDeg: number,
    altMaxDeg: number
  ): DayAlignmentSummary[] {
    return JSON.parse(
      this.reqEngine().score_days_alignment_json(
        body,
        JSON.stringify(params),
        new Uint32Array(dayNumbers),
        new Float64Array(dayStartsUtcMs),
        new Float64Array(dayDurationsS),
        obsLatDeg,
        obsLonDeg,
        obsElevOrthoM,
        altMinDeg,
        altMaxDeg
      )
    );
  }

  findNextFullMoonUtcMs(fromUtcMs: number): number {
    return next_full_moon_utc_ms(fromUtcMs);
  }

  snapCameraTrail(eastM: number, northM: number, maxRadiusM = 120): MagneticSnapResult {
    return JSON.parse(this.reqEngine().snap_camera_trail_json(eastM, northM, maxRadiusM));
  }

  innerCellM(): number {
    return this.reqEngine().inner_cell_m();
  }

  private async fallbackToWorker(): Promise<void> {
    this.gpu?.dispose();
    this.gpu = null;
    this.backend = 'WASM CPU';
    this.adapterName = 'WASM CPU Worker';
    if (this.lastPackBuf) {
      const copy = this.lastPackBuf.slice(0);
      await this.callWorker(
        'load',
        { bytes: copy, hillshadeStride: this.lastHillshadeStride },
        [copy]
      );
    }
  }

  async solveInverse(
    params: InverseParams,
    track: TrackSample[],
    topK = 5
  ): Promise<InverseResult> {
    const engine = this.reqEngine();
    if (this.gpu) {
      try {
        const t0 = performance.now();
        const skyClearances = engine.precompute_sky_clearances_f32(
          JSON.stringify(params),
          JSON.stringify(track)
        );
        const gpuOut = await this.gpu.runInverse(params, track, skyClearances);
        const topCandidates = JSON.parse(
          engine.rank_candidates_from_buffers_json(
            JSON.stringify(params),
            gpuOut.scores,
            gpuOut.bestTRelS,
            gpuOut.width,
            gpuOut.height,
            topK
          )
        ) as CandidateSpot[];
        const dt = performance.now() - t0;
        return {
          width: gpuOut.width,
          height: gpuOut.height,
          origin_e_m: engine.inner_origin_e_m(),
          origin_n_m: engine.inner_origin_n_m(),
          cell_size_m: engine.inner_cell_m() * Math.max(1, params.stride),
          rgba: gpuOut.rgba,
          scores: gpuOut.scores,
          best_t_rel_s: gpuOut.bestTRelS,
          top_candidates: topCandidates,
          backend: 'WebGPU',
          computeMs: dt,
        };
      } catch {
        await this.fallbackToWorker();
      }
    }

    const res = await this.callWorker<{
      width: number;
      height: number;
      origin_e_m: number;
      origin_n_m: number;
      cell_size_m: number;
      top_candidates: CandidateSpot[];
      rgba: ArrayBuffer;
      scores: ArrayBuffer;
      best_t_rel_s: ArrayBuffer;
      computeMs: number;
    }>('inverse', { params, track, topK });

    return {
      width: res.width,
      height: res.height,
      origin_e_m: res.origin_e_m,
      origin_n_m: res.origin_n_m,
      cell_size_m: res.cell_size_m,
      rgba: new Uint8ClampedArray(res.rgba),
      scores: new Float32Array(res.scores),
      best_t_rel_s: new Float32Array(res.best_t_rel_s),
      top_candidates: res.top_candidates,
      backend: 'WASM CPU',
      computeMs: res.computeMs,
    };
  }

  async horizon360(
    obsE: number,
    obsN: number,
    bins = 360,
    includeCanopy = true
  ): Promise<HorizonProfile> {
    const engine = this.reqEngine();
    const groundZ = engine.sample_ground_z(obsE, obsN);
    const obsZ = (Number.isFinite(groundZ) ? groundZ : 0) + 1.7;
    if (this.gpu && includeCanopy) {
      try {
        const gpuOut = await this.gpu.runHorizon360(obsE, obsN, obsZ, bins);
        return {
          obs_e_m: obsE,
          obs_n_m: obsN,
          obs_z_m: obsZ,
          bins,
          elevations_rad: gpuOut.elevations_rad,
          distances_m: gpuOut.distances_m,
        };
      } catch {
        await this.fallbackToWorker();
      }
    }
    return this.callWorker<HorizonProfile>('horizon', { obsE, obsN, bins, includeCanopy });
  }

  dispose(): void {
    this.gpu?.dispose();
    this.gpu = null;
    this.worker?.terminate();
    this.worker = null;
    this.wasmEngine?.free();
    this.wasmEngine = null;
  }
}
