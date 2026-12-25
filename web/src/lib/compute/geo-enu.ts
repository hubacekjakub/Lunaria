// Pure-TS GRS80/WGS84 geodetic <-> local metric ENU transforms and bilinear DEM sampling.
// Matches `crates/astro-core/src/coords.rs` and `crates/terrain-core/src/pyramid.rs`
// so main-thread UI/map boundary conversions run in < 0.01 ms with zero WASM/worker round-trip.

import { WALK_MASK, type EnuOrigin, type TargetLosStatus } from './types';

const GRS80_A_M = 6_378_137.0;
const GRS80_F = 1.0 / 298.257_222_101;
const GRS80_E2 = GRS80_F * (2.0 - GRS80_F);
const GRS80_B_M = GRS80_A_M * (1.0 - GRS80_F);
const GRS80_EP2 = (GRS80_A_M * GRS80_A_M - GRS80_B_M * GRS80_B_M) / (GRS80_B_M * GRS80_B_M);
const EARTH_RADIUS_M = 6_371_000.0;
const DEG_TO_RAD = Math.PI / 180.0;
const RAD_TO_DEG = 180.0 / Math.PI;

export interface InnerDemGrid {
  width: number;
  height: number;
  originE: number;
  originN: number;
  cellM: number;
  dem: Float32Array;
}

export interface CanopyGrid {
  width: number;
  height: number;
  originE: number;
  originN: number;
  cellM: number;
  canopy: Float32Array;
  walk?: Uint8Array;
}

function geodeticToEcef(latDeg: number, lonDeg: number, hM: number): [number, number, number] {
  const lat = latDeg * DEG_TO_RAD;
  const lon = lonDeg * DEG_TO_RAD;
  const sinLat = Math.sin(lat);
  const cosLat = Math.cos(lat);
  const sinLon = Math.sin(lon);
  const cosLon = Math.cos(lon);
  const n = GRS80_A_M / Math.sqrt(1.0 - GRS80_E2 * sinLat * sinLat);
  return [
    (n + hM) * cosLat * cosLon,
    (n + hM) * cosLat * sinLon,
    (n * (1.0 - GRS80_E2) + hM) * sinLat,
  ];
}

function ecefToGeodetic(x: number, y: number, z: number): { lat_deg: number; lon_deg: number } {
  const p = Math.hypot(x, y);
  const lonDeg = Math.atan2(y, x) * RAD_TO_DEG;

  const theta = Math.atan2(z * GRS80_A_M, p * GRS80_B_M);
  const sinT = Math.sin(theta);
  const cosT = Math.cos(theta);
  let lat = Math.atan2(
    z + GRS80_EP2 * GRS80_B_M * sinT * sinT * sinT,
    p - GRS80_E2 * GRS80_A_M * cosT * cosT * cosT
  );

  for (let i = 0; i < 3; i++) {
    const sinLat = Math.sin(lat);
    const n = GRS80_A_M / Math.sqrt(1.0 - GRS80_E2 * sinLat * sinLat);
    lat = Math.atan2(z + GRS80_E2 * n * sinLat, p);
  }

  return { lat_deg: lat * RAD_TO_DEG, lon_deg: lonDeg };
}

export function wgs84ToEnu(
  origin: EnuOrigin,
  latDeg: number,
  lonDeg: number
): { east_m: number; north_m: number; up_m: number } {
  const h0 = origin.elev_orthometric_m + origin.geoid_undulation_m;
  const [x0, y0, z0] = geodeticToEcef(origin.lat_deg, origin.lon_deg, h0);
  const [x, y, z] = geodeticToEcef(latDeg, lonDeg, h0);
  const dx = x - x0;
  const dy = y - y0;
  const dz = z - z0;

  const sinLat = Math.sin(origin.lat_deg * DEG_TO_RAD);
  const cosLat = Math.cos(origin.lat_deg * DEG_TO_RAD);
  const sinLon = Math.sin(origin.lon_deg * DEG_TO_RAD);
  const cosLon = Math.cos(origin.lon_deg * DEG_TO_RAD);

  return {
    east_m: -sinLon * dx + cosLon * dy,
    north_m: -sinLat * cosLon * dx - sinLat * sinLon * dy + cosLat * dz,
    up_m: cosLat * cosLon * dx + cosLat * sinLon * dy + sinLat * dz,
  };
}

