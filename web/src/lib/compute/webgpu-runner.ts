// Offscreen WebGPU compute runner consuming the EXACT canonical WGSL shaders
// from `/shaders/*.wgsl` verified by `crates/terrain-gpu-test`.

import commonWgsl from '../../../../shaders/common.wgsl?raw';
import horizonWgsl from '../../../../shaders/horizon_360.wgsl?raw';
import inverseWgsl from '../../../../shaders/inverse_heatmap.wgsl?raw';
import type { InverseParams, TrackSample } from './types';
import { getSharedGpuDevice } from './gpu-device';

export interface GpuInitBuffers {
  innerW: number;
  innerH: number;
  innerOriginE: number;
  innerOriginN: number;
  innerCellM: number;
  innerMaxLvl: number;
  innerDem: Float32Array;
  innerMaskU32: Uint32Array;
  innerPyr: Float32Array;
  innerMetaU32: Uint32Array;
  hasOuter: boolean;
  outerW: number;
  outerH: number;
  outerOriginE: number;
  outerOriginN: number;
  outerCellM: number;
  outerMaxLvl: number;
  outerPyr: Float32Array;
  outerMetaU32: Uint32Array;
}

// Keep TypeScript happy when lib.dom lacks full WebGPU types in TS 6.x.
/* eslint-disable @typescript-eslint/no-explicit-any */
const GPUBufferUsageFlags = {
  MAP_READ: 0x0001,
  COPY_SRC: 0x0004,
  COPY_DST: 0x0008,
  UNIFORM: 0x0040,
  STORAGE: 0x0080,
};

const MAX_GPU_CANDIDATES = 16384;
const CAND_STRUCT_BYTES = 16;
const CAND_DATA_BYTES = MAX_GPU_CANDIDATES * CAND_STRUCT_BYTES;
const CAND_META_BYTES = 16 + CAND_DATA_BYTES;
const ZERO_U32 = new Uint32Array([0]);

export class WebGpuComputeRunner {
  private device: any;
  private solvePipe: any;
  private contourPipe: any;
  private extractPipe: any;
  private horizonPipe: any;
  private meta: GpuInitBuffers;
  private demBuf: any;
  private maskBuf: any;
  private innerPyrBuf: any;
  private innerMetaBuf: any;
  private outerPyrBuf: any;
  private outerMetaBuf: any;

  // Persistent pooled inverse buffers (resized only when capacity grows).
  private uBuf: any;
  private uBufData = new ArrayBuffer(96);
  private uBufDv = new DataView(this.uBufData);
  private candCounterBuf: any;
  private candOutBuf: any;
  private readCandMeta: any;
  private extractBg1: any;

  private trkCap = 0;
  private trkBuf: any = null;
  private clrBuf: any = null;
  private trackStaging = new Float32Array(0);

  private outCapBytes = 0;
  private scoresBuf: any = null;
  private tBuf: any = null;
  private rgbaBuf: any = null;
  private readRgba: any = null;

  private solveBg: any = null;
  private contourBg: any = null;
  private extractBg0: any = null;

  private runQueue: Promise<void> = Promise.resolve();
  private disposed = false;

  public readonly adapterName: string;

  private constructor(
    device: any,
    adapterName: string,
    solvePipe: any,
    contourPipe: any,
    extractPipe: any,
    horizonPipe: any,
    meta: GpuInitBuffers
  ) {
    this.device = device;
    this.adapterName = adapterName;
    this.solvePipe = solvePipe;
    this.contourPipe = contourPipe;
    this.extractPipe = extractPipe;
    this.horizonPipe = horizonPipe;
    this.meta = meta;

    this.demBuf = this.makeBuffer(meta.innerDem, GPUBufferUsageFlags.STORAGE);
    this.maskBuf = this.makeBuffer(meta.innerMaskU32, GPUBufferUsageFlags.STORAGE);
    this.innerPyrBuf = this.makeBuffer(meta.innerPyr, GPUBufferUsageFlags.STORAGE);
    this.innerMetaBuf = this.makeBuffer(meta.innerMetaU32, GPUBufferUsageFlags.STORAGE);
    this.outerPyrBuf = this.makeBuffer(meta.outerPyr, GPUBufferUsageFlags.STORAGE);
    this.outerMetaBuf = this.makeBuffer(meta.outerMetaU32, GPUBufferUsageFlags.STORAGE);

    this.uBuf = this.device.createBuffer({
      size: 96,
      usage: GPUBufferUsageFlags.UNIFORM | GPUBufferUsageFlags.COPY_DST,
    });
    this.candCounterBuf = this.device.createBuffer({
      size: 16,
      usage:
        GPUBufferUsageFlags.STORAGE |
        GPUBufferUsageFlags.COPY_SRC |
        GPUBufferUsageFlags.COPY_DST,
    });
    this.candOutBuf = this.device.createBuffer({
      size: CAND_DATA_BYTES,
      usage: GPUBufferUsageFlags.STORAGE | GPUBufferUsageFlags.COPY_SRC,
    });
    this.readCandMeta = this.device.createBuffer({
      size: CAND_META_BYTES,
      usage: GPUBufferUsageFlags.MAP_READ | GPUBufferUsageFlags.COPY_DST,
    });
    this.extractBg1 = this.device.createBindGroup({
      layout: this.extractPipe.getBindGroupLayout(1),
      entries: [
        { binding: 0, resource: { buffer: this.candCounterBuf } },
        { binding: 1, resource: { buffer: this.candOutBuf } },
      ],
    });
  }

