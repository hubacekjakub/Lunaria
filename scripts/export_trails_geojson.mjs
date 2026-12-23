#!/usr/bin/env node
// Exports cached ZABAGED® layer 150 (Turistická trasa) into compact simplified GeoJSON
// overlays under `web/public/trails/<slug>.geojson` for razor-sharp vector display.

import fs from 'node:fs';
import path from 'node:path';

const CACHE_DIR = path.resolve('data/cache/zabaged');
const OUT_DIR = path.resolve('web/public/trails');
fs.mkdirSync(OUT_DIR, { recursive: true });

const SLUGS = process.argv.slice(2);
const targets =
  SLUGS.length > 0
    ? SLUGS
    : fs
        .readdirSync(CACHE_DIR, { withFileTypes: true })
        .filter((d) => d.isDirectory())
        .map((d) => d.name)
        .sort();

function roundCoord(c) {
  return [Math.round(c[0] * 1e5) / 1e5, Math.round(c[1] * 1e5) / 1e5];
}

function sqDist(a, b) {
  const dx = a[0] - b[0];
  const dy = a[1] - b[1];
  return dx * dx + dy * dy;
}

function sqSegDist(p, a, b) {
  let x = a[0];
  let y = a[1];
  let dx = b[0] - x;
  let dy = b[1] - y;
  if (dx !== 0 || dy !== 0) {
    const t = ((p[0] - x) * dx + (p[1] - y) * dy) / (dx * dx + dy * dy);
    if (t > 1) {
      x = b[0];
      y = b[1];
    } else if (t > 0) {
      x += dx * t;
      y += dy * t;
    }
  }
  dx = p[0] - x;
  dy = p[1] - y;
  return dx * dx + dy * dy;
}

function simplifyDP(pts, sqTol) {
  if (pts.length <= 2) return pts;
  const keep = new Uint8Array(pts.length);
  keep[0] = 1;
  keep[pts.length - 1] = 1;
  const stack = [[0, pts.length - 1]];
  while (stack.length > 0) {
    const [first, last] = stack.pop();
    let maxDist = sqTol;
    let idx = -1;
    for (let i = first + 1; i < last; i++) {
      const d = sqSegDist(pts[i], pts[first], pts[last]);
      if (d > maxDist) {
        idx = i;
        maxDist = d;
      }
    }
    if (idx !== -1) {
      keep[idx] = 1;
      stack.push([first, idx], [idx, last]);
    }
  }
  const out = [];
  for (let i = 0; i < pts.length; i++) {
    if (keep[i]) out.push(roundCoord(pts[i]));
  }
  return out;
}

// ~12 m simplification tolerance in degrees (~0.00012°)
const SQ_TOL = 0.00012 * 0.00012;

for (const slug of targets) {
  const srcFile = path.join(CACHE_DIR, slug, 'layer_150.json');
  if (!fs.existsSync(srcFile)) {
    console.log(`  skip ${slug} (no layer_150.json)`);
    continue;
  }
  const feats = JSON.parse(fs.readFileSync(srcFile, 'utf8'));
  const lines = [];
  for (const f of feats) {
    const paths = f?.geometry?.paths;
    if (!Array.isArray(paths)) continue;
    for (const p of paths) {
      if (!Array.isArray(p) || p.length < 2) continue;
      const simp = simplifyDP(p, SQ_TOL);
      if (simp.length >= 2 && sqDist(simp[0], simp[simp.length - 1]) >= 0) {
        lines.push(simp);
      }
    }
  }
  const fc = {
    type: 'FeatureCollection',
    features:
      lines.length > 0
        ? [
            {
              type: 'Feature',
              properties: { kind: 'kct_trail' },
              geometry: { type: 'MultiLineString', coordinates: lines },
            },
          ]
        : [],
  };
  const outPath = path.join(OUT_DIR, `${slug}.geojson`);
  const json = JSON.stringify(fc);
  fs.writeFileSync(outPath, json);
  console.log(`  ${slug}: ${lines.length} trail segments -> ${(json.length / 1024).toFixed(1)} KB`);
}
