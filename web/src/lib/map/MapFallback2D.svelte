<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import type {
    BoundsWgs84,
    CandidateSpot,
    HillshadeResult,
    LandmarkCategory,
    LandmarkConfig,
    TrailsGeoJson,
  } from '../compute/types';
  import { cuzkTileUrl, type BasemapKind } from './cuzk-styles';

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

  const TILE_SIZE = 256;
  const MAX_CACHE_TILES = 160;
  const MIN_ZOOM = 6;
  const MAX_ZOOM = 17;

  const CATEGORY_GLYPH: Record<LandmarkCategory, string> = {
    castle: '♜',
    peak: '▲',
    rock: '◆',
    tower: '⌖',
    cathedral: '✝',
    custom: '◎',
  };

  let hostEl: HTMLDivElement | undefined = $state();
  let canvasEl: HTMLCanvasElement | undefined = $state();

  let viewW = 1024;
  let viewH = 768;
  let centerLon = 16.6619;
  let centerLat = 48.8758;
  let zoom = 12.1;
  let lastBoundsKey = '';

  const hillshadeCanvas = document.createElement('canvas');
  const contourCanvas = document.createElement('canvas');
  let hasHillshade = false;
  let hasContour = false;

  const tileCache = new Map<string, HTMLImageElement | 'loading' | 'error'>();
  let rafId = 0;
  let resizeObserver: ResizeObserver | null = null;

  let dragState: {
    pointerId: number;
    startX: number;
    startY: number;
    lastX: number;
    lastY: number;
    moved: boolean;
  } | null = null;

  function lonToMercX(lon: number): number {
    return (lon + 180) / 360;
  }

  function latToMercY(lat: number): number {
    const clamped = Math.max(-85.05112878, Math.min(85.05112878, lat));
    const rad = (clamped * Math.PI) / 180;
    return (1 - Math.log(Math.tan(rad) + 1 / Math.cos(rad)) / Math.PI) / 2;
  }

  function mercXToLon(x: number): number {
    return x * 360 - 180;
  }

  function mercYToLat(y: number): number {
    const n = Math.PI - 2 * Math.PI * y;
    return (180 / Math.PI) * Math.atan(0.5 * (Math.exp(n) - Math.exp(-n)));
  }

  function worldSize(): number {
    return TILE_SIZE * Math.pow(2, zoom);
  }

  function lonLatToScreen(lon: number, lat: number): [number, number] {
    const ws = worldSize();
    const cx = lonToMercX(centerLon) * ws;
    const cy = latToMercY(centerLat) * ws;
    return [lonToMercX(lon) * ws - cx + viewW / 2, latToMercY(lat) * ws - cy + viewH / 2];
  }

  function screenToLonLat(sx: number, sy: number): [number, number] {
    const ws = worldSize();
    const cx = lonToMercX(centerLon) * ws;
    const cy = latToMercY(centerLat) * ws;
    return [mercXToLon((cx + (sx - viewW / 2)) / ws), mercYToLat((cy + (sy - viewH / 2)) / ws)];
  }

  function paintOffscreen(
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
    ctx.putImageData(new ImageData(new Uint8ClampedArray(rgba), w, h), 0, 0);
  }

  function scheduleRender(): void {
    if (rafId) return;
    rafId = requestAnimationFrame(() => {
      rafId = 0;
      render();
    });
  }

  function fitToBounds(b: BoundsWgs84): void {
    const nw = b.quad[0];
    const ne = b.quad[1];
    const se = b.quad[2];
    const sw = b.quad[3];
    const minX = Math.min(lonToMercX(nw[0]), lonToMercX(sw[0]));
    const maxX = Math.max(lonToMercX(ne[0]), lonToMercX(se[0]));
    const minY = Math.min(latToMercY(nw[1]), latToMercY(ne[1]));
    const maxY = Math.max(latToMercY(sw[1]), latToMercY(se[1]));

    const padLeft = 60;
    const padRight = Math.min(320, viewW * 0.3);
    const padTop = 64;
    const padBottom = 118;
    const availW = Math.max(120, viewW - padLeft - padRight);
    const availH = Math.max(120, viewH - padTop - padBottom);

    const zx = Math.log2(availW / (Math.max(1e-6, maxX - minX) * TILE_SIZE));
    const zy = Math.log2(availH / (Math.max(1e-6, maxY - minY) * TILE_SIZE));
    zoom = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, Math.min(zx, zy)));

    const ws = worldSize();
    centerLon = mercXToLon((minX + maxX) / 2 + (padRight - padLeft) / 2 / ws);
    centerLat = mercYToLat((minY + maxY) / 2 + (padBottom - padTop) / 2 / ws);
  }

  function getTile(kind: BasemapKind, z: number, x: number, y: number): HTMLImageElement | null {
    const key = `${kind}/${z}/${x}/${y}`;
    const existing = tileCache.get(key);
    if (existing instanceof HTMLImageElement) return existing;
    if (existing === 'loading' || existing === 'error') return null;

    if (tileCache.size >= MAX_CACHE_TILES) {
      const oldest = tileCache.keys().next().value;
      if (oldest !== undefined) tileCache.delete(oldest);
    }

    tileCache.set(key, 'loading');
    const img = new Image();
    img.decoding = 'async';
    img.onload = () => {
      tileCache.set(key, img);
      scheduleRender();
    };
    img.onerror = () => {
      tileCache.set(key, 'error');
    };
    img.src = cuzkTileUrl(kind)
      .replace('{z}', String(z))
      .replace('{y}', String(y))
      .replace('{x}', String(x));
    return null;
  }

  function drawLandmark(
    ctx: CanvasRenderingContext2D,
    lon: number,
    lat: number,
    label: string,
    cat: LandmarkCategory,
    active: boolean
  ): void {
    const [sx, sy] = lonLatToScreen(lon, lat);
    ctx.beginPath();
    ctx.arc(sx, sy, active ? 14 : 11, 0, Math.PI * 2);
    ctx.fillStyle = active ? 'rgba(254, 243, 199, 0.16)' : 'rgba(186, 230, 253, 0.1)';
    ctx.fill();

    ctx.beginPath();
    ctx.arc(sx, sy, active ? 9.5 : 7.5, 0, Math.PI * 2);
    ctx.fillStyle = '#0b1222';
    ctx.fill();
    ctx.lineWidth = 2.4;
    ctx.strokeStyle = active ? '#fef3c7' : '#bae6fd';
    ctx.stroke();

    ctx.font = '11px ui-sans-serif, system-ui, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillStyle = active ? '#fef3c7' : '#bae6fd';
    ctx.fillText(CATEGORY_GLYPH[cat] ?? '♜', sx, sy + 0.5);

    ctx.font = '600 11px ui-sans-serif, system-ui, sans-serif';
    ctx.textBaseline = 'top';
    ctx.lineWidth = 3;
    ctx.strokeStyle = '#050811';
    ctx.strokeText(label, sx, sy + 13);
    ctx.fillStyle = active ? '#fef3c7' : '#e2e8f0';
    ctx.fillText(label, sx, sy + 13);
  }

  function render(): void {
    const canvas = canvasEl;
    if (!canvas) return;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const targetW = Math.max(1, Math.round(viewW * dpr));
    const targetH = Math.max(1, Math.round(viewH * dpr));
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }

    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    ctx.fillStyle = '#071020';
    ctx.fillRect(0, 0, viewW, viewH);

    // ČÚZK WMTS tiles
    const tileZ = Math.max(6, Math.min(18, Math.round(zoom)));
    const tileCount = 1 << tileZ;
    const ws = worldSize();
    const scaledTile = ws / tileCount;
    const cx = lonToMercX(centerLon) * ws;
    const cy = latToMercY(centerLat) * ws;
    const minTileX = Math.max(0, Math.floor((cx - viewW / 2) / scaledTile));
    const maxTileX = Math.min(tileCount - 1, Math.floor((cx + viewW / 2) / scaledTile));
    const minTileY = Math.max(0, Math.floor((cy - viewH / 2) / scaledTile));
    const maxTileY = Math.min(tileCount - 1, Math.floor((cy + viewH / 2) / scaledTile));

    ctx.save();
    ctx.filter =
      basemap === 'ortho'
        ? 'brightness(0.62) contrast(1.16) saturate(0.65)'
        : 'brightness(0.38) contrast(1.14) saturate(0.45)';
    ctx.globalAlpha = basemap === 'ortho' ? 0.86 : 0.75;
    for (let ty = minTileY; ty <= maxTileY; ty++) {
      for (let tx = minTileX; tx <= maxTileX; tx++) {
        const img = getTile(basemap, tileZ, tx, ty);
        if (!img) continue;
        ctx.drawImage(
          img,
          tx * scaledTile - cx + viewW / 2,
          ty * scaledTile - cy + viewH / 2,
          scaledTile + 0.5,
          scaledTile + 0.5
        );
      }
    }
    ctx.filter = 'none';
    ctx.globalAlpha = 1;
    ctx.restore();

    // Hillshade & alignment contours
    if (bounds) {
      const [nwX, nwY] = lonLatToScreen(bounds.quad[0][0], bounds.quad[0][1]);
      const [seX, seY] = lonLatToScreen(bounds.quad[2][0], bounds.quad[2][1]);
      if (seX - nwX > 1 && seY - nwY > 1) {
        if (hasHillshade) {
          ctx.globalAlpha = 0.88;
          ctx.drawImage(hillshadeCanvas, nwX, nwY, seX - nwX, seY - nwY);
        }
        if (hasContour) {
          ctx.globalAlpha = 0.96;
          ctx.drawImage(contourCanvas, nwX, nwY, seX - nwX, seY - nwY);
        }
        ctx.globalAlpha = 1;
      }
    }

    // KČT tourist trails vector overlay
    if (showTrails && trailsGeoJson) {
      ctx.save();
      ctx.lineJoin = 'round';
      ctx.lineCap = 'round';
      for (const pass of [
        { color: 'rgba(5, 8, 17, 0.78)', width: 3.4, dash: [] as number[] },
        { color: '#34d399', width: 1.7, dash: [6, 4] },
      ]) {
        ctx.strokeStyle = pass.color;
        ctx.lineWidth = pass.width;
        ctx.setLineDash(pass.dash);
        ctx.beginPath();
        for (const f of trailsGeoJson.features) {
          if (f.geometry.type !== 'MultiLineString') continue;
          for (const line of f.geometry.coordinates) {
            if (line.length < 2) continue;
            const [sx0, sy0] = lonLatToScreen(line[0][0], line[0][1]);
            ctx.moveTo(sx0, sy0);
            for (let i = 1; i < line.length; i++) {
              const [sx, sy] = lonLatToScreen(line[i][0], line[i][1]);
              ctx.lineTo(sx, sy);
            }
          }
        }
        ctx.stroke();
      }
      ctx.restore();
    }

    // Magnetic snap tether
    if (snapTether) {
      const [x0, y0] = lonLatToScreen(snapTether[0][0], snapTether[0][1]);
      const [x1, y1] = lonLatToScreen(snapTether[1][0], snapTether[1][1]);
      ctx.save();
      ctx.setLineDash([4, 4]);
      ctx.beginPath();
      ctx.moveTo(x0, y0);
      ctx.lineTo(x1, y1);
      ctx.strokeStyle = '#34d399';
      ctx.lineWidth = 2.2;
      ctx.stroke();
      ctx.restore();
    }

    // Cone, rays, candidates
    const activeLm = landmarks.find((l) => l.id === activeLandmarkId);
    const targetLL: [number, number] | null = customTargetLonLat
      ? customTargetLonLat
      : activeLm
        ? [activeLm.lon_deg, activeLm.lat_deg]
        : null;

    if (camLonLat && targetLL) {
      const [camX, camY] = lonLatToScreen(camLonLat[0], camLonLat[1]);
      const [lmX, lmY] = lonLatToScreen(targetLL[0], targetLL[1]);
      const dLon = targetLL[0] - camLonLat[0];
      const dLat = targetLL[1] - camLonLat[1];
      const cosLat = Math.cos((camLonLat[1] * Math.PI) / 180);
      const dist = Math.hypot(dLon * cosLat, dLat);
      if (dist > 1e-6) {
        const az = Math.atan2(dLon * cosLat, dLat);
        const half = Math.max(0.03, ((hFovDeg * Math.PI) / 360) * 1.6);
        const rayLen = dist * 1.25;
        const ptAt = (a: number): [number, number] =>
          lonLatToScreen(
            camLonLat[0] + (Math.sin(a) * rayLen) / cosLat,
            camLonLat[1] + Math.cos(a) * rayLen
          );
        const [p1x, p1y] = ptAt(az - half);
        const [p2x, p2y] = ptAt(az);
        const [p3x, p3y] = ptAt(az + half);
        ctx.beginPath();
        ctx.moveTo(camX, camY);
        ctx.lineTo(p1x, p1y);
        ctx.lineTo(p2x, p2y);
        ctx.lineTo(p3x, p3y);
        ctx.closePath();
        ctx.fillStyle = 'rgba(186, 230, 253, 0.14)';
        ctx.fill();
      }
      ctx.save();
      ctx.setLineDash([6, 4]);
      ctx.beginPath();
      ctx.moveTo(camX, camY);
      ctx.lineTo(lmX, lmY);
      ctx.strokeStyle = '#38bdf8';
      ctx.lineWidth = 2;
      ctx.stroke();
      ctx.restore();
    }

    if (camLonLat && bodyAzDeg !== null) {
      const [camX, camY] = lonLatToScreen(camLonLat[0], camLonLat[1]);
      const azRad = (bodyAzDeg * Math.PI) / 180;
      const cosLat = Math.cos((camLonLat[1] * Math.PI) / 180);
      const [endX, endY] = lonLatToScreen(
        camLonLat[0] + (Math.sin(azRad) * 0.055) / cosLat,
        camLonLat[1] + Math.cos(azRad) * 0.055
      );
      ctx.beginPath();
      ctx.moveTo(camX, camY);
      ctx.lineTo(endX, endY);
      ctx.strokeStyle = 'rgba(254, 243, 199, 0.85)';
      ctx.lineWidth = 1.6;
      ctx.stroke();
    }

    candidates.forEach((c, idx) => {
      const ll = toLonLat(c.e_m, c.n_m);
      const [sx, sy] = lonLatToScreen(ll[0], ll[1]);
      const selected = selectedSpotIdx === idx;
      ctx.beginPath();
      ctx.arc(sx, sy, selected ? 7.5 : 5.2, 0, Math.PI * 2);
      ctx.fillStyle = selected ? '#fef3c7' : '#38bdf8';
      ctx.fill();
      ctx.lineWidth = 1.5;
      ctx.strokeStyle = '#050811';
      ctx.stroke();
    });

    for (const lm of landmarks) {
      drawLandmark(
        ctx,
        lm.lon_deg,
        lm.lat_deg,
        lm.name,
        lm.category ?? 'castle',
        !customTargetLonLat && lm.id === activeLandmarkId
      );
    }

    if (customTargetLonLat) {
      drawLandmark(ctx, customTargetLonLat[0], customTargetLonLat[1], 'Custom Target', 'custom', true);
    }

    if (camLonLat) {
      const [sx, sy] = lonLatToScreen(camLonLat[0], camLonLat[1]);
      ctx.beginPath();
      ctx.arc(sx, sy, 8, 0, Math.PI * 2);
      ctx.fillStyle = '#fef3c7';
      ctx.fill();
      ctx.lineWidth = 2.5;
      ctx.strokeStyle = '#050811';
      ctx.stroke();
    }
  }

  function handlePointerDown(ev: PointerEvent): void {
    if (ev.button !== 0 || !canvasEl) return;
    canvasEl.setPointerCapture(ev.pointerId);
    dragState = {
      pointerId: ev.pointerId,
      startX: ev.clientX,
      startY: ev.clientY,
      lastX: ev.clientX,
      lastY: ev.clientY,
      moved: false,
    };
  }

  function handlePointerMove(ev: PointerEvent): void {
    if (!dragState || dragState.pointerId !== ev.pointerId) return;
    const dx = ev.clientX - dragState.lastX;
    const dy = ev.clientY - dragState.lastY;
    dragState.lastX = ev.clientX;
    dragState.lastY = ev.clientY;
    if (!dragState.moved && Math.hypot(ev.clientX - dragState.startX, ev.clientY - dragState.startY) > 5) {
      dragState.moved = true;
    }
    if (!dragState.moved) return;
    const ws = worldSize();
    centerLon = mercXToLon(lonToMercX(centerLon) - dx / ws);
    centerLat = mercYToLat(latToMercY(centerLat) - dy / ws);
    scheduleRender();
  }

  function handlePointerUp(ev: PointerEvent): void {
    if (!dragState || dragState.pointerId !== ev.pointerId || !canvasEl) return;
    const wasDrag = dragState.moved;
    dragState = null;
    if (canvasEl.hasPointerCapture(ev.pointerId)) canvasEl.releasePointerCapture(ev.pointerId);
    if (wasDrag) return;

    const rect = canvasEl.getBoundingClientRect();
    const sx = ev.clientX - rect.left;
    const sy = ev.clientY - rect.top;

    if (!ev.altKey) {
      for (let i = 0; i < candidates.length; i++) {
        const ll = toLonLat(candidates[i].e_m, candidates[i].n_m);
        const [cx, cy] = lonLatToScreen(ll[0], ll[1]);
        if (Math.hypot(sx - cx, sy - cy) <= 12) {
          onselectspot(i);
          return;
        }
      }
    }
    for (const lm of landmarks) {
      const [lx, ly] = lonLatToScreen(lm.lon_deg, lm.lat_deg);
      if (Math.hypot(sx - lx, sy - ly) <= 14) {
        onselectlandmark(lm.id);
        return;
      }
    }
    const [lon, lat] = screenToLonLat(sx, sy);
    oncamclick(lon, lat, ev.altKey);
  }

  function handleWheel(ev: WheelEvent): void {
    if (!canvasEl) return;
    ev.preventDefault();
    const rect = canvasEl.getBoundingClientRect();
    const sx = ev.clientX - rect.left;
    const sy = ev.clientY - rect.top;
    const [anchorLon, anchorLat] = screenToLonLat(sx, sy);
    zoom = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, zoom - ev.deltaY * 0.002));
    const ws = worldSize();
    centerLon = mercXToLon(lonToMercX(anchorLon) - (sx - viewW / 2) / ws);
    centerLat = mercYToLat(latToMercY(anchorLat) - (sy - viewH / 2) / ws);
    scheduleRender();
  }

  onMount(() => {
    if (!hostEl) return;
    const rect = hostEl.getBoundingClientRect();
    viewW = Math.max(1, rect.width);
    viewH = Math.max(1, rect.height);
    if (bounds) {
      lastBoundsKey = bounds.center.map((v) => v.toFixed(5)).join(',');
      fitToBounds(bounds);
    }
    scheduleRender();
    resizeObserver = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      viewW = Math.max(1, entry.contentRect.width);
      viewH = Math.max(1, entry.contentRect.height);
      scheduleRender();
    });
    resizeObserver.observe(hostEl);
  });

  $effect(() => {
    if (!bounds) return;
    const key = bounds.center.map((v) => v.toFixed(5)).join(',');
    if (lastBoundsKey !== key) {
      lastBoundsKey = key;
      fitToBounds(bounds);
      scheduleRender();
    }
  });

  $effect(() => {
    if (!hillshade) return;
    paintOffscreen(hillshadeCanvas, hillshade.rgba, hillshade.width, hillshade.height);
    hasHillshade = true;
    scheduleRender();
  });

  $effect(() => {
    if (!contourRgba || contourWidth <= 0 || contourHeight <= 0) return;
    paintOffscreen(contourCanvas, contourRgba, contourWidth, contourHeight);
    hasContour = true;
    scheduleRender();
  });

  $effect(() => {
    void basemap;
    void landmarks;
    void activeLandmarkId;
    void customTargetLonLat;
    void candidates;
    void selectedSpotIdx;
    void camLonLat;
    void bodyAzDeg;
    void hFovDeg;
    void trailsGeoJson;
    void showTrails;
    void snapTether;
    scheduleRender();
  });

  onDestroy(() => {
    resizeObserver?.disconnect();
    resizeObserver = null;
    if (rafId) cancelAnimationFrame(rafId);
  });
