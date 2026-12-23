// Pure zero-dependency Czech Republic timezone (Europe/Prague CET/CEST) helpers.
// Uses standard `Intl.DateTimeFormat` so DST transitions are always exact across all years.

const TZ = 'Europe/Prague';

const DATE_PARTS_FMT = new Intl.DateTimeFormat('en-CA', {
  timeZone: TZ,
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
});

const DATE_TIME_PARTS_FMT = new Intl.DateTimeFormat('en-GB', {
  timeZone: TZ,
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hour12: false,
});

const TIME_SHORT_FMT = new Intl.DateTimeFormat('en-GB', {
  timeZone: TZ,
  hour: '2-digit',
  minute: '2-digit',
  hour12: false,
  timeZoneName: 'short',
});

const DATE_LONG_FMT = new Intl.DateTimeFormat('en-GB', {
  timeZone: TZ,
  weekday: 'short',
  day: 'numeric',
  month: 'short',
  year: 'numeric',
});

const DATE_SHORT_FMT = new Intl.DateTimeFormat('en-GB', {
  timeZone: TZ,
  day: 'numeric',
  month: 'short',
  year: 'numeric',
});

const MONTH_YEAR_FMT = new Intl.DateTimeFormat('en-GB', {
  timeZone: TZ,
  month: 'long',
  year: 'numeric',
});

function partsMap(fmt: Intl.DateTimeFormat, ms: number): Record<string, string> {
  const out: Record<string, string> = {};
  for (const p of fmt.formatToParts(new Date(ms))) {
    if (p.type !== 'literal') out[p.type] = p.value;
  }
  return out;
}

/** Return today's real calendar date in `Europe/Prague` formatted as `YYYY-MM-DD`. */
export function todayCzechDateStr(): string {
  return utcMsToCzechDateStr(Date.now());
}

/** Convert any UTC Unix millisecond timestamp into its `Europe/Prague` `YYYY-MM-DD` date. */
export function utcMsToCzechDateStr(utcMs: number): string {
  const p = partsMap(DATE_PARTS_FMT, utcMs);
  return `${p.year}-${p.month}-${p.day}`;
}

/** Strictly parse a `YYYY-MM-DD` string into calendar integers. */
export function parseDateStr(dateStr: string): { year: number; month: number; day: number } | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(dateStr.trim());
  if (!m) return null;
  const year = Number(m[1]);
  const month = Number(m[2]);
  const day = Number(m[3]);
  if (year < 1900 || year > 2200 || month < 1 || month > 12 || day < 1 || day > 31) return null;
  const check = new Date(Date.UTC(year, month - 1, day));
  if (
    check.getUTCFullYear() !== year ||
    check.getUTCMonth() + 1 !== month ||
    check.getUTCDate() !== day
  ) {
    return null;
  }
  return { year, month, day };
}

