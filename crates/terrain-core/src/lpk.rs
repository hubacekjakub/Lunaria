//! Binary `.lpk` v1 locality pack codec and runtime `LocalityPack` container.
//!
//! Layout (little-endian, 8-byte aligned section payloads):
//! - File header: 128 bytes (`LUNARIA\0` magic, version 1, flags, CRC32, slug, origin, TOC)
//! - TOC: `section_count × 32` bytes (`SectionEntry`)
//! - Payloads: each raster section begins with a 32-byte `GridHeader` followed by data.
//!   Compression (`compression = 1`) uses pure-Rust Zstd (`ruzstd`) so native and WASM
//!   share one zero-FFI decoder.

use std::io::Read;

use astro_core::EnuOrigin;
use ruzstd::{
    decoding::StreamingDecoder,
    encoding::{compress_to_vec, CompressionLevel},
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    pyramid::{sample_bilinear, MaxMipPyramid},
    LandmarkConfig, LPK_GRID_HEADER_BYTES, LPK_HEADER_BYTES, LPK_MAGIC, LPK_SECTION_ENTRY_BYTES,
    LPK_VERSION,
};

/// Header flag indicating an outer horizon ring (`OUTER_DEM_Q16`) is present.
pub const FLAG_HAS_OUTER_RING: u16 = 1 << 0;
/// Header flag indicating prebuilt max-mip pyramids are stored inside the file.
pub const FLAG_HAS_PREBUILT_MIPS: u16 = 1 << 1;

/// Section kind identifiers stored in `SectionEntry.kind`.
pub mod section_kind {
    pub const INNER_DEM_Q16: u16 = 1;
    pub const INNER_DEM_F32: u16 = 2;
    pub const INNER_CANOPY_U16_DM: u16 = 3;
    pub const INNER_WALK_MASK_U8: u16 = 4;
    pub const INNER_MAX_MIP_F32: u16 = 5;
    pub const OUTER_DEM_Q16: u16 = 6;
    pub const OUTER_MAX_MIP_F32: u16 = 7;
    pub const METADATA_JSON: u16 = 8;
    /// Compact row-wise ZigZag delta + byte-plane split `u16` DEM (`0.10 m` default).
    pub const INNER_DEM_Q16_DELTA: u16 = 9;
    /// Compact `u8` peak canopy obstruction height in whole meters (`0..=255 m`).
    pub const INNER_CANOPY_U8_M: u16 = 10;
    /// Compact row-wise ZigZag delta + byte-plane split outer `u16` DEM (`0.50 m` default).
    pub const OUTER_DEM_Q16_DELTA: u16 = 11;
}

/// Compression codes stored in `SectionEntry.compression`.
pub mod compression {
    pub const NONE: u16 = 0;
    pub const ZSTD: u16 = 1;
}

/// Errors produced while decoding or encoding `.lpk` v1 files.
#[derive(Debug, Error)]
pub enum LpkError {
    #[error("file too short: expected at least {expected} bytes, got {actual}")]
    Truncated { expected: usize, actual: usize },
    #[error("invalid LPK magic bytes")]
    InvalidMagic,
    #[error("unsupported LPK version {0} (expected {LPK_VERSION})")]
    UnsupportedVersion(u16),
    #[error("header CRC32 mismatch (stored {stored:#010x}, computed {computed:#010x})")]
    HeaderCrcMismatch { stored: u32, computed: u32 },
    #[error("section {kind} CRC32 mismatch (stored {stored:#010x}, computed {computed:#010x})")]
    SectionCrcMismatch { kind: u16, stored: u32, computed: u32 },
    #[error("unsupported compression code {0}")]
    UnsupportedCompression(u16),
    #[error("zstd decompression failed: {0}")]
    Decompress(String),
    #[error("missing required section kind {0}")]
    MissingSection(u16),
    #[error("invalid section payload length for kind {kind}: expected {expected}, got {actual}")]
    InvalidPayloadLen {
        kind: u16,
        expected: usize,
        actual: usize,
    },
    #[error("metadata JSON error: {0}")]
    MetadataJson(#[from] serde_json::Error),
    #[error("invalid UTF-8 string in header: {0}")]
    Utf8(#[from] std::str::Utf8Error),
}

/// Fixed 32-byte raster header preceding every raster section payload.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GridHeader {
    pub width: u32,
    pub height: u32,
    pub origin_e_m: f32,
    pub origin_n_m: f32,
    pub cell_size_m: f32,
    pub z_base_m: f32,
    pub z_scale_m: f32,
    pub mip_levels: u32,
}

impl GridHeader {
    pub fn cell_count(&self) -> usize {
        (self.width as usize) * (self.height as usize)
    }

    pub fn max_e_m(&self) -> f32 {
        self.origin_e_m + (self.width as f32) * self.cell_size_m
    }

    pub fn max_n_m(&self) -> f32 {
        self.origin_n_m + (self.height as f32) * self.cell_size_m
    }

