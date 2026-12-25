<script lang="ts">
  import type {
    DayAlignmentSummary,
    DayEphemerisSummary,
    InverseParams,
    MonthCalendarSweep,
  } from '../compute/types';
  import {
    czechDayBoundsUtc,
    daysInMonth,
    formatDateStr,
    formatMonthYear,
    formatPragueDateShort,
    formatPragueTime,
    mondayWeekdayIndex,
    parseDateStr,
    shiftDateStr,
    shiftYearMonth,
    todayCzechDateStr,
    utcMsToCzechDateStr,
  } from '../time/czech-time';
  import MoonPhaseIcon from './MoonPhaseIcon.svelte';

  interface Props {
    open: boolean;
    ready: boolean;
    dateStr: string;
    cacheKey: string;
    dayEphemeris: DayEphemerisSummary | null;
    targetName: string;
    altMinDeg: number;
    altMaxDeg: number;
    obsLatDeg: number;
    obsLonDeg: number;
    obsElevOrthoM: number;
    inverseParams: InverseParams | null;
    getMonthEphemeris: (
      dayStarts: number[],
      dayDurations: number[],
      lat: number,
      lon: number,
      elev: number,
      altMin: number,
      altMax: number
    ) => Promise<DayEphemerisSummary[]>;
    scoreDaysAlignment: (
      params: InverseParams,
      dayNums: number[],
      dayStarts: number[],
      dayDurations: number[],
      lat: number,
      lon: number,
      elev: number,
      altMin: number,
      altMax: number
    ) => Promise<DayAlignmentSummary[]>;
    getMonthCalendarSweep?: (
      params: InverseParams | null,
      dayStarts: number[],
      dayDurations: number[],
      lat: number,
      lon: number,
      elev: number,
      altMin: number,
      altMax: number
    ) => Promise<MonthCalendarSweep>;
    findNextFullMoonUtcMs: (fromUtcMs: number) => number;
    ontoggle: (open: boolean) => void;
    ondatechange: (nextDateStr: string) => void;
  }

  let {
    open,
    ready,
    dateStr,
    cacheKey,
    dayEphemeris,
    targetName,
    altMinDeg,
    altMaxDeg,
    obsLatDeg,
    obsLonDeg,
    obsElevOrthoM,
    inverseParams,
    getMonthEphemeris,
    scoreDaysAlignment,
    getMonthCalendarSweep,
    findNextFullMoonUtcMs,
    ontoggle,
    ondatechange,
  }: Props = $props();

  const todayStr = todayCzechDateStr();
  let viewYear = $state(parseDateStr(todayStr)?.year ?? 2026);
  let viewMonth = $state(parseDateStr(todayStr)?.month ?? 12);
  let hoveredDay = $state<number | null>(null);

  let monthEphemeris = $state<DayEphemerisSummary[]>([]);
  let monthAlignments = $state<Record<number, DayAlignmentSummary>>({});
  let loadingEphem = $state(false);
  let sweeping = $state(false);
  let sweepProgress = $state(0);

  // Cache results per (locality/landmark/month/band/trails) so revisiting months is instant.
  const ephemCache = new Map<string, DayEphemerisSummary[]>();
  const alignCache = new Map<string, Record<number, DayAlignmentSummary>>();
  let sweepGen = 0;
  let kickTimer: ReturnType<typeof setTimeout> | null = null;

  // Keep calendar view synced when selected date changes externally (e.g., URL param or Full Moon jump).
  let lastSyncedDate = '';
  $effect(() => {
    if (dateStr !== lastSyncedDate) {
      lastSyncedDate = dateStr;
      const p = parseDateStr(dateStr);
      if (p) {
        viewYear = p.year;
        viewMonth = p.month;
      }
    }
  });

  function phaseLabel(frac: number, major?: string | null): string {
    if (major === 'new') return 'New Moon';
    if (major === 'first_quarter') return 'First Quarter';
    if (major === 'full') return 'Full Moon';
    if (major === 'last_quarter') return 'Last Quarter';
    const p = ((frac % 1) + 1) % 1;
    if (p < 0.04 || p > 0.96) return 'New Moon';
    if (p < 0.22) return 'Waxing Crescent';
    if (p < 0.28) return 'First Quarter';
    if (p < 0.46) return 'Waxing Gibbous';
    if (p < 0.54) return 'Full Moon';
    if (p < 0.72) return 'Waning Gibbous';
    if (p < 0.78) return 'Last Quarter';
    return 'Waning Crescent';
  }

  function alignmentTier(score: number | undefined): 'prime' | 'strong' | 'viable' | 'none' {
    if (score === undefined || score < 0.5) return 'none';
    if (score >= 0.85) return 'prime';
    if (score >= 0.68) return 'strong';
    return 'viable';
  }

  function runMonthSweep(): void {
    const gen = ++sweepGen;
    if (kickTimer) {
      clearTimeout(kickTimer);
      kickTimer = null;
    }

    // Immediate exit when hidden or not ready: open/hide stays instantaneous (< 16 ms).
    if (!open || !ready) {
      loadingEphem = false;
      sweeping = false;
      return;
    }

    const totalDays = daysInMonth(viewYear, viewMonth);
    const ephemKey = `${obsLatDeg.toFixed(3)},${obsLonDeg.toFixed(3)}|${altMinDeg}|${altMaxDeg}|${viewYear}-${viewMonth}`;
    const cachedEphem = ephemCache.get(ephemKey);
    const fullKey = `${cacheKey}|${viewYear}-${viewMonth}`;
    const cachedAlign = alignCache.get(fullKey);

    if (cachedEphem) {
      monthEphemeris = cachedEphem;
      loadingEphem = false;
    }
    if (cachedAlign) {
      monthAlignments = cachedAlign;
      sweeping = false;
      sweepProgress = totalDays;
    }
    if (cachedEphem && (!inverseParams || cachedAlign)) {
      return;
    }

    const starts: number[] = [];
    const durations: number[] = [];
    for (let d = 1; d <= totalDays; d++) {
      const b = czechDayBoundsUtc(viewYear, viewMonth, d);
      starts.push(b.startUtcMs);
      durations.push(b.durationS);
    }

    const paramsSnapshot = inverseParams ? { ...inverseParams, stride: 3 } : null;
    if (!cachedEphem) loadingEphem = true;
    if (paramsSnapshot && !cachedAlign) {
      monthAlignments = {};
      sweeping = true;
      sweepProgress = 0;
    }

    // Yield one task so the drawer shell paints instantaneously before dispatching worker calls.
    kickTimer = setTimeout(() => {
      kickTimer = null;
      void (async () => {
        if (gen !== sweepGen || !open) return;

        // Fast single-window combined sweep (both Moon phases + optional alignment scores in one pass).
        if (getMonthCalendarSweep) {
          try {
            const needAlign = Boolean(paramsSnapshot && !cachedAlign);
            const res = await getMonthCalendarSweep(
              needAlign ? paramsSnapshot : null,
              starts,
              durations,
              obsLatDeg,
              obsLonDeg,
              obsElevOrthoM,
              altMinDeg,
              altMaxDeg
            );
            if (gen !== sweepGen || !open) return;
            ephemCache.set(ephemKey, res.ephemeris);
            monthEphemeris = res.ephemeris;
            if (needAlign) {
              const accum: Record<number, DayAlignmentSummary> = {};
              for (const item of res.alignments) {
                accum[item.day] = item;
              }
              alignCache.set(fullKey, accum);
              monthAlignments = accum;
              sweepProgress = totalDays;
            }
          } finally {
            if (gen === sweepGen) {
              loadingEphem = false;
              sweeping = false;
            }
          }
          return;
        }

        // Fallback Stage 1: Off-thread Moon phases & rise/set times.
        if (!cachedEphem) {
          try {
            const ephem = await getMonthEphemeris(
              starts,
              durations,
              obsLatDeg,
              obsLonDeg,
              obsElevOrthoM,
              altMinDeg,
              altMaxDeg
            );
            if (gen !== sweepGen || !open) return;
            ephemCache.set(ephemKey, ephem);
            monthEphemeris = ephem;
          } finally {
            if (gen === sweepGen) loadingEphem = false;
          }
        }

        if (!paramsSnapshot || cachedAlign || gen !== sweepGen || !open) {
          if (gen === sweepGen) sweeping = false;
          return;
        }

        // Stage 2: Chunked off-thread terrain-aware alignment sweep (3 days per message).
        const accum: Record<number, DayAlignmentSummary> = {};
        const CHUNK = 3;
        for (let cursor = 0; cursor < totalDays; cursor += CHUNK) {
          if (gen !== sweepGen || !open) return;
          const end = Math.min(totalDays, cursor + CHUNK);
          const dayNums: number[] = [];
          const cStarts: number[] = [];
          const cDurs: number[] = [];
          for (let i = cursor; i < end; i++) {
            dayNums.push(i + 1);
            cStarts.push(starts[i]);
            cDurs.push(durations[i]);
          }
          const res = await scoreDaysAlignment(
            paramsSnapshot,
            dayNums,
            cStarts,
            cDurs,
            obsLatDeg,
            obsLonDeg,
            obsElevOrthoM,
            altMinDeg,
            altMaxDeg
          );
          if (gen !== sweepGen || !open) return;
          for (const item of res) {
            accum[item.day] = item;
          }
          monthAlignments = { ...accum };
          sweepProgress = end;
          // Yield to keep click/hide events maximally responsive between chunks.
          await new Promise<void>((r) => setTimeout(r, 0));
        }

        if (gen === sweepGen && open) {
          alignCache.set(fullKey, accum);
          sweeping = false;
        }
      })();
    }, 0);
  }

  $effect(() => {
    void ready;
    void open;
    void viewYear;
    void viewMonth;
    void cacheKey;
    void inverseParams;
    runMonthSweep();
    return () => {
      if (kickTimer) {
        clearTimeout(kickTimer);
        kickTimer = null;
      }
    };
  });

  const leadBlanks = $derived(mondayWeekdayIndex(viewYear, viewMonth, 1));
  const totalDaysInView = $derived(daysInMonth(viewYear, viewMonth));

  const dayCells = $derived.by(() => {
    const out: Array<{
      day: number;
      ds: string;
      ephem: DayEphemerisSummary | undefined;
      tier: 'prime' | 'strong' | 'viable' | 'none';
      isSelected: boolean;
      isToday: boolean;
    }> = [];
    for (let i = 0; i < totalDaysInView; i++) {
      const day = i + 1;
      const ds = formatDateStr(viewYear, viewMonth, day);
      out.push({
        day,
        ds,
        ephem: monthEphemeris[i],
        tier: alignmentTier(monthAlignments[day]?.best_score),
        isSelected: ds === dateStr,
        isToday: ds === todayStr,
      });
    }
    return out;
  });

  const selectedParsed = $derived(parseDateStr(dateStr));
  const activeDayNumber = $derived(
    hoveredDay ??
      (selectedParsed && selectedParsed.year === viewYear && selectedParsed.month === viewMonth
        ? selectedParsed.day
        : 1)
  );
  const activeDayEphem = $derived(monthEphemeris.find((e) => e.day === activeDayNumber) ?? null);
  const activeDayAlign = $derived(monthAlignments[activeDayNumber] ?? null);

  const bestDayInMonth = $derived.by(() => {
    let best: DayAlignmentSummary | null = null;
    for (const v of Object.values(monthAlignments)) {
      if (v.best_score >= 0.5 && (!best || v.best_score > best.best_score)) {
        best = v;
      }
    }
    return best;
  });

  function jumpMonth(delta: number): void {
    const next = shiftYearMonth(viewYear, viewMonth, delta);
    viewYear = next.year;
    viewMonth = next.month;
    hoveredDay = null;
  }

  function jumpToday(): void {
    const t = todayCzechDateStr();
    const p = parseDateStr(t);
    if (p) {
      viewYear = p.year;
      viewMonth = p.month;
    }
    ondatechange(t);
  }

  function jumpNextFullMoon(): void {
    if (!ready) return;
    const p = parseDateStr(dateStr);
    const baseMs = p ? czechDayBoundsUtc(p.year, p.month, p.day).startUtcMs + 12 * 3600 * 1000 : Date.now();
    const nextMs = findNextFullMoonUtcMs(baseMs);
    const nextDate = utcMsToCzechDateStr(nextMs);
    const np = parseDateStr(nextDate);
    if (np) {
      viewYear = np.year;
      viewMonth = np.month;
    }
    ondatechange(nextDate);
  }

  function jumpBestDay(): void {
    if (!bestDayInMonth) return;
    ondatechange(formatDateStr(viewYear, viewMonth, bestDayInMonth.day));
  }

  function selectDay(day: number): void {
    ondatechange(formatDateStr(viewYear, viewMonth, day));
  }
