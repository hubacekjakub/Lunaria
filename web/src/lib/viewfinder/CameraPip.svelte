<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import type {
    HorizonProfile,
    LandmarkConfig,
    TargetPatchData,
    TopocentricState,
    ViewfinderTerrainData,
  } from '../compute/types';
  import { ViewfinderController } from './scene';

  interface CamTelemetry {
    distKm: number;
    azDeg: number;
    targetAltDeg: number;
    bodyDiamDeg: number;
    scaleRatio: number;
  }

  interface Props {
    terrain: ViewfinderTerrainData | null;
    landmarks: LandmarkConfig[];
    activeLandmark: LandmarkConfig | null;
    targetEnu: { e: number; n: number; gz: number; targetZ: number } | null;
    targetPatch: TargetPatchData | null;
    camEnu: { e: number; n: number; gz: number } | null;
    camLonLat: [number, number] | null;
    camTelemetry: CamTelemetry | null;
    focalMm: number;
    bodyState: TopocentricState | null;
    horizonProfile: HorizonProfile | null;
    expanded: boolean;
    toEnu: (latDeg: number, lonDeg: number) => { east_m: number; north_m: number };
    onfocalchange: (mm: number) => void;
    ontoggleexpand: () => void;
  }

  let {
    terrain,
    landmarks,
    activeLandmark,
    targetEnu,
    targetPatch,
    camEnu,
    camLonLat,
    camTelemetry,
    focalMm,
    bodyState,
    horizonProfile,
    expanded,
    toEnu,
    onfocalchange,
    ontoggleexpand,
  }: Props = $props();

  let hostEl: HTMLDivElement | undefined = $state();
  let canvasEl: HTMLCanvasElement | undefined = $state();
  let rendererReady = $state(false);
  let backendLabel = $state<'WebGPU' | 'WebGL2'>('WebGPU');
  let showHorizonLine = $state(true);
  let initError = $state<string | null>(null);

  const controller = new ViewfinderController();
  let resizeObserver: ResizeObserver | null = null;
  let lastTerrainRef: ViewfinderTerrainData | null = null;
  let lastPatchRef: TargetPatchData | null = null;
  let lastLandmarkId = '';

  const vFovDeg = $derived((2 * Math.atan(24 / (2 * focalMm)) * 180) / Math.PI);
  const focalPresets = [70, 200, 300, 600];
  const googleMapsUrl = $derived(
    camLonLat
      ? `https://www.google.com/maps/search/?api=1&query=${camLonLat[1].toFixed(6)},${camLonLat[0].toFixed(6)}`
      : null
  );

  onMount(() => {
    if (!canvasEl || !hostEl) return;
    const rect = hostEl.getBoundingClientRect();
    controller
      .init(canvasEl, rect.width || 304, rect.height || 176)
      .then((label) => {
        backendLabel = label;
        rendererReady = true;
      })
      .catch((err) => {
        initError = err instanceof Error ? err.message : String(err);
      });

    resizeObserver = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      controller.resize(entry.contentRect.width, entry.contentRect.height);
    });
    resizeObserver.observe(hostEl);
  });

  $effect(() => {
    if (!rendererReady || !terrain || terrain === lastTerrainRef) return;
    lastTerrainRef = terrain;
    const pads = landmarks.map((lm) => {
      const enu = toEnu(lm.lat_deg, lm.lon_deg);
      return { e: enu.east_m, n: enu.north_m, radiusM: 140 };
    });
    controller.setTerrain(terrain, pads);
  });

  $effect(() => {
    if (
      !rendererReady ||
      !activeLandmark ||
      !targetEnu ||
      !targetPatch ||
      (targetPatch === lastPatchRef && activeLandmark.id === lastLandmarkId)
    ) {
      return;
    }
    lastPatchRef = targetPatch;
    lastLandmarkId = activeLandmark.id;
    controller.setActiveLandmark(activeLandmark, targetEnu.e, targetEnu.n, targetEnu.gz, targetPatch);
  });

  $effect(() => {
    if (!rendererReady || !camEnu || !targetEnu) return;
    controller.updateCamera({
      camE: camEnu.e,
      camN: camEnu.n,
      camGroundZ: camEnu.gz,
      targetE: targetEnu.e,
      targetN: targetEnu.n,
      targetZ: targetEnu.targetZ,
      focalMm,
      body: 'moon',
      bodyState,
      horizonProfile,
      showHorizonLine,
    });
  });

  onDestroy(() => {
    resizeObserver?.disconnect();
    resizeObserver = null;
    controller.dispose();
  });
</script>

