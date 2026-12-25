import {
  BufferAttribute,
  BufferGeometry,
  DoubleSide,
  Line,
  LineBasicNodeMaterial,
  Mesh,
  MeshStandardNodeMaterial,
  type UniformNode,
  type Vector2,
} from 'three/webgpu';
import {
  abs,
  attribute,
  float,
  fract,
  mix,
  positionGeometry,
  positionLocal,
  smoothstep,
  sqrt,
  vec3,
} from 'three/tsl';
import { WALK_MASK, type HorizonProfile, type LandmarkConfig, type TargetPatchData, type ViewfinderTerrainData } from '../compute/types';

export const EARTH_RADIUS_M = 6_371_000.0;
export const DEFAULT_REFRACTION_K = 0.13;
export const CURVATURE_COEFF = (1.0 - DEFAULT_REFRACTION_K) / (2.0 * EARTH_RADIUS_M);

export type CamXZUniform = UniformNode<'vec2', Vector2>;

/**
 * Apply Δz(d) = -(1 - k) * d^2 / (2R) to a world-origin terrain material via TSL `positionNode`.
 */
export function applyCurvaturePositionNode(
  mat: MeshStandardNodeMaterial,
  camXZ: CamXZUniform,
  withCanopyFade = false
): void {
  const dx = positionLocal.x.sub(camXZ.x);
  const dz = positionLocal.z.sub(camXZ.y);
  const d2 = dx.mul(dx).add(dz.mul(dz));
  const drop = d2.mul(-CURVATURE_COEFF);
  if (withCanopyFade) {
    // Keep camera clear of steep 40 m foreground slopes (15–95 m) and coarse canopy (250–450 m).
    const dist = sqrt(d2.add(1.0));
    const nearClear = float(1.0).sub(smoothstep(15.0, 95.0, dist)).mul(-14.0);
    const canopyFade = smoothstep(250.0, 450.0, dist);
    const canopyH = attribute('canopy', 'float');
    mat.positionNode = positionLocal.add(
      vec3(0, drop.add(nearClear).add(canopyH.mul(canopyFade)), 0)
    );
  } else {
    mat.positionNode = positionLocal.add(vec3(0, drop, 0));
  }
}

/**
 * Add subtle moonlight-toned topographic elevation contours (50 m minor / 200 m major)
 * via TSL `emissiveNode` so steep mountain walls remain legible even when filling the frame.
 * Uses unmodified `positionGeometry.y` so lines stay locked to true elevation regardless of curvature drop.
 */
function applyContourEmissive(
  mat: MeshStandardNodeMaterial,
  camXZ: CamXZUniform,
  intensity = 1.0
): void {
  const dx = positionGeometry.x.sub(camXZ.x);
  const dz = positionGeometry.z.sub(camXZ.y);
  const dist = sqrt(dx.mul(dx).add(dz.mul(dz)).add(1.0));
  const elev = positionGeometry.y;

  const dMinor = abs(fract(elev.div(50.0)).sub(0.5));
  const dMajor = abs(fract(elev.div(200.0)).sub(0.5));
  const minorFade = float(1.0).sub(smoothstep(9000.0, 24000.0, dist));
  const minorLine = smoothstep(0.46, 0.498, dMinor).mul(minorFade);
  const majorLine = smoothstep(0.478, 0.499, dMajor);

  const minorCol = vec3(0.05, 0.105, 0.165);
  const majorCol = vec3(0.105, 0.205, 0.30);
  const contours = mix(minorCol.mul(minorLine), majorCol, majorLine);
  mat.emissiveNode = contours.mul(float(intensity));
}

function setMaterialXRay(mat: MeshStandardNodeMaterial, enabled: boolean): void {
  mat.transparent = enabled;
  mat.opacity = enabled ? 0.34 : 1.0;
  mat.depthWrite = !enabled;
  mat.needsUpdate = true;
}

