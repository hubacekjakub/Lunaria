<script lang="ts">
  // Phase 0 shell: Moonlight Tactical Console layout with separate canvas hosts
  // for MapLibre GL JS (WebGL 2) and Three.js r188 WebGPURenderer (Camera PiP).

  type LocalityOption = { slug: string; name: string; landmark: string; elevM: number };

  const localities: LocalityOption[] = [
    { slug: 'palava', name: 'Pálava', landmark: 'Hrad Děvičky', elevM: 428 },
    { slug: 'prague', name: 'Prague', landmark: 'Vyšehrad Basilica', elevM: 225 },
    { slug: 'trosky', name: 'Trosky', landmark: 'Hrad Trosky', elevM: 488 },
    { slug: 'landstejn', name: 'Landštejn', landmark: 'Hrad Landštejn', elevM: 615 },
  ];

  let selectedSlug = $state('palava');
  let body = $state<'moon' | 'sun'>('moon');
  let dateStr = $state('2026-12-23');
  let altMaxDeg = $state(5.0);
  let trailsOnly = $state(false);
  let focalMm = $state(300);
  let pipExpanded = $state(false);
  let menuOpen = $state(true);

  const activeLocality = $derived(
    localities.find((l) => l.slug === selectedSlug) ?? localities[0]
  );

  const vFovDeg = $derived((2 * Math.atan(24 / (2 * focalMm)) * 180) / Math.PI);
</script>