export function enuToWgs84(
  origin: EnuOrigin,
  eastM: number,
  northM: number
): { lat_deg: number; lon_deg: number } {
  const h0 = origin.elev_orthometric_m + origin.geoid_undulation_m;
  const [x0, y0, z0] = geodeticToEcef(origin.lat_deg, origin.lon_deg, h0);

  const sinLat = Math.sin(origin.lat_deg * DEG_TO_RAD);
  const cosLat = Math.cos(origin.lat_deg * DEG_TO_RAD);
  const sinLon = Math.sin(origin.lon_deg * DEG_TO_RAD);
  const cosLon = Math.cos(origin.lon_deg * DEG_TO_RAD);

  const dx = -sinLon * eastM - sinLat * cosLon * northM;
  const dy = cosLon * eastM - sinLat * sinLon * northM;
  const dz = cosLat * northM;

  return ecefToGeodetic(x0 + dx, y0 + dy, z0 + dz);
}

/**
 * Bilinear ground elevation lookup matching `terrain_core::sample_bilinear`.
 * Returns `NaN` when `(eastM, northM)` lies outside the inner grid or on nodata.
 */
export function sampleGroundZFromGrid(
  grid: InnerDemGrid,
  eastM: number,
  northM: number
): number {
  const { width, height, originE, originN, cellM, dem } = grid;
  if (width === 0 || height === 0) return Number.NaN;

  const fx = (eastM - originE) / cellM - 0.5;
  const fy = (northM - originN) / cellM - 0.5;
  const maxX = width - 1;
  const maxY = height - 1;
  if (fx < -0.5 || fy < -0.5 || fx > maxX + 0.5 || fy > maxY + 0.5) {
    return Number.NaN;
  }

  const cx = Math.max(0, Math.min(maxX, fx));
  const cy = Math.max(0, Math.min(maxY, fy));
  const x0 = Math.floor(cx);
  const y0 = Math.floor(cy);
  const x1 = Math.min(x0 + 1, maxX);
  const y1 = Math.min(y0 + 1, maxY);
  const tx = cx - x0;
  const ty = cy - y0;

  const v00 = dem[y0 * width + x0];
  const v10 = dem[y0 * width + x1];
  const v01 = dem[y1 * width + x0];
  const v11 = dem[y1 * width + x1];

  if (
    !Number.isFinite(v00) ||
    !Number.isFinite(v10) ||
    !Number.isFinite(v01) ||
    !Number.isFinite(v11)
  ) {
    const nx = Math.round(cx);
    const ny = Math.round(cy);
    const vn = dem[ny * width + nx];
    return Number.isFinite(vn) ? vn : Number.NaN;
  }

  const v0 = v00 + (v10 - v00) * tx;
  const v1 = v01 + (v11 - v01) * tx;
  return v0 + (v1 - v0) * ty;
}

/**
 * Deterministic line-of-sight check between camera eye and target anchor using
 * curvature + refraction drop `Δz(d) = -(1 - k) * d^2 / (2R)`.
 * Canopy uses the same forest-masked 12 m cap as `terrain-mesh.ts` and starts at
 * `d >= 60 m` so coarse 40 m cells near the camera do not false-block clear spots.
 */
