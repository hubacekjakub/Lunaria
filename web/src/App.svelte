<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { LunariaComputeEngine } from './lib/compute/engine';
  import type {
    BoundsWgs84,
    CandidateSpot,
    CelestialBody,
    ComputeBackend,
    HorizonProfile,
    InverseParams,
    LandmarkConfig,
    TopocentricState,
    TrackSample,
  } from './lib/compute/types';
  import { CUZK_ATTRIBUTION, type BasemapKind } from './lib/map/cuzk-styles';
  import MapView from './lib/map/MapView.svelte';
  import ControlRail from './lib/ui/ControlRail.svelte';
  import TimeScrubber from './lib/ui/TimeScrubber.svelte';

  const engine = new LunariaComputeEngine();

  let status = $state<'loading' | 'ready' | 'error'>('loading');
  let errorMsg = $state<string | null>(null);
  let computing = $state(false);
  let backend = $state<ComputeBackend>('WASM CPU');
  let adapterName = $state('Initializing…');
  let computeMs = $state(0);

  let selectedSlug = $state('palava');
  let landmarks = $state<LandmarkConfig[]>([]);
  let activeLandmarkId = $state('');
  let bounds = $state<BoundsWgs84 | null>(null);
  let hillshade = $state<{ width: number; height: number; rgba: Uint8ClampedArray } | null>(null);
  let contourRgba = $state<Uint8ClampedArray | null>(null);
  let contourWidth = $state(0);
  let contourHeight = $state(0);
  let candidates = $state<CandidateSpot[]>([]);
  let selectedSpotIdx = $state<number | null>(null);
  let horizonProfile = $state<HorizonProfile | null>(null);

  let body = $state<CelestialBody>('moon');
  let dateStr = $state('2026-12-23');
  let altMinDeg = $state(0.0);
  let altMaxDeg = $state(5.0);
  let trailsOnly = $state(false);
  let basemap = $state<BasemapKind>('ztm');
  let focalMm = $state(300);
  let pipExpanded = $state(false);
  let menuOpen = $state(true);

  let camLonLat = $state<[number, number] | null>(null);
  let camEnu = $state<{ e: number; n: number; gz: number } | null>(null);
  let activeTrack = $state<TrackSample[]>([]);
  let timeRelS = $state(0);
  let snappedTRelS = $state<number | null>(null);
  let windowMinS = $state(0);
  let windowMaxS = $state(86400);
  let bodyState = $state<TopocentricState | null>(null);

  const activeLandmark = $derived(
    landmarks.find((l) => l.id === activeLandmarkId) ?? landmarks[0] ?? null
  );

  const dayStartUtcMs = $derived.by(() => {
    const [y, m, d] = dateStr.split('-').map(Number);
    if (!y || !m || !d) return Date.UTC(2026, 11, 23);
    return Date.UTC(y, m - 1, d, 0, 0, 0);
  });

  const vFovDeg = $derived((2 * Math.atan(24 / (2 * focalMm)) * 180) / Math.PI);
  const hFovDeg = $derived((2 * Math.atan(36 / (2 * focalMm)) * 180) / Math.PI);

  const camTelemetry = $derived.by(() => {
    if (!camEnu || !activeLandmark || status !== 'ready') return null;
    const tEnu = engine.wgs84ToEnu(activeLandmark.lat_deg, activeLandmark.lon_deg);
    const de = tEnu.east_m - camEnu.e;
    const dn = tEnu.north_m - camEnu.n;
    const distM = Math.hypot(de, dn);
    const azDeg = ((Math.atan2(de, dn) * 180) / Math.PI + 360) % 360;
    const targetGz = engine.sampleGroundZ(tEnu.east_m, tEnu.north_m);
    const targetZ =
      (Number.isFinite(targetGz) ? targetGz : activeLandmark.base_elev_m) +
      Math.max(8, activeLandmark.top_elev_m - activeLandmark.base_elev_m) * 0.6;
    const obsZ = camEnu.gz + 1.7;
    const dropM = -((1 - 0.13) * distM * distM) / (2 * 6371000);
    const targetAltDeg = (Math.atan2(targetZ - obsZ + dropM, Math.max(1, distM)) * 180) / Math.PI;
    const subjH = Math.max(12, activeLandmark.top_elev_m - activeLandmark.base_elev_m);
    const subjAngDeg = (Math.atan(subjH / Math.max(1, distM)) * 180) / Math.PI;
    const bodyDiamDeg = bodyState ? (bodyState.semi_diam_rad * 2 * 180) / Math.PI : 0.54;
    const scaleRatio = bodyDiamDeg / Math.max(0.05, subjAngDeg);
    return { distKm: distM / 1000, azDeg, targetAltDeg, bodyDiamDeg, scaleRatio };
  });

  function updateBodyState(): void {
    if (status !== 'ready' || !activeLandmark) return;
    const lat = camLonLat ? camLonLat[1] : activeLandmark.lat_deg;
    const lon = camLonLat ? camLonLat[0] : activeLandmark.lon_deg;
    const elev = camEnu ? camEnu.gz + 1.7 : activeLandmark.base_elev_m;
    bodyState = engine.bodyStateAt(body, dayStartUtcMs + Math.round(timeRelS) * 1000, lat, lon, elev);
  }

  async function refreshHorizon(e: number, n: number): Promise<void> {
    if (status !== 'ready') return;
    horizonProfile = await engine.horizon360(e, n, 360, true);
  }

  async function recomputeInverse(): Promise<void> {
    if (status !== 'ready' || !activeLandmark) return;
    computing = true;
    try {
      const tEnu = engine.wgs84ToEnu(activeLandmark.lat_deg, activeLandmark.lon_deg);
      const tGz = engine.sampleGroundZ(tEnu.east_m, tEnu.north_m);
      const targetZ =
        (Number.isFinite(tGz) ? tGz : activeLandmark.base_elev_m) +
        Math.max(8, activeLandmark.top_elev_m - activeLandmark.base_elev_m) * 0.6;

      const track = engine.buildHorizonTrack(
        body,
        dayStartUtcMs,
        activeLandmark.lat_deg,
        activeLandmark.lon_deg,
        Number.isFinite(tGz) ? tGz : activeLandmark.base_elev_m,
        altMinDeg,
        altMaxDeg,
        60
      );
      activeTrack = track;

      const params: InverseParams = {
        target_e_m: tEnu.east_m,
        target_n_m: tEnu.north_m,
        target_z_m: targetZ,
        min_dist_m: activeLandmark.default_min_dist_m,
        max_dist_m: activeLandmark.default_max_dist_m,
        eye_height_m: 1.7,
        refraction_k: 0.13,
        az_tol_rad: (0.85 * Math.PI) / 180,
        alt_tol_rad: (0.85 * Math.PI) / 180,
        trails_only: trailsOnly,
        stride: 2, // 10 m live grid (1200×1200)
        target_clearance_radius_m: 25.0,
        sky_max_range_m: 50000.0,
      };

      const res = await engine.solveInverse(params, track, 5);
      contourRgba = res.rgba;
      contourWidth = res.width;
      contourHeight = res.height;
      candidates = res.top_candidates;
      computeMs = res.computeMs;
      backend = res.backend;

      if (res.top_candidates.length > 0) {
        selectCandidate(0);
      } else {
        selectedSpotIdx = null;
        if (track.length > 0) {
          const midT = track[Math.floor(track.length / 2)].t_rel_s;
          setTimeWindowAround(midT);
          timeRelS = midT;
          snappedTRelS = midT;
        }
        updateBodyState();
      }
    } finally {
      computing = false;
    }
  }

  function setTimeWindowAround(centerT: number): void {
    // Zoom bottom time scrubber to a +/- 90 minute window around the active alignment event.
    windowMinS = Math.max(0, Math.floor((centerT - 5400) / 60) * 60);
    windowMaxS = Math.min(86400, Math.ceil((centerT + 5400) / 60) * 60);
  }

  function selectCandidate(idx: number): void {
    const spot = candidates[idx];
    if (!spot) return;
    selectedSpotIdx = idx;
    const ll = engine.enuToWgs84(spot.e_m, spot.n_m);
    camLonLat = [ll.lon_deg, ll.lat_deg];
    camEnu = { e: spot.e_m, n: spot.n_m, gz: spot.ground_z_m };
    // Auto-snap bottom time-scrubber bar to the optimal alignment timestamp t*.
    snappedTRelS = spot.t_rel_s;
    timeRelS = spot.t_rel_s;
    setTimeWindowAround(spot.t_rel_s);
    updateBodyState();
    void refreshHorizon(spot.e_m, spot.n_m);
  }

  function handleCamClick(lon: number, lat: number): void {
    if (status !== 'ready' || !activeLandmark) return;
    const enu = engine.wgs84ToEnu(lat, lon);
    const gz = engine.sampleGroundZ(enu.east_m, enu.north_m);
    if (!Number.isFinite(gz)) return;
    selectedSpotIdx = null;
    camLonLat = [lon, lat];
    camEnu = { e: enu.east_m, n: enu.north_m, gz };

    // Auto-snap time slider to closest azimuth match in the current day's horizon track.
    const tEnu = engine.wgs84ToEnu(activeLandmark.lat_deg, activeLandmark.lon_deg);
    const targetAz = ((Math.atan2(tEnu.east_m - enu.east_m, tEnu.north_m - enu.north_m) + Math.PI * 2) % (Math.PI * 2));
    if (activeTrack.length > 0) {
      let best = activeTrack[0];
      let bestDiff = Infinity;
      for (const s of activeTrack) {
        let d = Math.abs(s.az_rad - targetAz);
        if (d > Math.PI) d = Math.PI * 2 - d;
        if (d < bestDiff) {
          bestDiff = d;
          best = s;
        }
      }
      snappedTRelS = best.t_rel_s;
      timeRelS = best.t_rel_s;
      setTimeWindowAround(best.t_rel_s);
    }
    updateBodyState();
    void refreshHorizon(enu.east_m, enu.north_m);
  }

  async function loadLocality(slug: string): Promise<void> {
    status = 'loading';
    errorMsg = null;
    try {
      const info = await engine.loadPack(`/packs/${slug}.v1.lpk`, 4);
      selectedSlug = slug;
      landmarks = info.metadata.landmarks;
      activeLandmarkId = info.metadata.landmarks[0]?.id ?? '';
      bounds = info.bounds;
      hillshade = info.hillshade;
      backend = info.backend;
      adapterName = info.adapterName;
      computing = true;
      status = 'ready';
      await recomputeInverse();
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : String(err);
      status = 'error';
    }
  }

  const toLonLat = (e: number, n: number): [number, number] => {
    const g = engine.enuToWgs84(e, n);
    return [g.lon_deg, g.lat_deg];
  };

  onMount(() => {
    void loadLocality('palava');
  });

  onDestroy(() => {
    engine.dispose();
  });