    #[inline]
    pub fn col_to_e(&self, col: usize) -> f32 {
        self.origin_e_m + (col as f32 + 0.5) * self.cell_size_m
    }

    #[inline]
    pub fn row_to_n(&self, row: usize) -> f32 {
        self.origin_n_m + (row as f32 + 0.5) * self.cell_size_m
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&self.origin_e_m.to_le_bytes());
        out.extend_from_slice(&self.origin_n_m.to_le_bytes());
        out.extend_from_slice(&self.cell_size_m.to_le_bytes());
        out.extend_from_slice(&self.z_base_m.to_le_bytes());
        out.extend_from_slice(&self.z_scale_m.to_le_bytes());
        out.extend_from_slice(&self.mip_levels.to_le_bytes());
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LpkError> {
        if bytes.len() < LPK_GRID_HEADER_BYTES {
            return Err(LpkError::Truncated {
                expected: LPK_GRID_HEADER_BYTES,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            width: read_u32(bytes, 0),
            height: read_u32(bytes, 4),
            origin_e_m: read_f32(bytes, 8),
            origin_n_m: read_f32(bytes, 12),
            cell_size_m: read_f32(bytes, 16),
            z_base_m: read_f32(bytes, 20),
            z_scale_m: read_f32(bytes, 24),
            mip_levels: read_u32(bytes, 28),
        })
    }
}

/// Metadata stored in `METADATA_JSON` (section kind 8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackMetadata {
    pub slug: String,
    pub name: String,
    pub region: String,
    pub attribution: String,
    pub source_feeds: Vec<String>,
    pub built_unix_s: i64,
    pub max_canopy_cap_m: f32,
    pub cell_pool_mode: String,
    pub landmarks: Vec<LandmarkConfig>,
}

/// High-resolution inner terrain grid (bare DEM, `DMP OK` obstruction, walk mask, pyramids).
#[derive(Debug, Clone)]
pub struct InnerTerrain {
    pub header: GridHeader,
    pub dem_m: Vec<f32>,
    pub canopy_m: Vec<f32>,
    pub walk_mask: Vec<u8>,
    /// Conservative max-mip pyramid over `dem_m + canopy_m`.
    pub surface_pyramid: MaxMipPyramid,
    /// Conservative max-mip pyramid over bare `dem_m` only.
    pub bare_pyramid: MaxMipPyramid,
}

impl InnerTerrain {
    /// Construct inner terrain and build both surface and bare max-mip pyramids.
    pub fn new(header: GridHeader, dem_m: Vec<f32>, canopy_m: Vec<f32>, walk_mask: Vec<u8>) -> Self {
        let count = header.cell_count();
        assert_eq!(dem_m.len(), count);
        assert_eq!(canopy_m.len(), count);
        assert_eq!(walk_mask.len(), count);

        let mut surface = Vec::with_capacity(count);
        for (&d, &c) in dem_m.iter().zip(canopy_m.iter()) {
            if d.is_finite() {
                surface.push(d + if c.is_finite() { c.max(0.0) } else { 0.0 });
            } else {
                surface.push(f32::NAN);
            }
        }
        let surface_pyramid = MaxMipPyramid::build(&surface, header.width, header.height);
        let bare_pyramid = MaxMipPyramid::build(&dem_m, header.width, header.height);

        Self {
            header,
            dem_m,
            canopy_m,
            walk_mask,
            surface_pyramid,
            bare_pyramid,
        }
    }

    #[inline]
    pub fn sample_ground_z(&self, e_m: f32, n_m: f32) -> Option<f32> {
        sample_bilinear(
            &self.dem_m,
            self.header.width,
            self.header.height,
            self.header.origin_e_m,
            self.header.origin_n_m,
            self.header.cell_size_m,
            e_m,
            n_m,
        )
    }

    #[inline]
    pub fn sample_surface_z(&self, e_m: f32, n_m: f32) -> Option<f32> {
        let g = self.sample_ground_z(e_m, n_m)?;
        let c = sample_bilinear(
            &self.canopy_m,
            self.header.width,
            self.header.height,
            self.header.origin_e_m,
            self.header.origin_n_m,
            self.header.cell_size_m,
            e_m,
            n_m,
        )
        .unwrap_or(0.0);
        Some(g + c.max(0.0))
    }