  static async tryCreate(buffers: GpuInitBuffers): Promise<WebGpuComputeRunner | null> {
    try {
      const needed = Math.max(
        buffers.innerPyr.byteLength,
        buffers.outerPyr.byteLength,
        16 * 1024 * 1024
      );
      const shared = await getSharedGpuDevice(needed);
      if (!shared || needed > shared.maxStorageBinding) return null;
      const { device, adapterName } = shared;

      const invMod = device.createShaderModule({ code: `${commonWgsl}\n${inverseWgsl}` });
      const horMod = device.createShaderModule({ code: `${commonWgsl}\n${horizonWgsl}` });
      const [solvePipe, contourPipe, extractPipe, horizonPipe] = await Promise.all([
        device.createComputePipelineAsync({
          layout: 'auto',
          compute: { module: invMod, entryPoint: 'solve_inverse' },
        }),
        device.createComputePipelineAsync({
          layout: 'auto',
          compute: { module: invMod, entryPoint: 'render_contours_rgba' },
        }),
        device.createComputePipelineAsync({
          layout: 'auto',
          compute: { module: invMod, entryPoint: 'extract_candidates' },
        }),
        device.createComputePipelineAsync({
          layout: 'auto',
          compute: { module: horMod, entryPoint: 'main' },
        }),
      ]);

      return new WebGpuComputeRunner(
        device,
        adapterName,
        solvePipe,
        contourPipe,
        extractPipe,
        horizonPipe,
        buffers
      );
    } catch {
      return null;
    }
  }

