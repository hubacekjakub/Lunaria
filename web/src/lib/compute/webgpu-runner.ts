// Offscreen WebGPU compute runner consuming the EXACT canonical WGSL shaders
// from `/shaders/*.wgsl` verified by `crates/terrain-gpu-test`.

import commonWgsl from '../../../../shaders/common.wgsl?raw';
import horizonWgsl from '../../../../shaders/horizon_360.wgsl?raw';
import inverseWgsl from '../../../../shaders/inverse_heatmap.wgsl?raw';
import type { InverseParams, TrackSample } from './types';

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

export class WebGpuComputeRunner {
  private device: any;
  private solvePipe: any;
  private contourPipe: any;
  private horizonPipe: any;
  private meta: GpuInitBuffers;
  private demBuf: any;
  private maskBuf: any;
  private innerPyrBuf: any;
  private innerMetaBuf: any;
  private outerPyrBuf: any;
  private outerMetaBuf: any;
  public readonly adapterName: string;

  private constructor(
    device: any,
    adapterName: string,
    solvePipe: any,
    contourPipe: any,
    horizonPipe: any,
    meta: GpuInitBuffers
  ) {
    this.device = device;
    this.adapterName = adapterName;
    this.solvePipe = solvePipe;
    this.contourPipe = contourPipe;
    this.horizonPipe = horizonPipe;
    this.meta = meta;

    this.demBuf = this.makeBuffer(meta.innerDem, GPUBufferUsageFlags.STORAGE);
    this.maskBuf = this.makeBuffer(meta.innerMaskU32, GPUBufferUsageFlags.STORAGE);
    this.innerPyrBuf = this.makeBuffer(meta.innerPyr, GPUBufferUsageFlags.STORAGE);
    this.innerMetaBuf = this.makeBuffer(meta.innerMetaU32, GPUBufferUsageFlags.STORAGE);
    this.outerPyrBuf = this.makeBuffer(meta.outerPyr, GPUBufferUsageFlags.STORAGE);
    this.outerMetaBuf = this.makeBuffer(meta.outerMetaU32, GPUBufferUsageFlags.STORAGE);
  }

