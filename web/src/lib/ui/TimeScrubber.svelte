<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import type { HorizonWindow, TopocentricState } from '../compute/types';
  import { formatPragueClock, formatPragueTime } from '../time/czech-time';

  interface AltSample {
    tRelS: number;
    altDeg: number;
  }

  interface Props {
    dayStartUtcMs: number;
    dayDurationS: number;
    timeRelS: number;
    windowMinS: number;
    windowMaxS: number;
    zoomed: boolean;
    horizonWindows: HorizonWindow[];
    dayAltProfile?: AltSample[];
    focalMm?: number;
    snappedTRelS: number | null;
    bodyState: TopocentricState | null;
    ontimechange: (nextTRelS: number) => void;
    onsnap: () => void;
    ontogglezoom: () => void;
    onheightchange?: (h: number) => void;
  }

  const WINDOW_PAD_S = 900; // ±15 min around the active horizon event
  const SNAP_EXPAND_S = 1800; // expand minimally to keep nearby t* inside track
  const SPARK_W = 1000;
  const SPARK_H = 24;
  const SPARK_ALT_MIN = -30;
  const SPARK_ALT_MAX = 65;

  let {
    dayStartUtcMs,
    dayDurationS,
    timeRelS,
    windowMinS,
    windowMaxS,
    zoomed,
    horizonWindows,
    dayAltProfile = [],
    focalMm = 300,
    snappedTRelS,
    bodyState,
    ontimechange,
    onsnap,
    ontogglezoom,
    onheightchange,
  }: Props = $props();

  let rootEl: HTMLDivElement | undefined = $state();
  let resizeObserver: ResizeObserver | null = null;

  onMount(() => {
    if (!rootEl) return;
    const emitHeight = (h?: number) => {
      if (!rootEl) return;
      onheightchange?.(Math.ceil(h ?? rootEl.getBoundingClientRect().height));
    };
    emitHeight();
    resizeObserver = new ResizeObserver((entries) => {
      const entry = entries[0];
      emitHeight(entry?.borderBoxSize?.[0]?.blockSize);
    });
    resizeObserver.observe(rootEl);
  });

  onDestroy(() => {
    resizeObserver?.disconnect();
    resizeObserver = null;
  });

  function formatUtc(ms: number): string {
    const d = new Date(ms);
    const hh = String(d.getUTCHours()).padStart(2, '0');
    const mm = String(d.getUTCMinutes()).padStart(2, '0');
    const ss = String(d.getUTCSeconds()).padStart(2, '0');
    return `${hh}:${mm}:${ss} UTC`;
  }

  function clamp(val: number, min: number, max: number): number {
    return Math.max(min, Math.min(max, val));
  }

  function sparkAltToY(altDeg: number): number {
    const clamped = clamp(altDeg, SPARK_ALT_MIN, SPARK_ALT_MAX);
    const t = (clamped - SPARK_ALT_MIN) / (SPARK_ALT_MAX - SPARK_ALT_MIN);
    return SPARK_H - 2 - t * (SPARK_H - 4);
  }

  const activeWindowIdx = $derived.by(() => {
    if (horizonWindows.length === 0) return -1;
    const containing = horizonWindows.findIndex(
      (w) => timeRelS >= w.start_t_rel_s - WINDOW_PAD_S && timeRelS <= w.end_t_rel_s + WINDOW_PAD_S
    );
    if (containing >= 0) return containing;
    let bestIdx = 0;
    let bestDist = Infinity;
    for (let i = 0; i < horizonWindows.length; i++) {
      const mid = (horizonWindows[i].start_t_rel_s + horizonWindows[i].end_t_rel_s) * 0.5;
      const dist = Math.abs(timeRelS - mid);
      if (dist < bestDist) {
        bestDist = dist;
        bestIdx = i;
      }
    }
    return bestIdx;
  });

  const activeSpan = $derived.by(() => {
    if (!zoomed) return { min: 0, max: dayDurationS };
    if (activeWindowIdx >= 0) {
      const w = horizonWindows[activeWindowIdx];
      let min = Math.max(0, Math.floor((w.start_t_rel_s - WINDOW_PAD_S) / 60) * 60);
      let max = Math.min(dayDurationS, Math.ceil((w.end_t_rel_s + WINDOW_PAD_S) / 60) * 60);
      if (snappedTRelS !== null) {
        if (snappedTRelS < min && min - snappedTRelS <= SNAP_EXPAND_S) {
          min = Math.max(0, Math.floor(snappedTRelS / 60) * 60 - 60);
        } else if (snappedTRelS > max && snappedTRelS - max <= SNAP_EXPAND_S) {
          max = Math.min(dayDurationS, Math.ceil(snappedTRelS / 60) * 60 + 60);
        }
      }
      return { min, max: Math.max(min + 60, max) };
    }
    return { min: windowMinS, max: Math.max(windowMinS + 60, windowMaxS) };
  });

  const spanMinS = $derived(activeSpan.min);
  const spanMaxS = $derived(activeSpan.max);
  const spanLen = $derived(Math.max(1, spanMaxS - spanMinS));
  const sliderStep = $derived(zoomed ? (focalMm >= 400 ? 5 : 10) : 60);
  const nudgeStepS = $derived(focalMm >= 400 ? 15 : 30);

  const currentMs = $derived(dayStartUtcMs + Math.round(timeRelS) * 1000);
  const isSnapped = $derived(snappedTRelS !== null && Math.abs(timeRelS - snappedTRelS) < 5);
  const bodyAzDeg = $derived(bodyState ? (bodyState.azimuth_rad * 180) / Math.PI : null);
  const bodyAltDeg = $derived(bodyState ? (bodyState.alt_refracted_rad * 180) / Math.PI : null);
  const snapPct = $derived(
    snappedTRelS !== null ? ((snappedTRelS - spanMinS) / spanLen) * 100 : null
  );

  // Project pre-calculated "close to horizon" windows onto the active slider span.
  const visibleBands = $derived.by(() => {
    const out: Array<{ left: number; width: number; kind: 'rise' | 'set' | 'graze'; label: string }> = [];
    for (const w of horizonWindows) {
      const s = Math.max(spanMinS, w.start_t_rel_s);
      const e = Math.min(spanMaxS, w.end_t_rel_s);
      if (e <= s) continue;
      const left = ((s - spanMinS) / spanLen) * 100;
      const width = Math.max(1.2, ((e - s) / spanLen) * 100);
      const arrow = w.kind === 'rise' ? '↗' : w.kind === 'set' ? '↘' : '→';
      const label = `${arrow} ${formatPragueClock(dayStartUtcMs + w.start_t_rel_s * 1000)}–${formatPragueClock(dayStartUtcMs + w.end_t_rel_s * 1000)}`;
      out.push({ left, width, kind: w.kind, label });
    }
    return out;
  });

  const windowPills = $derived(
    horizonWindows.map((w, idx) => {
      const arrow = w.kind === 'rise' ? '↗' : w.kind === 'set' ? '↘' : '→';
      const snapInside =
        snappedTRelS !== null &&
        snappedTRelS >= w.start_t_rel_s - WINDOW_PAD_S &&
        snappedTRelS <= w.end_t_rel_s + WINDOW_PAD_S;
      return {
        idx,
        kind: w.kind,
        jumpT: snapInside ? snappedTRelS! : Math.round(w.peak_t_rel_s / 30) * 30,
        label: `${arrow} ${formatPragueClock(dayStartUtcMs + w.start_t_rel_s * 1000)}–${formatPragueClock(dayStartUtcMs + w.end_t_rel_s * 1000)}`,
      };
    })
  );

  const hourTicks = $derived.by(() => {
    if (zoomed) {
      return [
        spanMinS,
        spanMinS + spanLen * 0.25,
        spanMinS + spanLen * 0.5,
        spanMinS + spanLen * 0.75,
        spanMaxS,
      ];
    }
    const ticks: number[] = [];
    for (let h = 0; h <= Math.round(dayDurationS / 3600); h += 4) {
      ticks.push(Math.min(dayDurationS, h * 3600));
    }
    return ticks;
  });

  // Mini 24h altitude sparkline geometry.
  const sparkZeroY = sparkAltToY(0);
  const sparkCurve = $derived.by(() => {
    if (dayAltProfile.length < 2) return null;
    const pts = dayAltProfile.map((p) => {
      const x = (p.tRelS / Math.max(1, dayDurationS)) * SPARK_W;
      const y = sparkAltToY(p.altDeg);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    });
    const line = `M${pts.join(' L')}`;
    const firstX = ((dayAltProfile[0].tRelS / Math.max(1, dayDurationS)) * SPARK_W).toFixed(1);
    const lastX = (
      (dayAltProfile[dayAltProfile.length - 1].tRelS / Math.max(1, dayDurationS)) *
      SPARK_W
    ).toFixed(1);
    const area = `${line} L${lastX},${sparkZeroY.toFixed(1)} L${firstX},${sparkZeroY.toFixed(1)} Z`;
    return { line, area };
  });

  const sparkBands = $derived(
    horizonWindows.map((w) => {
      const leftPct = (clamp(w.start_t_rel_s, 0, dayDurationS) / Math.max(1, dayDurationS)) * 100;
      const rightPct = (clamp(w.end_t_rel_s, 0, dayDurationS) / Math.max(1, dayDurationS)) * 100;
      return {
        kind: w.kind,
        leftPct,
        widthPct: Math.max(1.0, rightPct - leftPct),
      };
    })
  );

  const sparkViewport = $derived(
    zoomed
      ? {
          leftPct: (spanMinS / Math.max(1, dayDurationS)) * 100,
          widthPct: Math.max(2.0, (spanLen / Math.max(1, dayDurationS)) * 100),
        }
      : null
  );

  const sparkPlayheadPct = $derived(
    (clamp(timeRelS, 0, dayDurationS) / Math.max(1, dayDurationS)) * 100
  );
  const sparkSnapPct = $derived(
    snappedTRelS !== null
      ? (clamp(snappedTRelS, 0, dayDurationS) / Math.max(1, dayDurationS)) * 100
      : null
  );

  function handleWindowPillClick(jumpT: number): void {
    ontimechange(jumpT);
    if (!zoomed) ontogglezoom();
  }

  function handleNudge(deltaS: number): void {
    const next = clamp(Math.round(timeRelS + deltaS), 0, dayDurationS);
    ontimechange(next);
  }

  function handleSparklineJump(ev: MouseEvent): void {
    const el = ev.currentTarget as HTMLElement | null;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const frac = clamp((ev.clientX - rect.left) / Math.max(1, rect.width), 0, 1);
    const tClick = Math.round((frac * dayDurationS) / 30) * 30;
    const nearWindow = horizonWindows.some(
      (w) => tClick >= w.start_t_rel_s - 1200 && tClick <= w.end_t_rel_s + 1200
    );
    ontimechange(tClick);
    if (nearWindow && !zoomed) ontogglezoom();
    else if (!nearWindow && zoomed) ontogglezoom();
  }

  function handleSparklineKeydown(ev: KeyboardEvent): void {
    if (ev.key === 'ArrowLeft') {
      ev.preventDefault();
      handleNudge(-nudgeStepS);
    } else if (ev.key === 'ArrowRight') {
      ev.preventDefault();
      handleNudge(nudgeStepS);
    }
  }
