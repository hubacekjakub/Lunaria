// Unified browser compute facade:
// - ALL heavy WASM work runs inside a dedicated Web Worker (`wasm-worker.ts`), which
//   owns the SOLE `LocalityEngine` instance (zero duplicate `.lpk` RAM on main thread).
// - Offscreen WebGPU WGSL compute accelerates `solveInverse` and `horizon360` when available.
// - Main thread keeps only tiny stateless WASM exports (`body_state_vec`, `next_full_moon_utc_ms`)
//   plus pure-TS GRS80 ENU math and `innerDem` for instant 60 fps time scrubbing & map clicks.

import initWasm, { body_state_vec, next_full_moon_utc_ms } from '../wasm-pkg/terrain_wasm.js';
import {
  checkTargetLosOnGrids,
  enuToWgs84 as geoEnuToWgs84,
  sampleGroundZFromGrid,
  wgs84ToEnu as geoWgs84ToEnu,
  type CanopyGrid,
  type InnerDemGrid,
} from './geo-enu';
import type {
  BoundsWgs84,
  CandidateSpot,
  ComputeBackend,
  DayAlignmentSummary,
  DayEphemerisAndTrack,
  DayEphemerisSummary,
  EnuOrigin,
  HorizonProfile,
  InverseParams,
  InverseResult,
  LoadedLocalityInfo,
  MagneticSnapResult,
  MonthCalendarSweep,
  PackMetadata,
  TargetLosStatus,
  TargetPatchData,
  TopocentricState,
  TrackSample,
  ViewfinderTerrainData,
} from './types';
import { WebGpuComputeRunner } from './webgpu-runner';

interface WorkerLoadResponse {
  metadata: PackMetadata;
  origin: EnuOrigin;
  bounds: BoundsWgs84;
  hillshade: { width: number; height: number; rgba: ArrayBuffer };
  innerGrid: {
    width: number;
    height: number;
    originE: number;
    originN: number;
    cellM: number;
    dem: ArrayBuffer;
  };
  viewfinderTerrain: {
    innerW: number;
    innerH: number;
    innerOriginE: number;
    innerOriginN: number;
    innerCellM: number;
    innerDem: ArrayBuffer;
    innerCanopy: ArrayBuffer;
    innerWalk: ArrayBuffer;
    hasOuter: boolean;
    outerW: number;
    outerH: number;
    outerOriginE: number;
    outerOriginN: number;
    outerCellM: number;
    outerDem: ArrayBuffer | null;
  };
  gpuBuffers: {
    innerW: number;
    innerH: number;
    innerOriginE: number;
    innerOriginN: number;
    innerCellM: number;
    innerMaxLvl: number;
    innerMaskU32: ArrayBuffer;
    innerPyr: ArrayBuffer;
    innerMetaU32: ArrayBuffer;
    hasOuter: boolean;
    outerW: number;
    outerH: number;
    outerOriginE: number;
    outerOriginN: number;
    outerCellM: number;
    outerMaxLvl: number;
    outerPyr: ArrayBuffer;
    outerMetaU32: ArrayBuffer;
  } | null;
}

export class LunariaComputeEngine {
  private gpu: WebGpuComputeRunner | null = null;
  private worker: Worker | null = null;
  private workerSeq = 0;
  private workerPending = new Map<
    number,
    { resolve: (v: unknown) => void; reject: (e: Error) => void }
  >();
  private wasmReady = false;
  private origin: EnuOrigin | null = null;
  private innerGrid: InnerDemGrid | null = null;
  private canopyGrid: CanopyGrid | null = null;

  public backend: ComputeBackend = 'WASM CPU';
  public adapterName = 'WASM CPU Worker';

