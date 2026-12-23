<script lang="ts">
  import type { CelestialBody, TopocentricState } from '../compute/types';

  interface Props {
    body: CelestialBody;
    dayStartUtcMs: number;
    timeRelS: number;
    windowMinS: number;
    windowMaxS: number;
    snappedTRelS: number | null;
    bodyState: TopocentricState | null;
    pipExpanded?: boolean;
    ontimechange: (nextTRelS: number) => void;
    onsnap: () => void;
  }

  let {
    body,
    dayStartUtcMs,
    timeRelS,
    windowMinS,
    windowMaxS,
    snappedTRelS,
    bodyState,
    pipExpanded = false,
    ontimechange,
    onsnap,
  }: Props = $props();

  function formatUtc(ms: number): string {
    const d = new Date(ms);
    const hh = String(d.getUTCHours()).padStart(2, '0');
    const mm = String(d.getUTCMinutes()).padStart(2, '0');
    const ss = String(d.getUTCSeconds()).padStart(2, '0');
    return `${hh}:${mm}:${ss} UTC`;
  }

  function formatLocal(ms: number): string {
    const d = new Date(ms);
    const hh = String(d.getHours()).padStart(2, '0');
    const mm = String(d.getMinutes()).padStart(2, '0');
    return `${hh}:${mm} local`;
  }

  const currentMs = $derived(dayStartUtcMs + Math.round(timeRelS) * 1000);
  const isSnapped = $derived(snappedTRelS !== null && Math.abs(timeRelS - snappedTRelS) <= 30);
  const bodyAzDeg = $derived(bodyState ? (bodyState.azimuth_rad * 180) / Math.PI : null);
  const bodyAltDeg = $derived(bodyState ? (bodyState.alt_refracted_rad * 180) / Math.PI : null);
  const snapPct = $derived(
    snappedTRelS !== null && windowMaxS > windowMinS
      ? ((snappedTRelS - windowMinS) / (windowMaxS - windowMinS)) * 100
      : null
  );
</script>

<div
  class={['time-scrubber', pipExpanded && 'pip-expanded']}
  data-testid="time-scrubber"
  aria-label="Time Scrubber"
>
  <div class="scrubber-top">
    <div class="time-readout">
      <span class="mono utc" data-testid="scrubber-utc">{formatUtc(currentMs)}</span>
      <span class="mono local">{formatLocal(currentMs)}</span>
    </div>
    <div class="body-readout mono">
      {#if bodyAzDeg !== null && bodyAltDeg !== null}
        <span class={['pill', body === 'moon' ? 'moon' : 'sun']}>
          {body === 'moon' ? 'Moon' : 'Sun'} Az {bodyAzDeg.toFixed(1)}° · Alt {bodyAltDeg.toFixed(2)}°
        </span>
      {/if}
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
    {#if snapPct !== null && snapPct >= 0 && snapPct <= 100}
      <div class="snap-marker" style={`left: ${snapPct.toFixed(2)}%`} title="Optimal alignment t*"></div>
    {/if}
    <input
      id="time-slider"
      type="range"
      min={windowMinS}
      max={windowMaxS}
      step={30}
      value={timeRelS}
      oninput={(e) => ontimechange(parseFloat((e.currentTarget as HTMLInputElement).value))}
      aria-label="Scrub event time"
    />
  </div>
  <div class="track-labels mono">
    <span>{formatUtc(dayStartUtcMs + windowMinS * 1000).slice(0, 5)}</span>
    <span>Horizon Window Scrub</span>
    <span>{formatUtc(dayStartUtcMs + windowMaxS * 1000).slice(0, 5)}</span>
  </div>
</div>

<style>
  .time-scrubber {
    position: absolute;
    left: 12px;
    right: 332px;
    bottom: 14px;
    padding: 8px 12px 7px;
    border-radius: 10px;
    background: var(--bg-panel);
    border: 1px solid var(--border-lunar);
    backdrop-filter: blur(12px);
    box-shadow: 0 12px 30px rgba(0, 0, 0, 0.5);
    display: flex;
    flex-direction: column;
    gap: 5px;
    z-index: 9;
    min-width: 240px;
    transition: right 180ms ease;
  }

  .time-scrubber.pip-expanded {
    right: 466px;
  }

  .scrubber-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 11px;
  }

  .time-readout {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .utc {
    font-size: 12px;
    font-weight: 600;
    color: var(--accent-moonlight);
  }

  .local {
    color: var(--text-secondary);
  }

  .body-readout {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .pill {
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 11px;
    border: 1px solid var(--border-subtle);
  }

  .pill.moon {
    background: rgba(186, 230, 253, 0.12);
    border-color: rgba(186, 230, 253, 0.35);
    color: var(--text-lunar);
  }

  .pill.sun {
    background: rgba(254, 243, 199, 0.12);
    border-color: rgba(254, 243, 199, 0.38);
    color: var(--accent-moonlight);
  }

  .snap-btn {
    border: 1px solid var(--border-lunar);
    background: rgba(56, 189, 248, 0.14);
    color: var(--text-lunar);
    border-radius: 5px;
    padding: 2px 7px;
    font-size: 11px;
    cursor: pointer;
  }

  .snap-btn.snapped {
    background: rgba(254, 243, 199, 0.16);
    border-color: rgba(254, 243, 199, 0.45);
    color: var(--accent-moonlight);
  }

  .track-wrap {
    position: relative;
    display: flex;
    align-items: center;
  }

  .snap-marker {
    position: absolute;
    top: -1px;
    bottom: -1px;
    width: 2px;
    background: var(--accent-moonlight);
    box-shadow: 0 0 6px var(--accent-moonlight);
    pointer-events: none;
    z-index: 2;
  }

  #time-slider {
    width: 100%;
    accent-color: var(--accent-cyan);
    cursor: pointer;
    margin: 0;
  }

  .track-labels {
    display: flex;
    justify-content: space-between;
    font-size: 10px;
    color: var(--text-secondary);
  }

  @media (max-width: 980px) {
    .time-scrubber {
      right: 12px;
      bottom: 230px;
    }
  }
</style>