</script>

<div class="shell" data-status={status} data-computing={computing ? 'true' : 'false'}>
  <section class="map-stage" aria-label="Map View">
    <MapView
      {basemap}
      {bounds}
      {hillshade}
      {contourRgba}
      {contourWidth}
      {contourHeight}
      {landmarks}
      {activeLandmarkId}
      {candidates}
      {selectedSpotIdx}
      {camLonLat}
      bodyAzDeg={bodyState ? (bodyState.azimuth_rad * 180) / Math.PI : null}
      {hFovDeg}
      {toLonLat}
      oncamclick={handleCamClick}
      onselectspot={selectCandidate}
      onselectlandmark={(id) => {
        activeLandmarkId = id;
        void recomputeInverse();
      }}
    />

    <!-- Top-left status pill -->
    <div class="stage-status">
      <span class="brand">LUNARIA</span>
      <span class="sep">·</span>
      <span>{activeLandmark ? activeLandmark.name : selectedSlug}</span>
      {#if status === 'loading'}
        <span class="badge">Loading pack…</span>
      {:else if status === 'error'}
        <span class="badge err">{errorMsg}</span>
      {:else if computing}
        <span class="badge">Computing…</span>
      {/if}
    </div>

    <!-- Legend & required ČÚZK CC BY 4.0 attribution -->
    <div class="map-footer">
      <div class="legend">
        <span><i style="background: var(--accent-cyan)"></i>50% Viable</span>
        <span><i style="background: var(--accent-silver)"></i>70% Strong</span>
        <span><i style="background: var(--accent-moonlight)"></i>90% Prime</span>
      </div>
      <div class="attribution">{CUZK_ATTRIBUTION}</div>
    </div>

    <!-- Bottom Time Scrubber Bar (auto-snaps to t*, manually scrubbable) -->
    <TimeScrubber
      {body}
      {dayStartUtcMs}
      {timeRelS}
      {windowMinS}
      {windowMaxS}
      {snappedTRelS}
      {bodyState}
      {pipExpanded}
      ontimechange={(t) => {
        timeRelS = t;
        updateBodyState();
      }}
      onsnap={() => {
        if (snappedTRelS !== null) {
          timeRelS = snappedTRelS;
          updateBodyState();
        }
      }}
    />

    <!-- Dedicated Unreal-style Camera PiP docked at bottom-right of map viewport (separate canvas host) -->
    <aside
      class={['camera-pip', pipExpanded && 'expanded']}
      aria-label="3D Telephoto Camera Viewfinder"
    >
      <div class="pip-header">
        <span class="mono pip-title">CAM_01 · {focalMm} mm · vFOV {vFovDeg.toFixed(2)}°</span>
        <button type="button" class="pip-btn" onclick={() => (pipExpanded = !pipExpanded)}>
          {pipExpanded ? 'Shrink' : 'Expand'}
        </button>
      </div>
      <div class="pip-canvas-host" data-canvas="three-webgpu">
        <div class="reticle-corners"></div>
        <div class="pip-placeholder">
          <div class="pip-phase">
            {activeLandmark ? activeLandmark.name : 'Select Landmark'}
          </div>
          {#if camTelemetry}
            <div class="mono pip-meta">
              {camTelemetry.distKm.toFixed(2)} km · BRG {camTelemetry.azDeg.toFixed(1)}°
            </div>
            <div class="mono pip-sub">
              Target {camTelemetry.targetAltDeg.toFixed(2)}° · {body === 'moon' ? 'Moon' : 'Sun'}
              {camTelemetry.scaleRatio.toFixed(2)}×
            </div>
          {:else}
            <div class="mono pip-meta">Click map or ranked spot</div>
          {/if}
          <div class="pip-note">3D WebGPURenderer attaches in Phase 3</div>
        </div>
      </div>
    </aside>

    {#if !menuOpen}
      <button type="button" class="menu-reopen" onclick={() => (menuOpen = true)}>Menu</button>
    {/if}
  </section>

  {#if menuOpen}
    <ControlRail
      {selectedSlug}
      {landmarks}
      {activeLandmarkId}
      {body}
      {dateStr}
      {altMinDeg}
      {altMaxDeg}
      {trailsOnly}
      {basemap}
      {focalMm}
      {horizonProfile}
      {bodyState}
      targetAzDeg={camTelemetry ? camTelemetry.azDeg : null}
      {candidates}
      {selectedSpotIdx}
      {dayStartUtcMs}
      {backend}
      {adapterName}
      {computeMs}
      {computing}
      onclose={() => (menuOpen = false)}
      onlocalitychange={(s) => void loadLocality(s)}
      onlandmarkchange={(id) => {
        activeLandmarkId = id;
        void recomputeInverse();
      }}
      onbodychange={(b) => {
        body = b;
        void recomputeInverse();
      }}
      ondatechange={(d) => {
        dateStr = d;
        void recomputeInverse();
      }}
      onaltmaxchange={(v) => {
        altMaxDeg = v;
        void recomputeInverse();
      }}
      ontrailschange={(v) => {
        trailsOnly = v;
        void recomputeInverse();
      }}
      onbasemapchange={(k) => (basemap = k)}
      onfocalchange={(mm) => (focalMm = mm)}
      onselectspot={selectCandidate}
    />
  {/if}
</div>

<style>
  .shell {
    display: flex;
    width: 100%;
    height: 100%;
    background: var(--bg-void);
    position: relative;
  }

  .map-stage {
    position: relative;
    flex: 1;
    min-width: 0;
    height: 100%;
    overflow: hidden;
  }

  .stage-status {
    position: absolute;
    top: 12px;
    left: 12px;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px;
    border-radius: 8px;
    background: var(--bg-panel);
    border: 1px solid var(--border-lunar);
    backdrop-filter: blur(10px);
    font-size: 12px;
    z-index: 8;
  }

  .brand {
    font-weight: 700;
    letter-spacing: 0.12em;
    color: var(--text-lunar);
  }

  .sep {
    color: var(--text-secondary);
  }

  .badge {
    padding: 2px 7px;
    border-radius: 999px;
    background: rgba(56, 189, 248, 0.14);
    border: 1px solid rgba(56, 189, 248, 0.35);
    color: var(--text-lunar);
    font-size: 11px;
  }

  .badge.err {
    background: rgba(239, 68, 68, 0.2);
    border-color: rgba(248, 113, 113, 0.5);
    color: #fecaca;
  }

  .map-footer {
    position: absolute;
    bottom: 94px;
    left: 12px;
    display: flex;
    flex-direction: column;
    gap: 5px;
    font-size: 11px;
    color: var(--text-secondary);
    z-index: 8;
  }

  .legend {
    display: flex;
    gap: 10px;
    padding: 4px 10px;
    border-radius: 7px;
    background: var(--bg-panel);
    border: 1px solid var(--border-subtle);
  }

  .legend span {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .legend i {
    display: inline-block;
    width: 8px;
    height: 8px;
    border-radius: 999px;
  }

  .attribution {
    padding: 3px 8px;
    border-radius: 5px;
    background: rgba(5, 8, 17, 0.82);
    border: 1px solid var(--border-subtle);
    width: fit-content;
  }

  .camera-pip {
    position: absolute;
    right: 14px;
    bottom: 14px;
    width: 306px;
    height: 208px;
    border-radius: 10px;
    overflow: hidden;
    background: rgba(6, 10, 20, 0.94);
    border: 1px solid var(--border-lunar);
    box-shadow: 0 18px 40px rgba(0, 0, 0, 0.65), 0 0 24px rgba(56, 189, 248, 0.14);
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
    padding: 5px 10px;
    background: rgba(11, 18, 34, 0.95);
    border-bottom: 1px solid var(--border-subtle);
    font-size: 11px;
  }

  .pip-title {
    color: var(--text-lunar);
  }

  .pip-btn {
    border: 1px solid var(--border-subtle);
    background: transparent;
    padding: 2px 7px;
    border-radius: 4px;
    font-size: 11px;
    color: var(--text-secondary);
    cursor: pointer;
  }

  .pip-btn:hover {
    color: var(--text-primary);
    border-color: var(--border-lunar);
  }

  .pip-canvas-host {
    position: relative;
    flex: 1;
    background: linear-gradient(180deg, #070b18 0%, #15233f 72%, #090e18 100%);
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .reticle-corners {
    position: absolute;
    inset: 10px;
    border: 1px solid rgba(186, 230, 253, 0.28);
    pointer-events: none;
  }

  .pip-placeholder {
    text-align: center;
    padding: 8px;
  }

  .pip-phase {
    font-size: 12px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .pip-meta {
    margin-top: 4px;
    font-size: 11px;
    color: var(--accent-moonlight);
  }

  .pip-sub {
    margin-top: 2px;
    font-size: 11px;
    color: var(--text-lunar);
  }

  .pip-note {
    margin-top: 6px;
    font-size: 10px;
    color: var(--text-secondary);
  }

  .menu-reopen {
    position: absolute;
    top: 12px;
    right: 12px;
    padding: 7px 12px;
    border-radius: 8px;
    background: var(--bg-panel);
    border: 1px solid var(--border-lunar);
    font-size: 12px;
    cursor: pointer;
    z-index: 12;
  }
</style>
