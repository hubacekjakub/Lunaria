<script lang="ts">
  interface Props {
    /** Synodic phase fraction in `[0, 1)`: 0 = New, 0.25 = First Quarter, 0.5 = Full, 0.75 = Last Quarter. */
    phaseFraction: number;
    size?: number;
    majorPhase?: string | null;
  }

  let { phaseFraction, size = 16, majorPhase = null }: Props = $props();

  const p = $derived(((phaseFraction % 1) + 1) % 1);
  const r = 8;
  const cx = 12;
  const cy = 12;

  // Build exact SVG path of the illuminated lunar hemisphere using two semicircle/ellipse arcs.
  const litPath = $derived.by(() => {
    if (p < 0.015 || p > 0.985) return '';
    if (Math.abs(p - 0.5) < 0.015) {
      return `M ${cx} ${cy - r} A ${r} ${r} 0 1 1 ${cx} ${cy + r} A ${r} ${r} 0 1 1 ${cx} ${cy - r} Z`;
    }
    const rx = Math.abs(Math.cos(p * Math.PI * 2)) * r;
    const isWaxing = p < 0.5;
    const isGibbous = p > 0.25 && p < 0.75;
    const outerSweep = isWaxing ? 1 : 0;
    const innerSweep = isWaxing ? (isGibbous ? 1 : 0) : isGibbous ? 0 : 1;
    return `M ${cx} ${cy - r} A ${r} ${r} 0 0 ${outerSweep} ${cx} ${cy + r} A ${rx.toFixed(3)} ${r} 0 0 ${innerSweep} ${cx} ${cy - r} Z`;
  });
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  class="moon-icon"
  aria-hidden="true"
>
  {#if majorPhase === 'full'}
    <circle cx={cx} cy={cy} r={r + 2.4} fill="none" stroke="rgba(254, 243, 199, 0.7)" stroke-width="1.3" />
  {:else if majorPhase === 'new'}
    <circle
      cx={cx}
      cy={cy}
      r={r + 2.0}
      fill="none"
      stroke="rgba(148, 163, 184, 0.55)"
      stroke-width="1"
      stroke-dasharray="2 2"
    />
  {/if}
  <circle cx={cx} cy={cy} r={r} fill="#0f172a" stroke="rgba(148, 163, 184, 0.42)" stroke-width="1" />
  {#if litPath}
    <path d={litPath} fill="#fef3c7" />
  {/if}
</svg>

<style>
  .moon-icon {
    display: inline-block;
    flex-shrink: 0;
    vertical-align: middle;
  }
</style>
