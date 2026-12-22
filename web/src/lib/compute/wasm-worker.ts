// Dedicated Web Worker running pure-Rust `terrain-wasm` off the main thread
// whenever WebGPU is unavailable or adapter creation fails.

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
      const bytes = new Uint8Array(payload.bytes);
      engine?.free();
      engine = new LocalityEngine(bytes);
      const hillRgba = engine.compute_hillshade_rgba(payload.hillshadeStride ?? 4);
      const ih = engine.inner_width();
      const iv = engine.inner_height();
      const stride = payload.hillshadeStride ?? 4;
      const hw = Math.ceil(ih / stride);
      const hh = Math.ceil(iv / stride);
      const msg = {
        id,
        ok: true,
        result: {
          metadata: JSON.parse(engine.metadata_json()),
          origin: JSON.parse(engine.origin_json()),
          bounds: JSON.parse(engine.bounds_wgs84_json()),
          hillshade: { width: hw, height: hh, rgba: hillRgba.buffer },
        },
      };
      (self as unknown as Worker).postMessage(msg, [hillRgba.buffer]);
      return;
    }

    if (!engine) throw new Error('LocalityEngine not loaded');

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