  static async tryCreate(buffers: GpuInitBuffers): Promise<WebGpuComputeRunner | null> {
    const nav = navigator as any;
    if (!nav?.gpu) return null;
    try {
      const adapter = await nav.gpu.requestAdapter({ powerPreference: 'high-performance' });
      if (!adapter) return null;
      const needed = Math.max(
        buffers.innerPyr.byteLength,
        buffers.outerPyr.byteLength,
        16 * 1024 * 1024
      );
      const maxSupported = adapter.limits?.maxStorageBufferBindingSize ?? 128 * 1024 * 1024;
      if (needed > maxSupported) return null;

      const device = await adapter.requestDevice({
        requiredLimits: {
          maxStorageBufferBindingSize: Math.min(maxSupported, Math.max(needed, 128 * 1024 * 1024)),
        },
      });
      const adapterName =
        adapter.info?.description || adapter.info?.device || adapter.info?.vendor || 'WebGPU Adapter';

      const invMod = device.createShaderModule({ code: `${commonWgsl}\n${inverseWgsl}` });
      const horMod = device.createShaderModule({ code: `${commonWgsl}\n${horizonWgsl}` });
      const solvePipe = await device.createComputePipelineAsync({
        layout: 'auto',
        compute: { module: invMod, entryPoint: 'solve_inverse' },
      });
      const contourPipe = await device.createComputePipelineAsync({
        layout: 'auto',
        compute: { module: invMod, entryPoint: 'render_contours_rgba' },
      });
      const horizonPipe = await device.createComputePipelineAsync({
        layout: 'auto',
        compute: { module: horMod, entryPoint: 'main' },
      });

      return new WebGpuComputeRunner(device, adapterName, solvePipe, contourPipe, horizonPipe, buffers);
    } catch {
      return null;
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
    scores: Float32Array;
    bestTRelS: Float32Array;
  }> {
    const stride = Math.max(1, params.stride | 0);
    const outW = Math.ceil(this.meta.innerW / stride);
    const outH = Math.ceil(this.meta.innerH / stride);
    const outLen = outW * outH;
    const outBytes = outLen * 4;

    const uBufData = new ArrayBuffer(96);
    const dv = new DataView(uBufData);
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

    const trackF32 = new Float32Array(Math.max(1, track.length) * 4);
    for (let i = 0; i < track.length; i++) {
      trackF32[i * 4] = track[i].t_rel_s;
      trackF32[i * 4 + 1] = track[i].az_rad;
      trackF32[i * 4 + 2] = track[i].alt_rad;
      trackF32[i * 4 + 3] = track[i].semi_diam_rad;
    }
    const clrF32 = skyClearances.length > 0 ? skyClearances : new Float32Array(1);

    const uBuf = this.makeBuffer(new Uint8Array(uBufData), GPUBufferUsageFlags.UNIFORM);
    const trkBuf = this.makeBuffer(trackF32, GPUBufferUsageFlags.STORAGE);
    const clrBuf = this.makeBuffer(clrF32, GPUBufferUsageFlags.STORAGE);
    const scoresBuf = this.device.createBuffer({
      size: outBytes,
      usage: GPUBufferUsageFlags.STORAGE | GPUBufferUsageFlags.COPY_SRC,
    });
    const tBuf = this.device.createBuffer({
      size: outBytes,
      usage: GPUBufferUsageFlags.STORAGE | GPUBufferUsageFlags.COPY_SRC,
    });
    const rgbaBuf = this.device.createBuffer({
      size: outBytes,
      usage: GPUBufferUsageFlags.STORAGE | GPUBufferUsageFlags.COPY_SRC,
    });

    const solveBg = this.device.createBindGroup({
      layout: this.solvePipe.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: uBuf } },
        { binding: 1, resource: { buffer: this.demBuf } },
        { binding: 2, resource: { buffer: this.maskBuf } },
        { binding: 3, resource: { buffer: this.innerPyrBuf } },
        { binding: 4, resource: { buffer: this.innerMetaBuf } },
        { binding: 5, resource: { buffer: trkBuf } },
        { binding: 6, resource: { buffer: clrBuf } },
        { binding: 7, resource: { buffer: scoresBuf } },
        { binding: 8, resource: { buffer: tBuf } },
      ],
    });
    const contourBg = this.device.createBindGroup({
      layout: this.contourPipe.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: uBuf } },
        { binding: 7, resource: { buffer: scoresBuf } },
        { binding: 9, resource: { buffer: rgbaBuf } },
      ],
    });

    const readRgba = this.device.createBuffer({
      size: outBytes,
      usage: GPUBufferUsageFlags.MAP_READ | GPUBufferUsageFlags.COPY_DST,
    });
    const readScores = this.device.createBuffer({
      size: outBytes,
      usage: GPUBufferUsageFlags.MAP_READ | GPUBufferUsageFlags.COPY_DST,
    });
    const readT = this.device.createBuffer({
      size: outBytes,
      usage: GPUBufferUsageFlags.MAP_READ | GPUBufferUsageFlags.COPY_DST,
    });

    const enc = this.device.createCommandEncoder();
    const pass = enc.beginComputePass();
    pass.setPipeline(this.solvePipe);
    pass.setBindGroup(0, solveBg);
    pass.dispatchWorkgroups(Math.ceil(outW / 8), Math.ceil(outH / 8));
    pass.setPipeline(this.contourPipe);
    pass.setBindGroup(0, contourBg);
    pass.dispatchWorkgroups(Math.ceil(outW / 8), Math.ceil(outH / 8));
    pass.end();
    enc.copyBufferToBuffer(rgbaBuf, 0, readRgba, 0, outBytes);
    enc.copyBufferToBuffer(scoresBuf, 0, readScores, 0, outBytes);
    enc.copyBufferToBuffer(tBuf, 0, readT, 0, outBytes);
    this.device.queue.submit([enc.finish()]);

    await Promise.all([readRgba.mapAsync(1), readScores.mapAsync(1), readT.mapAsync(1)]);
    const rgba = new Uint8ClampedArray(readRgba.getMappedRange().slice(0));
    const scores = new Float32Array(readScores.getMappedRange().slice(0));
    const bestTRelS = new Float32Array(readT.getMappedRange().slice(0));

    readRgba.unmap();
    readScores.unmap();
    readT.unmap();
    for (const b of [uBuf, trkBuf, clrBuf, scoresBuf, tBuf, rgbaBuf, readRgba, readScores, readT]) {
      b.destroy();
    }

    return { width: outW, height: outH, rgba, scores, bestTRelS };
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
    for (const b of [
      this.demBuf,
      this.maskBuf,
      this.innerPyrBuf,
      this.innerMetaBuf,
      this.outerPyrBuf,
      this.outerMetaBuf,
    ]) {
      b?.destroy();
    }
  }
}
