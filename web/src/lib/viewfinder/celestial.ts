import {
  BackSide,
  Mesh,
  MeshBasicNodeMaterial,
  PlaneGeometry,
  SphereGeometry,
  Vector3,
} from 'three/webgpu';
import {
  clamp,
  dot,
  float,
  mix,
  normalize,
  positionLocal,
  pow,
  sin,
  smoothstep,
  sqrt,
  uniform,
  uv,
  vec3,
  vec4,
} from 'three/tsl';
import type { CelestialBody, TopocentricState } from '../compute/types';

const SKY_DOME_RADIUS = 72_000;
const DISC_RADIUS_DIST = 60_000;
const QUAD_TO_DISC_SCALE = 2.6; // leaves generous halo around the true-scale angular disc

export interface CelestialBundle {
  skyDome: Mesh;
  discMesh: Mesh;
  update: (params: {
    obsX: number;
    obsY: number;
    obsZ: number;
    body: CelestialBody;
    bodyState: TopocentricState;
    cameraPos: Vector3;
  }) => void;
  dispose: () => void;
}

/**
 * Convert true-North clockwise azimuth & altitude (radians) to Three.js right-handed Y-up unit direction.
 */
export function azAltToDir(azRad: number, altRad: number, target = new Vector3()): Vector3 {
  const cosAlt = Math.cos(altRad);
  return target.set(Math.sin(azRad) * cosAlt, Math.sin(altRad), -Math.cos(azRad) * cosAlt);
}

/**
 * Build TSL atmospheric twilight/moonlight sky dome + true angular-diameter Sun/Moon disc
 * with lunar phase terminator and bright-limb zenith rotation.
 */
