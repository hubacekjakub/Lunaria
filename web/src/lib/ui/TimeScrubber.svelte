<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import type { HorizonWindow, TopocentricState } from '../compute/types';
  import { formatPragueClock, formatPragueTime } from '../time/czech-time';

  interface Props {
    dayStartUtcMs: number;
    dayDurationS: number;
    timeRelS: number;
    windowMinS: number;
    windowMaxS: number;
    zoomed: boolean;
    horizonWindows: HorizonWindow[];
    snappedTRelS: number | null;
    bodyState: TopocentricState | null;
    ontimechange: (nextTRelS: number) => void;
    onsnap: () => void;
    ontogglezoom: () => void;
    onheightchange?: (h: number) => void;
  }

  let {
    dayStartUtcMs,
    dayDurationS,
    timeRelS,
    windowMinS,
    windowMaxS,
    zoomed,
    horizonWindows,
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

  const spanMinS = $derived(zoomed ? windowMinS : 0);
  const spanMaxS = $derived(zoomed ? windowMaxS : dayDurationS);
  const spanLen = $derived(Math.max(1, spanMaxS - spanMinS));

  const currentMs = $derived(dayStartUtcMs + Math.round(timeRelS) * 1000);
  const isSnapped = $derived(snappedTRelS !== null && Math.abs(timeRelS - snappedTRelS) <= 30);
  const bodyAzDeg = $derived(bodyState ? (bodyState.azimuth_rad * 180) / Math.PI : null);
  const bodyAltDeg = $derived(bodyState ? (bodyState.alt_refracted_rad * 180) / Math.PI : null);
  const snapPct = $derived(
    snappedTRelS !== null
      ? ((snappedTRelS - spanMinS) / spanLen) * 100
      : null
  );

  // Project pre-calculated "close to horizon" windows onto the active slider span.
  const visibleBands = $derived.by(() => {
    const out: Array<{ left: number; width: number; kind: 'rise' | 'set' | 'graze'; label: string }> = [];
    for (const w of horizonWindows) {
      const s = Math.max(spanMinS, w.start_t_rel_s);
      const e = Math.min(spanMaxS, w.end_t_rel_s);
      if (e <= s) continue;
      const left = ((s - spanMinS) / spanLen) * 100;
      const width = Math.max(1.0, ((e - s) / spanLen) * 100);
      const arrow = w.kind === 'rise' ? '↗' : w.kind === 'set' ? '↘' : '→';
      const label = `${arrow} ${formatPragueClock(dayStartUtcMs + w.start_t_rel_s * 1000)}–${formatPragueClock(dayStartUtcMs + w.end_t_rel_s * 1000)}`;
      out.push({ left, width, kind: w.kind, label });
    }
    return out;
  });

  const windowPills = $derived(
    horizonWindows.map((w) => {
      const arrow = w.kind === 'rise' ? '↗' : w.kind === 'set' ? '↘' : '→';
      return {
        kind: w.kind,
        peak: Math.round(w.peak_t_rel_s / 30) * 30,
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
</script>

<div
  class="time-scrubber"
  data-testid="time-scrubber"
  aria-label="Time Scrubber"
  bind:this={rootEl}
>
  <div class="scrubber-top">
    <div class="time-readout">
      <span class="mono local-main" data-testid="scrubber-local">{formatPragueTime(currentMs)}</span>
      <span class="mono utc" data-testid="scrubber-utc">{formatUtc(currentMs)}</span>
    </div>

    <div class="horizon-pills" data-testid="horizon-window-pills">
      {#each windowPills as wp, idx (idx)}
        <button
          type="button"
          class={['win-pill mono', wp.kind]}
          onclick={() => ontimechange(wp.peak)}
          title={`Jump to Moon ${wp.kind} horizon window`}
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
        class={['mode-btn', zoomed && 'active']}
        onclick={ontogglezoom}
        title="Toggle between full 24h day view and zoomed ±90 min alignment window"
      >
        {zoomed ? '24h View' : 'Zoom ±90m'}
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

  <div class="track-wrap">
    <!-- Pre-calculated "close to horizon" glow bands -->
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
      step={zoomed ? 30 : 60}
      value={Math.max(spanMinS, Math.min(spanMaxS, timeRelS))}
      oninput={(e) => ontimechange(parseFloat((e.currentTarget as HTMLInputElement).value))}
      aria-label="Scrub event time"
    />
  </div>

  <div class="track-labels mono">
    {#each hourTicks as t, i (i)}
      <span>{formatPragueClock(dayStartUtcMs + t * 1000)}</span>
    {/each}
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
    gap: 6px;
    z-index: 11;
  }

  .scrubber-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    font-size: 11px;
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
  }

  .utc {
    font-size: 10.5px;
    color: var(--text-secondary);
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
    border: 1px solid rgba(56, 189, 248, 0.42);
    background: rgba(56, 189, 248, 0.14);
    color: var(--text-lunar);
    cursor: pointer;
  }

  .win-pill.rise {
    border-color: rgba(254, 243, 199, 0.48);
    background: rgba(254, 243, 199, 0.14);
    color: var(--accent-moonlight);
  }

  .win-pill.set {
    border-color: rgba(56, 189, 248, 0.48);
    background: rgba(56, 189, 248, 0.15);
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
    background: linear-gradient(90deg, rgba(254, 243, 199, 0.3), rgba(254, 243, 199, 0.65), rgba(254, 243, 199, 0.25));
    box-shadow: 0 0 8px rgba(254, 243, 199, 0.55);
  }

  .horizon-band.set {
    background: linear-gradient(90deg, rgba(56, 189, 248, 0.28), rgba(56, 189, 248, 0.68), rgba(56, 189, 248, 0.28));
    box-shadow: 0 0 8px rgba(56, 189, 248, 0.55);
  }

  .horizon-band.graze {
    background: rgba(186, 230, 253, 0.45);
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
    color: var(--text-secondary);
  }

  @media (max-width: 820px) {
    .time-scrubber {
      left: calc(8px + var(--safe-left));
      right: calc(8px + var(--safe-right));
      bottom: calc(8px + var(--safe-bottom));
      padding: 7px 10px 6px;
      gap: 5px;
    }

    .scrubber-top {
      gap: 5px 6px;
      font-size: 10.5px;
    }

    .time-readout {
      gap: 6px;
      min-width: 0;
    }

    .local-main {
      font-size: 12px;
      white-space: nowrap;
    }

    .horizon-pills {
      gap: 4px;
    }

    .win-pill {
      padding: 3px 7px;
      min-height: 26px;
      font-size: 10px;
      display: inline-flex;
      align-items: center;
    }

    .body-readout {
      width: 100%;
      justify-content: space-between;
      gap: 5px;
      flex-wrap: wrap;
    }

    .pill {
      padding: 3px 7px;
      min-height: 26px;
      display: inline-flex;
      align-items: center;
      font-size: 10px;
    }

    .mode-btn,
    .snap-btn {
      padding: 3px 8px;
      min-height: 26px;
      font-size: 10.5px;
      display: inline-flex;
      align-items: center;
    }

    .track-wrap {
      height: 28px;
    }

    .track-bands {
      top: 8px;
      bottom: 8px;
    }

    #time-slider {
      height: 28px;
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
  }

  @media (max-width: 540px) {
    .utc {
      display: none;
    }
  }
</style>
