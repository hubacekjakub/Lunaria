<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import type {
    HorizonProfile,
    LandmarkConfig,
    TargetLosStatus,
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
    targetLos?: TargetLosStatus | null;
    expanded: boolean;
    minimized?: boolean;
    toEnu: (latDeg: number, lonDeg: number) => { east_m: number; north_m: number };
    onfocalchange: (mm: number) => void;
    ontoggleexpand: () => void;
    ontoggleminimize?: () => void;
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
    targetLos = null,
    expanded,
    minimized = false,
    toEnu,
    onfocalchange,
    ontoggleexpand,
    ontoggleminimize,
  }: Props = $props();

  let hostEl: HTMLDivElement | undefined = $state();
  let canvasEl: HTMLCanvasElement | undefined = $state();
  let rendererReady = $state(false);
  let backendLabel = $state<'WebGPU' | 'WebGL2'>('WebGPU');
  let showHorizonLine = $state(true);
  let terrainXRay = $state(false);
  let contextLost = $state(false);
  let initError = $state<string | null>(null);

  const controller = new ViewfinderController();
  let resizeObserver: ResizeObserver | null = null;
  let lastTerrainRef: ViewfinderTerrainData | null = null;
  let lastPatchRef: TargetPatchData | null = null;
  let lastLandmarkId = '';
  let wasMinimized = false;
  let restoreRaf: number | null = null;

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
      .init(canvasEl, rect.width || 304, rect.height || 176, (state) => {
        contextLost = state === 'lost';
      })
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

  // Reset X-Ray whenever camera spot or target landmark changes so default view stays physically honest.
  $effect(() => {
    void camEnu?.e;
    void camEnu?.n;
    void activeLandmark?.id;
    terrainXRay = false;
  });

  // Restore render & resize cleanly when expanding back from minimized pill without recreating WebGL2 context.
  $effect(() => {
    const isMin = minimized;
    if (wasMinimized && !isMin && rendererReady) {
      if (restoreRaf !== null) cancelAnimationFrame(restoreRaf);
      restoreRaf = requestAnimationFrame(() => {
        restoreRaf = null;
        if (!hostEl) return;
        const r = hostEl.getBoundingClientRect();
        controller.resize(r.width, r.height);
        controller.restoreRender();
      });
    }
    wasMinimized = isMin;
  });

  $effect(() => {
    if (!rendererReady || !camEnu || !targetEnu) return;
    const targetBlocked = Boolean(targetLos?.blocked);
    const xray = terrainXRay;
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
      targetBlocked,
      terrainXRay: xray,
    });
  });

  onDestroy(() => {
    if (restoreRaf !== null) {
      cancelAnimationFrame(restoreRaf);
      restoreRaf = null;
    }
    resizeObserver?.disconnect();
    resizeObserver = null;
    controller.dispose();
  });
</script>

<aside
  class={['camera-pip', expanded && !minimized && 'expanded', minimized && 'minimized']}
  aria-label="3D Telephoto Camera Viewfinder"
