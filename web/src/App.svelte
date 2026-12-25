<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { LunariaComputeEngine } from './lib/compute/engine';
  import type {
    BoundsWgs84,
    CandidateSpot,
    ComputeBackend,
    DayEphemerisSummary,
    HorizonProfile,
    InverseParams,
    LandmarkConfig,
    PlacementMode,
    TargetPatchData,
    TopocentricState,
    TrackSample,
    TrailsGeoJson,
    ViewfinderTerrainData,
  } from './lib/compute/types';
  import { LOCALITY_NAMES, VALID_SLUGS } from './lib/localities';
  import { CUZK_ATTRIBUTION, type BasemapKind } from './lib/map/cuzk-styles';
  import MapView from './lib/map/MapView.svelte';
  import CalendarDrawer from './lib/ui/CalendarDrawer.svelte';
  import ControlRail from './lib/ui/ControlRail.svelte';
  import TimeScrubber from './lib/ui/TimeScrubber.svelte';
  import { czechDayBoundsUtc, parseDateStr, todayCzechDateStr } from './lib/time/czech-time';
  import CameraPip from './lib/viewfinder/CameraPip.svelte';

  const urlParams = new URLSearchParams(typeof window !== 'undefined' ? window.location.search : '');
  const initSlugParam = urlParams.get('locality');
  const initDateParam = urlParams.get('date');

  const engine = new LunariaComputeEngine();

  let status = $state<'loading' | 'ready' | 'error'>('loading');
  let errorMsg = $state<string | null>(null);
  let loadingLocality = $state<string | null>('Loading Pálava…');
  let computing = $state(false);
  let horizonLoading = $state(false);
  let snapping = $state(false);
  let backend = $state<ComputeBackend>('WASM CPU');
  let adapterName = $state('Initializing…');
  let computeMs = $state(0);

  let selectedSlug = $state(
    initSlugParam && VALID_SLUGS.has(initSlugParam) ? initSlugParam : 'palava'
  );
  let landmarks = $state<LandmarkConfig[]>([]);
  let activeLandmarkId = $state('');
  let customTargetLonLat = $state<[number, number] | null>(null);
  let customTargetHeightM = $state(18);
  let bounds = $state<BoundsWgs84 | null>(null);
  let hillshade = $state<{ width: number; height: number; rgba: Uint8ClampedArray } | null>(null);
  let viewfinderTerrain = $state<ViewfinderTerrainData | null>(null);
  let targetPatch = $state<TargetPatchData | null>(null);
  let contourRgba = $state<Uint8ClampedArray | null>(null);
  let contourWidth = $state(0);
  let contourHeight = $state(0);
  let candidates = $state<CandidateSpot[]>([]);
  let selectedSpotIdx = $state<number | null>(null);
  let horizonProfile = $state<HorizonProfile | null>(null);
  let trailsGeoJson = $state<TrailsGeoJson | null>(null);
  let showTrails = $state(false);

  let dateStr = $state(
    initDateParam && parseDateStr(initDateParam) ? initDateParam : todayCzechDateStr()
  );
  let altMinDeg = $state(0.0);
  let altMaxDeg = $state(5.0);
  let trailsOnly = $state(false);
  let basemap = $state<BasemapKind>('ztm');
  let focalMm = $state(300);
  let pipExpanded = $state(false);
  let pipMinimized = $state(false);
  let isMobile = $state(typeof window !== 'undefined' ? window.innerWidth <= 820 : false);
  let menuOpen = $state(typeof window !== 'undefined' ? window.innerWidth > 820 : true);
  let calendarOpen = $state(false);
  let scrubberHeight = $state(82);

  let placementMode = $state<PlacementMode>('camera');
  let magnetismOn = $state(true);
  let snapBanner = $state<string | null>(null);
  let snapTether = $state<[[number, number], [number, number]] | null>(null);
  let snapTimer: ReturnType<typeof setTimeout> | null = null;

  let camLonLat = $state<[number, number] | null>(null);
  let camEnu = $state<{ e: number; n: number; gz: number } | null>(null);
  let activeTrack = $state<TrackSample[]>([]);
  let dayEphemeris = $state<DayEphemerisSummary | null>(null);
  let timeRelS = $state(0);
  let timelineZoomed = $state(true);
  let snappedTRelS = $state<number | null>(null);
  let windowMinS = $state(0);
  let windowMaxS = $state(86400);
  let bodyState = $state<TopocentricState | null>(null);

  // Monotonic counters guarantee stale async computes never overwrite fresh UI state.
  let localitySeq = 0;
  let inverseSeq = 0;
  let horizonSeq = 0;
  let clickSeq = 0;
  let lastTargetPatchKey = '';
  let debounceTimer: ReturnType<typeof setTimeout> | null = null;

  const pendingLabel = $derived(
    loadingLocality ??
      (computing
        ? 'Computing alignments…'
        : snapping
          ? 'Snapping to trail…'
          : horizonLoading
            ? 'Computing horizon…'
            : null)
  );

  const activeLandmark = $derived(
    landmarks.find((l) => l.id === activeLandmarkId) ?? landmarks[0] ?? null
  );

  const activeTargetGeo = $derived.by(() => {
    if (customTargetLonLat) {
      return {
        name: 'Custom Target',
        lat_deg: customTargetLonLat[1],
        lon_deg: customTargetLonLat[0],
        fallbackElev: activeLandmark?.base_elev_m ?? 300,
        subjHeight: customTargetHeightM,
        minDist: 400,
        maxDist: 5500,
      };
    }
    if (!activeLandmark) return null;
    return {
      name: activeLandmark.name,
      lat_deg: activeLandmark.lat_deg,
      lon_deg: activeLandmark.lon_deg,
      fallbackElev: activeLandmark.base_elev_m,
      subjHeight: Math.max(8, activeLandmark.top_elev_m - activeLandmark.base_elev_m),
      minDist: activeLandmark.default_min_dist_m,
      maxDist: activeLandmark.default_max_dist_m,
    };
  });

  const targetEnu = $derived.by(() => {
    if (!activeTargetGeo || status !== 'ready') return null;
    const tEnu = engine.wgs84ToEnu(activeTargetGeo.lat_deg, activeTargetGeo.lon_deg);
    const tGz = engine.sampleGroundZ(tEnu.east_m, tEnu.north_m);
    const gz = Number.isFinite(tGz) ? tGz : activeTargetGeo.fallbackElev;
    const targetZ = gz + activeTargetGeo.subjHeight * 0.6;
    return { e: tEnu.east_m, n: tEnu.north_m, gz, targetZ };
  });

  const dayBounds = $derived.by(() => {
    const p = parseDateStr(dateStr) ?? parseDateStr(todayCzechDateStr())!;
    return czechDayBoundsUtc(p.year, p.month, p.day);
  });
  const dayStartUtcMs = $derived(dayBounds.startUtcMs);
  const dayDurationS = $derived(dayBounds.durationS);

  const dayAltProfile = $derived.by(() => {
    if (status !== 'ready' || !activeTargetGeo || !targetEnu) return [];
    const samples: Array<{ tRelS: number; altDeg: number }> = [];
    const steps = 48;
    for (let i = 0; i <= steps; i++) {
      const tRelS = Math.round((dayDurationS * i) / steps);
      const s = engine.bodyStateAt(
        dayStartUtcMs + tRelS * 1000,
        activeTargetGeo.lat_deg,
        activeTargetGeo.lon_deg,
        targetEnu.gz
      );
      samples.push({ tRelS, altDeg: (s.alt_refracted_rad * 180) / Math.PI });
    }
    return samples;
  });

  const hFovDeg = $derived((2 * Math.atan(36 / (2 * focalMm)) * 180) / Math.PI);

  const activeInverseParams = $derived.by((): InverseParams | null => {
    if (!targetEnu || !activeTargetGeo || status !== 'ready') return null;
    const cellM = engine.innerCellM();
    const stride = cellM >= 9.5 ? 1 : 2;
    return {
      target_e_m: targetEnu.e,
      target_n_m: targetEnu.n,
      target_z_m: targetEnu.targetZ,
      min_dist_m: activeTargetGeo.minDist,
      max_dist_m: activeTargetGeo.maxDist,
      eye_height_m: 1.7,
      refraction_k: 0.13,
      az_tol_rad: (0.85 * Math.PI) / 180,
      alt_tol_rad: (0.85 * Math.PI) / 180,
      trails_only: trailsOnly,
      stride,
      target_clearance_radius_m: Math.max(65.0, Math.min(85.0, activeTargetGeo.subjHeight * 1.35)),
      sky_max_range_m: 50000.0,
    };
  });

  const calendarCacheKey = $derived(
    `${selectedSlug}|${customTargetLonLat ? `${customTargetLonLat[0].toFixed(4)},${customTargetLonLat[1].toFixed(4)}:${customTargetHeightM}` : activeLandmarkId}|${altMaxDeg}|${trailsOnly}`
  );

  const camTelemetry = $derived.by(() => {
    if (!camEnu || !targetEnu || !activeTargetGeo || status !== 'ready') return null;
    const de = targetEnu.e - camEnu.e;
    const dn = targetEnu.n - camEnu.n;
    const distM = Math.hypot(de, dn);
    const azDeg = ((Math.atan2(de, dn) * 180) / Math.PI + 360) % 360;
    const obsZ = camEnu.gz + 1.7;
    const dropM = -((1 - 0.13) * distM * distM) / (2 * 6371000);
    const targetAltDeg = (Math.atan2(targetEnu.targetZ - obsZ + dropM, Math.max(1, distM)) * 180) / Math.PI;
    const subjAngDeg = (Math.atan(Math.max(12, activeTargetGeo.subjHeight) / Math.max(1, distM)) * 180) / Math.PI;
    const bodyDiamDeg = bodyState ? (bodyState.semi_diam_rad * 2 * 180) / Math.PI : 0.54;
    const scaleRatio = bodyDiamDeg / Math.max(0.05, subjAngDeg);
    return { distKm: distM / 1000, azDeg, targetAltDeg, bodyDiamDeg, scaleRatio };
  });

  const targetLos = $derived.by(() => {
    if (!camEnu || !targetEnu || status !== 'ready') return null;
    return engine.checkTargetLos(
      camEnu.e,
      camEnu.n,
      camEnu.gz + 1.7,
      targetEnu.e,
      targetEnu.n,
      targetEnu.targetZ,
      0.13,
      activeInverseParams?.target_clearance_radius_m ?? 70
    );
  });

  function syncUrlState(): void {
    if (typeof window === 'undefined') return;
    const next = new URLSearchParams(window.location.search);
    next.set('locality', selectedSlug);
    next.set('date', dateStr);
    next.delete('body');
    const qs = next.toString();
    window.history.replaceState(null, '', `${window.location.pathname}?${qs}`);
  }

  function showSnapFeedback(msg: string, tether: [[number, number], [number, number]] | null = null): void {
    snapBanner = msg;
    snapTether = tether;
    if (snapTimer) clearTimeout(snapTimer);
    snapTimer = setTimeout(() => {
      snapBanner = null;
      snapTether = null;
    }, 2600);
  }

  function updateBodyState(): void {
    if (status !== 'ready' || !activeTargetGeo) return;
    const lat = camLonLat ? camLonLat[1] : activeTargetGeo.lat_deg;
    const lon = camLonLat ? camLonLat[0] : activeTargetGeo.lon_deg;
    const elev = camEnu ? camEnu.gz + 1.7 : activeTargetGeo.fallbackElev;
    bodyState = engine.bodyStateAt(dayStartUtcMs + Math.round(timeRelS) * 1000, lat, lon, elev);
  }

  async function refreshHorizon(e: number, n: number): Promise<void> {
    if (status !== 'ready') return;
    const seq = ++horizonSeq;
    horizonLoading = true;
    try {
      const prof = await engine.horizon360(e, n, 360, true);
      if (seq !== horizonSeq) return;
      horizonProfile = prof;
    } finally {
      if (seq === horizonSeq) horizonLoading = false;
    }
  }

  function scheduleInverseRecompute(delayMs = 90): void {
    if (debounceTimer) clearTimeout(debounceTimer);
    debounceTimer = setTimeout(() => {
      debounceTimer = null;
      void recomputeInverse();
    }, delayMs);
  }

  async function recomputeInverse(): Promise<void> {
    if (status !== 'ready' || !activeTargetGeo || !targetEnu || !activeInverseParams) return;
    const seq = ++inverseSeq;
    computing = true;
    try {
      const patchKey = `${selectedSlug}|${targetEnu.e.toFixed(1)},${targetEnu.n.toFixed(1)}`;
      const needPatch = !targetPatch || patchKey !== lastTargetPatchKey;
      const [patch, dayData] = await Promise.all([
        needPatch ? engine.getTargetPatch(targetEnu.e, targetEnu.n, 640, 10) : Promise.resolve(targetPatch),
        engine.getDayEphemerisAndTrack(
          dayStartUtcMs,
          dayDurationS,
          activeTargetGeo.lat_deg,
          activeTargetGeo.lon_deg,
          targetEnu.gz,
          altMinDeg,
          altMaxDeg,
          60
        ),
      ]);
      if (seq !== inverseSeq) return;
      if (needPatch && patch) {
        targetPatch = patch;
        lastTargetPatchKey = patchKey;
      }
      dayEphemeris = dayData.summary;
      activeTrack = dayData.track;
      const track = dayData.track;

      const res = await engine.solveInverse(activeInverseParams, track, 5);
      if (seq !== inverseSeq) return;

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
        } else {
          setTimeWindowAround(dayDurationS * 0.5);
          timeRelS = dayDurationS * 0.5;
          snappedTRelS = null;
        }
        updateBodyState();
      }
    } finally {
      if (seq === inverseSeq) computing = false;
    }
  }

  function setTimeWindowAround(centerT: number): void {
    windowMinS = Math.max(0, Math.floor((centerT - 5400) / 60) * 60);
    windowMaxS = Math.min(dayDurationS, Math.ceil((centerT + 5400) / 60) * 60);
  }

  function selectCandidate(idx: number): void {
    const spot = candidates[idx];
    if (!spot) return;
    selectedSpotIdx = idx;
    const ll = engine.enuToWgs84(spot.e_m, spot.n_m);
    camLonLat = [ll.lon_deg, ll.lat_deg];
    camEnu = { e: spot.e_m, n: spot.n_m, gz: spot.ground_z_m };
    snappedTRelS = spot.t_rel_s;
    timeRelS = spot.t_rel_s;
    setTimeWindowAround(spot.t_rel_s);
    updateBodyState();
    void refreshHorizon(spot.e_m, spot.n_m);
  }

  async function handleMapClick(lon: number, lat: number, altKey: boolean): Promise<void> {
    if (status !== 'ready' || !activeTargetGeo || !targetEnu) return;
    const seq = ++clickSeq;
    const clickedEnu = engine.wgs84ToEnu(lat, lon);
    const gzClicked = engine.sampleGroundZ(clickedEnu.east_m, clickedEnu.north_m);
    if (!Number.isFinite(gzClicked)) return;

    const bypassSnap = altKey || !magnetismOn;

    // TARGET ("Shoot This") mode: select known landmark or place custom subject pin.
    if (placementMode === 'target') {
      if (!bypassSnap) {
        for (const lm of landmarks) {
          const lmEnu = engine.wgs84ToEnu(lm.lat_deg, lm.lon_deg);
          if (Math.hypot(lmEnu.east_m - clickedEnu.east_m, lmEnu.north_m - clickedEnu.north_m) <= 160) {
            customTargetLonLat = null;
            activeLandmarkId = lm.id;
            showSnapFeedback(`🧲 Target snapped to ${lm.name}`, [
              [lon, lat],
              [lm.lon_deg, lm.lat_deg],
            ]);
            void recomputeInverse();
            return;
          }
        }
      }
      customTargetLonLat = [lon, lat];
      showSnapFeedback(`🎯 Custom target placed (+${customTargetHeightM.toFixed(0)} m)`);
      void recomputeInverse();
      return;
    }

    // CAMERA ("Stand Here") mode with smart magnetism (Ranked Spots -> KČT Trails -> Paths).
    let finalE = clickedEnu.east_m;
    let finalN = clickedEnu.north_m;
    let finalLon = lon;
    let finalLat = lat;
    let finalGz = gzClicked;

    if (!bypassSnap) {
      let bestCandIdx = -1;
      let bestCandD = 120;
      for (let i = 0; i < candidates.length; i++) {
        const d = Math.hypot(candidates[i].e_m - clickedEnu.east_m, candidates[i].n_m - clickedEnu.north_m);
        if (d < bestCandD) {
          bestCandD = d;
          bestCandIdx = i;
        }
      }
      if (bestCandIdx >= 0) {
        const spot = candidates[bestCandIdx];
        const ll = engine.enuToWgs84(spot.e_m, spot.n_m);
        selectCandidate(bestCandIdx);
        showSnapFeedback(
          `🧲 Snapped to #${bestCandIdx + 1} spot (${Math.round(spot.score * 100)}%)`,
          [
            [lon, lat],
            [ll.lon_deg, ll.lat_deg],
          ]
        );
        return;
      }

      snapping = true;
      let trailSnap;
      try {
        trailSnap = await engine.snapCameraTrail(clickedEnu.east_m, clickedEnu.north_m, 120);
      } finally {
        if (seq === clickSeq) snapping = false;
      }
      if (seq !== clickSeq) return;
      if (trailSnap.snapped) {
        const ll = engine.enuToWgs84(trailSnap.e_m, trailSnap.n_m);
        finalE = trailSnap.e_m;
        finalN = trailSnap.n_m;
        finalLon = ll.lon_deg;
        finalLat = ll.lat_deg;
        finalGz = trailSnap.ground_z_m;
        const label = trailSnap.kind === 'tourist_trail' ? 'KČT Trail' : 'Path / Road';
        showSnapFeedback(`🧲 Snapped to ${label} · ${trailSnap.dist_m.toFixed(0)} m`, [
          [lon, lat],
          [finalLon, finalLat],
        ]);
      }
    }

    selectedSpotIdx = null;
    camLonLat = [finalLon, finalLat];
    camEnu = { e: finalE, n: finalN, gz: finalGz };

    const targetAz =
      (Math.atan2(targetEnu.e - finalE, targetEnu.n - finalN) + Math.PI * 2) % (Math.PI * 2);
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
    void refreshHorizon(finalE, finalN);
  }

  async function loadTrailsForSlug(slug: string, seq: number): Promise<void> {
    try {
      const resp = await fetch(`${import.meta.env.BASE_URL}trails/${slug}.geojson`);
      if (!resp.ok) {
        if (seq === localitySeq) trailsGeoJson = null;
        return;
      }
      const json = (await resp.json()) as TrailsGeoJson;
      if (seq === localitySeq) trailsGeoJson = json;
    } catch {
      if (seq === localitySeq) trailsGeoJson = null;
    }
  }

  async function loadLocality(slug: string): Promise<void> {
    const seq = ++localitySeq;
    status = 'loading';
    loadingLocality = `Loading ${LOCALITY_NAMES[slug] ?? slug}…`;
    errorMsg = null;
    try {
      const info = await engine.loadPack(`${import.meta.env.BASE_URL}packs/${slug}.v1.lpk`, 0);
      if (seq !== localitySeq) return;
      selectedSlug = slug;
      landmarks = info.metadata.landmarks;
      activeLandmarkId = info.metadata.landmarks[0]?.id ?? '';
      customTargetLonLat = null;
      camLonLat = null;
      camEnu = null;
      selectedSpotIdx = null;
      horizonProfile = null;
      dayEphemeris = null;
      bounds = info.bounds;
      hillshade = info.hillshade;
      viewfinderTerrain = info.viewfinderTerrain;
      targetPatch = null;
      lastTargetPatchKey = '';
      backend = info.backend;
      adapterName = info.adapterName;
      loadingLocality = null;
      computing = true;
      status = 'ready';
      syncUrlState();
      void loadTrailsForSlug(slug, seq);
      await recomputeInverse();
    } catch (err) {
      if (seq !== localitySeq) return;
      loadingLocality = null;
      errorMsg = err instanceof Error ? err.message : String(err);
      status = 'error';
    }
  }

  const toLonLat = (e: number, n: number): [number, number] => {
    const g = engine.enuToWgs84(e, n);
    return [g.lon_deg, g.lat_deg];
  };

  const toEnu = (latDeg: number, lonDeg: number): { east_m: number; north_m: number } => {
    const e = engine.wgs84ToEnu(latDeg, lonDeg);
    return { east_m: e.east_m, north_m: e.north_m };
  };

  let mobileMql: MediaQueryList | null = null;
  const onMobileChange = (e: MediaQueryListEvent) => {
    isMobile = e.matches;
  };

  onMount(() => {
    mobileMql = window.matchMedia('(max-width: 820px)');
    isMobile = mobileMql.matches;
    mobileMql.addEventListener('change', onMobileChange);
    void loadLocality(selectedSlug);
  });

  onDestroy(() => {
    mobileMql?.removeEventListener('change', onMobileChange);
    mobileMql = null;
    if (debounceTimer) clearTimeout(debounceTimer);
    if (snapTimer) clearTimeout(snapTimer);
    engine.dispose();
  });