  private ensureInversePools(trackLen: number, outBytes: number): void {
    const neededTrk = Math.max(128, trackLen);
    let dirty = false;

    if (neededTrk > this.trkCap || !this.trkBuf || !this.clrBuf) {
      this.trkBuf?.destroy();
      this.clrBuf?.destroy();
      let cap = Math.max(128, this.trkCap || 128);
      while (cap < neededTrk) cap *= 2;
      this.trkCap = cap;
      this.trkBuf = this.device.createBuffer({
        size: cap * 16,
        usage: GPUBufferUsageFlags.STORAGE | GPUBufferUsageFlags.COPY_DST,
      });
      this.clrBuf = this.device.createBuffer({
        size: cap * 4,
        usage: GPUBufferUsageFlags.STORAGE | GPUBufferUsageFlags.COPY_DST,
      });
      this.trackStaging = new Float32Array(cap * 4);
      dirty = true;
    }

    if (outBytes > this.outCapBytes || !this.scoresBuf || !this.tBuf || !this.rgbaBuf || !this.readRgba) {
      this.scoresBuf?.destroy();
      this.tBuf?.destroy();
      this.rgbaBuf?.destroy();
      this.readRgba?.destroy();
      this.outCapBytes = Math.max(16, outBytes);
      this.scoresBuf = this.device.createBuffer({
        size: this.outCapBytes,
        usage: GPUBufferUsageFlags.STORAGE | GPUBufferUsageFlags.COPY_SRC,
      });
      this.tBuf = this.device.createBuffer({
        size: this.outCapBytes,
        usage: GPUBufferUsageFlags.STORAGE | GPUBufferUsageFlags.COPY_SRC,
      });
      this.rgbaBuf = this.device.createBuffer({
        size: this.outCapBytes,
        usage: GPUBufferUsageFlags.STORAGE | GPUBufferUsageFlags.COPY_SRC,
      });
      this.readRgba = this.device.createBuffer({
        size: this.outCapBytes,
        usage: GPUBufferUsageFlags.MAP_READ | GPUBufferUsageFlags.COPY_DST,
      });
      dirty = true;
    }

    if (dirty || !this.solveBg || !this.contourBg || !this.extractBg0) {
      this.solveBg = this.device.createBindGroup({
        layout: this.solvePipe.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: { buffer: this.uBuf } },
          { binding: 1, resource: { buffer: this.demBuf } },
          { binding: 2, resource: { buffer: this.maskBuf } },
          { binding: 3, resource: { buffer: this.innerPyrBuf } },
          { binding: 4, resource: { buffer: this.innerMetaBuf } },
          { binding: 5, resource: { buffer: this.trkBuf } },
          { binding: 6, resource: { buffer: this.clrBuf } },
          { binding: 7, resource: { buffer: this.scoresBuf } },
          { binding: 8, resource: { buffer: this.tBuf } },
        ],
      });
      this.contourBg = this.device.createBindGroup({
        layout: this.contourPipe.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: { buffer: this.uBuf } },
          { binding: 7, resource: { buffer: this.scoresBuf } },
          { binding: 9, resource: { buffer: this.rgbaBuf } },
        ],
      });
      this.extractBg0 = this.device.createBindGroup({
        layout: this.extractPipe.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: { buffer: this.uBuf } },
          { binding: 7, resource: { buffer: this.scoresBuf } },
          { binding: 8, resource: { buffer: this.tBuf } },
        ],
      });
    }
  }

  private makeBuffer(data: ArrayBufferView, usage: number): any {
    const byteLen = Math.ceil(data.byteLength / 4) * 4;
    const buf = this.device.createBuffer({
      size: Math.max(16, byteLen),
      usage: usage | GPUBufferUsageFlags.COPY_DST,
    });
    this.device.queue.writeBuffer(buf, 0, data.buffer, data.byteOffset, data.byteLength);
    return buf;
  }

  async runInverse(
    params: InverseParams,
    track: TrackSample[],
    skyClearances: Float32Array
  ): Promise<{
    width: number;
    height: number;
    rgba: Uint8ClampedArray;
    candIndices: Uint32Array;
    candScores: Float32Array;
    candTRelS: Float32Array;
  }> {
    let release!: () => void;
    const prev = this.runQueue;
    this.runQueue = new Promise<void>((resolve) => {
      release = resolve;
    });
    await prev;

    try {
      if (this.disposed) {
        throw new Error('WebGpuComputeRunner disposed');
      }

      const stride = Math.max(1, params.stride | 0);
      const outW = Math.ceil(this.meta.innerW / stride);
      const outH = Math.ceil(this.meta.innerH / stride);
      const outBytes = outW * outH * 4;

      this.ensureInversePools(track.length, outBytes);

      // Tight ROI bounds around (target_e_m ± max_dist_m, target_n_m ± max_dist_m).
      const invCell = 1 / this.meta.innerCellM;
      const pad = this.meta.innerCellM * stride * 2;
      const minCol = Math.floor(
        (params.target_e_m - params.max_dist_m - pad - this.meta.innerOriginE) * invCell
      );
      const maxCol = Math.ceil(
        (params.target_e_m + params.max_dist_m + pad - this.meta.innerOriginE) * invCell
      );
      const minRow = Math.floor(
        (params.target_n_m - params.max_dist_m - pad - this.meta.innerOriginN) * invCell
      );
      const maxRow = Math.ceil(
        (params.target_n_m + params.max_dist_m + pad - this.meta.innerOriginN) * invCell
      );
      const rx0 = Math.max(0, Math.min(outW - 1, Math.floor(minCol / stride)));
      const rx1 = Math.max(rx0 + 1, Math.min(outW, Math.ceil(maxCol / stride) + 1));
      const ry0 = Math.max(0, Math.min(outH - 1, Math.floor(minRow / stride)));
      const ry1 = Math.max(ry0 + 1, Math.min(outH, Math.ceil(maxRow / stride) + 1));
      const roiXPacked =
        rx0 <= 65535 && rx1 <= 65535 ? ((rx0 & 0xffff) | ((rx1 & 0xffff) << 16)) >>> 0 : 0;
      const roiYPacked =
        ry0 <= 65535 && ry1 <= 65535 ? ((ry0 & 0xffff) | ((ry1 & 0xffff) << 16)) >>> 0 : 0;

      const dv = this.uBufDv;
      dv.setFloat32(0, params.target_e_m, true);
      dv.setFloat32(4, params.target_n_m, true);
      dv.setFloat32(8, params.target_z_m, true);
      dv.setFloat32(12, params.min_dist_m, true);
      dv.setFloat32(16, params.max_dist_m, true);
      dv.setFloat32(20, params.eye_height_m, true);
      dv.setFloat32(24, params.refraction_k, true);
      dv.setFloat32(28, params.az_tol_rad, true);
      dv.setFloat32(32, params.alt_tol_rad, true);
      dv.setFloat32(36, params.target_clearance_radius_m, true);
      dv.setUint32(40, params.trails_only ? 1 : 0, true);
      dv.setUint32(44, stride, true);
      dv.setUint32(48, this.meta.innerW, true);
      dv.setUint32(52, this.meta.innerH, true);
      dv.setUint32(56, outW, true);
      dv.setUint32(60, outH, true);
      dv.setFloat32(64, this.meta.innerOriginE, true);
      dv.setFloat32(68, this.meta.innerOriginN, true);
      dv.setFloat32(72, this.meta.innerCellM, true);
      dv.setUint32(76, this.meta.innerMaxLvl, true);
      dv.setUint32(80, track.length, true);
      dv.setUint32(84, roiXPacked, true);
      dv.setUint32(88, roiYPacked, true);
      dv.setUint32(92, 0, true);

      this.device.queue.writeBuffer(this.uBuf, 0, this.uBufData, 0, 96);

      if (track.length > 0) {
        const tf = this.trackStaging;
        for (let i = 0; i < track.length; i++) {
          const base = i * 4;
          tf[base] = track[i].t_rel_s;
          tf[base + 1] = track[i].az_rad;
          tf[base + 2] = track[i].alt_rad;
          tf[base + 3] = track[i].semi_diam_rad;
        }
        this.device.queue.writeBuffer(this.trkBuf, 0, tf.buffer, 0, track.length * 16);
      }
      if (skyClearances.length > 0) {
        this.device.queue.writeBuffer(
          this.clrBuf,
          0,
          skyClearances.buffer,
          skyClearances.byteOffset,
          skyClearances.byteLength
        );
      }

      // Reset atomic candidate counter before encoding the compute pass.
      this.device.queue.writeBuffer(this.candCounterBuf, 0, ZERO_U32);

      const enc = this.device.createCommandEncoder();
      const pass = enc.beginComputePass();
      pass.setPipeline(this.solvePipe);
      pass.setBindGroup(0, this.solveBg);
      pass.dispatchWorkgroups(Math.ceil(outW / 8), Math.ceil(outH / 8));
      pass.setPipeline(this.contourPipe);
      pass.setBindGroup(0, this.contourBg);
      pass.dispatchWorkgroups(Math.ceil(outW / 8), Math.ceil(outH / 8));
      pass.setPipeline(this.extractPipe);
      pass.setBindGroup(0, this.extractBg0);
      pass.setBindGroup(1, this.extractBg1);
      pass.dispatchWorkgroups(Math.ceil((rx1 - rx0) / 8), Math.ceil((ry1 - ry0) / 8));
      pass.end();

      enc.copyBufferToBuffer(this.rgbaBuf, 0, this.readRgba, 0, outBytes);
      enc.copyBufferToBuffer(this.candCounterBuf, 0, this.readCandMeta, 0, 4);
      enc.copyBufferToBuffer(this.candOutBuf, 0, this.readCandMeta, 16, CAND_DATA_BYTES);
      this.device.queue.submit([enc.finish()]);

      await Promise.all([this.readRgba.mapAsync(1), this.readCandMeta.mapAsync(1)]);
      const rgba = new Uint8ClampedArray(this.readRgba.getMappedRange(0, outBytes).slice(0));
      const metaRange = this.readCandMeta.getMappedRange(0, CAND_META_BYTES);
      const metaDv = new DataView(metaRange);
      const count = Math.min(metaDv.getUint32(0, true), MAX_GPU_CANDIDATES);

      const candIndices = new Uint32Array(count);
      const candScores = new Float32Array(count);
      const candTRelS = new Float32Array(count);
      for (let i = 0; i < count; i++) {
        const base = 16 + i * CAND_STRUCT_BYTES;
        candIndices[i] = metaDv.getUint32(base, true);
        candScores[i] = metaDv.getFloat32(base + 8, true);
        candTRelS[i] = metaDv.getFloat32(base + 12, true);
      }

      this.readRgba.unmap();
      this.readCandMeta.unmap();

      return { width: outW, height: outH, rgba, candIndices, candScores, candTRelS };
    } finally {
      release();
    }
  }

  async runHorizon360(obsE: number, obsN: number, obsZ: number, bins: number): Promise<{
    elevations_rad: number[];
    distances_m: number[];
  }> {
    const outBytes = bins * 4;
    const uData = new ArrayBuffer(96);
    const dv = new DataView(uData);
    dv.setFloat32(0, obsE, true);
    dv.setFloat32(4, obsN, true);
    dv.setFloat32(8, obsZ, true);
    dv.setFloat32(12, 0.13, true);
    dv.setFloat32(16, 50000.0, true);
    dv.setUint32(20, bins, true);
    dv.setUint32(24, this.meta.hasOuter ? 1 : 0, true);
    dv.setFloat32(32, this.meta.innerOriginE, true);
    dv.setFloat32(36, this.meta.innerOriginN, true);
    dv.setFloat32(40, this.meta.innerCellM, true);
    dv.setUint32(44, this.meta.innerMaxLvl, true);
    dv.setUint32(48, this.meta.innerW, true);
    dv.setUint32(52, this.meta.innerH, true);
    dv.setFloat32(64, this.meta.outerOriginE, true);
    dv.setFloat32(68, this.meta.outerOriginN, true);
    dv.setFloat32(72, this.meta.outerCellM, true);
    dv.setUint32(76, this.meta.outerMaxLvl, true);
    dv.setUint32(80, this.meta.outerW, true);
    dv.setUint32(84, this.meta.outerH, true);

    const uBuf = this.makeBuffer(new Uint8Array(uData), GPUBufferUsageFlags.UNIFORM);
    const elevBuf = this.device.createBuffer({
      size: outBytes,
      usage: GPUBufferUsageFlags.STORAGE | GPUBufferUsageFlags.COPY_SRC,
    });
    const distBuf = this.device.createBuffer({
      size: outBytes,
      usage: GPUBufferUsageFlags.STORAGE | GPUBufferUsageFlags.COPY_SRC,
    });
    const readElev = this.device.createBuffer({
      size: outBytes,
      usage: GPUBufferUsageFlags.MAP_READ | GPUBufferUsageFlags.COPY_DST,
    });
    const readDist = this.device.createBuffer({
      size: outBytes,
      usage: GPUBufferUsageFlags.MAP_READ | GPUBufferUsageFlags.COPY_DST,
    });

    const bg = this.device.createBindGroup({
      layout: this.horizonPipe.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: uBuf } },
        { binding: 1, resource: { buffer: this.innerPyrBuf } },
        { binding: 2, resource: { buffer: this.innerMetaBuf } },
        { binding: 3, resource: { buffer: this.outerPyrBuf } },
        { binding: 4, resource: { buffer: this.outerMetaBuf } },
        { binding: 5, resource: { buffer: elevBuf } },
        { binding: 6, resource: { buffer: distBuf } },
      ],
    });
    const enc = this.device.createCommandEncoder();
    const pass = enc.beginComputePass();
    pass.setPipeline(this.horizonPipe);
    pass.setBindGroup(0, bg);
    pass.dispatchWorkgroups(Math.ceil(bins / 64));
    pass.end();
    enc.copyBufferToBuffer(elevBuf, 0, readElev, 0, outBytes);
    enc.copyBufferToBuffer(distBuf, 0, readDist, 0, outBytes);
    this.device.queue.submit([enc.finish()]);

    await Promise.all([readElev.mapAsync(1), readDist.mapAsync(1)]);
    const elevArr = new Float32Array(readElev.getMappedRange().slice(0));
    const distArr = new Float32Array(readDist.getMappedRange().slice(0));
    readElev.unmap();
    readDist.unmap();
    for (const b of [uBuf, elevBuf, distBuf, readElev, readDist]) b.destroy();

    return {
      elevations_rad: Array.from(elevArr),
      distances_m: Array.from(distArr),
    };
  }

  dispose() {
    this.disposed = true;
    for (const b of [
      this.demBuf,
      this.maskBuf,
      this.innerPyrBuf,
      this.innerMetaBuf,
      this.outerPyrBuf,
      this.outerMetaBuf,
      this.uBuf,
      this.candCounterBuf,
      this.candOutBuf,
      this.readCandMeta,
      this.trkBuf,
      this.clrBuf,
      this.scoresBuf,
      this.tBuf,
      this.rgbaBuf,
      this.readRgba,
    ]) {
      b?.destroy();
    }
    this.trkBuf = null;
    this.clrBuf = null;
    this.scoresBuf = null;
    this.tBuf = null;
    this.rgbaBuf = null;
    this.readRgba = null;
    this.solveBg = null;
    this.contourBg = null;
    this.extractBg0 = null;
    this.extractBg1 = null;
  }
}