  private async ensureWasm(): Promise<void> {
    if (!this.wasmReady) {
      await initWasm();
      this.wasmReady = true;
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

  async loadPack(url: string, hillshadeStride = 0): Promise<LoadedLocalityInfo> {
    await this.ensureWasm();
    const resp = await fetch(url);
    if (!resp.ok) {
      throw new Error(`Failed to fetch locality pack ${url} (HTTP ${resp.status})`);
    }
    const arrayBuf = await resp.arrayBuffer();
    const wantGpuBuffers = typeof navigator !== 'undefined' && 'gpu' in navigator;

    // Transfer raw `.lpk` bytes zero-copy to the dedicated background worker.
    const loaded = await this.callWorker<WorkerLoadResponse>(
      'load',
      { bytes: arrayBuf, hillshadeStride, wantGpuBuffers },
      [arrayBuf]
    );

    const innerDem = new Float32Array(loaded.innerGrid.dem);
    this.origin = loaded.origin;
    this.innerGrid = {
      width: loaded.innerGrid.width,
      height: loaded.innerGrid.height,
      originE: loaded.innerGrid.originE,
      originN: loaded.innerGrid.originN,
      cellM: loaded.innerGrid.cellM,
      dem: innerDem,
    };
    this.canopyGrid = null;

    const viewfinderTerrain: ViewfinderTerrainData = {
      innerW: loaded.viewfinderTerrain.innerW,
      innerH: loaded.viewfinderTerrain.innerH,
      innerOriginE: loaded.viewfinderTerrain.innerOriginE,
      innerOriginN: loaded.viewfinderTerrain.innerOriginN,
      innerCellM: loaded.viewfinderTerrain.innerCellM,
      innerDem: new Float32Array(loaded.viewfinderTerrain.innerDem),
      innerCanopy: new Float32Array(loaded.viewfinderTerrain.innerCanopy),
      innerWalk: new Uint8Array(loaded.viewfinderTerrain.innerWalk),
      hasOuter: loaded.viewfinderTerrain.hasOuter,
      outerW: loaded.viewfinderTerrain.outerW,
      outerH: loaded.viewfinderTerrain.outerH,
      outerOriginE: loaded.viewfinderTerrain.outerOriginE,
      outerOriginN: loaded.viewfinderTerrain.outerOriginN,
      outerCellM: loaded.viewfinderTerrain.outerCellM,
      outerDem: loaded.viewfinderTerrain.outerDem
        ? new Float32Array(loaded.viewfinderTerrain.outerDem)
        : null,
    };

    this.canopyGrid = {
      width: viewfinderTerrain.innerW,
      height: viewfinderTerrain.innerH,
      originE: viewfinderTerrain.innerOriginE,
      originN: viewfinderTerrain.innerOriginN,
      cellM: viewfinderTerrain.innerCellM,
      canopy: viewfinderTerrain.innerCanopy,
      walk: viewfinderTerrain.innerWalk,
    };

    // Attempt WebGPU WGSL backend using buffers transferred from the worker.
    this.gpu?.dispose();
    this.gpu = null;
    if (loaded.gpuBuffers) {
      const gb = loaded.gpuBuffers;
      this.gpu = await WebGpuComputeRunner.tryCreate({
        innerW: gb.innerW,
        innerH: gb.innerH,
        innerOriginE: gb.innerOriginE,
        innerOriginN: gb.innerOriginN,
        innerCellM: gb.innerCellM,
        innerMaxLvl: gb.innerMaxLvl,
        innerDem, // queue.writeBuffer reads without detaching `this.innerGrid.dem`
        innerMaskU32: new Uint32Array(gb.innerMaskU32),
        innerPyr: new Float32Array(gb.innerPyr),
        innerMetaU32: new Uint32Array(gb.innerMetaU32),
        hasOuter: gb.hasOuter,
        outerW: gb.outerW,
        outerH: gb.outerH,
        outerOriginE: gb.outerOriginE,
        outerOriginN: gb.outerOriginN,
        outerCellM: gb.outerCellM,
        outerMaxLvl: gb.outerMaxLvl,
        outerPyr: new Float32Array(gb.outerPyr),
        outerMetaU32: new Uint32Array(gb.outerMetaU32),
      });
    }

    if (this.gpu) {
      this.backend = 'WebGPU';
      this.adapterName = this.gpu.adapterName;
    } else {
      this.backend = 'WASM CPU';
      this.adapterName = 'WASM CPU Worker';
    }

    return {
      metadata: loaded.metadata,
      origin: loaded.origin,
      bounds: loaded.bounds,
      backend: this.backend,
      adapterName: this.adapterName,
      hillshade: {
        width: loaded.hillshade.width,
        height: loaded.hillshade.height,
        rgba: new Uint8ClampedArray(loaded.hillshade.rgba),
      },
      viewfinderTerrain,
    };
  }

  private reqOrigin(): EnuOrigin {
    if (!this.origin) throw new Error('LocalityEngine not loaded');
    return this.origin;
  }

  private reqGrid(): InnerDemGrid {
    if (!this.innerGrid) throw new Error('LocalityEngine not loaded');
    return this.innerGrid;
  }

  wgs84ToEnu(latDeg: number, lonDeg: number): { east_m: number; north_m: number; up_m: number } {
    return geoWgs84ToEnu(this.reqOrigin(), latDeg, lonDeg);
  }

  enuToWgs84(eastM: number, northM: number): { lat_deg: number; lon_deg: number } {
    return geoEnuToWgs84(this.reqOrigin(), eastM, northM);
  }

  sampleGroundZ(eastM: number, northM: number): number {
    return sampleGroundZFromGrid(this.reqGrid(), eastM, northM);
  }

  checkTargetLos(
    camE: number,
    camN: number,
    obsZ: number,
    targetE: number,
    targetN: number,
    targetZ: number,
    refractionK = 0.13,
    clearanceRadiusM = 70
  ): TargetLosStatus {
    if (!this.innerGrid) {
      const dist = Math.hypot(targetE - camE, targetN - camN);
      const coeff = (1.0 - refractionK) / (2.0 * 6_371_000.0);
      const targetAltDeg =
        (Math.atan2(targetZ - obsZ - coeff * dist * dist, Math.max(1.0, dist)) * 180.0) / Math.PI;
      return {
        blocked: false,
        blockerDistM: null,
        maxRidgeAltDeg: targetAltDeg,
        targetAltDeg,
        deficitDeg: 0,
        reason: 'clear',
      };
    }
    return checkTargetLosOnGrids(
      this.innerGrid,
      this.canopyGrid,
      camE,
      camN,
      obsZ,
      targetE,
      targetN,
      targetZ,
      refractionK,
      clearanceRadiusM
    );
  }

  innerCellM(): number {
    return this.reqGrid().cellM;
  }

  /** Fast stateless Moon topocentric evaluation (< 0.05 ms, zero JSON) for 60 fps time-slider scrubbing. */
  bodyStateAt(
    utcUnixMs: number,
    latDeg: number,
    lonDeg: number,
    elevOrthoM: number
  ): TopocentricState {
    const geoid = this.origin?.geoid_undulation_m ?? 45.0;
    const v = body_state_vec('moon', utcUnixMs, latDeg, lonDeg, elevOrthoM + geoid);
    return {
      azimuth_rad: v[0],
      alt_geometric_rad: v[1],
      alt_refracted_rad: v[2],
      semi_diam_rad: v[3],
      distance_km: v[4],
      illumination: v[5],
      bright_limb_zenith_angle_rad: v[6],
    };
  }

  findNextFullMoonUtcMs(fromUtcMs: number): number {
    return next_full_moon_utc_ms(fromUtcMs);
  }

  async getTargetPatch(
    centerE: number,
    centerN: number,
    halfExtentM = 640,
    stepM = 10
  ): Promise<TargetPatchData> {
    const res = await this.callWorker<{
      size: number;
      originE: number;
      originN: number;
      stepM: number;
      dem: ArrayBuffer;
    }>('target_patch', { centerE, centerN, halfExtentM, stepM });
    return {
      size: res.size,
      originE: res.originE,
      originN: res.originN,
      stepM: res.stepM,
      dem: new Float32Array(res.dem),
    };
  }

  async buildHorizonTrack(
    dayStartUtcMs: number,
    obsLatDeg: number,
    obsLonDeg: number,
    obsElevOrthoM: number,
    altMinDeg: number,
    altMaxDeg: number,
    stepS = 60
  ): Promise<TrackSample[]> {
    return this.callWorker<TrackSample[]>('build_horizon_track', {
      dayStartUtcMs,
      obsLatDeg,
      obsLonDeg,
      obsElevOrthoM,
      altMinDeg,
      altMaxDeg,
      stepS,
    });
  }

  async getDayEphemeris(
    dayStartUtcMs: number,
    dayDurationS: number,
    obsLatDeg: number,
    obsLonDeg: number,
    obsElevOrthoM: number,
    altMinDeg: number,
    altMaxDeg: number,
    stepS = 120
  ): Promise<DayEphemerisSummary> {
    return this.callWorker<DayEphemerisSummary>('day_ephemeris', {
      dayStartUtcMs,
      dayDurationS,
      obsLatDeg,
      obsLonDeg,
      obsElevOrthoM,
      altMinDeg,
      altMaxDeg,
      stepS,
    });
  }

  async getDayEphemerisAndTrack(
    dayStartUtcMs: number,
    dayDurationS: number,
    obsLatDeg: number,
    obsLonDeg: number,
    obsElevOrthoM: number,
    altMinDeg: number,
    altMaxDeg: number,
    stepS = 60
  ): Promise<DayEphemerisAndTrack> {
    return this.callWorker<DayEphemerisAndTrack>('day_ephemeris_and_track', {
      dayStartUtcMs,
      dayDurationS,
      obsLatDeg,
      obsLonDeg,
      obsElevOrthoM,
      altMinDeg,
      altMaxDeg,
      stepS,
    });
  }

  async getMonthCalendarSweep(
    params: InverseParams | null,
    dayStartsUtcMs: number[],
    dayDurationsS: number[],
    obsLatDeg: number,
    obsLonDeg: number,
    obsElevOrthoM: number,
    altMinDeg: number,
    altMaxDeg: number
  ): Promise<MonthCalendarSweep> {
    return this.callWorker<MonthCalendarSweep>('month_calendar_sweep', {
      params,
      dayStartsUtcMs,
      dayDurationsS,
      obsLatDeg,
      obsLonDeg,
      obsElevOrthoM,
      altMinDeg,
      altMaxDeg,
    });
  }

  async getMonthEphemeris(
    dayStartsUtcMs: number[],
    dayDurationsS: number[],
    obsLatDeg: number,
    obsLonDeg: number,
    obsElevOrthoM: number,
    altMinDeg: number,
    altMaxDeg: number
  ): Promise<DayEphemerisSummary[]> {
    return this.callWorker<DayEphemerisSummary[]>('month_ephemeris', {
      dayStartsUtcMs,
      dayDurationsS,
      obsLatDeg,
      obsLonDeg,
      obsElevOrthoM,
      altMinDeg,
      altMaxDeg,
    });
  }

  async scoreDaysAlignment(
    params: InverseParams,
    dayNumbers: number[],
    dayStartsUtcMs: number[],
    dayDurationsS: number[],
    obsLatDeg: number,
    obsLonDeg: number,
    obsElevOrthoM: number,
    altMinDeg: number,
    altMaxDeg: number
  ): Promise<DayAlignmentSummary[]> {
    return this.callWorker<DayAlignmentSummary[]>('score_days_alignment', {
      params,
      dayNumbers,
      dayStartsUtcMs,
      dayDurationsS,
      obsLatDeg,
      obsLonDeg,
      obsElevOrthoM,
      altMinDeg,
      altMaxDeg,
    });
  }

  async snapCameraTrail(
    eastM: number,
    northM: number,
    maxRadiusM = 120
  ): Promise<MagneticSnapResult> {
    return this.callWorker<MagneticSnapResult>('snap_trail', { eastM, northM, maxRadiusM });
  }

  private fallbackToWorker(): void {
    this.gpu?.dispose();
    this.gpu = null;
    this.backend = 'WASM CPU';
    this.adapterName = 'WASM CPU Worker';
  }

  async solveInverse(
    params: InverseParams,
    track: TrackSample[],
    topK = 5
  ): Promise<InverseResult> {
    const grid = this.reqGrid();
    if (this.gpu) {
      try {
        const t0 = performance.now();
        const skyBuf = await this.callWorker<ArrayBuffer>('precompute_sky_clearances', {
          params,
          track,
        });
        const skyClearances = new Float32Array(skyBuf);
        const gpuOut = await this.gpu.runInverse(params, track, skyClearances);
        // Transfer only compacted GPU candidates (score >= 0.45) zero-copy to the worker.
        const topCandidates = await this.callWorker<CandidateSpot[]>(
          'rank_compact_candidates',
          {
            params,
            outIndices: gpuOut.candIndices.buffer,
            scores: gpuOut.candScores.buffer,
            tRelS: gpuOut.candTRelS.buffer,
            outW: gpuOut.width,
            topK,
          },
          [gpuOut.candIndices.buffer, gpuOut.candScores.buffer, gpuOut.candTRelS.buffer]
        );
        const dt = performance.now() - t0;
        return {
          width: gpuOut.width,
          height: gpuOut.height,
          origin_e_m: grid.originE,
          origin_n_m: grid.originN,
          cell_size_m: grid.cellM * Math.max(1, params.stride),
          rgba: gpuOut.rgba,
          scores: new Float32Array(0),
          best_t_rel_s: new Float32Array(0),
          top_candidates: topCandidates,
          backend: 'WebGPU',
          computeMs: dt,
        };
      } catch {
        this.fallbackToWorker();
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
    const groundZ = this.sampleGroundZ(obsE, obsN);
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
        this.fallbackToWorker();
      }
    }
    return this.callWorker<HorizonProfile>('horizon', { obsE, obsN, bins, includeCanopy });
  }

  dispose(): void {
    this.gpu?.dispose();
    this.gpu = null;
    this.worker?.terminate();
    this.worker = null;
    this.workerPending.clear();
    this.origin = null;
    this.innerGrid = null;
    this.canopyGrid = null;
  }
}