</script>

{#if !open}
  <button
    type="button"
    class="calendar-pill"
    data-testid="calendar-toggle"
    onclick={() => ontoggle(true)}
    title="Open Date & Moon Phase Calendar"
  >
    <MoonPhaseIcon
      phaseFraction={dayEphemeris?.moon_phase.phase_fraction ?? 0.5}
      size={17}
      majorPhase={dayEphemeris?.major_phase ?? null}
    />
    <span class="pill-date mono">{formatPragueDateShort(dateStr)}</span>
    {#if dayEphemeris}
      <span class="pill-illum mono">{Math.round(dayEphemeris.moon_phase.illumination * 100)}%</span>
    {/if}
    <span class="pill-chev" aria-hidden="true">▾</span>
  </button>
{:else}
  <aside class="calendar-drawer" data-testid="calendar-drawer" aria-label="Date and Moon Phase Calendar">
    <header class="drawer-header">
      <div class="drawer-title-group">
        <span class="drawer-title">LUNAR CALENDAR</span>
        <span class="drawer-sub">{targetName || 'Select landmark'} · Europe/Prague</span>
      </div>
      <button
        type="button"
        class="ghost-btn"
        onclick={() => ontoggle(false)}
        title="Collapse calendar"
      >
        Hide
      </button>
    </header>

    <div class="selected-bar">
      <button type="button" class="icon-btn" onclick={() => ondatechange(shiftDateStr(dateStr, -1))} title="Previous day">‹</button>
      <div class="selected-mid">
        <MoonPhaseIcon
          phaseFraction={dayEphemeris?.moon_phase.phase_fraction ?? 0.5}
          size={18}
          majorPhase={dayEphemeris?.major_phase ?? null}
        />
        <span class="mono">{formatPragueDateShort(dateStr)}</span>
      </div>
      <button type="button" class="icon-btn" onclick={() => ondatechange(shiftDateStr(dateStr, 1))} title="Next day">›</button>
    </div>

    <div class="quick-row">
      <button type="button" class="q-btn" onclick={jumpToday}>Today</button>
      <button type="button" class="q-btn moon" onclick={jumpNextFullMoon}>Full Moon</button>
      <button
        type="button"
        class="q-btn gold"
        onclick={jumpBestDay}
        disabled={!bestDayInMonth}
        title={bestDayInMonth ? `Jump to best day (${Math.round(bestDayInMonth.best_score * 100)}%)` : 'No clear alignment in this month'}
      >
        Best Day
      </button>
    </div>

    <div class="month-header">
      <button type="button" class="icon-btn" onclick={() => jumpMonth(-1)} aria-label="Previous month">‹</button>
      <span class="month-label">{formatMonthYear(viewYear, viewMonth)}</span>
      <button type="button" class="icon-btn" onclick={() => jumpMonth(1)} aria-label="Next month">›</button>
    </div>

    <div class="weekday-row mono" aria-hidden="true">
      <span>Mo</span><span>Tu</span><span>We</span><span>Th</span><span>Fr</span><span>Sa</span><span>Su</span>
    </div>

    <div class="day-grid" data-testid="calendar-grid">
      {#each Array(leadBlanks) as _, idx (idx)}
        <span class="day-blank"></span>
      {/each}

      {#each dayCells as cell (cell.ds)}
        <button
          type="button"
          class={[
            'day-cell',
            cell.isSelected && 'selected',
            cell.isToday && 'today',
            cell.ephem?.major_phase === 'full' && 'full-moon',
          ]}
          data-date={cell.ds}
          data-alignment-tier={cell.tier}
          onmouseenter={() => (hoveredDay = cell.day)}
          onmouseleave={() => (hoveredDay = null)}
          onclick={() => selectDay(cell.day)}
        >
          <span class="day-num mono">{cell.day}</span>
          {#if cell.ephem}
            <MoonPhaseIcon
              phaseFraction={cell.ephem.moon_phase.phase_fraction}
              size={14}
              majorPhase={cell.ephem.major_phase}
            />
          {/if}
          <span class={['align-dot', cell.tier]}></span>
        </button>
      {/each}
    </div>

    {#if loadingEphem || sweeping}
      <div class="sweep-wrap" data-testid="calendar-progress">
        <div class="sweep-bar mono">
          {#if loadingEphem}
            Loading Moon phases…
          {:else}
            Scanning terrain visibility… {sweepProgress}/{totalDaysInView}
          {/if}
        </div>
        <div class="progress-track" aria-hidden="true">
          {#if loadingEphem}
            <div class="progress-indet"></div>
          {:else}
            <div
              class="progress-fill"
              style={`width: ${Math.min(100, Math.round((sweepProgress / Math.max(1, totalDaysInView)) * 100))}%`}
            ></div>
          {/if}
        </div>
      </div>
    {/if}

    {#if activeDayEphem}
      <div class="day-detail">
        <div class="detail-head">
          <MoonPhaseIcon
            phaseFraction={activeDayEphem.moon_phase.phase_fraction}
            size={24}
            majorPhase={activeDayEphem.major_phase}
          />
          <div>
            <div class="detail-phase">
              {phaseLabel(activeDayEphem.moon_phase.phase_fraction, activeDayEphem.major_phase)}
            </div>
            <div class="detail-meta mono">
              {Math.round(activeDayEphem.moon_phase.illumination * 100)}% lit · Age {activeDayEphem.moon_phase.age_days.toFixed(1)}d · Ø {(activeDayEphem.moon_phase.semi_diam_arcmin * 2).toFixed(1)}'
            </div>
          </div>
        </div>

        <div class="detail-grid mono">
          <span>
            Moonrise:
            <strong>
              {activeDayEphem.rise_t_rel_s !== null
                ? formatPragueTime(activeDayEphem.day_start_utc_ms + Math.round(activeDayEphem.rise_t_rel_s) * 1000)
                : '—'}
            </strong>
          </span>
          <span>
            Moonset:
            <strong>
              {activeDayEphem.set_t_rel_s !== null
                ? formatPragueTime(activeDayEphem.day_start_utc_ms + Math.round(activeDayEphem.set_t_rel_s) * 1000)
                : '—'}
            </strong>
          </span>
        </div>

        {#if activeDayAlign}
          <div class={['detail-align mono', alignmentTier(activeDayAlign.best_score)]}>
            {#if activeDayAlign.best_score >= 0.5}
              <span>
                {targetName}: <strong>{Math.round(activeDayAlign.best_score * 100)}%</strong>
                @ {formatPragueTime(activeDayEphem.day_start_utc_ms + Math.round(activeDayAlign.best_t_rel_s) * 1000)}
              </span>
              <span class="detail-tag">{activeDayAlign.on_trail ? 'Trail' : 'Open'} · {(activeDayAlign.best_dist_m / 1000).toFixed(1)} km</span>
            {:else}
              <span>{targetName}: Terrain / canopy blocked</span>
            {/if}
          </div>
        {/if}
      </div>
    {/if}

    <div class="cal-legend mono">
      <span><i style="background:#38bdf8"></i>50%</span>
      <span><i style="background:#bae6fd"></i>68%</span>
      <span><i style="background:#fef3c7"></i>85% Prime</span>
    </div>
  </aside>
{/if}

<style>
  .calendar-pill {
    position: absolute;
    top: 52px;
    left: 12px;
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 6px 11px;
    border-radius: 8px;
    background: var(--bg-panel);
    border: 1px solid var(--border-lunar);
    backdrop-filter: blur(10px);
    font-size: 12px;
    cursor: pointer;
    z-index: 12;
  }

  .calendar-pill:hover {
    border-color: var(--accent-moonlight);
  }

  .pill-date {
    color: var(--text-primary);
  }

  .pill-illum {
    color: var(--accent-moonlight);
    font-size: 11px;
  }

  .pill-chev {
    color: var(--text-secondary);
    font-size: 11px;
  }

  .calendar-drawer {
    position: absolute;
    top: 52px;
    left: 12px;
    width: 296px;
    max-height: calc(100% - 166px);
    overflow-y: auto;
    padding: 10px 11px;
    border-radius: 10px;
    background: rgba(7, 13, 25, 0.96);
    border: 1px solid var(--border-lunar);
    backdrop-filter: blur(12px);
    box-shadow: 0 18px 40px rgba(0, 0, 0, 0.65);
    display: flex;
    flex-direction: column;
    gap: 8px;
    z-index: 12;
  }

  .drawer-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .drawer-title-group {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .drawer-title {
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.12em;
    color: var(--text-lunar);
  }

  .drawer-sub {
    font-size: 10px;
    color: var(--text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .ghost-btn,
  .icon-btn {
    border: 1px solid var(--border-subtle);
    background: rgba(15, 23, 42, 0.8);
    border-radius: 6px;
    color: var(--text-secondary);
    cursor: pointer;
    font-size: 11px;
    padding: 3px 8px;
  }

  .icon-btn {
    padding: 2px 9px;
    font-size: 14px;
    line-height: 1.2;
  }

  .ghost-btn:hover,
  .icon-btn:hover {
    color: var(--text-lunar);
    border-color: var(--border-lunar);
  }

  .selected-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 4px 5px;
    border-radius: 7px;
    background: rgba(15, 23, 42, 0.72);
    border: 1px solid var(--border-subtle);
  }

  .selected-mid {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--accent-moonlight);
  }

  .quick-row {
    display: grid;
    grid-template-columns: 1fr 1.15fr 1fr;
    gap: 5px;
  }

  .q-btn {
    padding: 4px 6px;
    border-radius: 6px;
    font-size: 10.5px;
    border: 1px solid var(--border-subtle);
    background: rgba(15, 23, 42, 0.8);
    color: var(--text-primary);
    cursor: pointer;
  }

  .q-btn:hover:not(:disabled) {
    border-color: var(--border-lunar);
    color: var(--text-lunar);
  }

  .q-btn.moon {
    border-color: rgba(186, 230, 253, 0.35);
    color: var(--text-lunar);
  }

  .q-btn.gold {
    border-color: rgba(254, 243, 199, 0.4);
    color: var(--accent-moonlight);
  }

  .q-btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .month-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 2px;
  }

  .month-label {
    font-size: 12px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .weekday-row {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    text-align: center;
    font-size: 10px;
    color: var(--text-secondary);
  }

  .day-grid {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    gap: 3px;
  }

  .day-blank {
    height: 44px;
  }

  .day-cell {
    position: relative;
    height: 44px;
    padding: 2px 1px;
    border-radius: 6px;
    border: 1px solid rgba(148, 163, 184, 0.12);
    background: rgba(15, 23, 42, 0.52);
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: space-between;
    cursor: pointer;
    transition: border-color 120ms ease, background 120ms ease;
  }

  .day-cell:hover {
    border-color: rgba(147, 197, 253, 0.55);
    background: rgba(30, 41, 59, 0.78);
  }

  .day-cell.today {
    border-color: rgba(56, 189, 248, 0.65);
  }

  .day-cell.full-moon {
    background: rgba(254, 243, 199, 0.08);
  }

  .day-cell.selected {
    border-color: var(--accent-moonlight);
    background: rgba(56, 189, 248, 0.18);
    box-shadow: inset 0 0 0 1px rgba(254, 243, 199, 0.35);
  }

  .day-num {
    font-size: 9.5px;
    line-height: 1;
    color: var(--text-primary);
  }

  .align-dot {
    width: 5px;
    height: 5px;
    border-radius: 999px;
    background: rgba(100, 116, 139, 0.25);
  }

  .align-dot.viable {
    background: #38bdf8;
    box-shadow: 0 0 4px rgba(56, 189, 248, 0.7);
  }

  .align-dot.strong {
    background: #bae6fd;
    box-shadow: 0 0 5px rgba(186, 230, 253, 0.8);
  }

  .align-dot.prime {
    background: #fef3c7;
    box-shadow: 0 0 6px rgba(254, 243, 199, 0.9);
  }

  .sweep-wrap {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .sweep-bar {
    font-size: 10px;
    color: var(--text-lunar);
    text-align: center;
  }

  .progress-track {
    position: relative;
    height: 3px;
    border-radius: 999px;
    background: rgba(148, 163, 184, 0.2);
    overflow: hidden;
  }

  .progress-fill {
    height: 100%;
    border-radius: 999px;
    background: linear-gradient(90deg, #38bdf8, #fef3c7);
    transition: width 160ms ease;
  }

  .progress-indet {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 40%;
    border-radius: 999px;
    background: linear-gradient(90deg, transparent, #38bdf8, #fef3c7, transparent);
    animation: cal-indet 1.1s ease-in-out infinite;
  }

  @keyframes cal-indet {
    0% {
      left: -40%;
    }
    100% {
      left: 100%;
    }
  }

  .day-detail {
    padding: 8px;
    border-radius: 7px;
    background: rgba(5, 8, 17, 0.75);
    border: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .detail-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .detail-phase {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--accent-moonlight);
  }

  .detail-meta {
    font-size: 9.5px;
    color: var(--text-secondary);
  }

  .detail-grid {
    display: flex;
    justify-content: space-between;
    font-size: 10px;
    color: var(--text-secondary);
  }

  .detail-grid strong {
    color: var(--text-primary);
    font-weight: 600;
  }

  .detail-align {
    display: flex;
    flex-direction: column;
    gap: 1px;
    font-size: 10px;
    padding-top: 4px;
    border-top: 1px solid var(--border-subtle);
    color: var(--text-secondary);
  }

  .detail-align.prime strong {
    color: #fef3c7;
  }

  .detail-align.strong strong {
    color: #bae6fd;
  }

  .detail-align.viable strong {
    color: #38bdf8;
  }

  .detail-tag {
    font-size: 9.5px;
    opacity: 0.85;
  }

  .cal-legend {
    display: flex;
    justify-content: space-around;
    font-size: 9.5px;
    color: var(--text-secondary);
  }

  .cal-legend span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .cal-legend i {
    width: 6px;
    height: 6px;
    border-radius: 999px;
    display: inline-block;
  }

  @media (max-width: 820px) {
    .calendar-pill {
      top: calc(48px + var(--safe-top));
      left: calc(10px + var(--safe-left));
      padding: 5px 9px;
      font-size: 11.5px;
      min-height: 32px;
    }

    .calendar-drawer {
      left: calc(8px + var(--safe-left));
      right: calc(8px + var(--safe-right));
      width: auto;
      top: calc(50px + var(--safe-top));
      max-height: calc(100dvh - 70px - var(--safe-top) - var(--safe-bottom));
      z-index: 25;
      -webkit-overflow-scrolling: touch;
    }

    .day-cell {
      height: 44px;
    }

    .q-btn {
      padding: 6px 8px;
      min-height: 34px;
      font-size: 11.5px;
    }

    .icon-btn {
      padding: 4px 11px;
      min-height: 34px;
      min-width: 34px;
    }

    .ghost-btn {
      padding: 5px 10px;
      min-height: 32px;
      font-size: 11.5px;
    }
  }
</style>
