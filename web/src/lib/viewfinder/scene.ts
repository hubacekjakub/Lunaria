import {
  BufferAttribute,
  BufferGeometry,
  DirectionalLight,
  FogExp2,
  HemisphereLight,
  LineBasicNodeMaterial,
  LineSegments,
  PCFShadowMap,
  PerspectiveCamera,
  Scene,
  Timer,
  Vector2,
  WebGPURenderer,
} from 'three/webgpu';
import { uniform } from 'three/tsl';
import type {
  CelestialBody,
  HorizonProfile,
  LandmarkConfig,
  TargetPatchData,
  TopocentricState,
  ViewfinderTerrainData,
} from '../compute/types';
import { azAltToDir, buildCelestialRig, type CelestialBundle } from './celestial';
import { getSharedGpuDevice } from './../compute/gpu-device';
import { buildLandmarkProxy, type LandmarkProxyBundle } from './landmark-proxy';
import {
  buildHorizonLine,
  buildTargetPatchMesh,
  buildTerrainMeshes,
  CURVATURE_COEFF,
  type TerrainMeshBundle,
} from './terrain-mesh';

export interface ViewfinderCameraParams {
  camE: number;
  camN: number;
  camGroundZ: number;
  targetE: number;
  targetN: number;
  targetZ: number;
  focalMm: number;
  body: CelestialBody;
  bodyState: TopocentricState | null;
  horizonProfile: HorizonProfile | null;
  showHorizonLine: boolean;
  targetBlocked?: boolean;
  terrainXRay?: boolean;
}

export class ViewfinderController {
  private renderer: WebGPURenderer | null = null;
  private scene = new Scene();
  private camera = new PerspectiveCamera(4.58, 1.5, 5, 95_000);
  private timer = new Timer();
  private camXZ = uniform(new Vector2(0, 0));

  private hemiLight = new HemisphereLight(0x8bb8e8, 0x101828, 0.85);
  private bodyLight = new DirectionalLight(0xdbeafe, 1.6);
  private celestial: CelestialBundle;
  private terrainBundle: TerrainMeshBundle | null = null;
  private patchBundle: {
    mesh: import('three/webgpu').Mesh;
    setXRay: (enabled: boolean) => void;
    dispose: () => void;
  } | null = null;
  private proxyBundle: LandmarkProxyBundle | null = null;
  private horizonBundle: { line: import('three/webgpu').Line; dispose: () => void } | null = null;
  private lastHorizonProfile: HorizonProfile | null = null;
  private ghostBeacon: LineSegments;
  private ghostBeaconGeo: BufferGeometry;
  private ghostBeaconMat: LineBasicNodeMaterial;
  private terrainXRay = false;

  private canvas: HTMLCanvasElement | null = null;
  private onContextLost: ((e: Event) => void) | null = null;
  private onContextRestored: (() => void) | null = null;

  private pendingRaf = 0;
  private initialized = false;
  private disposed = false;
  public backendLabel: 'WebGPU' | 'WebGL2' = 'WebGPU';
  public lastRenderMs = 0;

  constructor() {
    this.scene.fog = new FogExp2(0x0b1528, 0.000018);
    this.scene.add(this.hemiLight);
    this.scene.add(this.bodyLight);
    this.scene.add(this.bodyLight.target);
    this.celestial = buildCelestialRig();
    this.scene.add(this.celestial.skyDome);
    this.scene.add(this.celestial.discMesh);

    const segs = 16;
    const verts: number[] = [];
    for (let i = 0; i < segs; i++) {
      const a0 = (i / segs) * Math.PI * 2;
      const a1 = ((i + 1) / segs) * Math.PI * 2;
      verts.push(Math.cos(a0), 0, Math.sin(a0), Math.cos(a1), 0, Math.sin(a1));
    }
    // Crosshair + vertical mast so the occluded target stays readable through ridges.
    verts.push(-1.35, 0, 0, 1.35, 0, 0);
    verts.push(0, 0, -1.35, 0, 0, 1.35);
    verts.push(0, -0.35, 0, 0, 2.6, 0);
    this.ghostBeaconGeo = new BufferGeometry();
    this.ghostBeaconGeo.setAttribute('position', new BufferAttribute(new Float32Array(verts), 3));
    this.ghostBeaconMat = new LineBasicNodeMaterial({
      color: 0xfef3c7,
      transparent: true,
      opacity: 0.85,
      depthTest: false,
      depthWrite: false,
      fog: false,
    });
    this.ghostBeacon = new LineSegments(this.ghostBeaconGeo, this.ghostBeaconMat);
    this.ghostBeacon.renderOrder = 20;
    this.ghostBeacon.frustumCulled = false;
    this.ghostBeacon.visible = false;
    this.scene.add(this.ghostBeacon);
  }