    #[inline]
    pub fn walk_mask_at(&self, e_m: f32, n_m: f32) -> u8 {
        let col = ((e_m - self.header.origin_e_m) / self.header.cell_size_m).floor() as isize;
        let row = ((n_m - self.header.origin_n_m) / self.header.cell_size_m).floor() as isize;
        if col < 0 || row < 0 || col >= self.header.width as isize || row >= self.header.height as isize {
            return 0;
        }
        self.walk_mask[row as usize * self.header.width as usize + col as usize]
    }
}

/// Coarse outer horizon ring (`DMR 4G` bare terrain only, e.g. 50 m cell size).
#[derive(Debug, Clone)]
pub struct OuterTerrain {
    pub header: GridHeader,
    pub dem_m: Vec<f32>,
    pub pyramid: MaxMipPyramid,
}

impl OuterTerrain {
    pub fn new(header: GridHeader, dem_m: Vec<f32>) -> Self {
        assert_eq!(dem_m.len(), header.cell_count());
        let pyramid = MaxMipPyramid::build(&dem_m, header.width, header.height);
        Self {
            header,
            dem_m,
            pyramid,
        }
    }

    #[inline]
    pub fn sample_ground_z(&self, e_m: f32, n_m: f32) -> Option<f32> {
        sample_bilinear(
            &self.dem_m,
            self.header.width,
            self.header.height,
            self.header.origin_e_m,
            self.header.origin_n_m,
            self.header.cell_size_m,
            e_m,
            n_m,
        )
    }
}

/// Loaded runtime locality pack containing ENU terrain, obstruction, walkability, and metadata.
#[derive(Debug, Clone)]
pub struct LocalityPack {
    pub slug: String,
    pub origin: EnuOrigin,
    pub built_unix_s: i64,
    pub metadata: PackMetadata,
    pub inner: InnerTerrain,
    pub outer: Option<OuterTerrain>,
}

/// Encoding options for writing `.lpk` v1 files.
#[derive(Debug, Clone, Copy)]
pub struct LpkWriteOptions {
    pub compress_zstd: bool,
    pub dem_q16_scale_m: f32,
    /// When `true`, emit compact ZigZag row-delta byte-plane DEM (`9`/`11`) and `u8` canopy (`10`).
    pub compact_delta: bool,
}

impl Default for LpkWriteOptions {
    fn default() -> Self {
        Self {
            compress_zstd: true,
            dem_q16_scale_m: 0.10,
            compact_delta: true,
        }
    }
}

/// Summary header metadata decoded from the first 128 bytes without unpacking rasters.
#[derive(Debug, Clone)]
pub struct LpkHeader {
    pub version: u16,
    pub flags: u16,
    pub slug: String,
    pub origin: EnuOrigin,
    pub toc_offset: u64,
    pub section_count: u32,
    pub built_unix_s: i64,
}

#[derive(Debug, Clone, Copy)]
struct SectionEntry {
    kind: u16,
    compression: u16,
    crc32: u32,
    offset: u64,
    stored_len: u64,
    raw_len: u64,
}

impl LocalityPack {
    /// Sample bare terrain elevation anywhere in the inner core or outer ring.
    pub fn sample_ground_z(&self, e_m: f32, n_m: f32) -> Option<f32> {
        self.inner
            .sample_ground_z(e_m, n_m)
            .or_else(|| self.outer.as_ref().and_then(|o| o.sample_ground_z(e_m, n_m)))
    }