<aside class={['camera-pip', expanded && 'expanded']} aria-label="3D Telephoto Camera Viewfinder">
  <div class="pip-header">
    <span class="mono pip-title">CAM_01 · {focalMm} mm · vFOV {vFovDeg.toFixed(2)}°</span>
    <div class="pip-actions">
      {#if googleMapsUrl}
        <a
          class="pip-btn maps-pip-btn"
          data-testid="pip-google-maps"
          href={googleMapsUrl}
          target="_blank"
          rel="noopener noreferrer"
          title="Open selected camera spot in Google Maps"
        >
          Maps ↗
        </a>
      {/if}
      <button
        type="button"
        class={['pip-btn', showHorizonLine && 'active']}
        onclick={() => (showHorizonLine = !showHorizonLine)}
        title="Toggle 360° computed horizon line overlay"
      >
        Horizon
      </button>
      <button type="button" class="pip-btn" onclick={ontoggleexpand}>
        {expanded ? 'Shrink' : 'Expand'}
      </button>
    </div>
  </div>

  <div class="pip-canvas-host" bind:this={hostEl} data-canvas="three-webgpu">
    <canvas bind:this={canvasEl} class="pip-canvas" style:opacity={camEnu ? 1 : 0}></canvas>

    <!-- Unreal-style viewfinder reticle chrome -->
    <div class="reticle-corners" aria-hidden="true"></div>
    <div class="crosshair" aria-hidden="true"></div>

    <span class="backend-pill mono">{backendLabel}</span>

    {#if initError}
      <div class="pip-fallback mono">{initError}</div>
    {:else if !camEnu}
      <div class="pip-fallback mono">Click map or ranked spot</div>
    {/if}

    {#if camTelemetry && activeLandmark}
      <div class="pip-hud-bottom">
        <div class="pip-telemetry mono">
          <span class="lm">{activeLandmark.name}</span>
          <span>{camTelemetry.distKm.toFixed(2)} km · BRG {camTelemetry.azDeg.toFixed(1)}°</span>
          <span>Target {camTelemetry.targetAltDeg.toFixed(2)}° · Moon {camTelemetry.scaleRatio.toFixed(2)}×</span>
        </div>
        <div class="focal-chips mono">
          {#each focalPresets as mm (mm)}
            <button
              type="button"
              class={['chip', focalMm === mm && 'active']}
              onclick={() => onfocalchange(mm)}
            >
              {mm}
            </button>
          {/each}
        </div>
      </div>
    {/if}
  </div>
</aside>

<style>
  .camera-pip {
    position: absolute;
    right: 14px;
    bottom: 104px;
    width: 306px;
    height: 208px;
    border-radius: 10px;
    overflow: hidden;
    background: rgba(6, 10, 20, 0.96);
    border: 1px solid var(--border-lunar);
    box-shadow: 0 18px 40px rgba(0, 0, 0, 0.68), 0 0 24px rgba(56, 189, 248, 0.14);
    display: flex;
    flex-direction: column;
    transition: width 180ms ease, height 180ms ease;
    z-index: 10;
  }

  .camera-pip.expanded {
    width: 440px;
    height: 300px;
  }

  .pip-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 5px 8px;
    background: rgba(11, 18, 34, 0.96);
    border-bottom: 1px solid var(--border-subtle);
    font-size: 11px;
  }

  .pip-title {
    color: var(--text-lunar);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .pip-actions {
    display: flex;
    gap: 4px;
    flex-shrink: 0;
  }

  .pip-btn {
    border: 1px solid var(--border-subtle);
    background: transparent;
    padding: 2px 6px;
    border-radius: 4px;
    font-size: 10px;
    color: var(--text-secondary);
    cursor: pointer;
  }

  .pip-btn:hover,
  .pip-btn.active {
    color: var(--text-lunar);
    border-color: var(--border-lunar);
    background: rgba(56, 189, 248, 0.14);
  }

  .maps-pip-btn {
    text-decoration: none;
    color: var(--accent-moonlight);
    display: inline-flex;
    align-items: center;
    white-space: nowrap;
  }

  .pip-canvas-host {
    position: relative;
    flex: 1;
    min-height: 0;
    background: #070d1c;
    overflow: hidden;
  }

  .pip-canvas {
    width: 100%;
    height: 100%;
    display: block;
  }

  .reticle-corners {
    position: absolute;
    inset: 9px;
    border: 1px solid rgba(186, 230, 253, 0.24);
    pointer-events: none;
  }

  .crosshair {
    position: absolute;
    left: 50%;
    top: 50%;
    width: 14px;
    height: 14px;
    transform: translate(-50%, -50%);
    pointer-events: none;
  }

  .crosshair::before,
  .crosshair::after {
    content: '';
    position: absolute;
    background: rgba(254, 243, 199, 0.48);
  }

  .crosshair::before {
    left: 0;
    right: 0;
    top: 6px;
    height: 1px;
  }

  .crosshair::after {
    top: 0;
    bottom: 0;
    left: 6px;
    width: 1px;
  }

  .backend-pill {
    position: absolute;
    top: 12px;
    right: 12px;
    padding: 1px 5px;
    border-radius: 3px;
    font-size: 9px;
    letter-spacing: 0.04em;
    background: rgba(5, 8, 17, 0.68);
    border: 1px solid rgba(148, 163, 184, 0.28);
    color: var(--text-lunar);
    pointer-events: none;
  }

  .pip-fallback {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 10px;
    text-align: center;
    font-size: 11px;
    color: var(--text-secondary);
    pointer-events: none;
  }

  .pip-hud-bottom {
    position: absolute;
    left: 12px;
    right: 12px;
    bottom: 11px;
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 6px;
    pointer-events: none;
  }

  .pip-telemetry {
    display: flex;
    flex-direction: column;
    gap: 1px;
    font-size: 9.5px;
    line-height: 1.25;
    color: var(--text-lunar);
    text-shadow: 0 1px 4px rgba(0, 0, 0, 0.9);
  }

  .pip-telemetry .lm {
    font-family: var(--font-sans);
    font-weight: 600;
    font-size: 10.5px;
    color: var(--accent-moonlight);
  }

  .focal-chips {
    display: flex;
    gap: 2px;
    pointer-events: auto;
  }

  .chip {
    padding: 1px 4px;
    border-radius: 3px;
    font-size: 9px;
    border: 1px solid rgba(148, 163, 184, 0.28);
    background: rgba(5, 8, 17, 0.72);
    color: var(--text-secondary);
    cursor: pointer;
  }

  .chip:hover,
  .chip.active {
    color: var(--accent-moonlight);
    border-color: rgba(254, 243, 199, 0.55);
    background: rgba(56, 189, 248, 0.18);
  }
</style>