function buildGridGeometry(
  w: number,
  h: number,
  originE: number,
  originN: number,
  cellM: number,
  sampleY: (col: number, row: number) => number,
  sampleColor?: (col: number, row: number, y: number) => [number, number, number],
  skipQuad?: (col: number, row: number) => boolean
): BufferGeometry {
  const count = w * h;
  const positions = new Float32Array(count * 3);
  const colors = sampleColor ? new Float32Array(count * 3) : null;
  const indices = new Uint32Array((w - 1) * (h - 1) * 6);

  // Fill finite fallback elevation so nodata border tiles never create vertical spikes.
  let sum = 0;
  let valid = 0;
  for (let r = 0; r < h; r++) {
    for (let c = 0; c < w; c++) {
      const y = sampleY(c, r);
      if (Number.isFinite(y)) {
        sum += y;
        valid++;
      }
    }
  }
  const fallbackY = valid > 0 ? sum / valid : 250;

  let p = 0;
  for (let r = 0; r < h; r++) {
    const north = originN + (r + 0.5) * cellM;
    const zWorld = -north;
    for (let c = 0; c < w; c++) {
      const east = originE + (c + 0.5) * cellM;
      const rawY = sampleY(c, r);
      const y = Number.isFinite(rawY) ? rawY : fallbackY;
      positions[p] = east;
      positions[p + 1] = y;
      positions[p + 2] = zWorld;
      if (colors && sampleColor) {
        const [cr, cg, cb] = sampleColor(c, r, y);
        colors[p] = cr;
        colors[p + 1] = cg;
        colors[p + 2] = cb;
      }
      p += 3;
    }
  }

  let k = 0;
  for (let r = 0; r < h - 1; r++) {
    for (let c = 0; c < w - 1; c++) {
      if (skipQuad && skipQuad(c, r)) continue;
      const a = r * w + c;
      const b = a + 1;
      const d = (r + 1) * w + c;
      const e = d + 1;
      // Counter-clockwise winding when viewed from +Y (since +r moves toward -Z).
      indices[k++] = a;
      indices[k++] = b;
      indices[k++] = e;
      indices[k++] = a;
      indices[k++] = e;
      indices[k++] = d;
    }
  }

  const geo = new BufferGeometry();
  geo.setAttribute('position', new BufferAttribute(positions, 3));
  if (colors) {
    geo.setAttribute('color', new BufferAttribute(colors, 3));
  }
  geo.setIndex(new BufferAttribute(k === indices.length ? indices : indices.subarray(0, k), 1));
  geo.computeVertexNormals();
  return geo;
}

export interface TerrainMeshBundle {
  innerMesh: Mesh;
  outerMesh: Mesh | null;
  setXRay: (enabled: boolean) => void;
  dispose: () => void;
}

/**
 * Build curvature-displaced inner (5m->40m w/ DMP OK canopy outside landmark pads)
 * and outer (50m->400m bare DMR far-horizon ring) terrain meshes.
 */