    /// Encode this pack into the `.lpk` v1 binary format.
    pub fn to_bytes(&self, opts: LpkWriteOptions) -> Result<Vec<u8>, LpkError> {
        let mut sections: Vec<(u16, Vec<u8>)> = Vec::with_capacity(5);

        if opts.compact_delta {
            sections.push((
                section_kind::INNER_DEM_Q16_DELTA,
                encode_dem_q16_delta(&self.inner.header, &self.inner.dem_m, opts.dem_q16_scale_m),
            ));
            sections.push((
                section_kind::INNER_CANOPY_U8_M,
                encode_canopy_u8_m(&self.inner.header, &self.inner.canopy_m),
            ));
        } else {
            sections.push((
                section_kind::INNER_DEM_Q16,
                encode_dem_q16(&self.inner.header, &self.inner.dem_m, opts.dem_q16_scale_m),
            ));
            sections.push((
                section_kind::INNER_CANOPY_U16_DM,
                encode_canopy_u16_dm(&self.inner.header, &self.inner.canopy_m),
            ));
        }
        sections.push((
            section_kind::INNER_WALK_MASK_U8,
            encode_walk_mask(&self.inner.header, &self.inner.walk_mask),
        ));

        let mut flags = 0u16;
        if let Some(outer) = &self.outer {
            flags |= FLAG_HAS_OUTER_RING;
            if opts.compact_delta {
                sections.push((
                    section_kind::OUTER_DEM_Q16_DELTA,
                    encode_dem_q16_delta(&outer.header, &outer.dem_m, opts.dem_q16_scale_m.max(0.5)),
                ));
            } else {
                sections.push((
                    section_kind::OUTER_DEM_Q16,
                    encode_dem_q16(&outer.header, &outer.dem_m, opts.dem_q16_scale_m),
                ));
            }
        }

        let meta_bytes = serde_json::to_vec(&self.metadata)?;
        sections.push((section_kind::METADATA_JSON, meta_bytes));

        let mut toc = Vec::with_capacity(sections.len());
        let mut payload_buf = Vec::new();
        let toc_offset = LPK_HEADER_BYTES as u64;
        let data_start = LPK_HEADER_BYTES + sections.len() * LPK_SECTION_ENTRY_BYTES;
        let mut cursor = align_up_8(data_start);
        payload_buf.resize(cursor - data_start, 0);

        for (kind, raw) in sections {
            let raw_len = raw.len() as u64;
            let (comp_code, stored) = if opts.compress_zstd {
                let c = compress_to_vec(raw.as_slice(), CompressionLevel::Fastest);
                if c.len() < raw.len() {
                    (compression::ZSTD, c)
                } else {
                    (compression::NONE, raw)
                }
            } else {
                (compression::NONE, raw)
            };

            let crc32 = crc32fast::hash(&stored);
            let stored_len = stored.len() as u64;
            let offset = cursor as u64;

            payload_buf.extend_from_slice(&stored);
            let padded_end = align_up_8(cursor + stored.len());
            payload_buf.resize(payload_buf.len() + (padded_end - (cursor + stored.len())), 0);
            cursor = padded_end;

            toc.push(SectionEntry {
                kind,
                compression: comp_code,
                crc32,
                offset,
                stored_len,
                raw_len,
            });
        }

        // Build 128-byte header with CRC32 computed over zeroed checksum field.
        let mut header = [0u8; LPK_HEADER_BYTES];
        header[0x00..0x08].copy_from_slice(&LPK_MAGIC);
        header[0x08..0x0A].copy_from_slice(&LPK_VERSION.to_le_bytes());
        header[0x0A..0x0C].copy_from_slice(&flags.to_le_bytes());
        // 0x0C..0x10 left zero for CRC calculation
        let slug_bytes = self.slug.as_bytes();
        let copy_len = slug_bytes.len().min(32);
        header[0x10..0x10 + copy_len].copy_from_slice(&slug_bytes[..copy_len]);
        header[0x30..0x38].copy_from_slice(&self.origin.lat_deg.to_le_bytes());
        header[0x38..0x40].copy_from_slice(&self.origin.lon_deg.to_le_bytes());
        header[0x40..0x48].copy_from_slice(&self.origin.elev_orthometric_m.to_le_bytes());
        header[0x48..0x50].copy_from_slice(&self.origin.geoid_undulation_m.to_le_bytes());
        header[0x50..0x58].copy_from_slice(&toc_offset.to_le_bytes());
        header[0x58..0x5C].copy_from_slice(&(toc.len() as u32).to_le_bytes());
        header[0x60..0x68].copy_from_slice(&self.built_unix_s.to_le_bytes());

        let header_crc = crc32fast::hash(&header);
        header[0x0C..0x10].copy_from_slice(&header_crc.to_le_bytes());

        let mut out = Vec::with_capacity(cursor);
        out.extend_from_slice(&header);
        for entry in &toc {
            out.extend_from_slice(&entry.kind.to_le_bytes());
            out.extend_from_slice(&entry.compression.to_le_bytes());
            out.extend_from_slice(&entry.crc32.to_le_bytes());
            out.extend_from_slice(&entry.offset.to_le_bytes());
            out.extend_from_slice(&entry.stored_len.to_le_bytes());
            out.extend_from_slice(&entry.raw_len.to_le_bytes());
        }
        out.extend_from_slice(&payload_buf);
        Ok(out)
    }

    /// Decode and verify an `.lpk` v1 binary buffer, rebuilding max-mip pyramids on load.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LpkError> {
        let header = parse_header(bytes)?;
        let toc_start = header.toc_offset as usize;
        let toc_end = toc_start + (header.section_count as usize) * LPK_SECTION_ENTRY_BYTES;
        if bytes.len() < toc_end {
            return Err(LpkError::Truncated {
                expected: toc_end,
                actual: bytes.len(),
            });
        }

        let mut entries = Vec::with_capacity(header.section_count as usize);
        for i in 0..header.section_count as usize {
            let s = &bytes[toc_start + i * LPK_SECTION_ENTRY_BYTES..];
            entries.push(SectionEntry {
                kind: read_u16(s, 0),
                compression: read_u16(s, 2),
                crc32: read_u32(s, 4),
                offset: read_u64(s, 8),
                stored_len: read_u64(s, 16),
                raw_len: read_u64(s, 24),
            });
        }

        let find_section = |kind: u16| -> Option<SectionEntry> {
            entries.iter().copied().find(|e| e.kind == kind)
        };

        let (inner_hdr, inner_dem) =
            if let Some(entry) = find_section(section_kind::INNER_DEM_Q16_DELTA) {
                let raw = read_section_bytes(bytes, entry)?;
                decode_dem_q16_delta(entry.kind, &raw)?
            } else if let Some(entry) = find_section(section_kind::INNER_DEM_Q16) {
                let raw = read_section_bytes(bytes, entry)?;
                decode_dem_q16(entry.kind, &raw)?
            } else if let Some(entry) = find_section(section_kind::INNER_DEM_F32) {
                let raw = read_section_bytes(bytes, entry)?;
                decode_dem_f32(entry.kind, &raw)?
            } else {
                return Err(LpkError::MissingSection(section_kind::INNER_DEM_Q16));
            };

