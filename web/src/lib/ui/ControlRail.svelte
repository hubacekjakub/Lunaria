<script lang="ts">
  import {
    WALK_MASK,
    type CandidateSpot,
    type ComputeBackend,
    type HorizonProfile,
    type LandmarkConfig,
    type TopocentricState,
  } from '../compute/types';
  import { LOCALITIES } from '../localities';
  import { formatPragueTime } from '../time/czech-time';
  import type { BasemapKind } from '../map/cuzk-styles';
  import HorizonChart from './HorizonChart.svelte';

  interface Props {
    selectedSlug: string;
    landmarks: LandmarkConfig[];
    activeLandmarkId: string;
    isCustomTarget: boolean;
    customTargetHeightM: number;
    altMinDeg: number;
    altMaxDeg: number;
    trailsOnly: boolean;
    basemap: BasemapKind;
    focalMm: number;
    horizonProfile: HorizonProfile | null;
    bodyState: TopocentricState | null;
    targetAzDeg: number | null;
    candidates: CandidateSpot[];
    selectedSpotIdx: number | null;
    camLonLat: [number, number] | null;
    dayStartUtcMs: number;
    backend: ComputeBackend;
    adapterName: string;
    computeMs: number;
    computing: boolean;
    horizonLoading?: boolean;
    onclose: () => void;
    onlocalitychange: (slug: string) => void;
    onlandmarkchange: (id: string) => void;
    oncustomheightchange: (h: number) => void;
    onaltmaxchange: (val: number) => void;
    ontrailschange: (val: boolean) => void;
    onbasemapchange: (kind: BasemapKind) => void;
    onfocalchange: (mm: number) => void;
    onselectspot: (idx: number) => void;
  }

  let {
    selectedSlug,
    landmarks,
    activeLandmarkId,
    isCustomTarget,
    customTargetHeightM,
    altMinDeg,
    altMaxDeg,
    trailsOnly,
    basemap,
    focalMm,
    horizonProfile,
    bodyState,
    targetAzDeg,
    candidates,
    selectedSpotIdx,
    camLonLat,
    dayStartUtcMs,
    backend,
    adapterName,
    computeMs,
    computing,
    horizonLoading = false,
    onclose,
    onlocalitychange,
    onlandmarkchange,
    oncustomheightchange,
    onaltmaxchange,
    ontrailschange,
    onbasemapchange,
    onfocalchange,
    onselectspot,
  }: Props = $props();

  const activeLandmark = $derived(
    landmarks.find((l) => l.id === activeLandmarkId) ?? landmarks[0] ?? null
  );

  const googleMapsUrl = $derived(
    camLonLat
      ? `https://www.google.com/maps/search/?api=1&query=${camLonLat[1].toFixed(6)},${camLonLat[0].toFixed(6)}`
      : null
  );

  function fmtTime(tRelS: number): string {
    return formatPragueTime(dayStartUtcMs + Math.round(tRelS) * 1000);
  }

  function spotTag(mask: number): string {
    if ((mask & WALK_MASK.TOURIST_TRAIL) !== 0) return 'KČT';
    if ((mask & WALK_MASK.ROAD_PATH) !== 0) return 'Trail';
    if ((mask & WALK_MASK.FOREST_DENSE) !== 0) return 'Forest';
    return 'Open';
  }
</script>

