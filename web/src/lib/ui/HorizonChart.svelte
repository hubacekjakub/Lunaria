<script lang="ts">
  import type { HorizonProfile, TopocentricState } from '../compute/types';

  interface Props {
    profile: HorizonProfile | null;
    bodyState: TopocentricState | null;
    targetAzDeg: number | null;
    loading?: boolean;
  }

  let { profile, bodyState, targetAzDeg, loading = false }: Props = $props();

  const W = 260;
  const H = 82;
  const PAD_BOTTOM = 16;
  const BASE_Y = H - PAD_BOTTOM;

  function altToY(deg: number): number {
    // Clamp displayed horizon band nicely to [-2° .. +22°].
    const clamped = Math.max(-2, Math.min(22, deg));
    return BASE_Y - ((clamped + 2) / 24) * (BASE_Y - 8);
  }

  const ridgePath = $derived.by(() => {
    if (!profile || profile.elevations_rad.length === 0) {
      return `M0 ${BASE_Y} L${W} ${BASE_Y} Z`;
    }
    const n = profile.elevations_rad.length;
    let d = `M0 ${BASE_Y}`;
    for (let i = 0; i < n; i++) {
      const x = (i / (n - 1)) * W;
      const deg = (profile.elevations_rad[i] * 180) / Math.PI;
      d += ` L${x.toFixed(1)} ${altToY(deg).toFixed(1)}`;
    }
    d += ` L${W} ${BASE_Y} Z`;
    return d;
  });

  const targetX = $derived(
    targetAzDeg !== null ? (((targetAzDeg % 360) + 360) % 360) * (W / 360) : null
  );
  const bodyX = $derived(
    bodyState ? ((((bodyState.azimuth_rad * 180) / Math.PI) % 360 + 360) % 360) * (W / 360) : null
  );
  const bodyY = $derived(
    bodyState ? altToY((bodyState.alt_refracted_rad * 180) / Math.PI) : null
  );
  const zeroY = $derived(altToY(0));
  const fiveY = $derived(altToY(5));
</script>

<div class="horizon-panel">
  <div class="label-row">
    <span class="label">360° Horizon Profile</span>
    <span class="mono muted">
      {#if loading}
        <span class="h-spin" aria-hidden="true"></span>Computing…
      {:else if profile}
        {profile.bins} rays
      {:else}
        Click map
      {/if}
    </span>
  </div>
  <svg viewBox={`0 0 ${W} ${H}`} class="horizon-svg" aria-label="360 degree horizon profile">
    <!-- 0° and 5° reference lines -->
    <line x1="0" y1={zeroY} x2={W} y2={zeroY} stroke="rgba(148,163,184,0.28)" stroke-width="0.9" />
    <line
      x1="0"
      y1={fiveY}
      x2={W}
      y2={fiveY}
      stroke="rgba(147,197,253,0.18)"
      stroke-dasharray="3 3"
      stroke-width="0.9"
    />
    <!-- Terrain + canopy ridge -->
    <path
      d={ridgePath}
      fill="rgba(56, 189, 248, 0.16)"
      stroke="rgba(186, 230, 253, 0.82)"
      stroke-width="1.2"
    />
    <!-- Camera->Target azimuth line -->
    {#if targetX !== null}
      <line
        x1={targetX}
        y1="4"
        x2={targetX}
        y2={BASE_Y}
        stroke="rgba(56, 189, 248, 0.72)"
        stroke-dasharray="2 2"
        stroke-width="1.1"
      />
    {/if}
    <!-- Moon dot at current scrubbed time -->
    {#if bodyX !== null && bodyY !== null}
      <circle
        cx={bodyX}
        cy={bodyY}
        r="4"
        fill="#fef3c7"
        stroke="#050811"
        stroke-width="1.2"
      />
    {/if}
    <!-- Compass ticks -->
    <text x="2" y={H - 3} fill="#94a3b8" font-size="9">0°N</text>
    <text x="58" y={H - 3} fill="#94a3b8" font-size="9">90°E</text>
    <text x="118" y={H - 3} fill="#94a3b8" font-size="9">180°S</text>
    <text x="178" y={H - 3} fill="#94a3b8" font-size="9">270°W</text>
    <text x="233" y={H - 3} fill="#94a3b8" font-size="9">360°</text>
  </svg>
</div>

<style>
  .horizon-panel {
    padding: 10px;
    border-radius: 8px;
    background: rgba(5, 8, 17, 0.72);
    border: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    gap: 5px;
    flex-shrink: 0;
    overflow: hidden;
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

  .muted {
    font-size: 11px;
    color: var(--text-secondary);
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .h-spin {
    display: inline-block;
    width: 8px;
    height: 8px;
    border-radius: 999px;
    border: 1.5px solid rgba(186, 230, 253, 0.25);
    border-top-color: var(--accent-cyan);
    animation: h-spin 0.7s linear infinite;
  }

  @keyframes h-spin {
    to {
      transform: rotate(360deg);
    }
  }

  .horizon-svg {
    width: 100%;
    height: auto;
    display: block;
  }
</style>