</script>

<div
  class="time-scrubber"
  data-testid="time-scrubber"
  aria-label="Time Scrubber"
  bind:this={rootEl}
>
  <div class="scrubber-top">
    <div class="time-group">
      <div class="time-readout">
        <span class="mono local-main" data-testid="scrubber-local">{formatPragueTime(currentMs)}</span>
        <span class="mono utc" data-testid="scrubber-utc">{formatUtc(currentMs)}</span>
      </div>
      <div class="nudge-group mono">
        <button
          type="button"
          class="nudge-btn"
          data-testid="nudge-back"
          onclick={() => handleNudge(-nudgeStepS)}
          title={`Step backward ${nudgeStepS} seconds`}
        >
          −{nudgeStepS}s
        </button>
        <button
          type="button"
          class="nudge-btn"
          data-testid="nudge-fwd"
          onclick={() => handleNudge(nudgeStepS)}
          title={`Step forward ${nudgeStepS} seconds`}
        >
          +{nudgeStepS}s
        </button>
      </div>
    </div>

    <div class="horizon-pills" data-testid="horizon-window-pills">
      {#each windowPills as wp (wp.idx)}
        <button
          type="button"
          class={['win-pill mono', wp.kind, zoomed && activeWindowIdx === wp.idx && 'active']}
          onclick={() => handleWindowPillClick(wp.jumpT)}
          title={`Focus main slider on Moon ${wp.kind} horizon window`}
        >
          {wp.label}
        </button>
      {/each}
    </div>

    <div class="body-readout mono">
      {#if bodyAzDeg !== null && bodyAltDeg !== null}
        <span class="pill moon">
          Moon Az {bodyAzDeg.toFixed(1)}° · Alt {bodyAltDeg.toFixed(2)}°
        </span>
      {/if}
      <button
        type="button"
        class={['mode-btn', !zoomed && 'active']}
        data-testid="timeline-mode-btn"
        onclick={ontogglezoom}
        title={zoomed
          ? 'Switch main slider to full 24h day view'
          : 'Focus main slider on active rise/set event window'}
      >
        {zoomed ? '24h View' : 'Event View'}
      </button>
      {#if snappedTRelS !== null}
        <button
          type="button"
          class={['snap-btn', isSnapped && 'snapped']}
          onclick={onsnap}
          title="Snap back to optimal alignment timestamp t*"
        >
          {isSnapped ? 'At t*' : 'Snap t*'}
        </button>
      {/if}
    </div>
  </div>

  <!-- Focused high-precision slider track -->
  <div class="track-wrap">
    <div class="track-bands" aria-hidden="true">
      {#each visibleBands as b, idx (idx)}
        <div
          class={['horizon-band', b.kind]}
          style={`left:${b.left.toFixed(2)}%;width:${b.width.toFixed(2)}%`}
          title={b.label}
        ></div>
      {/each}
    </div>

    {#if snapPct !== null && snapPct >= 0 && snapPct <= 100}
      <div class="snap-marker" style={`left: ${snapPct.toFixed(2)}%`} title="Optimal alignment t*"></div>
    {/if}

    <input
      id="time-slider"
      type="range"
      min={spanMinS}
      max={spanMaxS}
      step={sliderStep}
      value={clamp(timeRelS, spanMinS, spanMaxS)}
      oninput={(e) => ontimechange(parseFloat((e.currentTarget as HTMLInputElement).value))}
      aria-label="Scrub event time"
    />
  </div>

  <div class="track-labels mono">
    {#each hourTicks as t, i (i)}
      <span>{formatPragueClock(dayStartUtcMs + t * 1000)}</span>
    {/each}
  </div>

  <!-- Interactive mini 24h Moon altitude sparkline for full-day context & jump -->
  <div
    class="sparkline-wrap"
    data-testid="day-sparkline"
    role="slider"
    tabindex="0"
    aria-label="24-hour Moon altitude overview"
    aria-valuemin={0}
    aria-valuemax={dayDurationS}
    aria-valuenow={Math.round(timeRelS)}
    onclick={handleSparklineJump}
    onkeydown={handleSparklineKeydown}
    title="Click or tap anywhere on the 24h Moon arc to jump"
  >
    {#each sparkBands as b, idx (idx)}
      <div
        class={['spark-band', b.kind]}
        style={`left:${b.leftPct.toFixed(2)}%;width:${b.widthPct.toFixed(2)}%`}
        aria-hidden="true"
      ></div>
    {/each}

    {#if sparkViewport}
      <div
        class="spark-viewport"
        style={`left:${sparkViewport.leftPct.toFixed(2)}%;width:${sparkViewport.widthPct.toFixed(2)}%`}
        aria-hidden="true"
      ></div>
    {/if}

    <svg
      class="spark-svg"
      viewBox={`0 0 ${SPARK_W} ${SPARK_H}`}
      preserveAspectRatio="none"
      aria-hidden="true"
    >
      <defs>
        <clipPath id="lunaria-spark-above">
          <rect x="0" y="0" width={SPARK_W} height={sparkZeroY} />
        </clipPath>
        <clipPath id="lunaria-spark-below">
          <rect x="0" y={sparkZeroY} width={SPARK_W} height={SPARK_H - sparkZeroY} />
        </clipPath>
      </defs>
      <line
        x1="0"
        y1={sparkZeroY}
        x2={SPARK_W}
        y2={sparkZeroY}
        stroke="rgba(148,163,184,0.34)"
        stroke-width="0.9"
        stroke-dasharray="4 4"
      />
      {#if sparkCurve}
        <path d={sparkCurve.area} fill="rgba(186,230,253,0.18)" clip-path="url(#lunaria-spark-above)" />
        <path d={sparkCurve.area} fill="rgba(51,65,85,0.22)" clip-path="url(#lunaria-spark-below)" />
        <path
          d={sparkCurve.line}
          fill="none"
          stroke="rgba(226,232,240,0.72)"
          stroke-width="1.4"
          vector-effect="non-scaling-stroke"
        />
      {/if}
    </svg>

    {#if sparkSnapPct !== null}
      <div
        class="spark-snap"
        style={`left:${sparkSnapPct.toFixed(2)}%`}
        aria-hidden="true"
      ></div>
    {/if}
    <div
      class="spark-playhead"
      style={`left:${sparkPlayheadPct.toFixed(2)}%`}
      aria-hidden="true"
    ></div>

    <div class="spark-hours mono" aria-hidden="true">
      <span>00:00</span>
      <span>12:00</span>
      <span>24:00</span>
    </div>
  </div>
</div>

<style>
  .time-scrubber {
    position: absolute;
    left: 12px;
    right: 12px;
    bottom: 12px;
    padding: 8px 14px 7px;
    border-radius: 10px;
    background: var(--bg-panel);
    border: 1px solid var(--border-lunar);
    backdrop-filter: blur(12px);
    box-shadow: 0 14px 32px rgba(0, 0, 0, 0.58);
    display: flex;
    flex-direction: column;
    gap: 5px;
    z-index: 11;
  }

  .scrubber-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px 10px;
    flex-wrap: wrap;
    font-size: 11px;
  }

  .time-group {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .time-readout {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .local-main {
    font-size: 12.5px;
    font-weight: 700;
    color: var(--accent-moonlight);
    white-space: nowrap;
  }

  .utc {
    font-size: 10.5px;
    color: var(--text-secondary);
    white-space: nowrap;
  }

  .nudge-group {
    display: inline-flex;
    align-items: center;
    gap: 3px;
  }

  .nudge-btn {
    border: 1px solid var(--border-subtle);
    background: rgba(15, 23, 42, 0.85);
    color: var(--text-secondary);
    border-radius: 5px;
    padding: 2px 5px;
    font-size: 10px;
    cursor: pointer;
    line-height: 1.2;
  }

  .nudge-btn:hover {
    color: var(--text-lunar);
    border-color: var(--border-lunar);
    background: rgba(56, 189, 248, 0.14);
  }

  .horizon-pills {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
  }

  .win-pill {
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 10px;
    border: 1px solid rgba(56, 189, 248, 0.36);
    background: rgba(56, 189, 248, 0.08);
    color: var(--text-secondary);
    cursor: pointer;
  }

  .win-pill.rise {
    border-color: rgba(254, 243, 199, 0.38);
    background: rgba(254, 243, 199, 0.08);
    color: rgba(254, 243, 199, 0.82);
  }

  .win-pill.set {
    border-color: rgba(56, 189, 248, 0.38);
    background: rgba(56, 189, 248, 0.09);
    color: rgba(186, 230, 253, 0.85);
  }

  .win-pill.active {
    filter: brightness(1.18);
    box-shadow: 0 0 0 1px currentColor;
  }

  .win-pill.rise.active {
    background: rgba(254, 243, 199, 0.22);
    border-color: rgba(254, 243, 199, 0.82);
    color: var(--accent-moonlight);
  }

  .win-pill.set.active {
    background: rgba(56, 189, 248, 0.22);
    border-color: rgba(56, 189, 248, 0.85);
    color: var(--text-lunar);
  }

  .win-pill:hover {
    filter: brightness(1.18);
  }

  .body-readout {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .pill {
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 10.5px;
    border: 1px solid var(--border-subtle);
  }

  .pill.moon {
    background: rgba(186, 230, 253, 0.12);
    border-color: rgba(186, 230, 253, 0.35);
    color: var(--text-lunar);
  }

  .mode-btn,
  .snap-btn {
    border: 1px solid var(--border-subtle);
    background: rgba(15, 23, 42, 0.8);
    color: var(--text-secondary);
    border-radius: 5px;
    padding: 2px 7px;
    font-size: 10.5px;
    cursor: pointer;
  }

  .mode-btn:hover,
  .mode-btn.active {
    border-color: var(--border-lunar);
    color: var(--text-lunar);
    background: rgba(56, 189, 248, 0.14);
  }

  .snap-btn {
    border-color: var(--border-lunar);
    background: rgba(56, 189, 248, 0.14);
    color: var(--text-lunar);
  }

  .snap-btn.snapped {
    background: rgba(254, 243, 199, 0.16);
    border-color: rgba(254, 243, 199, 0.45);
    color: var(--accent-moonlight);
  }

  .track-wrap {
    position: relative;
    height: 18px;
    display: flex;
    align-items: center;
  }

  .track-bands {
    position: absolute;
    left: 0;
    right: 0;
    top: 3px;
    bottom: 3px;
    border-radius: 999px;
    background: rgba(15, 23, 42, 0.85);
    border: 1px solid rgba(148, 163, 184, 0.18);
    overflow: hidden;
    pointer-events: none;
  }

  .horizon-band {
    position: absolute;
    top: 0;
    bottom: 0;
    border-radius: 999px;
  }

  .horizon-band.rise {
    background: linear-gradient(90deg, rgba(254, 243, 199, 0.25), rgba(254, 243, 199, 0.62), rgba(254, 243, 199, 0.22));
    box-shadow: 0 0 8px rgba(254, 243, 199, 0.45);
  }

  .horizon-band.set {
    background: linear-gradient(90deg, rgba(56, 189, 248, 0.24), rgba(56, 189, 248, 0.62), rgba(56, 189, 248, 0.22));
    box-shadow: 0 0 8px rgba(56, 189, 248, 0.45);
  }

  .horizon-band.graze {
    background: rgba(186, 230, 253, 0.42);
  }

  .snap-marker {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    background: var(--accent-moonlight);
    box-shadow: 0 0 7px var(--accent-moonlight);
    pointer-events: none;
    z-index: 3;
  }

  #time-slider {
    position: relative;
    width: 100%;
    height: 18px;
    -webkit-appearance: none;
    appearance: none;
    cursor: pointer;
    margin: 0;
    background: transparent;
    z-index: 2;
  }

  #time-slider::-webkit-slider-runnable-track {
    background: transparent;
    height: 12px;
  }

  #time-slider::-webkit-slider-thumb {
    -webkit-appearance: none;
    appearance: none;
    width: 14px;
    height: 14px;
    margin-top: -1px;
    border-radius: 999px;
    background: var(--accent-moonlight);
    border: 2px solid #050811;
    box-shadow: 0 0 8px rgba(254, 243, 199, 0.85);
  }

  #time-slider::-moz-range-track {
    background: transparent;
    height: 12px;
  }

  #time-slider::-moz-range-thumb {
    width: 12px;
    height: 12px;
    border-radius: 999px;
    background: var(--accent-moonlight);
    border: 2px solid #050811;
    box-shadow: 0 0 8px rgba(254, 243, 199, 0.85);
  }

  .track-labels {
    display: flex;
    justify-content: space-between;
    font-size: 9.5px;
    line-height: 1;
    color: var(--text-secondary);
  }

  /* Interactive mini 24h altitude sparkline */
  .sparkline-wrap {
    position: relative;
    height: 22px;
    border-radius: 6px;
    background: rgba(7, 12, 24, 0.86);
    border: 1px solid rgba(148, 163, 184, 0.16);
    overflow: hidden;
    cursor: pointer;
    user-select: none;
    margin-top: 1px;
  }

  .sparkline-wrap:focus-visible {
    outline: 1.5px solid var(--accent-cyan);
    outline-offset: 1px;
  }

  .spark-svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    display: block;
    pointer-events: none;
  }

  .spark-band {
    position: absolute;
    top: 0;
    bottom: 0;
    pointer-events: none;
  }

  .spark-band.rise {
    background: rgba(254, 243, 199, 0.24);
  }

  .spark-band.set {
    background: rgba(56, 189, 248, 0.24);
  }

  .spark-band.graze {
    background: rgba(186, 230, 253, 0.2);
  }

  .spark-viewport {
    position: absolute;
    top: 0;
    bottom: 0;
    border: 1px solid rgba(186, 230, 253, 0.65);
    background: rgba(56, 189, 248, 0.08);
    border-radius: 3px;
    pointer-events: none;
    z-index: 2;
  }

  .spark-snap {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1.5px;
    background: rgba(254, 243, 199, 0.85);
    pointer-events: none;
    z-index: 3;
  }

  .spark-playhead {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    margin-left: -1px;
    background: var(--accent-moonlight);
    box-shadow: 0 0 6px var(--accent-moonlight);
    pointer-events: none;
    z-index: 4;
  }

  .spark-hours {
    position: absolute;
    left: 5px;
    right: 5px;
    bottom: 1px;
    display: flex;
    justify-content: space-between;
    font-size: 8px;
    line-height: 1;
    color: rgba(203, 213, 225, 0.72);
    text-shadow: 0 1px 2px #050811, 0 0 4px #050811;
    pointer-events: none;
    z-index: 2;
  }

  @media (max-width: 820px) {
    .time-scrubber {
      left: calc(8px + var(--safe-left));
      right: calc(8px + var(--safe-right));
      bottom: calc(8px + var(--safe-bottom));
      padding: 6px 10px 6px;
      gap: 4px;
    }

    .scrubber-top {
      gap: 4px 6px;
      font-size: 10.5px;
    }

    .time-group {
      gap: 5px;
    }

    .time-readout {
      gap: 4px;
      min-width: 0;
    }

    .local-main {
      font-size: 12px;
    }

    .nudge-btn {
      padding: 2px 6px;
      min-height: 24px;
      font-size: 9.5px;
      display: inline-flex;
      align-items: center;
    }

    .horizon-pills {
      gap: 4px;
    }

    .win-pill {
      padding: 2px 6px;
      min-height: 24px;
      font-size: 9.5px;
      display: inline-flex;
      align-items: center;
    }

    .body-readout {
      width: 100%;
      justify-content: space-between;
      gap: 4px;
      flex-wrap: wrap;
    }

    .pill {
      padding: 2px 7px;
      min-height: 24px;
      display: inline-flex;
      align-items: center;
      font-size: 10px;
    }

    .mode-btn,
    .snap-btn {
      padding: 2px 7px;
      min-height: 24px;
      font-size: 10px;
      display: inline-flex;
      align-items: center;
    }

    .track-wrap {
      height: 26px;
    }

    .track-bands {
      top: 7px;
      bottom: 7px;
    }

    #time-slider {
      height: 26px;
    }

    #time-slider::-webkit-slider-runnable-track {
      height: 12px;
    }

    #time-slider::-webkit-slider-thumb {
      width: 20px;
      height: 20px;
      margin-top: -4px;
    }

    #time-slider::-moz-range-track {
      height: 12px;
    }

    #time-slider::-moz-range-thumb {
      width: 20px;
      height: 20px;
      box-sizing: border-box;
    }

    .sparkline-wrap {
      height: 19px;
    }
  }

  @media (max-width: 540px) {
    .utc {
      display: none;
    }
  }
</style>