<div class="shell">
  <!-- Main full-bleed Map View canvas host (WebGL 2 / MapLibre GL JS 6.23 in Phase 2) -->
  <section class="map-stage" aria-label="Map View">
    <div class="canvas-host" data-canvas="maplibre-webgl2">
      <div class="grid-backdrop"></div>
      <div class="stage-status">
        <span class="brand">LUNARIA</span>
        <span class="sep">·</span>
        <span>{activeLocality.name} / {activeLocality.landmark}</span>
        <span class="badge">Phase 0 Shell</span>
      </div>
      <div class="center-callout">
        <div class="callout-title">Map Canvas Host (WebGL 2 · MapLibre 6.23.0)</div>
        <div class="callout-sub">
          Contoured moonlight iso-zone renders here in Phase 2 ({body === 'moon' ? 'Moon' : 'Sun'} 0.0°–{altMaxDeg.toFixed(1)}°)
        </div>
      </div>
    </div>

    <!-- Bottom-left legend & required ČÚZK CC BY 4.0 attribution -->
    <div class="map-footer">
      <div class="legend">
        <span><i style="background: var(--accent-cyan)"></i>50% Viable</span>
        <span><i style="background: var(--accent-silver)"></i>70% Strong</span>
        <span><i style="background: var(--accent-moonlight)"></i>90% Prime</span>
      </div>
      <div class="attribution">© ČÚZK (CC BY 4.0) · DMR 4G, DMP OK, ZABAGED®</div>
    </div>

    <!-- Dedicated Unreal-style Camera PiP docked at bottom-right of map stage -->
    <aside class={['camera-pip', pipExpanded && 'expanded']} aria-label="3D Telephoto Camera Viewfinder">
      <div class="pip-header">
        <span class="mono pip-title">CAM_01 · {focalMm} mm · vFOV {vFovDeg.toFixed(2)}°</span>
        <button
          type="button"
          class="pip-btn"
          onclick={() => (pipExpanded = !pipExpanded)}
        >
          {pipExpanded ? 'Shrink' : 'Expand'}
        </button>
      </div>
      <div class="pip-canvas-host" data-canvas="three-webgpu">
        <div class="reticle-corners"></div>
        <div class="pip-placeholder">
          <div class="pip-phase">Camera PiP Host (WebGPU · Three.js 0.188.0)</div>
          <div class="mono pip-meta">{activeLocality.landmark} · {activeLocality.elevM} m</div>
        </div>
      </div>
    </aside>

    {#if !menuOpen}
      <button type="button" class="menu-reopen" onclick={() => (menuOpen = true)}>
        Menu
      </button>
    {/if}
  </section>

  <!-- Fixed right-hand Moonlight Tactical Console menu (includes embedded 360° horizon profile) -->
  {#if menuOpen}
    <aside class="control-rail" aria-label="Shot Planner Controls">
      <header class="rail-header">
        <div>
          <div class="rail-brand">LUNARIA</div>
          <div class="rail-sub">Moonlight Console</div>
        </div>
        <button type="button" class="ghost-btn" onclick={() => (menuOpen = false)} title="Collapse menu">
          Hide
        </button>
      </header>

      <div class="rail-section">
        <label class="label" for="locality-select">Locality</label>
        <select id="locality-select" class="input" bind:value={selectedSlug}>
          {#each localities as loc (loc.slug)}
            <option value={loc.slug}>{loc.name} — {loc.landmark}</option>
          {/each}
        </select>
      </div>

      <div class="rail-section">
        <div class="label">Target Landmark</div>
        <div class="landmark-card">
          <span>{activeLocality.landmark}</span>
          <span class="mono lunar">{activeLocality.elevM} m</span>
        </div>
      </div>

      <div class="rail-section">
        <div class="label">Celestial Body &amp; Date</div>
        <div class="seg-row">
          <button
            type="button"
            class={['seg-btn', body === 'moon' && 'active']}
            onclick={() => (body = 'moon')}
          >
            Moon
          </button>
          <button
            type="button"
            class={['seg-btn', body === 'sun' && 'active']}
            onclick={() => (body = 'sun')}
          >
            Sun
          </button>
        </div>
        <input type="date" class="input mono" bind:value={dateStr} />
      </div>

      <div class="rail-section">
        <div class="label-row">
          <label class="label" for="alt-band">Horizon Alt Band</label>
          <span class="mono lunar">0.0°–{altMaxDeg.toFixed(1)}°</span>
        </div>
        <input
          id="alt-band"
          type="range"
          min="2"
          max="10"
          step="0.5"
          bind:value={altMaxDeg}
        />
        <label class="toggle-row">
          <input type="checkbox" bind:checked={trailsOnly} />
          <span>Trails &amp; roads only (ZABAGED®)</span>
        </label>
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
          bind:value={focalMm}
        />
      </div>

      <!-- Embedded 360° Horizon Profile inside the right menu -->
      <div class="rail-section horizon-panel">
        <div class="label-row">
          <span class="label">360° Horizon Profile</span>
          <span class="mono muted">Phase 1–2</span>
        </div>
        <svg viewBox="0 0 260 76" class="horizon-svg" aria-label="360 degree horizon profile placeholder">
          <line x1="0" y1="62" x2="260" y2="62" stroke="rgba(148,163,184,0.22)" />
          <line x1="0" y1="36" x2="260" y2="36" stroke="rgba(147,197,253,0.14)" stroke-dasharray="3 3" />
          <path
            d="M0 62 L0 52 L28 48 L56 34 L82 46 L112 54 L144 42 L176 38 L208 50 L236 46 L260 52 L260 62 Z"
            fill="rgba(56, 189, 248, 0.14)"
            stroke="rgba(186, 230, 253, 0.72)"
            stroke-width="1.25"
          />
          <circle cx="56" cy="30" r="3.5" fill={body === 'moon' ? '#fef3c7' : '#fde047'} />
          <text x="2" y="73" fill="#94a3b8" font-size="9">0°N</text>
          <text x="60" y="73" fill="#94a3b8" font-size="9">90°E</text>
          <text x="120" y="73" fill="#94a3b8" font-size="9">180°S</text>
          <text x="180" y="73" fill="#94a3b8" font-size="9">270°W</text>
          <text x="234" y="73" fill="#94a3b8" font-size="9">360°</text>
        </svg>
      </div>

      <div class="rail-section spots-panel">
        <div class="label">Ranked Spots</div>
        <div class="muted-note">Computed automatically once locality packs load in Phase 2.</div>
      </div>
    </aside>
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

  .canvas-host {
    position: relative;
    width: 100%;
    height: 100%;
    background: radial-gradient(circle at 38% 54%, #101d36 0%, #080e1c 52%, #050811 100%);
  }

  .grid-backdrop {
    position: absolute;
    inset: 0;
    background-image:
      linear-gradient(rgba(148, 163, 184, 0.06) 1px, transparent 1px),
      linear-gradient(90deg, rgba(148, 163, 184, 0.06) 1px, transparent 1px);
    background-size: 48px 48px;
    pointer-events: none;
  }

  .stage-status {
    position: absolute;
    top: 12px;
    left: 12px;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 12px;
    border-radius: 8px;
    background: var(--bg-panel);
    border: 1px solid var(--border-lunar);
    backdrop-filter: blur(10px);
    font-size: 12px;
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

  .center-callout {
    position: absolute;
    top: 44%;
    left: 50%;
    transform: translate(-50%, -50%);
    text-align: center;
    padding: 14px 20px;
    border-radius: 10px;
    background: rgba(9, 14, 26, 0.72);
    border: 1px dashed var(--border-lunar);
    max-width: 90%;
  }

  .callout-title {
    font-size: 13px;
    font-weight: 600;
    color: var(--text-lunar);
  }

  .callout-sub {
    margin-top: 4px;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .map-footer {
    position: absolute;
    bottom: 12px;
    left: 12px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 11px;
    color: var(--text-secondary);
  }

  .legend {
    display: flex;
    gap: 10px;
    padding: 5px 10px;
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
    background: rgba(5, 8, 17, 0.78);
    border: 1px solid var(--border-subtle);
    width: fit-content;
  }

  /* Unreal-style Camera PiP docked at bottom-right of map viewport */
  .camera-pip {
    position: absolute;
    right: 14px;
    bottom: 14px;
    width: 300px;
    height: 208px;
    border-radius: 10px;
    overflow: hidden;
    background: rgba(6, 10, 20, 0.94);
    border: 1px solid var(--border-lunar);
    box-shadow: 0 18px 40px rgba(0, 0, 0, 0.65), 0 0 24px rgba(56, 189, 248, 0.12);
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
    border: 1px solid rgba(186, 230, 253, 0.25);
    pointer-events: none;
  }

  .pip-placeholder {
    text-align: center;
    padding: 8px;
  }

  .pip-phase {
    font-size: 12px;
    color: var(--text-primary);
  }

  .pip-meta {
    margin-top: 3px;
    font-size: 11px;
    color: var(--accent-moonlight);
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
  }

  /* Fixed right-hand control menu rail */
  .control-rail {
    width: 300px;
    flex-shrink: 0;
    height: 100%;
    background: var(--bg-panel);
    border-left: 1px solid var(--border-lunar);
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    overflow-y: auto;
  }

  .rail-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-bottom: 10px;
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
    gap: 6px;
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
    padding: 7px 9px;
    border-radius: 7px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    font-size: 12px;
  }

  .landmark-card {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 10px;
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
    padding: 6px;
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

  .horizon-panel {
    padding: 10px;
    border-radius: 8px;
    background: rgba(5, 8, 17, 0.65);
    border: 1px solid var(--border-subtle);
  }

  .horizon-svg {
    width: 100%;
    height: auto;
    display: block;
  }

  .spots-panel {
    padding-top: 8px;
    border-top: 1px solid var(--border-subtle);
  }

  .muted-note {
    font-size: 12px;
    color: var(--text-secondary);
    line-height: 1.45;
  }

  @media (max-width: 820px) {
    .control-rail {
      position: absolute;
      right: 0;
      top: 0;
      z-index: 20;
      width: min(300px, 88vw);
    }

    .camera-pip {
      width: 240px;
      height: 168px;
    }
  }
</style>
