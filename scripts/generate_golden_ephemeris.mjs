// Generates independent reference Sun & Moon topocentric vectors in
// tests/fixtures/golden_ephemeris.json using `astronomy-engine@2.1.19` (MIT).
// Used strictly as a dev/test oracle for verifying pure-Rust `solar-ephemeris`.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import * as Astronomy from '../web/node_modules/astronomy-engine/astronomy.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const outPath = path.resolve(__dirname, '../tests/fixtures/golden_ephemeris.json');

const SUN_RADIUS_KM = 695700.0;
const MOON_RADIUS_KM = 1737.4;
const AU_KM = 149597870.7;

const SITES = {
  palava: { lat: 48.8758, lon: 16.6619, elev: 428.0 + 44.5 },
  prague: { lat: 50.0642, lon: 14.4194, elev: 225.0 + 45.8 },
  trosky: { lat: 50.5167, lon: 15.2311, elev: 488.0 + 45.2 },
  landstejn: { lat: 49.0239, lon: 15.2306, elev: 615.0 + 46.1 },
};

const CASES = [
  // Solstices & equinoxes (Sun)
  { id: 'palava_sun_winter_rise', site: 'palava', body: 'sun', utc: '2026-12-21T07:00:00Z' },
  { id: 'palava_sun_winter_noon', site: 'palava', body: 'sun', utc: '2026-12-21T11:00:00Z' },
  { id: 'prague_sun_summer_rise', site: 'prague', body: 'sun', utc: '2026-06-21T03:05:00Z' },
  { id: 'prague_sun_summer_set', site: 'prague', body: 'sun', utc: '2026-06-21T19:10:00Z' },
  { id: 'trosky_sun_spring_eq', site: 'trosky', body: 'sun', utc: '2026-03-20T16:45:00Z' },
  { id: 'landstejn_sun_autumn_eq', site: 'landstejn', body: 'sun', utc: '2026-09-22T05:15:00Z' },
  { id: 'prague_sun_midday_aug', site: 'prague', body: 'sun', utc: '2026-08-15T10:30:00Z' },
  { id: 'palava_sun_low_dec', site: 'palava', body: 'sun', utc: '2026-12-23T14:40:00Z' },

  // Moon across seasons, phases, low horizon
  { id: 'palava_moon_dec_rise', site: 'palava', body: 'moon', utc: '2026-12-23T14:30:00Z' },
  { id: 'palava_moon_dec_low', site: 'palava', body: 'moon', utc: '2026-12-23T15:10:00Z' },
  { id: 'palava_moon_dec_high', site: 'palava', body: 'moon', utc: '2026-12-23T22:00:00Z' },
  { id: 'prague_moon_jan_full', site: 'prague', body: 'moon', utc: '2026-01-03T16:00:00Z' },
  { id: 'prague_moon_jul_full', site: 'prague', body: 'moon', utc: '2026-07-29T19:30:00Z' },
  { id: 'trosky_moon_crescent_w', site: 'trosky', body: 'moon', utc: '2026-04-20T19:15:00Z' },
  { id: 'trosky_moon_quarter', site: 'trosky', body: 'moon', utc: '2026-05-23T20:00:00Z' },
  { id: 'landstejn_moon_waning', site: 'landstejn', body: 'moon', utc: '2026-10-03T04:00:00Z' },
  { id: 'landstejn_moon_oct_rise', site: 'landstejn', body: 'moon', utc: '2026-10-25T16:15:00Z' },
  { id: 'prague_moon_feb_set', site: 'prague', body: 'moon', utc: '2026-02-02T06:20:00Z' },
  { id: 'palava_moon_perigee_ish', site: 'palava', body: 'moon', utc: '2026-12-24T01:00:00Z' },
  { id: 'trosky_moon_apogee_ish', site: 'trosky', body: 'moon', utc: '2026-06-15T18:30:00Z' },
  { id: 'prague_moon_mar_high', site: 'prague', body: 'moon', utc: '2026-03-28T20:30:00Z' },
  { id: 'palava_moon_nov_low', site: 'palava', body: 'moon', utc: '2026-11-24T15:30:00Z' },

  // Explicit topocentric elevation parallax pair (same UTC instant, 0 m vs 650 m)
  { id: 'parallax_pair_0m', site: 'landstejn', body: 'moon', utc: '2026-10-25T16:40:00Z', elevOverride: 0.0 },
  { id: 'parallax_pair_650m', site: 'landstejn', body: 'moon', utc: '2026-10-25T16:40:00Z', elevOverride: 650.0 },
];