export function buildCelestialRig(): CelestialBundle {
  const uBodyDir = uniform(new Vector3(0, 0.08, -1));
  const uIsSun = uniform(0.0);
  const uIllum = uniform(1.0);
  const uBodyColor = uniform(new Vector3(0.996, 0.953, 0.780));
  const uHaloColor = uniform(new Vector3(0.576, 0.773, 0.992));

  // --- Sky dome (smooth moonlight/twilight zenith-to-horizon gradient + directional glow) ---
  const skyGeo = new SphereGeometry(SKY_DOME_RADIUS, 32, 20);
  const skyMat = new MeshBasicNodeMaterial({
    side: BackSide,
    depthWrite: false,
    fog: false,
  });

  const viewDir = normalize(positionLocal);
  const h = clamp(viewDir.y, 0.0, 1.0);
  const horizMix = pow(clamp(float(1.0).sub(h), 0.0001, 1.0), 2.4);
  const sunGlow = pow(clamp(dot(viewDir, uBodyDir), 0.0001, 1.0), mix(float(18.0), float(10.0), uIsSun));

  const nightZenith = vec3(0.004, 0.010, 0.028);
  const nightHorizon = vec3(0.022, 0.044, 0.088);
  const duskZenith = vec3(0.010, 0.022, 0.062);
  const duskHorizon = vec3(0.140, 0.065, 0.042);

  const zenithCol = mix(nightZenith, duskZenith, uIsSun);
  const horizonCol = mix(nightHorizon, duskHorizon, uIsSun);
  const baseSky = mix(zenithCol, horizonCol, horizMix);
  const glowCol = mix(vec3(0.045, 0.095, 0.19), vec3(0.42, 0.18, 0.06), uIsSun);
  skyMat.colorNode = baseSky.add(glowCol.mul(sunGlow.mul(0.85)));

  const skyDome = new Mesh(skyGeo, skyMat);
  skyDome.frustumCulled = false;
  skyDome.renderOrder = -10;

  // --- True angular-diameter Sun/Moon disc with phase terminator ---
  const discGeo = new PlaneGeometry(2, 2);
  const discMat = new MeshBasicNodeMaterial({
    transparent: true,
    depthTest: true,
    depthWrite: false,
    fog: false,
  });

  // Scale UV so |p| = 1.0 corresponds strictly to the true astronomical semi-diameter.
  const p = uv().sub(0.5).mul(2.0 * QUAD_TO_DISC_SCALE);
  const r2 = dot(p, p);
  const r = sqrt(r2);

  const discMask = smoothstep(float(1.04), float(0.96), r);
  const pz = sqrt(clamp(float(1.0).sub(r2), 0.0, 1.0));

  // Exact phase terminator oriented toward local +Y (rotated in world space by bright_limb_zenith_angle_rad).
  const cosPsi = clamp(uIllum.mul(2.0).sub(1.0), -1.0, 1.0);
  const sinPsi = sqrt(clamp(float(1.0).sub(cosPsi.mul(cosPsi)), 0.0, 1.0));
  const lightDot = p.y.mul(sinPsi).add(pz.mul(cosPsi));
  const litFactor = mix(smoothstep(float(-0.04), float(0.08), lightDot), float(1.0), uIsSun);

  // Subtle deterministic maria contrast for the Moon so it reads naturally at 300–600 mm.
  const mariaWave = sin(p.x.mul(3.4).add(0.8)).mul(sin(p.y.mul(2.9).sub(0.5))).mul(0.11);
  const mariaMod = mix(float(0.92).add(mariaWave), float(1.0), uIsSun);
  const limbShade = mix(float(0.76), float(1.0), pow(clamp(pz, 0.0001, 1.0), 0.45));

  const litColor = uBodyColor.mul(mariaMod).mul(limbShade).mul(mix(float(1.18), float(1.55), uIsSun));
  const earthshine = vec3(0.07, 0.11, 0.18).mul(float(1.0).sub(uIsSun));
  const faceColor = mix(earthshine, litColor, litFactor);

  // Soft atmospheric halo outside the true disc edge.
  const halo = pow(clamp(float(1.0).sub(r.div(QUAD_TO_DISC_SCALE)), 0.0001, 1.0), 3.6).mul(
    mix(float(0.38), float(0.65), uIsSun)
  );
  const finalRgb = mix(uHaloColor.mul(halo), faceColor, discMask);
  const finalAlpha = clamp(discMask.mul(mix(float(0.95), float(1.0), litFactor)).add(halo.mul(float(1.0).sub(discMask))), 0.0, 1.0);

  discMat.colorNode = vec4(finalRgb, finalAlpha);

  const discMesh = new Mesh(discGeo, discMat);
  discMesh.frustumCulled = false;
  discMesh.renderOrder = -5;

  const tmpDir = new Vector3();

  return {
    skyDome,
    discMesh,
    update({ obsX, obsY, obsZ, body, bodyState, cameraPos }) {
      skyDome.position.set(obsX, obsY, obsZ);

      const isSun = body === 'sun';
      azAltToDir(bodyState.azimuth_rad, bodyState.alt_refracted_rad, tmpDir);
      uBodyDir.value.copy(tmpDir);
      uIsSun.value = isSun ? 1.0 : 0.0;
      uIllum.value = isSun ? 1.0 : bodyState.illumination;
      if (isSun) {
        uBodyColor.value.set(1.0, 0.953, 0.769);
        uHaloColor.value.set(0.984, 0.749, 0.141);
      } else {
        uBodyColor.value.set(0.996, 0.953, 0.780);
        uHaloColor.value.set(0.576, 0.773, 0.992);
      }

      discMesh.position.set(
        obsX + tmpDir.x * DISC_RADIUS_DIST,
        obsY + tmpDir.y * DISC_RADIUS_DIST,
        obsZ + tmpDir.z * DISC_RADIUS_DIST
      );

      // True angular semi-diameter scaled to quad extent (half-width = R * tan(sd) * QUAD_TO_DISC_SCALE).
      const discHalfSize = DISC_RADIUS_DIST * Math.tan(Math.max(0.001, bodyState.semi_diam_rad)) * QUAD_TO_DISC_SCALE;
      discMesh.scale.set(discHalfSize, discHalfSize, 1);

      discMesh.lookAt(cameraPos);
      if (!isSun) {
        // Rotate CCW from local zenith by bright_limb_zenith_angle_rad.
        discMesh.rotateZ(bodyState.bright_limb_zenith_angle_rad);
      }
    },
    dispose() {
      skyGeo.dispose();
      skyMat.dispose();
      discGeo.dispose();
      discMat.dispose();
    },
  };
}