export function buildTerrainMeshes(
  terrain: ViewfinderTerrainData,
  landmarkEnuPads: Array<{ e: number; n: number; radiusM: number }>,
  camXZ: CamXZUniform
): TerrainMeshBundle {
  const { innerW, innerH, innerOriginE, innerOriginN, innerCellM, innerDem, innerCanopy, innerWalk } =
    terrain;

  // Estimate min/max elevation for subtle moonlight ridge tinting.
  let minZ = Infinity;
  let maxZ = -Infinity;
  for (let i = 0; i < innerDem.length; i++) {
    const z = innerDem[i];
    if (Number.isFinite(z)) {
      if (z < minZ) minZ = z;
      if (z > maxZ) maxZ = z;
    }
  }
  const spanZ = Math.max(40, maxZ - minZ);

  const innerCanopyAttr = new Float32Array(innerW * innerH);
  const innerGeo = buildGridGeometry(
    innerW,
    innerH,
    innerOriginE,
    innerOriginN,
    innerCellM,
    (c, r) => {
      const idx = r * innerW + c;
      const z = innerDem[idx];
      if (!Number.isFinite(z)) return NaN;
      const e = innerOriginE + (c + 0.5) * innerCellM;
      const n = innerOriginN + (r + 0.5) * innerCellM;
      // Suppress coarse DMP OK canopy inside landmark pads so parametric 3D proxies sit cleanly on bare ridge.
      const inPad = landmarkEnuPads.some((pad) => {
        const de = e - pad.e;
        const dn = n - pad.n;
        return de * de + dn * dn <= pad.radiusM * pad.radiusM;
      });
      const isForest = (innerWalk[idx] & WALK_MASK.FOREST_DENSE) !== 0;
      const isWater = (innerWalk[idx] & WALK_MASK.WATER) !== 0;
      // Only add gentle capped forest canopy on the coarse 40 m mesh; never smear urban buildings across streets.
      const canopy = inPad || isWater || !isForest ? 0 : Math.min(12.0, innerCanopy[idx]);
      innerCanopyAttr[idx] = canopy;
      return z;
    },
    (c, r, y) => {
      const idx = r * innerW + c;
      const mask = innerWalk[idx];
      const normH = Math.max(0, Math.min(1, (y - minZ) / spanZ));
      if ((mask & WALK_MASK.WATER) !== 0) {
        return [0.04, 0.11, 0.21];
      }
      if ((mask & WALK_MASK.BUILDING) !== 0) {
        return [0.16 + normH * 0.08, 0.21 + normH * 0.09, 0.30 + normH * 0.11];
      }
      if ((mask & WALK_MASK.FOREST_DENSE) !== 0) {
        return [0.08 + normH * 0.05, 0.16 + normH * 0.07, 0.20 + normH * 0.08];
      }
      // Bare limestone / open terrain — cool moonlit slate gradient with ridge brightening.
      return [0.15 + normH * 0.18, 0.21 + normH * 0.20, 0.30 + normH * 0.22];
    }
  );
  innerGeo.setAttribute('canopy', new BufferAttribute(innerCanopyAttr, 1));

  const innerMat = new MeshStandardNodeMaterial({
    vertexColors: true,
    roughness: 0.94,
    metalness: 0.02,
    side: DoubleSide,
  });
  applyCurvaturePositionNode(innerMat, camXZ, true);
  applyContourEmissive(innerMat, camXZ, 1.0);
  const innerMesh = new Mesh(innerGeo, innerMat);
  innerMesh.receiveShadow = true;
  innerMesh.frustumCulled = false;

  let outerMesh: Mesh | null = null;
  let outerMat: MeshStandardNodeMaterial | null = null;
  if (terrain.hasOuter && terrain.outerDem && terrain.outerW > 1 && terrain.outerH > 1) {
    const outerDem = terrain.outerDem;
    const ow = terrain.outerW;
    const oh = terrain.outerH;
    const oOrgE = terrain.outerOriginE;
    const oOrgN = terrain.outerOriginN;
    const oCell = terrain.outerCellM;
    const inMinE = innerOriginE;
    const inMaxE = innerOriginE + innerW * innerCellM;
    const inMinN = innerOriginN;
    const inMaxN = innerOriginN + innerH * innerCellM;

    const outerGeo = buildGridGeometry(
      ow,
      oh,
      oOrgE,
      oOrgN,
      oCell,
      (c, r) => {
        const z = outerDem[r * ow + c];
        if (!Number.isFinite(z)) return NaN;
        const e = oOrgE + (c + 0.5) * oCell;
        const n = oOrgN + (r + 0.5) * oCell;
        // Depress strictly interior boundary-skirt vertices so zero overhang sits over deep inner valleys.
        const deepInside =
          e > inMinE + oCell && e < inMaxE - oCell && n > inMinN + oCell && n < inMaxN - oCell;
        return deepInside ? z - 500 : z;
      },
      undefined,
      (c, r) => {
        const e = oOrgE + (c + 1.0) * oCell;
        const n = oOrgN + (r + 1.0) * oCell;
        // Cut clean interior hole where high-res innerMesh covers the terrain completely.
        return (
          e > inMinE + innerCellM &&
          e < inMaxE - innerCellM &&
          n > inMinN + innerCellM &&
          n < inMaxN - innerCellM
        );
      }
    );

    outerMat = new MeshStandardNodeMaterial({
      color: 0x16243a,
      roughness: 0.98,
      metalness: 0.0,
      side: DoubleSide,
    });
    applyCurvaturePositionNode(outerMat, camXZ);
    applyContourEmissive(outerMat, camXZ, 0.72);
    outerMesh = new Mesh(outerGeo, outerMat);
    outerMesh.frustumCulled = false;
  }

  let xrayEnabled = false;
  const setXRay = (enabled: boolean) => {
    if (enabled === xrayEnabled) return;
    xrayEnabled = enabled;
    setMaterialXRay(innerMat, enabled);
    if (outerMat) setMaterialXRay(outerMat, enabled);
  };

  return {
    innerMesh,
    outerMesh,
    setXRay,
    dispose() {
      innerGeo.dispose();
      innerMat.dispose();
      if (outerMesh) {
        outerMesh.geometry.dispose();
        (outerMesh.material as MeshStandardNodeMaterial).dispose();
      }
    },
  };
}