function norm360(deg) {
  return ((deg % 360) + 360) % 360;
}

const vectors = CASES.map((c) => {
  const s = SITES[c.site];
  const elevM = c.elevOverride !== undefined ? c.elevOverride : s.elev;
  const date = new Date(c.utc);
  const obs = new Astronomy.Observer(s.lat, s.lon, elevM);
  const bodyEnum = c.body === 'sun' ? Astronomy.Body.Sun : Astronomy.Body.Moon;
  const eq = Astronomy.Equator(bodyEnum, date, obs, true, true);
  const horGeo = Astronomy.Horizon(date, obs, eq.ra, eq.dec, undefined);
  const horRefr = Astronomy.Horizon(date, obs, eq.ra, eq.dec, 'normal');

  const distKm = eq.dist * AU_KM;
  const radiusKm = c.body === 'sun' ? SUN_RADIUS_KM : MOON_RADIUS_KM;
  const semiDiamDeg = (Math.asin(radiusKm / distKm) * 180) / Math.PI;

  let illumination = 1.0;
  let brightLimbZenithAngleDeg = 0.0;
  if (c.body === 'moon') {
    const illum = Astronomy.Illumination(bodyEnum, date);
    illumination = illum.phase_fraction;

    const eqSun = Astronomy.Equator(Astronomy.Body.Sun, date, obs, true, true);
    const raM = (eq.ra * 15 * Math.PI) / 180;
    const decM = (eq.dec * Math.PI) / 180;
    const raS = (eqSun.ra * 15 * Math.PI) / 180;
    const decS = (eqSun.dec * Math.PI) / 180;
    const dra = raS - raM;

    const chi = Math.atan2(
      Math.cos(decS) * Math.sin(dra),
      Math.cos(decM) * Math.sin(decS) - Math.sin(decM) * Math.cos(decS) * Math.cos(dra)
    );
    const gastHours = Astronomy.SiderealTime(date);
    const lstDeg = norm360(gastHours * 15 + s.lon);
    const hRad = ((lstDeg - eq.ra * 15) * Math.PI) / 180;
    const phiRad = (s.lat * Math.PI) / 180;
    const q = Math.atan2(
      Math.sin(hRad),
      Math.tan(phiRad) * Math.cos(decM) - Math.sin(decM) * Math.cos(hRad)
    );
    brightLimbZenithAngleDeg = norm360(((chi - q) * 180) / Math.PI);
  }

  return {
    id: c.id,
    site: c.site,
    body: c.body,
    utc_iso: c.utc,
    utc_unix_ms: date.getTime(),
    lat_deg: s.lat,
    lon_deg: s.lon,
    elev_m: elevM,
    azimuth_deg: horGeo.azimuth,
    alt_geometric_deg: horGeo.altitude,
    alt_refracted_deg: horRefr.altitude,
    semi_diam_deg: semiDiamDeg,
    distance_km: distKm,
    illumination,
    bright_limb_zenith_angle_deg: brightLimbZenithAngleDeg,
  };
});

fs.mkdirSync(path.dirname(outPath), { recursive: true });
fs.writeFileSync(
  outPath,
  JSON.stringify(
    {
      generator: 'astronomy-engine@2.1.19 (MIT)',
      count: vectors.length,
      vectors,
    },
    null,
    2
  ) + '\n'
);
console.log(`Wrote ${vectors.length} golden ephemeris vectors to ${outPath}`);