</script>

<div class="shell" data-status={status} data-computing={computing ? 'true' : 'false'}>
  <section class="map-stage" aria-label="Map View" style={`--scrubber-h: ${scrubberHeight}px`}>
    <MapView
      {basemap}
      {bounds}
      {hillshade}
      {contourRgba}
      {contourWidth}
      {contourHeight}
      {landmarks}
      {activeLandmarkId}
      {customTargetLonLat}
      {candidates}
      {selectedSpotIdx}
      {camLonLat}
      bodyAzDeg={bodyState ? (bodyState.azimuth_rad * 180) / Math.PI : null}
      {hFovDeg}
      {trailsGeoJson}
      {showTrails}
      {snapTether}
      {toLonLat}
      oncamclick={(lon, lat, altKey) => void handleMapClick(lon, lat, altKey)}
      onselectspot={selectCandidate}
      onselectlandmark={(id) => {
        customTargetLonLat = null;
        activeLandmarkId = id;
        void recomputeInverse();
      }}
    />

    <!-- Left expandable Date & Moon Phase Calendar Drawer -->
    <CalendarDrawer
      open={calendarOpen}
      ready={status === 'ready'}
      {dateStr}
      cacheKey={calendarCacheKey}
      {dayEphemeris}
      targetName={activeTargetGeo?.name ?? ''}
      {altMinDeg}
      {altMaxDeg}
      obsLatDeg={activeTargetGeo?.lat_deg ?? 48.8758}
      obsLonDeg={activeTargetGeo?.lon_deg ?? 16.6619}
      obsElevOrthoM={targetEnu?.gz ?? 420}
      inverseParams={activeInverseParams}
      getMonthEphemeris={(s, d, la, lo, el, amin, amax) =>
        engine.getMonthEphemeris(s, d, la, lo, el, amin, amax)}
      scoreDaysAlignment={(p, dn, s, d, la, lo, el, amin, amax) =>
        engine.scoreDaysAlignment(p, dn, s, d, la, lo, el, amin, amax)}
      getMonthCalendarSweep={(p, s, d, la, lo, el, amin, amax) =>
        engine.getMonthCalendarSweep(p, s, d, la, lo, el, amin, amax)}
      findNextFullMoonUtcMs={(ms) => engine.findNextFullMoonUtcMs(ms)}
      ontoggle={(v) => {
        calendarOpen = v;
        if (v && isMobile) menuOpen = false;
      }}
      ondatechange={(d) => {
        dateStr = d;
        syncUrlState();
        void recomputeInverse();
      }}
    />

    <!-- Top-center compact tactical mode bar (Stand Here / Shoot This / Snap / Trails) -->
    <div class="tactical-bar" data-testid="tactical-bar">
      <button
        type="button"
        class={['t-btn', placementMode === 'camera' && 'active']}
        onclick={() => (placementMode = 'camera')}
        title="Click map to place Camera position"
      >
        Stand Here
      </button>
      <button
        type="button"
        class={['t-btn target', placementMode === 'target' && 'active']}
        onclick={() => (placementMode = 'target')}
        title="Click landmark or any terrain point to Shoot"
      >
        Shoot This
      </button>
      <button
        type="button"
        class={['t-btn snap', magnetismOn && 'active']}
        onclick={() => (magnetismOn = !magnetismOn)}
        title="Magnetic snap to suggested spots & KČT trails (hold Alt to bypass)"
      >
        Snap
      </button>
      <button
        type="button"
        class={['t-btn trail', showTrails && 'active']}
        onclick={() => (showTrails = !showTrails)}
        title="Toggle KČT tourist trail overlay"
      >
        Trails
      </button>
    </div>

    <!-- Permanent top-left brand & target status bar (calendar button sits directly below) -->
    <div class="stage-status" data-testid="stage-status">
      <span class="brand">LUNARIA</span>
      {#if activeTargetGeo}
        <span class="sep">·</span>
        <span class="target-name">{activeTargetGeo.name}</span>
      {/if}
      {#if status === 'error'}
        <span class="badge err">{errorMsg}</span>
      {:else if pendingLabel}
        <span class="badge pending" data-testid="pending-indicator">
          <span class="status-spin" aria-hidden="true"></span>
          {pendingLabel}
        </span>
      {/if}
    </div>

    {#if snapBanner}
      <div class="snap-toast mono" data-testid="snap-toast">{snapBanner}</div>
    {/if}

    <!-- Bottom-left legend + required CC BY 4.0 attribution -->
    <div class={['map-footer', calendarOpen && 'shifted', pipMinimized && 'pip-minimized']}>
      <div class="legend mono">
        <span><i style="background:#38bdf8"></i>50% Viable</span>
        <span><i style="background:#bae6fd"></i>70% Strong</span>
        <span><i style="background:#fef3c7"></i>90% Prime</span>
      </div>
      <div class="attribution">{isMobile ? '© ČÚZK (CC BY 4.0)' : CUZK_ATTRIBUTION}</div>
    </div>

    <!-- Dedicated 3D Telephoto Camera PiP sitting cleanly above full-width bottom timeline -->
    <CameraPip
      terrain={viewfinderTerrain}
      {landmarks}
      activeLandmark={customTargetLonLat ? null : activeLandmark}
      {targetEnu}
      {targetPatch}
      {camEnu}
      {camLonLat}
      {camTelemetry}
      {focalMm}
      {bodyState}
      {horizonProfile}
      {targetLos}
      expanded={pipExpanded}
      minimized={pipMinimized}
      {toEnu}
      onfocalchange={(mm) => (focalMm = mm)}
      ontoggleexpand={() => (pipExpanded = !pipExpanded)}
      ontoggleminimize={() => (pipMinimized = !pipMinimized)}
    />

    <!-- Full-width bottom 24h time scrubber with pre-calculated horizon zones -->
    <TimeScrubber
      {dayStartUtcMs}
      {dayDurationS}
      {timeRelS}
      {windowMinS}
      {windowMaxS}
      zoomed={timelineZoomed}
      horizonWindows={dayEphemeris?.horizon_windows ?? []}
      {dayAltProfile}
      {focalMm}
      {snappedTRelS}
      {bodyState}
      ontimechange={(t) => {
        timeRelS = t;
        updateBodyState();
      }}
      onsnap={() => {
        if (snappedTRelS !== null) {
          timeRelS = snappedTRelS;
          const wins = dayEphemeris?.horizon_windows ?? [];
          if (wins.some((w) => snappedTRelS! >= w.start_t_rel_s - 900 && snappedTRelS! <= w.end_t_rel_s + 900)) {
            timelineZoomed = true;
          }
          updateBodyState();
        }
      }}
      ontogglezoom={() => (timelineZoomed = !timelineZoomed)}
      onheightchange={(h) => (scrubberHeight = h)}
    />

    {#if !menuOpen}
      <button
        type="button"
        class="menu-reopen"
        onclick={() => {
          menuOpen = true;
          if (isMobile) calendarOpen = false;
        }}
      >
        Menu
      </button>
    {/if}
  </section>

  {#if isMobile && (menuOpen || calendarOpen)}
    <button
      type="button"
      class="mobile-scrim"
      aria-label="Close panel"
      onclick={() => {
        menuOpen = false;
        calendarOpen = false;
      }}
    ></button>
  {/if}

  {#if menuOpen}
    <ControlRail
      {selectedSlug}
      {landmarks}
      {activeLandmarkId}
      isCustomTarget={customTargetLonLat !== null}
      {customTargetHeightM}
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
      {camLonLat}
      {dayStartUtcMs}
      {backend}
      {adapterName}
      {computeMs}
      {computing}
      {horizonLoading}
      onclose={() => (menuOpen = false)}
      onlocalitychange={(s) => void loadLocality(s)}
      onlandmarkchange={(id) => {
        customTargetLonLat = null;
        activeLandmarkId = id;
        void recomputeInverse();
      }}
      oncustomheightchange={(h) => {
        customTargetHeightM = h;
        scheduleInverseRecompute(120);
      }}
      onaltmaxchange={(v) => {
        altMaxDeg = v;
        scheduleInverseRecompute(90);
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

  .tactical-bar {
    position: absolute;
    top: 12px;
    left: 50%;
    transform: translateX(-50%);
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 4px;
    border-radius: 9px;
    background: rgba(7, 13, 25, 0.9);
    border: 1px solid var(--border-lunar);
    backdrop-filter: blur(10px);
    box-shadow: 0 10px 24px rgba(0, 0, 0, 0.45);
    z-index: 10;
  }

  .t-btn {
    border: 1px solid transparent;
    background: transparent;
    padding: 4px 10px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 600;
    color: var(--text-secondary);
    cursor: pointer;
    white-space: nowrap;
  }

  .t-btn:hover {
    color: var(--text-primary);
    background: rgba(148, 163, 184, 0.12);
  }

  .t-btn.active {
    color: var(--text-lunar);
    background: rgba(56, 189, 248, 0.18);
    border-color: rgba(56, 189, 248, 0.5);
  }

  .t-btn.target.active {
    color: var(--accent-moonlight);
    background: rgba(254, 243, 199, 0.16);
    border-color: rgba(254, 243, 199, 0.48);
  }

  .t-btn.snap.active,
  .t-btn.trail.active {
    color: #6ee7b7;
    background: rgba(16, 185, 129, 0.16);
    border-color: rgba(52, 211, 153, 0.48);
  }

  .stage-status {
    position: absolute;
    top: 12px;
    left: 12px;
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 5px 11px;
    border-radius: 8px;
    background: var(--bg-panel);
    border: 1px solid var(--border-subtle);
    backdrop-filter: blur(10px);
    font-size: 11.5px;
    z-index: 13;
  }

  .brand {
    font-weight: 700;
    letter-spacing: 0.12em;
    color: var(--text-lunar);
    flex-shrink: 0;
  }

  .target-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sep {
    color: var(--text-secondary);
  }

  .badge {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 7px;
    border-radius: 999px;
    background: rgba(56, 189, 248, 0.14);
    border: 1px solid rgba(56, 189, 248, 0.35);
    color: var(--text-lunar);
    font-size: 11px;
  }

  .status-spin {
    display: inline-block;
    width: 9px;
    height: 9px;
    border-radius: 999px;
    border: 1.5px solid rgba(186, 230, 253, 0.28);
    border-top-color: var(--accent-cyan);
    animation: stage-spin 0.7s linear infinite;
  }

  @keyframes stage-spin {
    to {
      transform: rotate(360deg);
    }
  }

  .badge.err {
    background: rgba(239, 68, 68, 0.2);
    border-color: rgba(248, 113, 113, 0.5);
    color: #fecaca;
  }

  .snap-toast {
    position: absolute;
    top: 56px;
    left: 50%;
    transform: translateX(-50%);
    padding: 4px 10px;
    border-radius: 999px;
    background: rgba(6, 78, 59, 0.9);
    border: 1px solid rgba(52, 211, 153, 0.55);
    color: #d1fae5;
    font-size: 11px;
    pointer-events: none;
    z-index: 14;
  }

  .map-footer {
    position: absolute;
    bottom: calc(var(--scrubber-h, 82px) + 20px);
    left: 12px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 10.5px;
    color: var(--text-secondary);
    z-index: 8;
    transition: left 180ms ease;
  }

  .map-footer.shifted {
    left: 320px;
  }

  .legend {
    display: flex;
    gap: 10px;
    padding: 4px 9px;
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
    width: 7px;
    height: 7px;
    border-radius: 999px;
  }

  .attribution {
    padding: 3px 8px;
    border-radius: 5px;
    background: rgba(5, 8, 17, 0.82);
    border: 1px solid var(--border-subtle);
    width: fit-content;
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

  .mobile-scrim {
    position: fixed;
    inset: 0;
    background: rgba(5, 8, 17, 0.56);
    border: none;
    padding: 0;
    margin: 0;
    z-index: 22;
    cursor: pointer;
    backdrop-filter: blur(2px);
  }

  @media (max-width: 820px) {
    .stage-status {
      left: calc(10px + var(--safe-left));
      right: calc(74px + var(--safe-right));
      top: calc(8px + var(--safe-top));
      padding: 5px 10px;
      overflow: hidden;
      white-space: nowrap;
      text-overflow: ellipsis;
      min-height: 34px;
    }

    .badge {
      flex-shrink: 0;
      font-size: 10px;
      padding: 2px 6px;
    }

    .menu-reopen {
      top: calc(8px + var(--safe-top));
      right: calc(10px + var(--safe-right));
      min-height: 34px;
      padding: 6px 12px;
      z-index: 14;
      display: inline-flex;
      align-items: center;
    }

    .map-footer,
    .map-footer.shifted,
    .map-footer.pip-minimized {
      top: calc(52px + var(--safe-top));
      right: calc(10px + var(--safe-right));
      bottom: auto;
      left: auto;
      align-items: flex-end;
      z-index: 9;
      pointer-events: none;
    }

    .legend {
      display: none;
    }

    .attribution {
      font-size: 9.5px;
      padding: 4px 8px;
      min-height: 24px;
      display: inline-flex;
      align-items: center;
      white-space: nowrap;
    }

    .tactical-bar {
      top: calc(88px + var(--safe-top));
      left: calc(10px + var(--safe-left));
      right: calc(10px + var(--safe-right));
      transform: none;
      display: flex;
      justify-content: space-between;
      width: auto;
      gap: 3px;
      padding: 3px;
    }

    .t-btn {
      flex: 1;
      padding: 6px 4px;
      font-size: 11px;
      text-align: center;
      min-height: 30px;
    }

    .snap-toast {
      top: calc(128px + var(--safe-top));
      max-width: calc(100vw - 24px - var(--safe-left) - var(--safe-right));
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
    }
  }
</style>
