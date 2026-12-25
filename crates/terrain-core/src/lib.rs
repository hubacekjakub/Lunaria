//! Pure-Rust terrain kernel: `.lpk` v1 specification constants, walkability bitmasks,
//! locality catalog config types (with oriented parametric 3D landmark proxies),
//! and Phase 1+ modules for pyramid acceleration, horizon, and inverse solving.

pub mod horizon;
pub mod inverse;
pub mod lpk;
pub mod precalc;
pub mod pyramid;
pub mod synthetic;

pub use horizon::{
    apparent_alt_rad_f32, apparent_slope_f32, compute_horizon_naive, compute_horizon_pyramid,
    line_of_sight_pyramid, march_horizon_range_pyramid, min_clearance_radius_pyramid,
    sky_clearance_rad_pyramid, upper_bound_apparent_alt_rad, upper_bound_slope, HorizonConfig,
    HorizonProfile,
};
pub use inverse::{
    angular_diff_rad, snap_camera_to_walkable_trail, solve_inverse_grid, solve_reverse_ray_1d,
    summarize_day_alignment, CandidateSpot, DayAlignmentSummary, InverseGridResult, InverseParams,
    MagneticSnapResult,
};
pub use lpk::{
    compression, section_kind, GridHeader, InnerTerrain, LocalityPack, LpkError, LpkHeader,
    LpkWriteOptions, OuterTerrain, PackMetadata, FLAG_HAS_OUTER_RING, FLAG_HAS_PREBUILT_MIPS,
    FLAG_HAS_PRECALC_LANDMARKS,
};
pub use precalc::{
    PrecalcLandmark, VisibleCellEntry, AZ_SECTOR_BINS, FAR_SKY_START_M, SKY_HORIZON_BINS,
};
pub use pyramid::{sample_bilinear, MaxMipPyramid, MipLevelMeta};

use serde::{Deserialize, Serialize};

/// Magic bytes for binary Lunaria locality pack (`.lpk` v1).
pub const LPK_MAGIC: [u8; 8] = *b"LUNARIA\0";
/// Current binary `.lpk` format version.
pub const LPK_VERSION: u16 = 1;
/// Fixed file header length (bytes).
pub const LPK_HEADER_BYTES: usize = 128;
/// Fixed `SectionEntry` TOC record length (bytes).
pub const LPK_SECTION_ENTRY_BYTES: usize = 32;
/// Fixed raster `GridHeader` prefix length (bytes).
pub const LPK_GRID_HEADER_BYTES: usize = 32;

/// Per-cell ZABAGED® walkability bitmask flags stored in `INNER_WALK_MASK_U8`.
pub mod walk_mask {
    pub const WATER: u8 = 0x01;
    pub const BUILDING: u8 = 0x02;
    pub const HIGHWAY_RAIL: u8 = 0x04;
    pub const ROAD_PATH: u8 = 0x08;
    pub const FOREST_DENSE: u8 = 0x10;
    pub const RESTRICTED: u8 = 0x20;
    /// Dedicated bit for marked KČT Czech tourist trails (`ZABAGED®` layer 150).
    pub const TOURIST_TRAIL: u8 = 0x40;

    /// Hard-excluded surfaces in default Inverse Mode scoring.
    pub const HARD_EXCLUDE_MASK: u8 = WATER | BUILDING | HIGHWAY_RAIL | RESTRICTED;
}

/// Root catalog parsed from `data/localities.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalityCatalog {
    pub localities: Vec<LocalityConfig>,
}

/// Configuration for a single Czech MVP locality.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalityConfig {
    pub slug: String,
    pub name: String,
    pub region: String,
    pub phase: u8,
    pub origin_lat_deg: f64,
    pub origin_lon_deg: f64,
    pub origin_elev_m: f64,
    pub geoid_undulation_m: f64,
    pub inner_size_m: f64,
    pub inner_cell_m: f64,
    pub outer_radius_m: f64,
    pub outer_cell_m: f64,
    pub max_canopy_cap_m: f32,
    pub description: String,
    pub landmarks: Vec<LandmarkConfig>,
}

/// Semantic category for distinct landmark icons and labels on the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LandmarkCategory {
    #[default]
    Castle,
    Peak,
    Rock,
    Tower,
    Cathedral,
    Custom,
}

/// Target landmark preset with default telephoto framing bounds and 3D proxy geometry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LandmarkConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub category: LandmarkCategory,
    pub lat_deg: f64,
    pub lon_deg: f64,
    pub base_elev_m: f64,
    pub top_elev_m: f64,
    pub default_min_dist_m: f64,
    pub default_max_dist_m: f64,
    #[serde(default)]
    pub gltf_url: Option<String>,
    pub primitives: Vec<ParametricPrimitive>,
}

/// Primitive geometry kind for lightweight oriented 3D landmark proxies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrimitiveKind {
    Box,
    Cylinder,
    Cone,
    Wall,
}

/// Single oriented primitive in local ENU meters relative to its parent landmark anchor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParametricPrimitive {
    pub kind: PrimitiveKind,
    pub e_m: f32,
    pub n_m: f32,
    pub base_z_offset_m: f32,
    pub width_m: f32,
    pub depth_m: f32,
    pub height_m: f32,
    /// Orientation clockwise from True North (degrees).
    pub yaw_deg: f32,
}

impl LocalityConfig {
    /// Convert locality origin config into an [`astro_core::EnuOrigin`].
    pub fn enu_origin(&self) -> astro_core::EnuOrigin {
        astro_core::EnuOrigin {
            lat_deg: self.origin_lat_deg,
            lon_deg: self.origin_lon_deg,
            elev_orthometric_m: self.origin_elev_m,
            geoid_undulation_m: self.geoid_undulation_m,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mvp_localities_toml() {
        let raw = include_str!("../../../data/localities.toml");
        let catalog: LocalityCatalog = toml::from_str(raw).expect("valid localities.toml");
        let slugs: Vec<&str> = catalog.localities.iter().map(|l| l.slug.as_str()).collect();
        assert_eq!(
            slugs,
            vec![
                "palava", "prague", "trosky", "landstejn", "jested", "karlstejn", "bezdez", "brno",
                "snezka", "praded", "lysahora", "radhost", "rip", "hazmburk", "milesovka",
                "kuneticka", "hluboka", "krumlov", "pernstyn", "bouzov", "buchlov", "sovinec"
            ]
        );
        for loc in &catalog.localities {
            assert!(!loc.landmarks.is_empty(), "{} needs landmarks", loc.slug);
            for lm in &loc.landmarks {
                assert!(
                    !lm.primitives.is_empty(),
                    "{}/{} needs parametric 3D proxy primitives",
                    loc.slug,
                    lm.id
                );
                assert!(lm.default_max_dist_m > lm.default_min_dist_m);
                assert!(lm.top_elev_m > lm.base_elev_m);
            }
        }
    }
}