        let (_, inner_canopy) =
            if let Some(entry) = find_section(section_kind::INNER_CANOPY_U8_M) {
                decode_canopy_u8_m(entry.kind, &read_section_bytes(bytes, entry)?)?
            } else if let Some(entry) = find_section(section_kind::INNER_CANOPY_U16_DM) {
                decode_canopy_u16_dm(entry.kind, &read_section_bytes(bytes, entry)?)?
            } else {
                return Err(LpkError::MissingSection(section_kind::INNER_CANOPY_U16_DM));
            };

        let mask_entry = find_section(section_kind::INNER_WALK_MASK_U8)
            .ok_or(LpkError::MissingSection(section_kind::INNER_WALK_MASK_U8))?;
        let (_, inner_mask) =
            decode_walk_mask(mask_entry.kind, &read_section_bytes(bytes, mask_entry)?)?;

        let outer = if let Some(entry) = find_section(section_kind::OUTER_DEM_Q16_DELTA) {
            let raw = read_section_bytes(bytes, entry)?;
            let (outer_hdr, outer_dem) = decode_dem_q16_delta(entry.kind, &raw)?;
            Some(OuterTerrain::new(outer_hdr, outer_dem))
        } else if let Some(entry) = find_section(section_kind::OUTER_DEM_Q16) {
            let raw = read_section_bytes(bytes, entry)?;
            let (outer_hdr, outer_dem) = decode_dem_q16(entry.kind, &raw)?;
            Some(OuterTerrain::new(outer_hdr, outer_dem))
        } else {
            None
        };

        let meta_entry = find_section(section_kind::METADATA_JSON)
            .ok_or(LpkError::MissingSection(section_kind::METADATA_JSON))?;
        let meta_raw = read_section_bytes(bytes, meta_entry)?;
        let metadata: PackMetadata = serde_json::from_slice(&meta_raw)?;

        let inner = InnerTerrain::new(inner_hdr, inner_dem, inner_canopy, inner_mask);

        Ok(Self {
            slug: header.slug,
            origin: header.origin,
            built_unix_s: header.built_unix_s,
            metadata,
            inner,
            outer,
        })
    }
}

/// Validate and parse only the 128-byte `.lpk` v1 header (useful for `Range` requests).
pub fn parse_header(bytes: &[u8]) -> Result<LpkHeader, LpkError> {
    if bytes.len() < LPK_HEADER_BYTES {
        return Err(LpkError::Truncated {
            expected: LPK_HEADER_BYTES,
            actual: bytes.len(),
        });
    }
    if bytes[0x00..0x08] != LPK_MAGIC {
        return Err(LpkError::InvalidMagic);
    }
    let version = read_u16(bytes, 0x08);
    if version != LPK_VERSION {
        return Err(LpkError::UnsupportedVersion(version));
    }
    let flags = read_u16(bytes, 0x0A);
    let stored_crc = read_u32(bytes, 0x0C);
    let mut header_copy = [0u8; LPK_HEADER_BYTES];
    header_copy.copy_from_slice(&bytes[..LPK_HEADER_BYTES]);
    header_copy[0x0C..0x10].fill(0);
    let computed_crc = crc32fast::hash(&header_copy);
    if stored_crc != computed_crc {
        return Err(LpkError::HeaderCrcMismatch {
            stored: stored_crc,
            computed: computed_crc,
        });
    }

    let slug_slice = &bytes[0x10..0x30];
    let nul_pos = slug_slice.iter().position(|&b| b == 0).unwrap_or(32);
    let slug = std::str::from_utf8(&slug_slice[..nul_pos])?.to_string();

    Ok(LpkHeader {
        version,
        flags,
        slug,
        origin: EnuOrigin {
            lat_deg: read_f64(bytes, 0x30),
            lon_deg: read_f64(bytes, 0x38),
            elev_orthometric_m: read_f64(bytes, 0x40),
            geoid_undulation_m: read_f64(bytes, 0x48),
        },
        toc_offset: read_u64(bytes, 0x50),
        section_count: read_u32(bytes, 0x58),
        built_unix_s: read_i64(bytes, 0x60),
    })
}

