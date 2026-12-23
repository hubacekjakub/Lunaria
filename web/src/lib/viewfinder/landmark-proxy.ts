import {
  BoxGeometry,
  ConeGeometry,
  CylinderGeometry,
  Group,
  Mesh,
  MeshStandardNodeMaterial,
} from 'three/webgpu';
import { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js';
import type { LandmarkConfig } from '../compute/types';
import { CURVATURE_COEFF } from './terrain-mesh';

export interface LandmarkProxyBundle {
  group: Group;
  anchorE: number;
  anchorN: number;
  groundZ: number;
  updateCurvature: (camE: number, camN: number) => void;
  dispose: () => void;
}

/**
 * Build an oriented parametric 3D landmark proxy (`box` | `cylinder` | `cone` | `wall`)
 * anchored at local ENU `(anchorE, groundZ, -anchorN)`, with an optional `gltf_url` override hook.
 */
export function buildLandmarkProxy(
  landmark: LandmarkConfig,
  anchorE: number,
  anchorN: number,
  groundZ: number
): LandmarkProxyBundle {
  const group = new Group();
  group.name = `landmark-${landmark.id}`;
  group.position.set(anchorE, groundZ, -anchorN);

  const wallMat = new MeshStandardNodeMaterial({
    color: 0x64748b,
    roughness: 0.85,
    metalness: 0.08,
    emissive: 0x162436,
    emissiveIntensity: 0.55,
  });
  const spireMat = new MeshStandardNodeMaterial({
    color: 0x8ea4bf,
    roughness: 0.72,
    metalness: 0.14,
    emissive: 0x1e334d,
    emissiveIntensity: 0.65,
  });

  const disposables: Array<{ dispose: () => void }> = [wallMat, spireMat];

  for (const prim of landmark.primitives) {
    let geo;
    let mat = wallMat;
    if (prim.kind === 'cylinder') {
      const r = Math.max(0.5, prim.width_m * 0.5);
      geo = new CylinderGeometry(r, r * 1.05, Math.max(1, prim.height_m), 16);
    } else if (prim.kind === 'cone') {
      const r = Math.max(0.5, prim.width_m * 0.5);
      geo = new ConeGeometry(r, Math.max(1, prim.height_m), 12);
      mat = spireMat;
    } else {
      geo = new BoxGeometry(
        Math.max(0.5, prim.width_m),
        Math.max(1, prim.height_m),
        Math.max(0.5, prim.depth_m)
      );
    }
    disposables.push(geo);

    const mesh = new Mesh(geo, mat);
    mesh.castShadow = true;
    mesh.receiveShadow = true;
    mesh.position.set(prim.e_m, prim.base_z_offset_m + prim.height_m * 0.5, -prim.n_m);
    // True-North clockwise yaw -> negative rotation around Three.js +Y axis.
    mesh.rotation.y = (-prim.yaw_deg * Math.PI) / 180;
    group.add(mesh);
  }

  // Optional custom glTF override hook (keeps parametric silhouette immediately visible while loading).
  let disposed = false;
  if (landmark.gltf_url) {
    const loader = new GLTFLoader();
    loader.load(
      landmark.gltf_url,
      (gltf) => {
        if (disposed) return;
        group.clear();
        group.add(gltf.scene);
      },
      undefined,
      () => {
        // Keep parametric proxy if optional glTF fails to load.
      }
    );
  }

  return {
    group,
    anchorE,
    anchorN,
    groundZ,
    updateCurvature(camE: number, camN: number) {
      const de = anchorE - camE;
      const dn = anchorN - camN;
      const dropY = -CURVATURE_COEFF * (de * de + dn * dn);
      group.position.set(anchorE, groundZ + dropY, -anchorN);
    },
    dispose() {
      disposed = true;
      for (const d of disposables) {
        d.dispose();
      }
    },
  };
}