>
  <div class="pip-header">
    {#if minimized}
      <span class="mono pip-title">CAM_01 · {focalMm} mm</span>
      <div class="pip-actions">
        <button
          type="button"
          class="pip-btn active"
          data-testid="pip-restore-btn"
          onclick={() => ontoggleminimize?.()}
        >
          Show
        </button>
      </div>
    {:else}
      <span class="mono pip-title"
        >CAM_01 · {focalMm} mm<span class="pip-vfov"> · vFOV {vFovDeg.toFixed(2)}°</span></span
      >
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
        {#if ontoggleminimize}
          <button
            type="button"
            class="pip-btn pip-min-btn"
            data-testid="pip-minimize-btn"
            onclick={ontoggleminimize}
            aria-label="Minimize viewfinder"
            title="Minimize viewfinder"
          >
            −
          </button>
        {/if}
      </div>
    {/if}
  </div>

  <div class="pip-canvas-host" bind:this={hostEl} data-canvas="three-webgpu">
    <canvas bind:this={canvasEl} class="pip-canvas" style:opacity={camEnu ? 1 : 0}></canvas>

    <!-- Unreal-style viewfinder reticle chrome -->
    <div class="reticle-corners" aria-hidden="true"></div>
    <div class="crosshair" aria-hidden="true"></div>

    <span class="backend-pill mono">{backendLabel}</span>

    {#if targetLos?.blocked && camEnu && !initError && !contextLost}
      <div class="los-warning mono" data-testid="pip-los-badge">
        <span>
          ⚠ {targetLos.reason === 'canopy' ? 'Canopy' : 'Terrain'} Blocked (+{targetLos.deficitDeg.toFixed(1)}°)
        </span>
        <button
          type="button"
          class={['xray-btn', terrainXRay && 'active']}
          data-testid="pip-xray-toggle"
          onclick={() => (terrainXRay = !terrainXRay)}
          title="Toggle translucent terrain to inspect occluded target"
        >
          {terrainXRay ? 'X-Ray On' : 'X-Ray'}
        </button>
      </div>
    {/if}

    {#if contextLost}
      <div class="pip-context-lost mono" data-testid="pip-context-lost">
        <span>WebGL2 context lost — tap to reload</span>
        <div class="ctx-actions">
          <button type="button" class="pip-btn active" onclick={() => controller.restoreRender()}>
            Retry Render
          </button>
          <button type="button" class="pip-btn" onclick={() => window.location.reload()}>
            Reload Page
          </button>
        </div>
      </div>
    {:else if initError}
      <div class="pip-fallback mono">{initError}</div>
    {:else if !camEnu}
      <div class="pip-fallback mono">Click map or ranked spot</div>
    {/if}

    {#if camTelemetry && activeLandmark && !contextLost}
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
    bottom: calc(var(--scrubber-h, 82px) + 22px);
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

  .camera-pip.minimized {
    width: auto;
    height: auto;
  }

  .camera-pip.minimized .pip-header {
    border-bottom: none;
  }

  .camera-pip.minimized .pip-canvas-host {
    flex: 0 0 0;
    height: 0;
    min-height: 0;
    visibility: hidden;
  }

  .pip-min-btn {
    display: none;
    align-items: center;
    justify-content: center;
    font-weight: 700;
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

  .los-warning {
    position: absolute;
    top: 10px;
    left: 10px;
    width: fit-content;
    max-width: calc(100% - 76px);
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3px 6px;
    border-radius: 5px;
    font-size: 9.5px;
    line-height: 1.2;
    color: #fde68a;
    background: rgba(120, 53, 15, 0.82);
    border: 1px solid rgba(251, 191, 36, 0.58);
    backdrop-filter: blur(6px);
    z-index: 4;
  }

  .xray-btn {
    flex-shrink: 0;
    padding: 2px 6px;
    border-radius: 4px;
    font-size: 9px;
    font-weight: 600;
    border: 1px solid rgba(253, 224, 71, 0.55);
    background: rgba(15, 23, 42, 0.72);
    color: #fef3c7;
    cursor: pointer;
  }

  .xray-btn.active {
    background: rgba(56, 189, 248, 0.28);
    border-color: var(--accent-cyan);
    color: var(--text-lunar);
  }

  .pip-context-lost {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 12px;
    text-align: center;
    font-size: 11px;
    color: #fecaca;
    background: rgba(5, 8, 17, 0.88);
    z-index: 6;
  }

  .ctx-actions {
    display: flex;
    gap: 6px;
  }

  @media (max-width: 820px) {
    .camera-pip {
      left: calc(10px + var(--safe-left));
      right: calc(10px + var(--safe-right));
      width: auto;
      height: 196px;
      bottom: calc(var(--scrubber-h, 118px) + 18px + var(--safe-bottom));
    }

    .camera-pip.expanded {
      left: calc(8px + var(--safe-left));
      right: calc(8px + var(--safe-right));
      width: auto;
      height: min(56dvh, 420px);
      bottom: calc(var(--scrubber-h, 118px) + 18px + var(--safe-bottom));
      z-index: 16;
    }

    .pip-vfov {
      display: none;
    }

    .camera-pip.minimized {
      left: auto;
      right: calc(10px + var(--safe-right));
      width: auto;
      height: auto;
      bottom: calc(var(--scrubber-h, 118px) + 18px + var(--safe-bottom));
    }

    .pip-min-btn {
      display: inline-flex;
    }

    .pip-header {
      padding: 5px 8px;
      gap: 4px;
    }

    .pip-title {
      font-size: 10.5px;
    }

    .pip-btn {
      padding: 4px 8px;
      min-height: 28px;
      font-size: 11px;
      display: inline-flex;
      align-items: center;
    }

    .los-warning {
      font-size: 10px;
      padding: 4px 7px;
      right: 60px;
    }

    .xray-btn {
      padding: 3px 7px;
      min-height: 24px;
      font-size: 10px;
    }

    .pip-hud-bottom {
      left: 10px;
      right: 10px;
      bottom: 9px;
      gap: 5px;
      flex-wrap: wrap;
      align-items: flex-end;
    }

    .pip-telemetry {
      font-size: 9.5px;
      min-width: 0;
    }

    .focal-chips {
      gap: 3px;
    }

    .chip {
      padding: 4px 7px;
      min-height: 26px;
      font-size: 10.5px;
      display: inline-flex;
      align-items: center;
    }
  }
</style>