fn read_section_bytes(file: &[u8], entry: SectionEntry) -> Result<Vec<u8>, LpkError> {
    let start = entry.offset as usize;
    let end = start + entry.stored_len as usize;
    if file.len() < end {
        return Err(LpkError::Truncated {
            expected: end,
            actual: file.len(),
        });
    }
    let stored = &file[start..end];
    let computed_crc = crc32fast::hash(stored);
    if computed_crc != entry.crc32 {
        return Err(LpkError::SectionCrcMismatch {
            kind: entry.kind,
            stored: entry.crc32,
            computed: computed_crc,
        });
    }

    match entry.compression {
        compression::NONE => Ok(stored.to_vec()),
        compression::ZSTD => {
            let mut decoder =
                StreamingDecoder::new(stored).map_err(|e| LpkError::Decompress(e.to_string()))?;
            let mut raw = Vec::with_capacity(entry.raw_len as usize);
            decoder
                .read_to_end(&mut raw)
                .map_err(|e| LpkError::Decompress(e.to_string()))?;
            if raw.len() != entry.raw_len as usize {
                return Err(LpkError::InvalidPayloadLen {
                    kind: entry.kind,
                    expected: entry.raw_len as usize,
                    actual: raw.len(),
                });
            }
            Ok(raw)
        }
        other => Err(LpkError::UnsupportedCompression(other)),
    }
}

fn encode_dem_q16(base_hdr: &GridHeader, dem_m: &[f32], default_scale_m: f32) -> Vec<u8> {
    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    for &z in dem_m {
        if z.is_finite() {
            min_z = min_z.min(z);
            max_z = max_z.max(z);
        }
    }
    let (z_base, z_scale) = if !min_z.is_finite() {
        (0.0, default_scale_m)
    } else {
        let range = (max_z - min_z).max(0.0);
        let min_scale_for_range = range / 65534.0;
        let scale = default_scale_m.max(min_scale_for_range);
        (min_z, scale)
    };

    let hdr = GridHeader {
        z_base_m: z_base,
        z_scale_m: z_scale,
        mip_levels: 1,
        ..*base_hdr
    };
    let mut out = Vec::with_capacity(LPK_GRID_HEADER_BYTES + dem_m.len() * 2);
    hdr.encode(&mut out);
    for &z in dem_m {
        let q = if z.is_finite() {
            let v = ((z - z_base) / z_scale).round().clamp(0.0, 65534.0);
            v as u16
        } else {
            u16::MAX
        };
        out.extend_from_slice(&q.to_le_bytes());
    }
    out
}

fn decode_dem_q16(kind: u16, raw: &[u8]) -> Result<(GridHeader, Vec<f32>), LpkError> {
    let hdr = GridHeader::decode(raw)?;
    let count = hdr.cell_count();
    let expected = LPK_GRID_HEADER_BYTES + count * 2;
    if raw.len() != expected {
        return Err(LpkError::InvalidPayloadLen {
            kind,
            expected,
            actual: raw.len(),
        });
    }
    let mut out = Vec::with_capacity(count);
    for chunk in raw[LPK_GRID_HEADER_BYTES..].chunks_exact(2) {
        let q = u16::from_le_bytes([chunk[0], chunk[1]]);
        if q == u16::MAX {
            out.push(f32::NAN);
        } else {
            out.push(hdr.z_base_m + (q as f32) * hdr.z_scale_m);
        }
    }
    Ok((hdr, out))
}

/// Encode quantized DEM as row-wise ZigZag signed 16-bit deltas split into `[lo_plane..., hi_plane...]`.
/// Preserves exact `u16::MAX` NaN sentinel as a separate rare-delta sentinel when encountered:
/// since all real elevations are quantized to `0..=65533`, `q == 65534` encodes NaN directly
/// with zero bit-loss.
fn encode_dem_q16_delta(base_hdr: &GridHeader, dem_m: &[f32], default_scale_m: f32) -> Vec<u8> {
    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    for &z in dem_m {
        if z.is_finite() {
            min_z = min_z.min(z);
            max_z = max_z.max(z);
        }
    }
    let (z_base, z_scale) = if !min_z.is_finite() {
        (0.0, default_scale_m)
    } else {
        let range = (max_z - min_z).max(0.0);
        let min_scale_for_range = range / 65533.0;
        let scale = default_scale_m.max(min_scale_for_range);
        (min_z, scale)
    };

    let w = base_hdr.width as usize;
    let h = base_hdr.height as usize;
    let count = w * h;
    let hdr = GridHeader {
        z_base_m: z_base,
        z_scale_m: z_scale,
        mip_levels: 1,
        ..*base_hdr
    };

    let mut out = Vec::with_capacity(LPK_GRID_HEADER_BYTES + count * 2);
    hdr.encode(&mut out);
    let mut lo = vec![0u8; count];
    let mut hi = vec![0u8; count];

    for y in 0..h {
        let mut prev: u16 = 0;
        let row_off = y * w;
        for x in 0..w {
            let z = dem_m[row_off + x];
            let q = if z.is_finite() {
                ((z - z_base) / z_scale).round().clamp(0.0, 65533.0) as u16
            } else {
                65534u16
            };
            let diff = q.wrapping_sub(prev) as i16;
            let zz = ((diff << 1) ^ (diff >> 15)) as u16;
            lo[row_off + x] = (zz & 0xFF) as u8;
            hi[row_off + x] = (zz >> 8) as u8;
            prev = q;
        }
    }
    out.extend_from_slice(&lo);
    out.extend_from_slice(&hi);
    out
}