/** Format `(year, month, day)` integers as `YYYY-MM-DD`. */
export function formatDateStr(year: number, month: number, day: number): string {
  return `${String(year).padStart(4, '0')}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
}

/** Return the number of days in a Gregorian `(year, month)` where `month` is `1..=12`. */
export function daysInMonth(year: number, month: number): number {
  return new Date(Date.UTC(year, month, 0)).getUTCDate();
}

/** Shift a `YYYY-MM-DD` calendar string by `deltaDays`. */
export function shiftDateStr(dateStr: string, deltaDays: number): string {
  const parsed = parseDateStr(dateStr);
  if (!parsed) return todayCzechDateStr();
  const d = new Date(Date.UTC(parsed.year, parsed.month - 1, parsed.day + deltaDays));
  return formatDateStr(d.getUTCFullYear(), d.getUTCMonth() + 1, d.getUTCDate());
}

/** Shift a `(year, month)` pair by `deltaMonths`. */
export function shiftYearMonth(
  year: number,
  month: number,
  deltaMonths: number
): { year: number; month: number } {
  const d = new Date(Date.UTC(year, month - 1 + deltaMonths, 1));
  return { year: d.getUTCFullYear(), month: d.getUTCMonth() + 1 };
}

/**
 * Find the exact UTC Unix ms timestamp corresponding to `00:00:00` local time in `Europe/Prague`
 * on `(year, month, day)`. Exact across CET/CEST DST boundaries.
 */
function pragueMidnightUtcMs(year: number, month: number, day: number): number {
  const utcGuess = Date.UTC(year, month - 1, day, 0, 0, 0);
  const p = partsMap(DATE_TIME_PARTS_FMT, utcGuess);
  const pragueAsUtc = Date.UTC(
    Number(p.year),
    Number(p.month) - 1,
    Number(p.day),
    Number(p.hour) % 24,
    Number(p.minute),
    Number(p.second)
  );
  const offsetMs = pragueAsUtc - utcGuess;
  let candidate = utcGuess - offsetMs;
  // Second pass handles midnight sitting right across a DST shift.
  const p2 = partsMap(DATE_TIME_PARTS_FMT, candidate);
  const pragueAsUtc2 = Date.UTC(
    Number(p2.year),
    Number(p2.month) - 1,
    Number(p2.day),
    Number(p2.hour) % 24,
    Number(p2.minute),
    Number(p2.second)
  );
  candidate += utcGuess - pragueAsUtc2;
  return candidate;
}

/** Return exact UTC start ms and duration in seconds (`86400`, or `82800`/`90000` on DST days). */
export function czechDayBoundsUtc(
  year: number,
  month: number,
  day: number
): { startUtcMs: number; durationS: number } {
  const startUtcMs = pragueMidnightUtcMs(year, month, day);
  const next = new Date(Date.UTC(year, month - 1, day + 1));
  const endUtcMs = pragueMidnightUtcMs(
    next.getUTCFullYear(),
    next.getUTCMonth() + 1,
    next.getUTCDate()
  );
  return {
    startUtcMs,
    durationS: Math.round((endUtcMs - startUtcMs) / 1000),
  };
}

/** Return `HH:MM CET` / `HH:MM CEST` (or `GMT+1`/`GMT+2` normalized to `CET`/`CEST`). */
export function formatPragueTime(utcMs: number): string {
  const raw = TIME_SHORT_FMT.format(new Date(utcMs));
  return raw.replace('GMT+1', 'CET').replace('GMT+2', 'CEST');
}

/** Return `HH:MM` strictly in `Europe/Prague`. */
export function formatPragueClock(utcMs: number): string {
  const p = partsMap(DATE_TIME_PARTS_FMT, utcMs);
  return `${p.hour === '24' ? '00' : p.hour}:${p.minute}`;
}

/** Format `YYYY-MM-DD` as e.g. `Wed, 23 Dec 2026`. */
export function formatPragueDateLong(dateStr: string): string {
  const parsed = parseDateStr(dateStr);
  if (!parsed) return dateStr;
  const noon = pragueMidnightUtcMs(parsed.year, parsed.month, parsed.day) + 12 * 3600 * 1000;
  return DATE_LONG_FMT.format(new Date(noon));
}

/** Format `YYYY-MM-DD` as e.g. `23 Dec 2026`. */
export function formatPragueDateShort(dateStr: string): string {
  const parsed = parseDateStr(dateStr);
  if (!parsed) return dateStr;
  const noon = pragueMidnightUtcMs(parsed.year, parsed.month, parsed.day) + 12 * 3600 * 1000;
  return DATE_SHORT_FMT.format(new Date(noon));
}

/** Format `(year, month)` as e.g. `December 2026`. */
export function formatMonthYear(year: number, month: number): string {
  const noon = pragueMidnightUtcMs(year, month, 15) + 12 * 3600 * 1000;
  return MONTH_YEAR_FMT.format(new Date(noon));
}

/** Return Monday-first weekday index (`0 = Mon .. 6 = Sun`) for `(year, month, day)`. */
export function mondayWeekdayIndex(year: number, month: number, day: number): number {
  const dow = new Date(Date.UTC(year, month - 1, day)).getUTCDay();
  return (dow + 6) % 7;
}