<aside class="control-rail" aria-label="Shot Planner Controls">
  <header class="rail-header">
    <div>
      <div class="rail-brand">LUNARIA</div>
      <div class="rail-sub">Moonlight Console</div>
    </div>
    <button type="button" class="ghost-btn" onclick={onclose} title="Collapse menu">Hide</button>
  </header>

  <div class="backend-bar mono" data-testid="compute-backend">
    <span class={['dot', backend === 'WebGPU' ? 'gpu' : 'cpu', computing && 'pulsing']}></span>
    <span class="backend-name" title={adapterName}>{backend}</span>
    <span class="backend-ms">
      {#if computing}
        <span class="inline-spin" aria-hidden="true"></span>Computing…
      {:else}
        {computeMs.toFixed(0)} ms
      {/if}
    </span>
  </div>

  <div class="rail-section">
    <label class="label" for="locality-select">Locality</label>
    <select
      id="locality-select"
      class="input"
      value={selectedSlug}
      onchange={(e) => onlocalitychange((e.currentTarget as HTMLSelectElement).value)}
    >
      {#each LOCALITIES as loc (loc.slug)}
        <option value={loc.slug}>{loc.label}</option>
      {/each}
    </select>
  </div>

  <div class="rail-section">
    <label class="label" for="landmark-select">Target Landmark</label>
    {#if landmarks.length > 0}
      <select
        id="landmark-select"
        class="input"
        value={activeLandmarkId}
        onchange={(e) => onlandmarkchange((e.currentTarget as HTMLSelectElement).value)}
      >
        {#each landmarks as lm (lm.id)}
          <option value={lm.id}>{lm.name} ({lm.top_elev_m.toFixed(0)} m)</option>
        {/each}
      </select>
      {#if isCustomTarget}
        <div class="landmark-card">
          <span>◎ Custom Target</span>
          <span class="mono lunar">+{customTargetHeightM.toFixed(0)} m</span>
        </div>
        <div class="label-row">
          <label class="label" for="custom-target-h">Subject Height</label>
          <span class="mono lunar">{customTargetHeightM.toFixed(0)} m</span>
        </div>
        <input
          id="custom-target-h"
          type="range"
          min="2"
          max="120"
          step="2"
          value={customTargetHeightM}
          oninput={(e) => oncustomheightchange(parseFloat((e.currentTarget as HTMLInputElement).value))}
        />
      {:else if activeLandmark}
        <div class="landmark-card">
          <span>{activeLandmark.name}</span>
          <span class="mono lunar">{activeLandmark.top_elev_m.toFixed(0)} m</span>
        </div>
      {/if}
    {/if}
  </div>

  <div class="rail-section">
    <div class="label-row">
      <label class="label" for="alt-band">Horizon Alt Band</label>
      <span class="mono lunar">{altMinDeg.toFixed(1)}°–{altMaxDeg.toFixed(1)}°</span>
    </div>
    <input
      id="alt-band"
      type="range"
      min="2"
      max="10"
      step="0.5"
      value={altMaxDeg}
      oninput={(e) => onaltmaxchange(parseFloat((e.currentTarget as HTMLInputElement).value))}
    />
    <label class="toggle-row">
      <input
        id="trails-only"
        type="checkbox"
        checked={trailsOnly}
        onchange={(e) => ontrailschange((e.currentTarget as HTMLInputElement).checked)}
      />
      <span>Trails &amp; roads only (ZABAGED®)</span>
    </label>
    <div class="seg-row">
      <button
        type="button"
        class={['seg-btn', basemap === 'ztm' && 'active']}
        onclick={() => onbasemapchange('ztm')}
      >
        ZTM Topo
      </button>
      <button
        type="button"
        class={['seg-btn', basemap === 'ortho' && 'active']}
        onclick={() => onbasemapchange('ortho')}
      >
        Ortofoto
      </button>
    </div>
  </div>

  <div class="rail-section">
    <div class="label-row">
      <label class="label" for="focal-mm">Camera Lens (35 mm)</label>
      <span class="mono lunar">{focalMm} mm</span>
    </div>
    <input
      id="focal-mm"
      type="range"
      min="70"
      max="600"
      step="10"
      value={focalMm}
      oninput={(e) => onfocalchange(parseInt((e.currentTarget as HTMLInputElement).value, 10))}
    />
  </div>

  <!-- Embedded 360° Horizon Profile inside the right menu -->
  <HorizonChart profile={horizonProfile} {bodyState} {targetAzDeg} loading={computing || horizonLoading} />

  <div class="rail-section spots-panel">
    <div class="label-row">
      <span class="label">Ranked Spots</span>
      <span class="mono muted">
        {#if computing}
          <span class="inline-spin" aria-hidden="true"></span>Updating…
        {:else}
          {candidates.length} found
        {/if}
      </span>
    </div>
    {#if camLonLat && googleMapsUrl}
      <div class="selected-spot-bar">
        <span class="mono coord-readout" title="Selected camera GPS coordinates (WGS84)">
          {camLonLat[1].toFixed(5)}, {camLonLat[0].toFixed(5)}
        </span>
        <a
          class="maps-link"
          data-testid="open-google-maps"
          href={googleMapsUrl}
          target="_blank"
          rel="noopener noreferrer"
          title="Open selected camera spot in Google Maps"
        >
          Google Maps ↗
        </a>
      </div>
    {/if}
    {#if candidates.length === 0}
      <div class="muted-note">
        {computing ? 'Scanning terrain alignments…' : 'No clear alignments in current horizon band / filter.'}
      </div>
    {:else}
      <div class={['spot-list', computing && 'dimmed']} data-testid="ranked-spots">
        {#each candidates as spot, i (`${i}-${spot.e_m.toFixed(0)}-${spot.n_m.toFixed(0)}`)}
          <button
            type="button"
            class={['spot-item', selectedSpotIdx === i && 'selected']}
            onclick={() => onselectspot(i)}
          >
            <div class="spot-main">
              <span class="spot-rank">#{i + 1}</span>
              <span class="mono">{Math.round(spot.score * 100)}%</span>
              <span class="spot-tag">{spotTag(spot.walk_mask)}</span>
            </div>
            <div class="spot-meta mono">
              <span>{fmtTime(spot.t_rel_s)}</span>
              <span>{(spot.dist_m / 1000).toFixed(2)} km</span>
            </div>
          </button>
        {/each}
      </div>
    {/if}
  </div>
</aside>

<style>
  .control-rail {
    width: 300px;
    flex-shrink: 0;
    height: 100%;
    background: var(--bg-panel);
    border-left: 1px solid var(--border-lunar);
    padding: 13px;
    display: flex;
    flex-direction: column;
    gap: 11px;
    overflow-y: auto;
  }

  .rail-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-bottom: 9px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .rail-brand {
    font-size: 14px;
    font-weight: 700;
    letter-spacing: 0.14em;
    color: var(--text-lunar);
  }

  .rail-sub {
    font-size: 11px;
    color: var(--text-secondary);
  }

  .backend-bar {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    padding: 5px 8px;
    border-radius: 6px;
    background: rgba(5, 8, 17, 0.72);
    border: 1px solid var(--border-subtle);
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 999px;
  }

  .dot.gpu {
    background: #38bdf8;
    box-shadow: 0 0 8px #38bdf8;
  }

  .dot.cpu {
    background: #fef3c7;
  }

  .backend-name {
    color: var(--text-lunar);
    flex: 1;
  }

  .backend-ms {
    color: var(--text-secondary);
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .dot.pulsing {
    animation: dot-pulse 1s ease-in-out infinite;
  }

  .inline-spin {
    display: inline-block;
    width: 9px;
    height: 9px;
    border-radius: 999px;
    border: 1.5px solid rgba(186, 230, 253, 0.25);
    border-top-color: var(--accent-cyan);
    animation: rail-spin 0.7s linear infinite;
    margin-right: 4px;
    vertical-align: middle;
  }

  @keyframes rail-spin {
    to {
      transform: rotate(360deg);
    }
  }

  @keyframes dot-pulse {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.4;
    }
  }

  .ghost-btn {
    border: 1px solid var(--border-subtle);
    background: transparent;
    padding: 4px 8px;
    border-radius: 6px;
    font-size: 11px;
    color: var(--text-secondary);
    cursor: pointer;
  }

  .rail-section {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .label-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .label {
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--text-secondary);
  }

  .lunar {
    font-size: 12px;
    color: var(--text-lunar);
  }

  .muted {
    font-size: 11px;
    color: var(--text-secondary);
  }

  .input {
    width: 100%;
    padding: 6px 8px;
    border-radius: 7px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    font-size: 12px;
  }

  .landmark-card {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 6px 9px;
    border-radius: 7px;
    background: rgba(56, 189, 248, 0.08);
    border: 1px solid var(--border-lunar);
    font-size: 12px;
  }

  .seg-row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }

  .seg-btn {
    padding: 5px 6px;
    border-radius: 7px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    font-size: 12px;
    cursor: pointer;
  }

  .seg-btn.active {
    background: rgba(56, 189, 248, 0.18);
    border-color: var(--accent-cyan);
    color: var(--text-lunar);
    font-weight: 600;
  }

  input[type='range'] {
    width: 100%;
    accent-color: var(--accent-cyan);
  }

  .toggle-row {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    color: var(--text-primary);
    cursor: pointer;
    margin-top: 2px;
  }

  .spots-panel {
    padding-top: 8px;
    border-top: 1px solid var(--border-subtle);
  }

  .selected-spot-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 5px 8px;
    border-radius: 7px;
    background: rgba(5, 8, 17, 0.72);
    border: 1px solid var(--border-subtle);
  }

  .coord-readout {
    font-size: 10.5px;
    color: var(--text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .maps-link {
    flex-shrink: 0;
    padding: 2px 7px;
    border-radius: 5px;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--accent-moonlight);
    background: rgba(56, 189, 248, 0.14);
    border: 1px solid rgba(56, 189, 248, 0.42);
    text-decoration: none;
    white-space: nowrap;
  }

  .maps-link:hover {
    border-color: var(--accent-moonlight);
    background: rgba(56, 189, 248, 0.24);
  }

  .spot-list {
    display: flex;
    flex-direction: column;
    gap: 5px;
    transition: opacity 150ms ease;
  }

  .spot-list.dimmed {
    opacity: 0.6;
  }

  .spot-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 6px 8px;
    border-radius: 7px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    cursor: pointer;
    font-size: 12px;
    text-align: left;
  }

  .spot-item:hover {
    border-color: var(--border-lunar);
  }

  .spot-item.selected {
    background: rgba(56, 189, 248, 0.16);
    border-color: var(--accent-moonlight);
  }

  .spot-main {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .spot-rank {
    font-weight: 700;
    color: var(--accent-moonlight);
  }

  .spot-tag {
    font-size: 10px;
    padding: 1px 5px;
    border-radius: 4px;
    background: rgba(148, 163, 184, 0.15);
    color: var(--text-secondary);
  }

  .spot-meta {
    display: flex;
    gap: 6px;
    font-size: 10px;
    color: var(--text-secondary);
  }

  .muted-note {
    font-size: 11px;
    color: var(--text-secondary);
    line-height: 1.4;
  }

  @media (max-width: 820px) {
    .control-rail {
      position: fixed;
      right: 0;
      top: 0;
      height: 100dvh;
      z-index: 25;
      width: min(320px, 90vw);
      padding-top: calc(13px + var(--safe-top));
      padding-bottom: calc(20px + var(--safe-bottom));
      padding-right: calc(13px + var(--safe-right));
      background: rgba(7, 12, 22, 0.98);
      backdrop-filter: blur(16px);
      -webkit-overflow-scrolling: touch;
      box-shadow: -12px 0 36px rgba(0, 0, 0, 0.65);
    }

    select.input {
      font-size: 16px;
      min-height: 40px;
    }

    .spot-item,
    .seg-btn {
      min-height: 40px;
    }

    .ghost-btn {
      min-height: 34px;
      padding: 5px 11px;
    }

    .maps-link {
      padding: 6px 10px;
      min-height: 32px;
      display: inline-flex;
      align-items: center;
    }
  }
</style>