fn decode_dem_q16_delta(kind: u16, raw: &[u8]) -> Result<(GridHeader, Vec<f32>), LpkError> {
    let hdr = GridHeader::decode(raw)?;
    let w = hdr.width as usize;
    let h = hdr.height as usize;
    let count = w * h;
    let expected = LPK_GRID_HEADER_BYTES + count * 2;
    if raw.len() != expected {
        return Err(LpkError::InvalidPayloadLen {
            kind,
            expected,
            actual: raw.len(),
        });
    }
    let lo = &raw[LPK_GRID_HEADER_BYTES..LPK_GRID_HEADER_BYTES + count];
    let hi = &raw[LPK_GRID_HEADER_BYTES + count..];
    let mut out = Vec::with_capacity(count);
    for y in 0..h {
        let mut prev: u16 = 0;
        let row_off = y * w;
        for x in 0..w {
            let zz = (lo[row_off + x] as u16) | ((hi[row_off + x] as u16) << 8);
            let diff = ((zz >> 1) as i16) ^ -((zz & 1) as i16);
            let q = prev.wrapping_add(diff as u16);
            prev = q;
            if q >= 65534u16 {
                out.push(f32::NAN);
            } else {
                out.push(hdr.z_base_m + (q as f32) * hdr.z_scale_m);
            }
        }
    }
    Ok((hdr, out))
}

fn encode_canopy_u8_m(base_hdr: &GridHeader, canopy_m: &[f32]) -> Vec<u8> {
    let hdr = GridHeader {
        z_base_m: 0.0,
        z_scale_m: 1.0,
        mip_levels: 1,
        ..*base_hdr
    };
    let mut out = Vec::with_capacity(LPK_GRID_HEADER_BYTES + canopy_m.len());
    hdr.encode(&mut out);
    for &h in canopy_m {
        let q = if h.is_finite() {
            h.max(0.0).round().clamp(0.0, 255.0) as u8
        } else {
            0
        };
        out.push(q);
    }
    out
}

fn decode_canopy_u8_m(kind: u16, raw: &[u8]) -> Result<(GridHeader, Vec<f32>), LpkError> {
    let hdr = GridHeader::decode(raw)?;
    let count = hdr.cell_count();
    let expected = LPK_GRID_HEADER_BYTES + count;
    if raw.len() != expected {
        return Err(LpkError::InvalidPayloadLen {
            kind,
            expected,
            actual: raw.len(),
        });
    }
    let out = raw[LPK_GRID_HEADER_BYTES..]
        .iter()
        .map(|&v| hdr.z_base_m + (v as f32) * hdr.z_scale_m)
        .collect();
    Ok((hdr, out))
}