/**
 * High-resolution bare terrain patch directly under the active landmark for crisp close-up telephoto framing.
 */
export function buildTargetPatchMesh(
  patch: TargetPatchData,
  camXZ: CamXZUniform,
  _landmark: LandmarkConfig
): { mesh: Mesh; setXRay: (enabled: boolean) => void; dispose: () => void } {
  const { size, originE, originN, stepM, dem } = patch;
  let minZ = Infinity;
  let maxZ = -Infinity;
  for (let i = 0; i < dem.length; i++) {
    const z = dem[i];
    if (Number.isFinite(z)) {
      if (z < minZ) minZ = z;
      if (z > maxZ) maxZ = z;
    }
  }
  const span = Math.max(20, maxZ - minZ);
  const geo = buildGridGeometry(
    size,
    size,
    originE,
    originN,
    stepM,
    (c, r) => {
      const z = dem[r * size + c];
      if (!Number.isFinite(z)) return NaN;
      // Gentle feather skirt near patch boundary so it blends into the coarser inner mesh cleanly.
      const ex = Math.min(c, size - 1 - c) / Math.max(1, size * 0.14);
      const ey = Math.min(r, size - 1 - r) / Math.max(1, size * 0.14);
      const fade = Math.min(1, Math.min(ex, ey));
      return z + (fade * 0.8 - 0.6);
    },
    (c, r, y) => {
      const t = Math.max(0, Math.min(1, (y - minZ) / span));
      void c;
      void r;
      return [0.22 + t * 0.22, 0.28 + t * 0.23, 0.37 + t * 0.24];
    }
  );
  const mat = new MeshStandardNodeMaterial({
    vertexColors: true,
    roughness: 0.9,
    metalness: 0.04,
    side: DoubleSide,
  });
  applyCurvaturePositionNode(mat, camXZ);
  applyContourEmissive(mat, camXZ, 0.95);
  const mesh = new Mesh(geo, mat);
  mesh.receiveShadow = true;
  mesh.frustumCulled = false;

  let xrayEnabled = false;
  const setXRay = (enabled: boolean) => {
    if (enabled === xrayEnabled) return;
    xrayEnabled = enabled;
    setMaterialXRay(mat, enabled);
  };

  return {
    mesh,
    setXRay,
    dispose() {
      geo.dispose();
      mat.dispose();
    },
  };
}

/**
 * Translucent cyan-silver 360° horizon silhouette ring placed at sky radius R = 55 km
 * directly from the computed `HorizonProfile` (no extra curvature drop needed).
 */
export function buildHorizonLine(profile: HorizonProfile): { line: Line; dispose: () => void } {
  const rSky = 55_000;
  const n = profile.elevations_rad.length;
  const pts = new Float32Array((n + 1) * 3);
  for (let i = 0; i <= n; i++) {
    const idx = i % n;
    const az = (idx / n) * Math.PI * 2;
    const alt = profile.elevations_rad[idx];
    const cosAlt = Math.cos(alt);
    pts[i * 3] = profile.obs_e_m + Math.sin(az) * cosAlt * rSky;
    pts[i * 3 + 1] = profile.obs_z_m + Math.sin(alt) * rSky;
    pts[i * 3 + 2] = -profile.obs_n_m - Math.cos(az) * cosAlt * rSky;
  }
  const geo = new BufferGeometry();
  geo.setAttribute('position', new BufferAttribute(pts, 3));
  const mat = new LineBasicNodeMaterial({
    color: 0x38bdf8,
    transparent: true,
    opacity: 0.78,
    depthTest: true,
    depthWrite: false,
    fog: false,
  });
  const line = new Line(geo, mat);
  line.frustumCulled = false;
  return {
    line,
    dispose() {
      geo.dispose();
      mat.dispose();
    },
  };
}
