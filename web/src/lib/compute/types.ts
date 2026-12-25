export type CelestialBody = 'moon' | 'sun';
export type ComputeBackend = 'WebGPU' | 'WASM CPU';
export type LandmarkCategory = 'castle' | 'peak' | 'rock' | 'tower' | 'cathedral' | 'custom';
export type PlacementMode = 'camera' | 'target';

export interface MoonPhaseInfo {
  phase_fraction: number;
  illumination: number;
  age_days: number;
  is_waxing: boolean;
  semi_diam_arcmin: number;
}

export interface HorizonWindow {
  start_t_rel_s: number;
  end_t_rel_s: number;
  peak_t_rel_s: number;
  kind: 'rise' | 'set' | 'graze';
}

export interface DayEphemerisSummary {
  day: number;
  day_start_utc_ms: number;
  moon_phase: MoonPhaseInfo;
  major_phase: 'new' | 'first_quarter' | 'full' | 'last_quarter' | null;
  rise_t_rel_s: number | null;
  set_t_rel_s: number | null;
  horizon_windows: HorizonWindow[];
  horizon_sample_count: number;
}

export interface DayAlignmentSummary {
  day: number;
  best_score: number;
  best_t_rel_s: number;
  best_dist_m: number;
  viable_samples: number;
  on_trail: boolean;
}

export interface DayEphemerisAndTrack {
  summary: DayEphemerisSummary;
  track: TrackSample[];
}

export interface MonthCalendarSweep {
  ephemeris: DayEphemerisSummary[];
  alignments: DayAlignmentSummary[];
}

export interface MagneticSnapResult {
  snapped: boolean;
  kind: 'tourist_trail' | 'path' | 'none';
  e_m: number;
  n_m: number;
  ground_z_m: number;
  dist_m: number;
  walk_mask: number;
}

export interface TrailsGeoJson {
  type: 'FeatureCollection';
  features: Array<{
    type: 'Feature';
    properties: Record<string, unknown>;
    geometry: {
      type: 'MultiLineString';
      coordinates: Array<Array<[number, number]>>;
    };
  }>;
}

export interface ParametricPrimitive {
  kind: 'box' | 'cylinder' | 'cone' | 'wall';
  e_m: number;
  n_m: number;
  base_z_offset_m: number;
  width_m: number;
  depth_m: number;
  height_m: number;
  yaw_deg: number;
}

export interface LandmarkConfig {
  id: string;
  name: string;
  category?: LandmarkCategory;
  lat_deg: number;
  lon_deg: number;
  base_elev_m: number;
  top_elev_m: number;
  default_min_dist_m: number;
  default_max_dist_m: number;
  gltf_url?: string | null;
  primitives: ParametricPrimitive[];
}

export interface PackMetadata {
  slug: string;
  name: string;
  region: string;
  attribution: string;
  source_feeds: string[];
  built_unix_s: number;
  max_canopy_cap_m: number;
  cell_pool_mode: string;
  landmarks: LandmarkConfig[];
}

export interface EnuOrigin {
  lat_deg: number;
  lon_deg: number;
  elev_orthometric_m: number;
  geoid_undulation_m: number;
}

export interface BoundsWgs84 {
  /** `[lon, lat]` corners ordered `[NW, NE, SE, SW]`. */
  quad: [[number, number], [number, number], [number, number], [number, number]];
  center: [number, number];
  inner_width: number;
  inner_height: number;
  origin_e_m: number;
  origin_n_m: number;
  cell_size_m: number;
}

export interface TrackSample {
  t_rel_s: number;
  az_rad: number;
  alt_rad: number;
  semi_diam_rad: number;
}

export interface TopocentricState {
  azimuth_rad: number;
  alt_geometric_rad: number;
  alt_refracted_rad: number;
  semi_diam_rad: number;
  distance_km: number;
  illumination: number;
  bright_limb_zenith_angle_rad: number;
}

export interface HorizonProfile {
  obs_e_m: number;
  obs_n_m: number;
  obs_z_m: number;
  bins: number;
  elevations_rad: number[];
  distances_m: number[];
}

export interface InverseParams {
  target_e_m: number;
  target_n_m: number;
  target_z_m: number;
  min_dist_m: number;
  max_dist_m: number;
  eye_height_m: number;
  refraction_k: number;
  az_tol_rad: number;
  alt_tol_rad: number;
  trails_only: boolean;
  stride: number;
  target_clearance_radius_m: number;
  sky_max_range_m: number;
}

export interface CandidateSpot {
  e_m: number;
  n_m: number;
  ground_z_m: number;
  dist_m: number;
  az_rad: number;
  target_alt_rad: number;
  t_rel_s: number;
  sky_clearance_rad: number;
  score: number;
  walk_mask: number;
}

export interface InverseResult {
  width: number;
  height: number;
  origin_e_m: number;
  origin_n_m: number;
  cell_size_m: number;
  rgba: Uint8ClampedArray;
  scores: Float32Array;
  best_t_rel_s: Float32Array;
  top_candidates: CandidateSpot[];
  backend: ComputeBackend;
  computeMs: number;
}

export interface HillshadeResult {
  width: number;
  height: number;
  rgba: Uint8ClampedArray;
}

export interface LoadedLocalityInfo {
  metadata: PackMetadata;
  origin: EnuOrigin;
  bounds: BoundsWgs84;
  backend: ComputeBackend;
  adapterName: string;
  hillshade: HillshadeResult;
  viewfinderTerrain: ViewfinderTerrainData;
}

export interface ViewfinderTerrainData {
  innerW: number;
  innerH: number;
  innerOriginE: number;
  innerOriginN: number;
  innerCellM: number;
  innerDem: Float32Array;
  innerCanopy: Float32Array;
  innerWalk: Uint8Array;
  hasOuter: boolean;
  outerW: number;
  outerH: number;
  outerOriginE: number;
  outerOriginN: number;
  outerCellM: number;
  outerDem: Float32Array | null;
}

export interface TargetPatchData {
  size: number;
  originE: number;
  originN: number;
  stepM: number;
  dem: Float32Array;
}

export interface TargetLosStatus {
  blocked: boolean;
  blockerDistM: number | null;
  maxRidgeAltDeg: number;
  targetAltDeg: number;
  deficitDeg: number; // positive when ridge/canopy rises above target
  reason: 'clear' | 'terrain' | 'canopy';
}

export const WALK_MASK = {
  WATER: 0x01,
  BUILDING: 0x02,
  HIGHWAY_RAIL: 0x04,
  ROAD_PATH: 0x08,
  FOREST_DENSE: 0x10,
  RESTRICTED: 0x20,
  TOURIST_TRAIL: 0x40,
} as const;