fn decode_dem_f32(kind: u16, raw: &[u8]) -> Result<(GridHeader, Vec<f32>), LpkError> {
    let hdr = GridHeader::decode(raw)?;
    let count = hdr.cell_count();
    let expected = LPK_GRID_HEADER_BYTES + count * 4;
    if raw.len() != expected {
        return Err(LpkError::InvalidPayloadLen {
            kind,
            expected,
            actual: raw.len(),
        });
    }
    let mut out = Vec::with_capacity(count);
    for chunk in raw[LPK_GRID_HEADER_BYTES..].chunks_exact(4) {
        out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Ok((hdr, out))
}

fn encode_canopy_u16_dm(base_hdr: &GridHeader, canopy_m: &[f32]) -> Vec<u8> {
    let hdr = GridHeader {
        z_base_m: 0.0,
        z_scale_m: 0.1,
        mip_levels: 1,
        ..*base_hdr
    };
    let mut out = Vec::with_capacity(LPK_GRID_HEADER_BYTES + canopy_m.len() * 2);
    hdr.encode(&mut out);
    for &h in canopy_m {
        let q = if h.is_finite() {
            (h.max(0.0) * 10.0).round().clamp(0.0, 65534.0) as u16
        } else {
            u16::MAX
        };
        out.extend_from_slice(&q.to_le_bytes());
    }
    out
}

fn decode_canopy_u16_dm(kind: u16, raw: &[u8]) -> Result<(GridHeader, Vec<f32>), LpkError> {
    let hdr = GridHeader::decode(raw)?;
    let count = hdr.cell_count();
    let expected = LPK_GRID_HEADER_BYTES + count * 2;
    if raw.len() != expected {
        return Err(LpkError::InvalidPayloadLen {
            kind,
            expected,
            actual: raw.len(),
        });
    }
    let mut out = Vec::with_capacity(count);
    for chunk in raw[LPK_GRID_HEADER_BYTES..].chunks_exact(2) {
        let q = u16::from_le_bytes([chunk[0], chunk[1]]);
        if q == u16::MAX {
            out.push(0.0);
        } else {
            out.push(hdr.z_base_m + (q as f32) * hdr.z_scale_m);
        }
    }
    Ok((hdr, out))
}

fn encode_walk_mask(base_hdr: &GridHeader, mask: &[u8]) -> Vec<u8> {
    let hdr = GridHeader {
        z_base_m: 0.0,
        z_scale_m: 1.0,
        mip_levels: 1,
        ..*base_hdr
    };
    let mut out = Vec::with_capacity(LPK_GRID_HEADER_BYTES + mask.len());
    hdr.encode(&mut out);
    out.extend_from_slice(mask);
    out
}

fn decode_walk_mask(kind: u16, raw: &[u8]) -> Result<(GridHeader, Vec<u8>), LpkError> {
    let hdr = GridHeader::decode(raw)?;
    let count = hdr.cell_count();
    let expected = LPK_GRID_HEADER_BYTES + count;
    if raw.len() != expected {
        return Err(LpkError::InvalidPayloadLen {
            kind,
            expected,
            actual: raw.len(),
        });
    }
    Ok((hdr, raw[LPK_GRID_HEADER_BYTES..].to_vec()))
}

#[inline]
fn align_up_8(v: usize) -> usize {
    (v + 7) & !7
}

#[inline]
fn read_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[inline]
fn read_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[inline]
fn read_u64(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

#[inline]
fn read_i64(b: &[u8], off: usize) -> i64 {
    i64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

#[inline]
fn read_f32(b: &[u8], off: usize) -> f32 {
    f32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[inline]
fn read_f64(b: &[u8], off: usize) -> f64 {
    f64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::build_ridge_and_pillar;

    #[test]
    fn lpk_v1_roundtrip_uncompressed_and_zstd() {
        let pack = build_ridge_and_pillar();

        for compress_zstd in [false, true] {
            let bytes = pack
                .to_bytes(LpkWriteOptions {
                    compress_zstd,
                    dem_q16_scale_m: 0.025,
                    compact_delta: false,
                })
                .expect("encode lpk");
            assert_eq!(&bytes[0..8], &LPK_MAGIC);

            let decoded = LocalityPack::from_bytes(&bytes).expect("decode lpk");
            assert_eq!(decoded.slug, pack.slug);
            assert_eq!(decoded.inner.header.width, pack.inner.header.width);
            assert_eq!(decoded.inner.header.height, pack.inner.header.height);
            assert_eq!(decoded.inner.walk_mask, pack.inner.walk_mask);

            for (&orig, &got) in pack.inner.dem_m.iter().zip(decoded.inner.dem_m.iter()) {
                if orig.is_nan() {
                    assert!(got.is_nan(), "nodata lost");
                } else {
                    assert!((orig - got).abs() <= 0.015, "q16 error: {orig} vs {got}");
                }
            }
            for (&orig, &got) in pack.inner.canopy_m.iter().zip(decoded.inner.canopy_m.iter()) {
                assert!((orig - got).abs() <= 0.06, "canopy dm error: {orig} vs {got}");
            }
        }
    }

    #[test]
    fn lpk_v1_rejects_corrupted_header_and_section_crc() {
        let pack = build_ridge_and_pillar();
        let mut bytes = pack.to_bytes(LpkWriteOptions::default()).unwrap();
        bytes[0x20] ^= 0xFF; // corrupt slug in header
        assert!(matches!(
            LocalityPack::from_bytes(&bytes),
            Err(LpkError::HeaderCrcMismatch { .. })
        ));

        let mut bytes2 = pack.to_bytes(LpkWriteOptions::default()).unwrap();
        let last = bytes2.len() - 16;
        bytes2[last] ^= 0x01; // corrupt payload byte
        assert!(matches!(
            LocalityPack::from_bytes(&bytes2),
            Err(LpkError::SectionCrcMismatch { .. })
        ));
    }

    #[test]
    fn lpk_compact_delta_and_u8_canopy_roundtrip() {
        let pack = build_ridge_and_pillar();
        let bytes = pack
            .to_bytes(LpkWriteOptions {
                compress_zstd: true,
                dem_q16_scale_m: 0.10,
                compact_delta: true,
            })
            .expect("encode compact lpk");
        let decoded = LocalityPack::from_bytes(&bytes).expect("decode compact lpk");
        for (&orig, &got) in pack.inner.dem_m.iter().zip(decoded.inner.dem_m.iter()) {
            if orig.is_nan() {
                assert!(got.is_nan());
            } else {
                assert!((orig - got).abs() <= 0.101, "delta dem err: {orig} vs {got}");
            }
        }
        for (&orig, &got) in pack.inner.canopy_m.iter().zip(decoded.inner.canopy_m.iter()) {
            assert!((orig - got).abs() <= 1.0, "u8 canopy err: {orig} vs {got}");
        }
    }
}