</script>

<div class="fallback-host" bind:this={hostEl}>
  <canvas
    bind:this={canvasEl}
    class="fallback-canvas"
    data-canvas="fallback-2d"
    aria-label="2D Fallback Map"
    onpointerdown={handlePointerDown}
    onpointermove={handlePointerMove}
    onpointerup={handlePointerUp}
    onpointercancel={handlePointerUp}
    onwheel={handleWheel}
  ></canvas>
  <div
    class="fallback-badge mono"
    title="WebGL2 context could not be created. Restarting Firefox or enabling hardware WebGL2 restores full MapLibre acceleration."
  >
    2D Map Fallback · WebGL2 unavailable
  </div>
</div>

<style>
  .fallback-host {
    position: relative;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: #071020;
  }

  .fallback-canvas {
    display: block;
    width: 100%;
    height: 100%;
    cursor: grab;
    touch-action: none;
  }

  .fallback-canvas:active {
    cursor: grabbing;
  }

  .fallback-badge {
    position: absolute;
    bottom: 146px;
    left: 12px;
    padding: 4px 9px;
    border-radius: 6px;
    background: rgba(9, 14, 26, 0.9);
    border: 1px solid rgba(254, 243, 199, 0.35);
    color: var(--accent-moonlight, #fef3c7);
    font-size: 11px;
    pointer-events: auto;
    z-index: 8;
  }
</style>
