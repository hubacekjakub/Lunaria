// Shared singleton WebGPU GPUDevice manager so offscreen WGSL compute (`WebGpuComputeRunner`)
// and Three.js r188 `WebGPURenderer` share one device without dual-device Dawn/VRAM contention.

/* eslint-disable @typescript-eslint/no-explicit-any */
export interface SharedGpuDevice {
  device: any;
  adapterName: string;
  maxStorageBinding: number;
}

let cachedPromise: Promise<SharedGpuDevice | null> | null = null;

export function getSharedGpuDevice(minStorageBytes = 134_217_728): Promise<SharedGpuDevice | null> {
  if (cachedPromise) return cachedPromise;

  cachedPromise = (async () => {
    const nav = navigator as any;
    if (!nav?.gpu) return null;
    try {
      const adapter = await nav.gpu.requestAdapter({ powerPreference: 'high-performance' });
      if (!adapter) return null;

      const maxSupported = adapter.limits?.maxStorageBufferBindingSize ?? 128 * 1024 * 1024;
      const requiredFeatures: string[] = [];
      if (adapter.features?.has?.('core-features-and-limits')) {
        requiredFeatures.push('core-features-and-limits');
      }

      const targetLimit = Math.min(maxSupported, Math.max(minStorageBytes, 128 * 1024 * 1024));
      const device = await adapter.requestDevice({
        requiredFeatures,
        requiredLimits: {
          maxStorageBufferBindingSize: targetLimit,
        },
      });

      const adapterName =
        adapter.info?.description || adapter.info?.device || adapter.info?.vendor || 'WebGPU Adapter';

      device.lost?.then(() => {
        cachedPromise = null;
      });

      return { device, adapterName, maxStorageBinding: targetLimit };
    } catch {
      cachedPromise = null;
      return null;
    }
  })();

  return cachedPromise;
}