  async init(
    canvas: HTMLCanvasElement,
    width: number,
    height: number,
    onContextChange?: (state: 'ok' | 'lost') => void
  ): Promise<'WebGPU' | 'WebGL2'> {
    if (this.initialized || this.disposed) return this.backendLabel;
    const shared = await getSharedGpuDevice();
    if (this.disposed) return this.backendLabel;

    const isCompactViewport = window.innerWidth <= 820;
    const renderer = new WebGPURenderer({
      canvas,
      antialias: !isCompactViewport,
      alpha: false,
      ...(shared ? { device: shared.device } : {}),
    });
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, isCompactViewport ? 1.5 : 2));
    renderer.setSize(Math.max(1, width), Math.max(1, height), false);
    renderer.shadowMap.enabled = false;
    renderer.shadowMap.type = PCFShadowMap;
    renderer.toneMappingExposure = 1.05;

    await renderer.init();
    if (this.disposed) {
      renderer.dispose();
      return this.backendLabel;
    }

    this.canvas = canvas;
    this.onContextLost = (e: Event) => {
      e.preventDefault();
      onContextChange?.('lost');
    };
    this.onContextRestored = () => {
      onContextChange?.('ok');
      this.restoreRender();
    };
    canvas.addEventListener('webglcontextlost', this.onContextLost, false);
    canvas.addEventListener('webglcontextrestored', this.onContextRestored, false);

    this.renderer = renderer;
    this.initialized = true;
    const backendName = (renderer.backend as { isWebGPUBackend?: boolean } | undefined)?.isWebGPUBackend
      ? 'WebGPU'
      : 'WebGL2';
    this.backendLabel = backendName;
    this.camera.aspect = Math.max(0.2, width / Math.max(1, height));
    this.camera.updateProjectionMatrix();
    return backendName;
  }

  setTerrain(
    terrain: ViewfinderTerrainData,
    landmarkEnuPads: Array<{ e: number; n: number; radiusM: number }>
  ): void {
    if (this.terrainBundle) {
      this.scene.remove(this.terrainBundle.innerMesh);
      if (this.terrainBundle.outerMesh) this.scene.remove(this.terrainBundle.outerMesh);
      this.terrainBundle.dispose();
      this.terrainBundle = null;
    }
    this.terrainBundle = buildTerrainMeshes(terrain, landmarkEnuPads, this.camXZ);
    this.terrainBundle.setXRay(this.terrainXRay);
    this.scene.add(this.terrainBundle.innerMesh);
    if (this.terrainBundle.outerMesh) {
      this.scene.add(this.terrainBundle.outerMesh);
    }
    this.scheduleRender();
  }

  setActiveLandmark(
    landmark: LandmarkConfig,
    anchorE: number,
    anchorN: number,
    groundZ: number,
    patch: TargetPatchData
  ): void {
    if (this.proxyBundle) {
      this.scene.remove(this.proxyBundle.group);
      this.proxyBundle.dispose();
      this.proxyBundle = null;
    }
    if (this.patchBundle) {
      this.scene.remove(this.patchBundle.mesh);
      this.patchBundle.dispose();
      this.patchBundle = null;
    }
    this.patchBundle = buildTargetPatchMesh(patch, this.camXZ, landmark);
    this.patchBundle.setXRay(this.terrainXRay);
    this.scene.add(this.patchBundle.mesh);
    this.proxyBundle = buildLandmarkProxy(landmark, anchorE, anchorN, groundZ);
    this.scene.add(this.proxyBundle.group);
    this.scheduleRender();
  }

  updateCamera(params: ViewfinderCameraParams): void {
    const obsX = params.camE;
    const obsY = params.camGroundZ + 1.7;
    const obsZ = -params.camN;

    this.camXZ.value.set(obsX, obsZ);
    this.camera.position.set(obsX, obsY, obsZ);

    const vFovDeg = (2 * Math.atan(24 / (2 * Math.max(14, params.focalMm))) * 180) / Math.PI;
    this.camera.fov = vFovDeg;
    this.camera.updateProjectionMatrix();

    // Aim camera at the curvature-adjusted landmark position so it matches exact apparent elevation.
    const de = params.targetE - params.camE;
    const dn = params.targetN - params.camN;
    const dist = Math.hypot(de, dn);
    const dropY = -CURVATURE_COEFF * (de * de + dn * dn);
    this.camera.lookAt(params.targetE, params.targetZ + dropY, -params.targetN);

    const wantXRay = params.terrainXRay ?? false;
    this.terrainXRay = wantXRay;
    this.terrainBundle?.setXRay(wantXRay);
    this.patchBundle?.setXRay(wantXRay);

    const beaconScale = Math.max(10, dist * 0.007);
    this.ghostBeacon.position.set(params.targetE, params.targetZ + dropY, -params.targetN);
    this.ghostBeacon.scale.setScalar(beaconScale);
    this.ghostBeacon.visible = params.targetBlocked === true;

    if (this.proxyBundle) {
      this.proxyBundle.updateCurvature(params.camE, params.camN);
    }

    if (params.bodyState) {
      const isSun = params.body === 'sun';
      this.bodyLight.color.setHex(isSun ? 0xffe4b5 : 0xcce4ff);
      this.bodyLight.intensity = isSun ? 2.4 : 1.35;
      this.hemiLight.color.setHex(isSun ? 0x9ec5f0 : 0x6c92c4);
      this.hemiLight.intensity = isSun ? 1.05 : 0.78;
      if (this.scene.fog instanceof FogExp2) {
        this.scene.fog.color.setHex(isSun ? 0x162235 : 0x091325);
      }

      const dir = azAltToDir(params.bodyState.azimuth_rad, Math.max(0.06, params.bodyState.alt_refracted_rad));
      this.bodyLight.position.set(obsX + dir.x * 15_000, obsY + dir.y * 15_000, obsZ + dir.z * 15_000);
      this.bodyLight.target.position.set(params.targetE, params.targetZ + dropY, -params.targetN);
      this.bodyLight.target.updateMatrixWorld();

      this.celestial.update({
        obsX,
        obsY,
        obsZ,
        body: params.body,
        bodyState: params.bodyState,
        cameraPos: this.camera.position,
      });
      this.celestial.discMesh.visible = true;
    } else {
      this.celestial.discMesh.visible = false;
    }

    if (params.horizonProfile !== this.lastHorizonProfile) {
      this.lastHorizonProfile = params.horizonProfile;
      if (this.horizonBundle) {
        this.scene.remove(this.horizonBundle.line);
        this.horizonBundle.dispose();
        this.horizonBundle = null;
      }
      if (params.horizonProfile) {
        this.horizonBundle = buildHorizonLine(params.horizonProfile);
        this.scene.add(this.horizonBundle.line);
      }
    }
    if (this.horizonBundle) {
      this.horizonBundle.line.visible = params.showHorizonLine;
    }

    this.scheduleRender();
  }

  resize(width: number, height: number): void {
    if (width < 2 || height < 2) return;
    const w = Math.round(width);
    const h = Math.round(height);
    this.camera.aspect = Math.max(0.2, w / h);
    this.camera.updateProjectionMatrix();
    if (this.renderer) {
      this.renderer.setPixelRatio(
        Math.min(window.devicePixelRatio || 1, window.innerWidth <= 820 ? 1.5 : 2)
      );
      this.renderer.setSize(w, h, false);
      this.scheduleRender();
    }
  }

  restoreRender(): void {
    this.scheduleRender();
  }

  private scheduleRender(): void {
    if (!this.initialized || this.disposed || this.pendingRaf) return;
    this.pendingRaf = requestAnimationFrame(() => {
      this.pendingRaf = 0;
      this.renderNow();
    });
  }

  renderNow(): void {
    if (!this.renderer || this.disposed) return;
    this.timer.update();
    const t0 = performance.now();
    this.renderer.render(this.scene, this.camera);
    this.lastRenderMs = performance.now() - t0;
  }

  dispose(): void {
    this.disposed = true;
    if (this.pendingRaf) {
      cancelAnimationFrame(this.pendingRaf);
      this.pendingRaf = 0;
    }
    if (this.canvas) {
      if (this.onContextLost) {
        this.canvas.removeEventListener('webglcontextlost', this.onContextLost, false);
      }
      if (this.onContextRestored) {
        this.canvas.removeEventListener('webglcontextrestored', this.onContextRestored, false);
      }
    }
    this.canvas = null;
    this.onContextLost = null;
    this.onContextRestored = null;

    this.terrainBundle?.dispose();
    this.patchBundle?.dispose();
    this.proxyBundle?.dispose();
    this.horizonBundle?.dispose();
    this.ghostBeaconGeo.dispose();
    this.ghostBeaconMat.dispose();
    this.celestial.dispose();
    this.renderer?.dispose();
    this.renderer = null;
  }
}