export function checkTargetLosOnGrids(
  innerDem: InnerDemGrid,
  canopyGrid: CanopyGrid | null,
  camE: number,
  camN: number,
  obsZ: number,
  targetE: number,
  targetN: number,
  targetZ: number,
  refractionK = 0.13,
  clearanceRadiusM = 70
): TargetLosStatus {
  const dx = targetE - camE;
  const dy = targetN - camN;
  const dist = Math.hypot(dx, dy);
  const coeff = (1.0 - refractionK) / (2.0 * EARTH_RADIUS_M);
  const targetDrop = -coeff * dist * dist;
  const targetAltRad = Math.atan2(targetZ - obsZ + targetDrop, Math.max(1.0, dist));
  const targetAltDeg = targetAltRad * RAD_TO_DEG;

  if (dist <= clearanceRadiusM + 35) {
    return {
      blocked: false,
      blockerDistM: null,
      maxRidgeAltDeg: targetAltDeg,
      targetAltDeg,
      deficitDeg: 0,
      reason: 'clear',
    };
  }

  const dirE = dx / dist;
  const dirN = dy / dist;
  const step = Math.max(1.0, innerDem.cellM);
  const endD = dist - clearanceRadiusM;

  let maxBareAltRad = -Math.PI * 0.5;
  let maxBareDistM: number | null = null;
  let maxCanopyAltRad = -Math.PI * 0.5;
  let maxCanopyDistM: number | null = null;

  for (let d = 25; d <= endD; d += step) {
    const e = camE + dirE * d;
    const n = camN + dirN * d;
    const demZ = sampleGroundZFromGrid(innerDem, e, n);
    if (!Number.isFinite(demZ)) continue;

    const drop = -coeff * d * d;
    const bareAltRad = Math.atan2(demZ - obsZ + drop, d);
    if (bareAltRad > maxBareAltRad) {
      maxBareAltRad = bareAltRad;
      maxBareDistM = d;
    }

    if (canopyGrid && d >= 60) {
      const cx = Math.floor((e - canopyGrid.originE) / canopyGrid.cellM);
      const cy = Math.floor((n - canopyGrid.originN) / canopyGrid.cellM);
      if (cx >= 0 && cy >= 0 && cx < canopyGrid.width && cy < canopyGrid.height) {
        const idx = cy * canopyGrid.width + cx;
        let canopyH = canopyGrid.canopy[idx];
        if (Number.isFinite(canopyH) && canopyH > 0) {
          if (canopyGrid.walk) {
            const mask = canopyGrid.walk[idx];
            const isForest = (mask & WALK_MASK.FOREST_DENSE) !== 0;
            const isWater = (mask & WALK_MASK.WATER) !== 0;
            canopyH = isForest && !isWater ? Math.min(12.0, canopyH) : 0;
          } else {
            canopyH = Math.min(12.0, canopyH);
          }
          if (canopyH > 0) {
            const canopyAltRad = Math.atan2(demZ + canopyH - obsZ + drop, d);
            if (canopyAltRad > maxCanopyAltRad) {
              maxCanopyAltRad = canopyAltRad;
              maxCanopyDistM = d;
            }
          }
        }
      }
    }
  }

  const maxBareAltDeg = maxBareAltRad > -Math.PI * 0.49 ? maxBareAltRad * RAD_TO_DEG : targetAltDeg;
  const maxCanopyAltDeg =
    maxCanopyAltRad > -Math.PI * 0.49 ? maxCanopyAltRad * RAD_TO_DEG : targetAltDeg;

  const bareDeficitDeg = maxBareAltDeg - targetAltDeg;
  if (bareDeficitDeg > 0.25) {
    return {
      blocked: true,
      blockerDistM: maxBareDistM,
      maxRidgeAltDeg: maxBareAltDeg,
      targetAltDeg,
      deficitDeg: bareDeficitDeg,
      reason: 'terrain',
    };
  }

  const canopyDeficitDeg = maxCanopyAltDeg - targetAltDeg;
  if (canopyDeficitDeg > 0.35) {
    return {
      blocked: true,
      blockerDistM: maxCanopyDistM,
      maxRidgeAltDeg: maxCanopyAltDeg,
      targetAltDeg,
      deficitDeg: canopyDeficitDeg,
      reason: 'canopy',
    };
  }

  const maxRidgeAltDeg = Math.max(maxBareAltDeg, maxCanopyAltDeg);
  return {
    blocked: false,
    blockerDistM: null,
    maxRidgeAltDeg,
    targetAltDeg,
    deficitDeg: maxRidgeAltDeg - targetAltDeg,
    reason: 'clear',
  };
}
