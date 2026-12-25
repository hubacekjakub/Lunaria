<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { Map as MapLibreMap, setWorkerUrl, type GeoJSONSource, type ImageSource } from 'maplibre-gl';
  import maplibreWorkerUrl from 'maplibre-gl/dist/maplibre-gl-worker.mjs?url';
  import 'maplibre-gl/dist/maplibre-gl.css';

  setWorkerUrl(maplibreWorkerUrl);
  import type {
    BoundsWgs84,
    CandidateSpot,
    HillshadeResult,
    LandmarkCategory,
    LandmarkConfig,
    TrailsGeoJson,
  } from '../compute/types';
  import { buildCuzkStyle, type BasemapKind } from './cuzk-styles';
  import MapFallback2D from './MapFallback2D.svelte';

  interface Props {
    basemap: BasemapKind;
    bounds: BoundsWgs84 | null;
    hillshade: HillshadeResult | null;
    contourRgba: Uint8ClampedArray | null;
    contourWidth: number;
    contourHeight: number;
    landmarks: LandmarkConfig[];
    activeLandmarkId: string;
    customTargetLonLat: [number, number] | null;
    candidates: CandidateSpot[];
    selectedSpotIdx: number | null;
    camLonLat: [number, number] | null;
    bodyAzDeg: number | null;
    hFovDeg: number;
    trailsGeoJson: TrailsGeoJson | null;
    showTrails: boolean;
    snapTether: [[number, number], [number, number]] | null;
    toLonLat: (e: number, n: number) => [number, number];
    oncamclick: (lon: number, lat: number, altKey: boolean) => void;
    onselectspot: (idx: number) => void;
    onselectlandmark: (id: string) => void;
  }

  let {
    basemap,
    bounds,
    hillshade,
    contourRgba,
    contourWidth,
    contourHeight,
    landmarks,
    activeLandmarkId,
    customTargetLonLat,
    candidates,
    selectedSpotIdx,
    camLonLat,
    bodyAzDeg,
    hFovDeg,
    trailsGeoJson,
    showTrails,
    snapTether,
    toLonLat,
    oncamclick,
    onselectspot,
    onselectlandmark,
  }: Props = $props();

  let containerEl: HTMLDivElement | undefined = $state();
  let mapMountEl: HTMLDivElement | undefined = $state();
  let map: MapLibreMap | null = null;
  let mapReady = $state(false);
  let useFallback2D = $state(false);
  let contextLostTimer: ReturnType<typeof setTimeout> | null = null;
  let lastBasemap: BasemapKind | null = null;
  let lastBoundsKey = '';
  let resizeObserver: ResizeObserver | null = null;

  const hillshadeCanvas = document.createElement('canvas');
  const contourCanvas = document.createElement('canvas');

  const CATEGORY_GLYPH: Record<LandmarkCategory, string> = {
    castle: '♜',
    peak: '▲',
    rock: '◆',
    tower: '⌖',
    cathedral: '✝',
    custom: '◎',
  };

  function paintCanvas(
    canvas: HTMLCanvasElement,
    rgba: Uint8ClampedArray,
    w: number,
    h: number
  ): void {
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const view =
      rgba.buffer instanceof ArrayBuffer
        ? new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength)
        : new Uint8ClampedArray(rgba);
    ctx.putImageData(new ImageData(view, w, h), 0, 0);
  }

  function ensureOverlays(): void {
    if (!map || !mapReady || !bounds) return;

    if (!map.getSource('lunaria-hillshade')) {
      hillshadeCanvas.width = 2;
      hillshadeCanvas.height = 2;
      map.addSource('lunaria-hillshade', {
        type: 'canvas',
        canvas: hillshadeCanvas,
        animate: false,
        coordinates: bounds.quad,
      });
      map.addLayer({
        id: 'lunaria-hillshade-layer',
        type: 'raster',
        source: 'lunaria-hillshade',
        paint: { 'raster-opacity': 0.88, 'raster-fade-duration': 0 },
      });
    }

    if (!map.getSource('lunaria-contours')) {
      contourCanvas.width = 2;
      contourCanvas.height = 2;
      map.addSource('lunaria-contours', {
        type: 'canvas',
        canvas: contourCanvas,
        animate: false,
        coordinates: bounds.quad,
      });
      map.addLayer({
        id: 'lunaria-contours-layer',
        type: 'raster',
        source: 'lunaria-contours',
        paint: { 'raster-opacity': 0.96, 'raster-fade-duration': 0 },
      });
    }

    if (!map.getSource('lunaria-trails')) {
      map.addSource('lunaria-trails', {
        type: 'geojson',
        data: trailsGeoJson ?? { type: 'FeatureCollection', features: [] },
      });
      map.addLayer({
        id: 'lunaria-trails-casing',
        type: 'line',
        source: 'lunaria-trails',
        layout: { visibility: showTrails ? 'visible' : 'none', 'line-join': 'round', 'line-cap': 'round' },
        paint: { 'line-color': 'rgba(5, 8, 17, 0.78)', 'line-width': 3.4 },
      });
      map.addLayer({
        id: 'lunaria-trails-line',
        type: 'line',
        source: 'lunaria-trails',
        layout: { visibility: showTrails ? 'visible' : 'none', 'line-join': 'round', 'line-cap': 'round' },
        paint: {
          'line-color': '#34d399',
          'line-width': 1.7,
          'line-dasharray': [2.5, 1.5],
          'line-opacity': 0.9,
        },
      });
    }

    if (!map.getSource('lunaria-vectors')) {
      map.addSource('lunaria-vectors', {
        type: 'geojson',
        data: { type: 'FeatureCollection', features: [] },
      });
      map.addLayer({
        id: 'lunaria-cone-fill',
        type: 'fill',
        source: 'lunaria-vectors',
        filter: ['==', ['get', 'kind'], 'cone'],
        paint: { 'fill-color': '#bae6fd', 'fill-opacity': 0.14 },
      });
      map.addLayer({
        id: 'lunaria-ray-line',
        type: 'line',
        source: 'lunaria-vectors',
        filter: ['==', ['get', 'kind'], 'target-ray'],
        paint: {
          'line-color': '#38bdf8',
          'line-width': 2,
          'line-dasharray': [3, 2],
        },
      });
      map.addLayer({
        id: 'lunaria-body-ray',
        type: 'line',
        source: 'lunaria-vectors',
        filter: ['==', ['get', 'kind'], 'body-ray'],
        paint: {
          'line-color': '#fef3c7',
          'line-width': 1.6,
          'line-opacity': 0.85,
        },
      });
      map.addLayer({
        id: 'lunaria-snap-tether',
        type: 'line',
        source: 'lunaria-vectors',
        filter: ['==', ['get', 'kind'], 'snap-tether'],
        paint: {
          'line-color': '#34d399',
          'line-width': 2.2,
          'line-dasharray': [1.5, 1.5],
        },
      });
      map.addLayer({
        id: 'lunaria-candidates',
        type: 'circle',
        source: 'lunaria-vectors',
        filter: ['==', ['get', 'kind'], 'candidate'],
        paint: {
          'circle-radius': ['case', ['==', ['get', 'selected'], true], 7.5, 5.2],
          'circle-color': ['case', ['==', ['get', 'selected'], true], '#fef3c7', '#38bdf8'],
          'circle-stroke-color': '#050811',
          'circle-stroke-width': 1.5,
        },
      });
      map.addLayer({
        id: 'lunaria-landmarks-halo',
        type: 'circle',
        source: 'lunaria-vectors',
        filter: ['==', ['get', 'kind'], 'landmark'],
        paint: {
          'circle-radius': ['case', ['==', ['get', 'active'], true], 14, 11],
          'circle-color': ['case', ['==', ['get', 'active'], true], 'rgba(254, 243, 199, 0.16)', 'rgba(186, 230, 253, 0.10)'],
          'circle-stroke-width': 0,
        },
      });
      map.addLayer({
        id: 'lunaria-landmarks',
        type: 'circle',
        source: 'lunaria-vectors',
        filter: ['==', ['get', 'kind'], 'landmark'],
        paint: {
          'circle-radius': ['case', ['==', ['get', 'active'], true], 9.5, 7.5],
          'circle-color': '#0b1222',
          'circle-stroke-color': ['case', ['==', ['get', 'active'], true], '#fef3c7', '#bae6fd'],
          'circle-stroke-width': 2.4,
        },
      });
      map.addLayer({
        id: 'lunaria-landmarks-glyph',
        type: 'symbol',
        source: 'lunaria-vectors',
        filter: ['==', ['get', 'kind'], 'landmark'],
        layout: {
          'text-field': ['get', 'glyph'],
          'text-size': 11,
          'text-allow-overlap': true,
          'text-ignore-placement': true,
        },
        paint: {
          'text-color': ['case', ['==', ['get', 'active'], true], '#fef3c7', '#bae6fd'],
        },
      });
      map.addLayer({
        id: 'lunaria-landmarks-label',
        type: 'symbol',
        source: 'lunaria-vectors',
        filter: ['==', ['get', 'kind'], 'landmark'],
        layout: {
          'text-field': ['get', 'label'],
          'text-size': 11,
          'text-offset': [0, 1.35],
          'text-anchor': 'top',
          'text-allow-overlap': true,
        },
        paint: {
          'text-color': ['case', ['==', ['get', 'active'], true], '#fef3c7', '#e2e8f0'],
          'text-halo-color': '#050811',
          'text-halo-width': 1.6,
        },
      });
      map.addLayer({
        id: 'lunaria-camera',
        type: 'circle',
        source: 'lunaria-vectors',
        filter: ['==', ['get', 'kind'], 'camera'],
        paint: {
          'circle-radius': 8,
          'circle-color': '#fef3c7',
          'circle-stroke-color': '#050811',
          'circle-stroke-width': 2.5,
        },
      });
    }
  }

  function updateVectorFeatures(): void {
    if (!map || !mapReady) return;
    const src = map.getSource('lunaria-vectors') as GeoJSONSource | undefined;
    if (!src) return;
    const features: Array<{
      type: 'Feature';
      properties: Record<string, unknown>;
      geometry:
        | { type: 'Point'; coordinates: [number, number] }
        | { type: 'LineString'; coordinates: [number, number][] }
        | { type: 'Polygon'; coordinates: [number, number][][] };
    }> = [];

    for (const lm of landmarks) {
      const cat = lm.category ?? 'castle';
      const active = !customTargetLonLat && lm.id === activeLandmarkId;
      features.push({
        type: 'Feature',
        properties: {
          kind: 'landmark',
          id: lm.id,
          label: lm.name,
          glyph: CATEGORY_GLYPH[cat] ?? '♜',
          active,
        },
        geometry: { type: 'Point', coordinates: [lm.lon_deg, lm.lat_deg] },
      });
    }

    if (customTargetLonLat) {
      features.push({
        type: 'Feature',
        properties: {
          kind: 'landmark',
          id: '__custom__',
          label: 'Custom Target',
          glyph: CATEGORY_GLYPH.custom,
          active: true,
        },
        geometry: { type: 'Point', coordinates: customTargetLonLat },
      });
    }

    candidates.forEach((c, idx) => {
      const ll = toLonLat(c.e_m, c.n_m);
      features.push({
        type: 'Feature',
        properties: { kind: 'candidate', idx, selected: selectedSpotIdx === idx },
        geometry: { type: 'Point', coordinates: ll },
      });
    });

    if (snapTether) {
      features.push({
        type: 'Feature',
        properties: { kind: 'snap-tether' },
        geometry: { type: 'LineString', coordinates: snapTether },
      });
    }

    const activeLm = landmarks.find((l) => l.id === activeLandmarkId);
    const targetLL: [number, number] | null = customTargetLonLat
      ? customTargetLonLat
      : activeLm
        ? [activeLm.lon_deg, activeLm.lat_deg]
        : null;

    if (camLonLat) {
      features.push({
        type: 'Feature',
        properties: { kind: 'camera' },
        geometry: { type: 'Point', coordinates: camLonLat },
      });

      if (targetLL) {
        features.push({
          type: 'Feature',
          properties: { kind: 'target-ray' },
          geometry: { type: 'LineString', coordinates: [camLonLat, targetLL] },
        });

        const dLon = targetLL[0] - camLonLat[0];
        const dLat = targetLL[1] - camLonLat[1];
        const cosLat = Math.cos((camLonLat[1] * Math.PI) / 180);
        const dx = dLon * cosLat;
        const dy = dLat;
        const dist = Math.hypot(dx, dy);
        if (dist > 1e-6) {
          const az = Math.atan2(dx, dy);
          const half = Math.max(0.03, ((hFovDeg * Math.PI) / 360) * 1.6);
          const rayLen = dist * 1.25;
          const ptAt = (a: number): [number, number] => [
            camLonLat[0] + (Math.sin(a) * rayLen) / cosLat,
            camLonLat[1] + Math.cos(a) * rayLen,
          ];
          features.push({
            type: 'Feature',
            properties: { kind: 'cone' },
            geometry: {
              type: 'Polygon',
              coordinates: [[camLonLat, ptAt(az - half), ptAt(az), ptAt(az + half), camLonLat]],
            },
          });
        }
      }

      if (bodyAzDeg !== null) {
        const azRad = (bodyAzDeg * Math.PI) / 180;
        const cosLat = Math.cos((camLonLat[1] * Math.PI) / 180);
        const rayDeg = 0.055;
        features.push({
          type: 'Feature',
          properties: { kind: 'body-ray' },
          geometry: {
            type: 'LineString',
            coordinates: [
              camLonLat,
              [
                camLonLat[0] + (Math.sin(azRad) * rayDeg) / cosLat,
                camLonLat[1] + Math.cos(azRad) * rayDeg,
              ],
            ],
          },
        });
      }
    }

    src.setData({ type: 'FeatureCollection', features });
  }

  function createMapLibreInstance(
    container: HTMLDivElement,
    kind: BasemapKind,
    canvasContextAttributes: {
      powerPreference?: 'default' | 'high-performance' | 'low-power';
      antialias: boolean;
      failIfMajorPerformanceCaveat: boolean;
    }
  ): MapLibreMap {
    return new MapLibreMap({
      container,
      style: buildCuzkStyle(kind),
      center: [16.6619, 48.8758],
      zoom: 12.1,
      attributionControl: false,
      canvasContextAttributes,
    });
  }

  onMount(() => {
    if (containerEl) {
      resizeObserver = new ResizeObserver(() => {
        map?.resize();
      });
      resizeObserver.observe(containerEl);
    }
    if (!mapMountEl) return;
    lastBasemap = basemap;
    let m: MapLibreMap | null = null;
    try {
      m = createMapLibreInstance(mapMountEl, basemap, {
        powerPreference: 'default',
        antialias: false,
        failIfMajorPerformanceCaveat: false,
      });
    } catch {
      mapMountEl.innerHTML = '';
      try {
        m = createMapLibreInstance(mapMountEl, basemap, {
          antialias: false,
          failIfMajorPerformanceCaveat: false,
        });
      } catch {
        mapMountEl.innerHTML = '';
        useFallback2D = true;
        return;
      }
    }
    map = m;

    m.on('error', () => {
      // Suppress transient/offline external WMTS tile failures.
    });

    m.on('webglcontextlost', () => {
      if (contextLostTimer) clearTimeout(contextLostTimer);
      contextLostTimer = setTimeout(() => {
        contextLostTimer = null;
        if (!map) return;
        map.remove();
        map = null;
        mapReady = false;
        if (mapMountEl) mapMountEl.innerHTML = '';
        useFallback2D = true;
      }, 1500);
    });

    m.on('webglcontextrestored', () => {
      if (contextLostTimer) {
        clearTimeout(contextLostTimer);
        contextLostTimer = null;
      }
    });

    m.on('style.load', () => {
      mapReady = true;
      ensureOverlays();
      if (hillshade) {
        paintCanvas(hillshadeCanvas, hillshade.rgba, hillshade.width, hillshade.height);
        (m.getSource('lunaria-hillshade') as ImageSource | undefined)?.updateImage({
          image: hillshadeCanvas,
        });
        m.triggerRepaint();
      }
      if (contourRgba && contourWidth > 0 && contourHeight > 0) {
        paintCanvas(contourCanvas, contourRgba, contourWidth, contourHeight);
        (m.getSource('lunaria-contours') as ImageSource | undefined)?.updateImage({
          image: contourCanvas,
        });
        m.triggerRepaint();
      }
      updateVectorFeatures();
    });

    m.on('click', (ev) => {
      const altKey = Boolean(ev.originalEvent?.altKey);
      const candHits = m.queryRenderedFeatures(ev.point, { layers: ['lunaria-candidates'] });
      if (candHits.length > 0 && !altKey) {
        const idx = Number(candHits[0].properties?.idx);
        if (Number.isFinite(idx)) {
          onselectspot(idx);
          return;
        }
      }
      const lmHits = m.queryRenderedFeatures(ev.point, { layers: ['lunaria-landmarks'] });
      if (lmHits.length > 0) {
        const id = String(lmHits[0].properties?.id ?? '');
        if (id && id !== '__custom__') {
          onselectlandmark(id);
          return;
        }
      }
      oncamclick(ev.lngLat.lng, ev.lngLat.lat, altKey);
    });
  });

  $effect(() => {
    const kind = basemap;
    if (!map || lastBasemap === kind) return;
    lastBasemap = kind;
    mapReady = false;
    map.setStyle(buildCuzkStyle(kind));
  });

  $effect(() => {
    if (!map || !mapReady || !bounds) return;
    ensureOverlays();
    const key = bounds.center.map((v) => v.toFixed(5)).join(',');
    if (lastBoundsKey !== key) {
      lastBoundsKey = key;
      const hsSrc = map.getSource('lunaria-hillshade') as ImageSource | undefined;
      hsSrc?.setCoordinates?.(bounds.quad);
      const ctSrc = map.getSource('lunaria-contours') as ImageSource | undefined;
      ctSrc?.setCoordinates?.(bounds.quad);
      const sw = bounds.quad[3];
      const ne = bounds.quad[1];
      const isMobile = typeof window !== 'undefined' && window.innerWidth <= 820;
      map.fitBounds([sw, ne], {
        padding: isMobile
          ? { top: 140, bottom: 320, left: 20, right: 20 }
          : { top: 64, bottom: 118, left: 60, right: 320 },
        duration: 0,
      });
    }
  });

  $effect(() => {
    if (!map || !mapReady || !hillshade) return;
    ensureOverlays();
    paintCanvas(hillshadeCanvas, hillshade.rgba, hillshade.width, hillshade.height);
    const src = map.getSource('lunaria-hillshade') as ImageSource | undefined;
    src?.updateImage({ image: hillshadeCanvas });
    map.triggerRepaint();
  });

  $effect(() => {
    if (!map || !mapReady || !contourRgba || contourWidth <= 0 || contourHeight <= 0) return;
    ensureOverlays();
    paintCanvas(contourCanvas, contourRgba, contourWidth, contourHeight);
    const src = map.getSource('lunaria-contours') as ImageSource | undefined;
    src?.updateImage({ image: contourCanvas });
    map.triggerRepaint();
  });

  $effect(() => {
    if (!map || !mapReady) return;
    const src = map.getSource('lunaria-trails') as GeoJSONSource | undefined;
    if (src) {
      src.setData(trailsGeoJson ?? { type: 'FeatureCollection', features: [] });
    }
    const vis = showTrails ? 'visible' : 'none';
    if (map.getLayer('lunaria-trails-line')) map.setLayoutProperty('lunaria-trails-line', 'visibility', vis);
    if (map.getLayer('lunaria-trails-casing')) map.setLayoutProperty('lunaria-trails-casing', 'visibility', vis);
  });

  $effect(() => {
    void landmarks;
    void activeLandmarkId;
    void customTargetLonLat;
    void candidates;
    void selectedSpotIdx;
    void camLonLat;
    void bodyAzDeg;
    void hFovDeg;
    void snapTether;
    updateVectorFeatures();
  });

  onDestroy(() => {
    resizeObserver?.disconnect();
    resizeObserver = null;
    if (contextLostTimer) {
      clearTimeout(contextLostTimer);
      contextLostTimer = null;
    }
    map?.remove();
    map = null;
  });
</script>

<div
  class="map-container"
  bind:this={containerEl}
  data-canvas="maplibre-webgl2"
  data-map-mode={useFallback2D ? 'fallback-2d' : 'webgl2'}
>
  {#if useFallback2D}
    <MapFallback2D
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
      {bodyAzDeg}
      {hFovDeg}
      {trailsGeoJson}
      {showTrails}
      {snapTether}
      {toLonLat}
      {oncamclick}
      {onselectspot}
      {onselectlandmark}
    />
  {:else}
    <div class="maplibre-mount" bind:this={mapMountEl}></div>
  {/if}
</div>

<style>
  .map-container,
  .maplibre-mount {
    width: 100%;
    height: 100%;
    position: relative;
    background: #050811;
  }
</style>
