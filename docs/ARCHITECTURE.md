# Architecture Specification — Lunaria

**Status:** Approved (Phase 0 in progress)  
**Date:** 2026-12-22  
**Project / Repository:** `Lunaria` — Czech terrain-aware Sun & Moon shot planner  
**Companion docs:** [AGENTS.md](../AGENTS.md), [PROJECT_BRIEF.md](./PROJECT_BRIEF.md)

---

## 1. Confirmed MVP Decisions & Locality Catalog

### 1.1 Confirmed Product Decisions
1. **Project & repository name:** `Lunaria`
2. **MVP localities (4 localities):** `palava`, `prague`, `trosky`, `landstejn`
3. **Deployment model:** **Static-first frontend + prebuilt binary `.lpk` locality packs** (zero server cost; compute runs in offscreen WebGPU WGSL with `terrain-wasm` CPU Worker fallback). Using **per-section `zstd` compression** (`ruzstd` decoder in pure Rust/WASM), all 4 processed `.lpk` packs (~7–9 MB each, ~32–36 MB total) are committed directly in the repo under `web/public/packs/` (well below GitHub's 50 MB per-file warning) for zero-setup `npm run dev` and GitHub Pages deploy, while raw multi-GB ČÚZK TIFF ZIPs stay strictly gitignored. `planner-api` (`axum = "0.8.9"`) is built as an **optional self-hosted backend/API** supporting HTTP `Range`-served packs, manifests, and native validation queries (packaged with a Dockerfile in Phase 4).

### 1.2 MVP Locality Catalog (`data/localities.toml`)

| Slug | Primary Landmark(s) | Origin WGS84 (`φ₀`, `λ₀`) | Approx. Elev. (EVRS/Bpv) | Inner Core (5 m) | Outer Ring (50 m) | Phase | Validation Purpose |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `palava` | Hrad Děvičky / Děvín | `48.8758°N, 16.6619°E` | ~428 m | `12 × 12 km` | `R = 45 km` | **Phase 1 (vertical slice)** | Limestone ridge geometry, Nové Mlýny water masking, distant Chřiby / White Carpathians horizon |
| `prague` | Vyšehrad (Hradčany / St. Vitus secondary) | `50.0642°N, 14.4194°E` | ~225 m | `12 × 12 km` | `R = 40 km` | Phase 3 | Urban skyline/building `DMP OK` obstruction, Vltava river masking, optional LOD2/glTF landmark |
| `trosky` | Hrad Trosky (Panna / Baba spires) | `50.5167°N, 15.2311°E` | ~488–511 m | `12 × 12 km` | `R = 50 km` | Phase 3 | Iconic narrow twin-tower silhouette, Ještěd / Krkonoše far-horizon validation |
| `landstejn` | Hrad Landštejn | `49.0239°N, 15.2306°E` | ~615 m | `10 × 10 km` | `R = 40 km` | Phase 3 | Dense South Bohemian forest — primary stress test for `DMP OK` canopy obstruction & trail masking |

> **Note:** Exact target coordinates (tower pinnacle vs. cliff base) and per-locality quasigeoid undulation `N₀` (CR-2005) will be locked in `data/localities.toml` when `terrain-prep` inspects the live ČÚZK tiles in Phase 1.

### 1.3 Resolved Technical Audit Decisions (to sync to `AGENTS.md` / `PROJECT_BRIEF.md` after sign-off)
- **Ephemeris crate (100% pure-Rust policy):** `open-ephemeris` does **not** exist on crates.io (HTTP 404; it is a hosted API/MCP service). Use **`solar-ephemeris = "0.2.0"`** (`MIT OR Apache-2.0`, zero dependencies: VSOP2013 + ELP-MPP02 + TOP2013) evaluated in a Phase 0 validation spike behind `EphemerisProvider`. To keep the entire workspace 100% pure Rust (no Windows LLVM/`libclang`, no C/FFI, single native+WASM codepath), any missing topocentric parallax, bright-limb tilt, or astronomical refraction formulas will be implemented directly in pure-Rust `astro-core` on top of `solar-ephemeris` rather than falling back to `astronomy-engine-bindings`.
- **ČÚZK raster CRS feed:** Use ČÚZK's **`ETRS89/TM33N` (`EPSG:3045`)** Atom TIFF feeds (`DMR4G-ETRS89-TIFF` and `DMPOK-ETRS89-TIFF`) instead of `S-JTSK` (`EPSG:5514`). Verified live (`HTTP 200`): both deliver clean **2 × 2 km tiles** (`<E>_<N>.zip`) on GRS80, allowing analytical pure-Rust reprojection (`terrain-prep` stays zero-FFI with no GDAL/PROJ or S-JTSK grid-shift tables).
- **Verified pinned versions:** `axum = "0.8.9"`, `maplibre-gl = "6.23.0"`, `three = "0.188.0"`, `wgpu = "31.0.1"`, `tiff = "0.11.3"`, `astronomy-engine = "2.1.19"` (fallback).

---

## 2. System Topology & Architectural Boundaries

```mermaid
flowchart LR
    subgraph Offline["Offline ETL (Local / CI Prep)"]
        CUZK["ČÚZK Atom Feeds\nDMR 4G (5m) + DMP OK (0.5m)\nEPSG:3045 2x2 km TIFFs"]
        ZAB["ZABAGED® MapServer\nWater / Buildings / Roads / Trails"]
        PREP["crates/terrain-prep\nPure-Rust CLI"]
        LPK[("Locality Packs\n*.lpk v1 (binary)")]
        CUZK --> PREP
        ZAB --> PREP
        PREP --> LPK
    end

    subgraph Shared["Shared Pure-Rust Core & Shaders"]
        ASTRO["crates/astro-core\nEphemerisProvider + WGS84<->ENU\nCurvature / Refraction"]
        TCORE["crates/terrain-core\nENU Heightfield + Max-Mip Pyramid\nHorizon + Inverse Solver"]
        WGSL["shaders/*.wgsl\nCanonical Compute Shaders"]
        ASTRO --> TCORE
    end

    subgraph Tests["Parity & Verification"]
        GPUTEST["crates/terrain-gpu-test\nwgpu headless runner\n(include_str! WGSL)"]
        FIX["tests/fixtures/\nGolden Astro + Synthetic Terrain"]
        TCORE --> GPUTEST
        WGSL --> GPUTEST
        FIX --> GPUTEST
    end

    subgraph StaticWeb["Static-First Browser App (web/)"]
        WASM["crates/terrain-wasm\nwasm-bindgen CPU fallback"]
        UI["Svelte 5 + Vite + TS"]
        MAPLIBRE["Canvas 1: MapLibre GL 6.23\n(WebGL 2 + ČÚZK WMTS)"]
        THREE["Canvas 2: Three.js r188\nWebGPURenderer + TSL"]
        LPK --> UI
        TCORE --> WASM
        WASM --> UI
        WGSL --> UI
        UI --> MAPLIBRE
        UI --> THREE
    end

    subgraph OptionalAPI["Optional Self-Hosted Backend"]
        API["crates/planner-api\naxum 0.8.9 (Range .lpk + REST)"]
        LPK -.-> API
        ASTRO -.-> API
        TCORE -.-> API
    end
```

### Hard Architectural Boundaries
1. **Separate canvases (no WebGL/WebGPU sharing):**
   - **Canvas 1 (Map View):** MapLibre GL JS `6.23.0` (WebGL 2) rendering ČÚZK `ORTOFOTO_WM` / `ZTM_WM` WMTS layers plus alignment heatmap overlay via `CanvasSource`/`ImageSource` produced by offscreen WebGPU compute (or `terrain-wasm` Web Worker fallback).
   - **Canvas 2 (3D Viewfinder):** Dedicated Three.js `0.188.0` `WebGPURenderer` canvas rendered on-demand (camera/focal/time changes only — no 60 fps idle loop).
2. **Zero FFI in core & WASM crates:** `astro-core`, `terrain-core`, and `terrain-wasm` must remain pure Rust and compile cleanly for `wasm32-unknown-unknown`. `terrain-prep` also targets zero FFI by using `EPSG:3045` feeds, `tiff`, `zip`, `quick-xml`, and pure-Rust Transverse Mercator math.
3. **No ML in MVP:** All ephemeris, parallax, refraction, obstruction, and ray-marching calculations are deterministic geometry.
4. **Weather extensibility stub:** Define a minimal `WeatherProvider` trait stub in `astro-core` (or `planner-api`) returning clear-sky defaults so ČHMÚ ALADIN cloud overlays can be added post-MVP without refactoring solvers.

### Workspace Layout
```text
/
├── AGENTS.md
├── CREDITS.md                       # CC BY 4.0 ČÚZK & third-party attributions
├── Cargo.toml                       # Virtual workspace manifest
├── data/localities.toml             # Locality origins, bboxes, landmarks, caps
├── docs/
│   ├── PROJECT_BRIEF.md
│   └── ARCHITECTURE.md              # This specification
├── shaders/
│   ├── common.wgsl                  # Shared structs, curvature drop, sampling
│   ├── horizon_360.wgsl             # Forward 360° horizon profile compute
│   └── inverse_heatmap.wgsl         # Per-cell inverse alignment + LOS compute
├── crates/
│   ├── astro-core/                  # Pure Rust: ephemeris trait, ENU, refraction
│   ├── terrain-core/                # Pure Rust: .lpk reader, pyramid, horizon, inverse
│   ├── terrain-wasm/                # wasm-bindgen bindings + Web Worker API
│   ├── terrain-prep/                # Offline CLI: Atom streaming fetch + .lpk builder
│   ├── terrain-gpu-test/            # dev/CI crate: wgpu parity tests vs terrain-core
│   └── planner-api/                 # Optional axum 0.8.9 server
├── web/                             # Svelte 5 + Vite + TS + MapLibre 6.23 + Three r188
└── tests/fixtures/                  # Golden ephemeris vectors + synthetic terrain fixtures
```

---

## 3. Coordinate Systems & Local Metric ENU Transform Spec

### 3.1 Input CRS & Tile Ingestion (`terrain-prep`)
- **Primary feeds:**
  - `DMR 4G` (5 m bare terrain, 32-bit float TIFF, ~2×2 km tiles): `https://atom.cuzk.gov.cz/DMR4G-ETRS89-TIFF/DMR4G-ETRS89-TIFF.xml`
  - `DMP OK` (0.5 m photogrammetric surface, TIFF, ~2×2 km tiles): `https://atom.cuzk.gov.cz/DMPOK-ETRS89-TIFF/DMPOK-ETRS89-TIFF.xml`
- **Feed size & caching:** Root Atom XMLs are ~30 MB each. `terrain-prep` stream-parses them via `quick-xml` (never loads full DOM into memory) and caches a compact local tile index (`tile_id, min_lat, min_lon, max_lat, max_lon, dataset_feed_url, updated`).
- **Map projection (`EPSG:3045` — `ETRS89 / TM33N`):**
  - Reference ellipsoid: **GRS80** ($a = 6\,378\,137.0\text{ m}$, $1/f = 298.257222101$, $e^2 = 2f - f^2$).
  - Transverse Mercator parameters: $\lambda_0 = 15^\circ\text{E}$, $\phi_{\text{nat}} = 0^\circ$, $k_0 = 0.9996$, false easting $E_0 = 500\,000.0\text{ m}$, false northing $N_0 = 0.0\text{ m}$.
  - Conversion `(E_tm, N_tm) <-> (lat, lon)` uses **6th-order Krüger/Karney series** in `f64` (sub-millimeter accuracy across all of Czechia, 100% pure Rust).
  - ETRS89 and WGS84 agree to < 1 m (centimeter-level for modern epochs); runtime treats ETRS89 geodetic coordinates as equivalent to WGS84 at API/UI boundaries, documented as a known ~0.5 m ceiling far below the 5 m grid cell size.
- **Fallback / interop note:** `EPSG:5514` (`S-JTSK / Krovak East North`) is **not** used in the primary pipeline; if ever needed for an external dataset, handle it offline with an explicit ČÚZK transformation grid rather than a rough 7-parameter Helmert shift.

### 3.2 Geodetic (WGS84/GRS80) ↔ ECEF ↔ Local ENU Equations
All boundary transforms execute in **`f64`**. Each locality defines a fixed origin $(\phi_0, \lambda_0, H_0)$ and quasigeoid undulation $N_0$ (CR-2005, ~44–47 m in Czechia). Define origin ellipsoidal height $h_0 = H_0 + N_0$.

#### Ellipsoid constants (GRS80 / WGS84)
- $a = 6\,378\,137.0\text{ m}$
- $f_{\text{GRS80}} = 1 / 298.257222101$
- $e^2 = f(2 - f)$
- Prime vertical radius of curvature:
  $$N(\phi) = \frac{a}{\sqrt{1 - e^2 \sin^2 \phi}}$$

#### Geodetic $(\phi, \lambda, h) \to \text{ECEF } (X, Y, Z)$
$$X = (N(\phi) + h)\cos\phi\cos\lambda$$
$$Y = (N(\phi) + h)\cos\phi\sin\lambda$$
$$Z = \left(N(\phi)(1 - e^2) + h\right)\sin\phi$$

#### ECEF $(X, Y, Z) \to \text{Local ENU } (E, N, U)$
Given origin ECEF $(X_0, Y_0, Z_0)$ and $\Delta = [X - X_0,\; Y - Y_0,\; Z - Z_0]^T$:
$$\begin{bmatrix} E \\ N \\ U \end{bmatrix} = \begin{bmatrix} -\sin\lambda_0 & \cos\lambda_0 & 0 \\ -\sin\phi_0\cos\lambda_0 & -\sin\phi_0\sin\lambda_0 & \cos\phi_0 \\ \cos\phi_0\cos\lambda_0 & \cos\phi_0\sin\lambda_0 & \sin\phi_0 \end{bmatrix} \begin{bmatrix} X - X_0 \\ Y - Y_0 \\ Z - Z_0 \end{bmatrix}$$

#### Inverse: Local ENU $(E, N, U) \to \text{ECEF} \to \text{Geodetic } (\phi, \lambda, h)$
1. Rotate back using the transpose $\mathbf{R}^T(\phi_0, \lambda_0)$ (since $\mathbf{R}$ is orthonormal) and add $(X_0, Y_0, Z_0)$.
2. Convert ECEF to geodetic using Bowring's initial estimate followed by 3 Newton-Raphson iterations (guaranteed `< 1 mm` round-trip residual over all Czech latitudes and elevations up to 50 km radius).
3. Enforce unit test: `geodetic -> enu -> geodetic` round-trip error `≤ 1e-4 m` horizontally and vertically across 50 km offsets.

### 3.3 Vertical Datum & Anti-Double-Counting Curvature Invariant
> **Critical rule:** Do **not** store raw ECEF tangent-plane $U$ as the heightfield $z$ and then also subtract curvature drop $\Delta z(d)$ — that would double-count Earth curvature.

- **Horizontal coordinates** $(E, N)$ are local tangent-plane meters centered at $(\phi_0, \lambda_0)$ (East = `+X`, North = `+Y`).
- **Stored heightfield elevations** $z(E, N)$ are **orthometric/normal heights in EVRS/Bpv meters** (directly from `DMR 4G`).
- **Observer height** is always terrain-anchored:
  $$z_{\text{obs}} = z_{\text{ground}}(E_{\text{obs}}, N_{\text{obs}}) + h_{\text{eye}}$$
  with default $h_{\text{eye}} = 1.7\text{ m}$ (tripod/standing eye level). Raw GPS ellipsoidal altitude is **never** mixed with `DMR 4G`.
- **Single curvature + terrestrial refraction correction:** Every ray from observer $(E_0, N_0, z_0)$ to sample $(E, N, z)$ at horizontal distance $d = \sqrt{(E - E_0)^2 + (N - N_0)^2}$ applies:
  $$\Delta z(d) = -(1 - k)\frac{d^2}{2R}, \qquad R = 6\,371\,000\text{ m},\quad k = 0.13 \text{ (configurable)}$$
  $$\epsilon_{\text{app}}(d) = \operatorname{atan2}\!\left(z - z_0 + \Delta z(d),\; d\right)$$
  At $d = 50\text{ km}$, $\Delta z \approx -170.7\text{ m}$ (`≈ 0.196°`), which materially affects low-horizon Moon/Sun alignments.
- **Azimuth convention:** True North = `0°`, clockwise (East = `90°`, South = `180°`, West = `270°`):
  $$\alpha = \operatorname{atan2}(E - E_0,\; N - N_0) \bmod 2\pi$$

### 3.4 Raster Grid Convention & `DMP OK` Obstruction Derivation
- **Array layout:** Row-major `row * width + col`. Row `0` = Southmost row, Column `0` = Westmost column (`+col` is East, `+row` is North).
- **Cell-center coordinates:**
  $$E(c) = \text{origin\_e\_m} + (c + 0.5) \cdot \text{cell\_size\_m}, \qquad N(r) = \text{origin\_n\_m} + (r + 0.5) \cdot \text{cell\_size\_m}$$
- **`DMR 4G` (5 m bare terrain):** Bilinearly sampled in `EPSG:3045` at the inverse-projected coordinate of each ENU cell center.
- **`DMP OK` (0.5 m → 5 m surface):** **Conservative max-pooling** (default; configurable `p95` option for outlier denoising) across all valid 0.5 m sub-pixels falling within the 5 m ENU cell footprint. Average/bilinear downsampling is **prohibited** because it smears away thin trees, castle walls, and narrow towers.
- **Obstruction height (`canopy_m`):**
  - If `MASK_WATER` (`0x01`) is set: `h_obs = 0.0` (suppresses photogrammetric correlation spikes over lakes/rivers).
  - Otherwise: `h_obs = clamp(max(0.0, dmp_ok - dmr_4g), 0.0, max_canopy_cap_m)` (default `max_canopy_cap_m = 150.0 m`; override per locality for taller masts/towers).
- **Effective surface height during ray-marching:**
  - Inner core (5 m): `z_surf(r, c) = z_dmr(r, c) + h_obs(r, c)`
  - Outer ring (50 m): `z_surf(r, c) = z_dmr(r, c)` (bare terrain only)
- **ZABAGED® walkability rasterization:** Fetch polygon/line features for the inner core bbox via ArcGIS REST pagination (`resultOffset` / `resultRecordCount` until `exceededTransferLimit == false`) and rasterize into the 5 m `u8` bitmask.

---

## 4. Ephemeris & Astronomical Invariants (`astro-core`)

### 4.1 `EphemerisProvider` Trait Contract
```rust
pub struct ObserverGeo {
    pub lat_deg: f64,
    pub lon_deg: f64,
    /// Ellipsoidal height (EVRS/Bpv + locality geoid undulation N0), meters.
    pub elev_ellipsoidal_m: f64,
}

pub struct TopocentricState {
    /// True-North clockwise azimuth in radians [0, 2π).
    pub azimuth_rad: f64,
    /// Geometric (airless) topocentric altitude in radians [-π/2, π/2].
    pub alt_geometric_rad: f64,
    /// Refracted apparent altitude in radians (astronomical Bennett/Saemundsson).
    pub alt_refracted_rad: f64,
    /// Topocentric angular semi-diameter in radians (~0.25°–0.28° for Moon, ~0.26°–0.27° for Sun).
    pub semi_diam_rad: f64,
    /// Topocentric distance in kilometers (for parallax diagnostics).
    pub distance_km: f64,
    /// Illuminated fraction [0.0, 1.0] (1.0 for Sun).
    pub illumination: f64,
    /// Bright-limb position angle (counter-clockwise from local zenith) in radians, for Moon disc tilt.
    pub bright_limb_zenith_angle_rad: f64,
}

pub trait EphemerisProvider: Send + Sync {
    fn body_state(&self, body: CelestialBody, utc_unix_ms: i64, obs: &ObserverGeo) -> TopocentricState;
}
```

### 4.2 Refraction Separation
- **Terrain rays** use terrestrial refraction `k = 0.13` inside $\Delta z(d) = -(1 - k)\frac{d^2}{2R}$.
- **Celestial discs** use astronomical horizon refraction (Bennett's / Saemundsson's formula, ~`0.56°` at `0°` altitude) computed in `astro-core` (`alt_refracted_rad`).
- A body is considered visible above a terrain ridge when `alt_refracted_rad + semi_diam_rad > ridge_app_rad` (upper limb grazing) and fully clear when `alt_refracted_rad - semi_diam_rad > ridge_app_rad`. Never apply terrestrial `k = 0.13` to celestial altitudes or astronomical refraction to terrain.

### 4.3 Phase 0 Ephemeris Validation Gate
Before committing to `solar-ephemeris = "0.2.0"`, run a focused benchmark test in `astro-core` comparing it against reference JPL Horizons / `astronomy-engine@2.1.19` vectors across all 4 Czech localities (solstices, equinoxes, perigee/apogee full Moon, low-horizon moonrise at observer elev. 0 m vs. 650 m):
- **Pass criteria:**
  - Topocentric Sun/Moon azimuth & altitude within `≤ 0.01°` (36 arcsec)
  - Topocentric angular semi-diameter within `≤ 0.005°` (18 arcsec)
  - Moon parallax shift between observer elevation 0 m and 650 m verified nonzero and matching reference
  - Compiles cleanly to `wasm32-unknown-unknown` with zero extra crates
- **If it fails any gate or omits a required field:** Stay **100% pure Rust** — retain `solar-ephemeris` for core heliocentric/lunar ephemeris positions and implement any missing topocentric parallax, bright-limb zenith angle, or astronomical refraction formulas directly in `astro-core` (zero LLVM/`libclang`, zero FFI, single shared native + WASM implementation verified against `tests/fixtures/golden_ephemeris.json`).

### 4.4 Precomputed Track Buffer for Inverse Sweeps (Single-Day Horizon Band)
In MVP v1, Inverse Mode targets a **single selected date** filtered to a configurable **celestial altitude band near the horizon** (`alt_min_deg..alt_max_deg`, default `0.0°..5.0°`, leaving multi-day calendar sweeps for post-MVP). Rather than evaluating full VSOP/ELP ephemeris inside WGSL compute shaders, `astro-core` (native or WASM) samples the target's topocentric trajectory across the selected day's rise/set windows inside `[alt_min_deg, alt_max_deg]` (step `30–60 s`, typically ~40–120 samples per event = **~1–2 KB**; or up to 1,440 samples / 23 KB for a full 24 h debug sweep):
```c
struct TrackSample {
    t_rel_s: f32,       // seconds from window start
    az_rad: f32,        // true-North clockwise
    alt_rad: f32,       // astronomical refracted altitude
    semi_diam_rad: f32, // angular semi-diameter
}; // 16 bytes, std430 aligned
```
The GPU/WASM solver binary-searches this sorted buffer in $O(\log N)$ per candidate cell.

---

## 5. Binary Locality Pack Format (`.lpk` v1)

### 5.1 Design Goals
- **Little-endian**, **8-byte aligned** section payloads for zero-copy typed-array views (`Float32Array`, `Uint16Array`, `Uint8Array`) in browsers and `bytemuck` reads in Rust.
- **HTTP `Range`-request friendly:** Fixed 128-byte header + compact TOC allow clients to fetch metadata or inner core before (or without) optional prebuilt pyramids.
- **Immutable & checksummed:** CRC32 over header fields + per-section CRC32 inside each `SectionEntry`.

### 5.2 File Header (128 bytes, offset `0x00`)

| Offset | Size | Type | Field | Description |
| :--- | :--- | :--- | :--- | :--- |
| `0x00` | 8 | `[u8; 8]` | `magic` | ASCII `"LUNARIA\0"` |
| `0x08` | 2 | `u16` | `version` | Format version (`1`) |
| `0x0A` | 2 | `u16` | `flags` | Bit `0`: has outer ring; Bit `1`: prebuilt mips included; others `0` |
| `0x0C` | 4 | `u32` | `header_crc32` | IEEE CRC32 of bytes `0x00..0x7F` with this field zeroed |
| `0x10` | 32 | `[u8; 32]` | `slug` | UTF-8 NUL-padded locality slug (e.g. `"palava"`) |
| `0x30` | 8 | `f64` | `origin_lat_deg` | ENU origin latitude $\phi_0$ (degrees, WGS84/ETRS89) |
| `0x38` | 8 | `f64` | `origin_lon_deg` | ENU origin longitude $\lambda_0$ (degrees, WGS84/ETRS89) |
| `0x40` | 8 | `f64` | `origin_elev_m` | ENU origin orthometric height $H_0$ (EVRS/Bpv meters) |
| `0x48` | 8 | `f64` | `geoid_undulation_m` | Constant quasigeoid undulation $N_0$ (CR-2005, meters) |
| `0x50` | 8 | `u64` | `toc_offset` | Byte offset of `SectionEntry` table (always `128` in v1) |
| `0x58` | 4 | `u32` | `section_count` | Number of `SectionEntry` records |
| `0x5C` | 4 | `u32` | `reserved0` | `0` |
| `0x60` | 8 | `i64` | `built_unix_s` | UTC build timestamp (seconds) |
| `0x68` | 24 | `[u8; 24]` | `reserved1` | Zero-filled for future expansion |

### 5.3 Table of Contents (`SectionEntry`, 32 bytes each)

| Offset | Size | Type | Field | Description |
| :--- | :--- | :--- | :--- | :--- |
| `0x00` | 2 | `u16` | `kind` | Section kind enum (see below) |
| `0x02` | 2 | `u16` | `compression` | `0 = none`, `1 = zstd` (raw uncompressed size stored in `raw_len`) |
| `0x04` | 4 | `u32` | `crc32` | IEEE CRC32 of the stored payload bytes |
| `0x08` | 8 | `u64` | `offset` | 8-byte aligned byte offset from file start |
| `0x10` | 8 | `u64` | `stored_len` | Byte length stored on disk |
| `0x18` | 8 | `u64` | `raw_len` | Uncompressed payload length (`== stored_len` if `compression == 0`) |

**Section Kinds (`u16`):**
- `1`: `INNER_DEM_Q16` — `GridHeader` + `u16[W*H]` quantized EVRS bare terrain: `z = z_base_m + q * z_scale_m` (default `z_scale_m = 0.025`, spanning `1,638 m` local relief at 2.5 cm precision; `u16::MAX` = nodata).
- `2`: `INNER_DEM_F32` — Optional lossless `f32[W*H]` bare terrain (used for synthetic fixtures or high-relief zones).
- `3`: `INNER_CANOPY_U16_DM` — `GridHeader` + `u16[W*H]` unsigned obstruction height in decimeters (`z_scale_m = 0.1`, max `6,553.4 m`, `u16::MAX` = nodata).
- `4`: `INNER_WALK_MASK_U8` — `GridHeader` + `u8[W*H]` walkability bitmask:
  - `0x01`: `WATER` (lakes, ponds, rivers)
  - `0x02`: `BUILDING` (building footprints)
  - `0x04`: `HIGHWAY_RAIL` (motorways, fenced rail corridors)
  - `0x08`: `ROAD_PATH` (public roads, marked trails, footpaths)
  - `0x10`: `FOREST_DENSE` (dense canopy cover)
  - `0x20`: `RESTRICTED` (military, quarry, private closed areas)
- `5`: `INNER_MAX_MIP_F32` — Optional prebuilt conservative max-mip pyramid (`f32`, level 0 = `dem + canopy`, levels `1..L-1`). Static browser packs omit this section to save bandwidth and rebuild it deterministically in `< 15 ms` on load.
- `6`: `OUTER_DEM_Q16` — `GridHeader` + `u16[W*H]` 50 m outer horizon ring (`DMR 4G` bare terrain only).
- `7`: `OUTER_MAX_MIP_F32` — Optional prebuilt outer ring max-mip pyramid.
- `8`: `METADATA_JSON` — UTF-8 JSON containing display name, landmark presets (WGS84 + precomputed ENU + structure height + **oriented parametric 3D proxy** definition), ČÚZK source feed timestamps, attribution strings, and build parameters (`max_canopy_cap_m`, `cell_pool_mode`).
  - **Parametric 3D landmark proxy schema:** Each landmark defines an array of lightweight local-ENU primitives (`kind`: `"box" | "cylinder" | "cone" | "wall"`, `e_m`, `n_m`, `base_z_offset_m`, `width_m`, `depth_m`, `height_m`, `yaw_deg`) representing the real-world orientation and basic silhouette (e.g., Trosky's twin towers + connecting wall, Vyšehrad's twin spires, Děvičky's ridge bastion, Landštejn's dual keep), plus an optional `gltf_url` override field for future drop-in custom meshes.

### 5.4 Raster `GridHeader` (32 bytes, prefix of sections `1–7`)

| Offset | Size | Type | Field | Description |
| :--- | :--- | :--- | :--- | :--- |
| `0x00` | 4 | `u32` | `width` | Columns (East) |
| `0x04` | 4 | `u32` | `height` | Rows (North) |
| `0x08` | 4 | `f32` | `origin_e_m` | West edge Easting in local ENU meters |
| `0x0C` | 4 | `f32` | `origin_n_m` | South edge Northing in local ENU meters |
| `0x10` | 4 | `f32` | `cell_size_m` | Horizontal pixel size in meters (e.g. `5.0` or `50.0`) |
| `0x14` | 4 | `f32` | `z_base_m` | Base offset for Q16 decoding (`0.0` for F32/U8) |
| `0x18` | 4 | `f32` | `z_scale_m` | Scale factor for Q16/U16 decoding (`1.0` for F32/U8) |
| `0x1C` | 4 | `u32` | `mip_levels` | `1` for base grids; `>= 1` for pyramid sections |

### 5.5 Size Budget per Locality (12×12 km inner @ 5 m + 90×90 km outer @ 50 m)

| Section | Dimensions | Raw Size | Est. Zstd Size |
| :--- | :--- | :--- | :--- |
| `INNER_DEM_Q16` | `2400 × 2400` | 11.5 MB | ~2.5–3.5 MB |
| `INNER_CANOPY_U16_DM` | `2400 × 2400` | 11.5 MB | ~2.0–3.5 MB |
| `INNER_WALK_MASK_U8` | `2400 × 2400` | 5.8 MB | ~0.3–0.6 MB |
| `OUTER_DEM_Q16` | `1800 × 1800` | 6.5 MB | ~1.5–2.5 MB |
| `METADATA_JSON` | — | ~4 KB | ~2 KB |
| **Total (static CDN pack)** | — | **~35 MB** | **~6.5–10 MB** |

*(Default compression strategy for v1: **per-section `zstd` (`compression = 1`)** decoded in pure Rust/WASM via `ruzstd`. This keeps every committed locality pack ~7–9 MB (~32–36 MB total for all 4 localities in Git, well under GitHub's 50 MB per-file warning) so cloning the repo and running `npm run dev` or deploying to GitHub Pages works immediately with zero external CDN setup.)*

---

## 6. Terrain Compute Algorithms & Max-Mip Pyramid

### 6.1 Non-Power-of-Two Safe Max-Mip Pyramid
To avoid silently dropping odd right/bottom edge ridges or towers, pyramid levels use ceiling dimensions:
$$W_{l+1} = \lceil W_l / 2 \rceil, \qquad H_{l+1} = \lceil H_l / 2 \rceil$$
Each texel `(x, y)` at level `l + 1` takes the maximum over all valid in-bounds children in `{2x, min(2x + 1, W_l - 1)} × {2y, min(2y + 1, H_l - 1)}`. Because `2 * (ceil(W_l / 2) - 1) + 1 >= W_l - 1`, every column and row at level `l` is covered at least once with zero dropped edges.
- Nodata cells (`NaN` / `f32::NEG_INFINITY`) are ignored during `max`.
- Rust (`terrain-core`) and WGSL (`common.wgsl`) share this exact indexing rule and verify identical level-by-level outputs in `terrain-gpu-test`.

### 6.2 Hierarchical Ray-Marching (Forward Horizon & LOS)
- **Upper-bound pruning:** A cell block at mip level `l` spans a square footprint `[e0, e1] × [n0, n1]` with max elevation `z_max`. Using the **closest corner distance** `d_near` from the ray origin gives a strict upper bound on apparent elevation:
  $$\epsilon_{\text{ub}} = \operatorname{atan2}\!\left(z_{\max} - z_0 - (1 - k)\frac{d_{\text{near}}^2}{2R},\; d_{\text{near}}\right)$$
  (When `z_max - z_0` is negative, note `d_far` bounds the drop conservatively; to be unconditionally safe for negative slopes, evaluate `min(d_near, d_far)` carefully: specifically, maximize `(z_max - z_0 - c * d^2) / d` over `d ∈ [d_near, d_far]`, which is strictly monotonic decreasing for `z_max - z_0 >= 0` and evaluated at both endpoints otherwise.)
- If `ε_ub <= current_best_horizon_rad` (forward mode) or `ε_ub <= target_ray_rad` (LOS check), the entire tile is skipped at mip level `l`.
- **Two-tier transition:** Forward 360° horizon marches the inner 5 m surface pyramid (`DMR 4G + DMP OK`) until exiting the inner bbox, then seamlessly continues on the outer 50 m bare-terrain pyramid (`DMR 4G`) out to the outer ring boundary.
- **Observer self-occlusion guard:** Rays skip the first `start_offset_m = 2.0 * cell_size_m` (`10 m` on inner grid) so the observer does not hit their own standing cell or canopy pixel.

### 6.3 Inverse Mode Solver (Contoured Recommendation Zone)
- **UX contract:** Picking a Target Landmark immediately computes and renders a **contoured recommendation zone** on the ground over the selected single day and horizon altitude band (`alt_min_deg..alt_max_deg`, default `0.0°..5.0°`) using smart default framing — no mandatory distance/focal slider setup required upfront. Photographers click or drag a Camera Pin inside that shape to inspect the live shot in the Unreal-style Camera PiP.
- **Phase 1 (vertical slice, CPU):** 1D reverse-ray solver (`azimuth + 180°`) from target landmark at discrete timestamps to validate core geometry, curvature, canopy clearance, and golden fixtures.
- **Phase 2+ (interactive heatmap & iso-contours, WGSL & WASM):** **Per-cell inverse projection** over the landmark's default framing annulus `[d_min, d_max]` (with optional manual override for custom clicks; prevents fan-aliasing gaps at long telephoto distances):
  1. Compute `d`, azimuth `α = atan2(E_t - E_c, N_t - N_c)`, and apparent elevation angle `ε_target` from cell `(E_c, N_c, z_ground + h_eye)` to target `(E_t, N_t, z_target)`.
  2. Reject immediately if outside `[d_min, d_max]` or disallowed by hard walkability exclusion (`WATER | BUILDING | HIGHWAY_RAIL | RESTRICTED`; or `!(ROAD_PATH)` when the 1-click **"Trails & roads only"** toggle is active).
  3. Binary-search the sorted `TrackSample[]` buffer (pre-filtered to `[alt_min_deg, alt_max_deg]`) by azimuth (accounting for `2π` wraparound) to find candidate timestamp(s) matching `α` within `Δα_tol`.
  4. Check celestial altitude delta `|alt_body(t) - ε_target| <= Δε_tol` (rejects ~97–99% of cells without touching the pyramid!).
  5. For surviving cells only, run **two pyramid-accelerated LOS checks**:
     - Observer → Target (using inner surface pyramid; fails if tree/ridge/building blocks the landmark).
     - Target → Sky at `(α, ε_body)` (using inner + outer pyramids; confirms the celestial body is not occluded behind a further ridge behind the landmark).
  6. **Walkability-weighted score (`0.0..1.0`):** Combine angular alignment precision, `DMP OK` canopy clearance margin, and telephoto scale fit, then apply a positive proximity/presence bonus for `ROAD_PATH` (trails & minor roads) and a penalty inside `FOREST_DENSE`.
  7. **Output:** Continuous RGBA8 recommendation zone texture plus crisp **iso-contour bands** (e.g. `0.50`, `0.70`, `0.90` contour lines rendered cleanly in the heatmap/overlay pass so peak strength stands out inside the ground shape) and a compact ranked candidate buffer (top-K pins with exact UTC timestamp, distance, azimuth, focal-length Moon-to-target scale ratio, and walkability tag).
- **Open GPS-radius search:** Reuses the same forward horizon kernel over walkable cells inside a user radius `r` to rank unobstructed viewpoints for sunrise/sunset/moonrise/moonset.

---

## 7. Cross-Target Parity & Verification Contract

### 7.1 Single Source of Truth for Shaders
- Canonical WGSL files live in `/shaders/`.
- Rust `terrain-gpu-test` embeds them via `include_str!("../../../shaders/...")` and runs them headless on `wgpu = "31"` (DX12/Vulkan locally; WARP/lavapipe software adapter in CI).
- Vite bundles the exact same files via `?raw` imports.

### 7.2 Documented Cross-Target Tolerances

| Comparison | Metric | Tolerance |
| :--- | :--- | :--- |
| Geodetic ↔ ENU ↔ Geodetic | Position round-trip (50 km) | `≤ 1e-4 m` |
| `terrain-core` vs. `terrain-wasm` | Horizon elevation / score | `≤ 1e-6 rad` / `≤ 1e-6` |
| `terrain-core` vs. WGSL (`f32`) | Horizon elevation | `≤ 0.02°` (`3.5e-4 rad`) |
| `terrain-core` vs. WGSL (`f32`) | Inverse normalized score | `≤ 0.01` |
| `terrain-core` vs. WGSL (`f32`) | Binary LOS visibility | 100% match outside `±0.02°` grazing band |
| `terrain-core` vs. analytical fixture | Analytical ridge/sphere horizon | `≤ 0.05°` (grid discretization bound) |

### 7.3 Offline Synthetic Fixtures (`tests/fixtures/`)
So `cargo test --workspace` and parity tests stay deterministic, fast, and require zero multi-GB ČÚZK downloads:
1. **`flat_curvature_plane.lpk`:** Flat `z = 0` plane over 50 km radius — verifies exact analytical horizon depression `-(1-k)d/(2R)`.
2. **`analytical_ridge_and_pillar.lpk`:** Synthetic Gaussian hill + sharp vertical obstruction pixel (simulating `DMP OK` spire/tree) — tests max-pooling preservation, observer self-occlusion guard, and exact shadow boundaries.
3. **`golden_ephemeris.json`:** Reference Sun/Moon topocentric vectors (incl. elevation-dependent lunar parallax, angular diameter, bright-limb angle) across all 4 Czech localities.

### 7.4 Verification Commands
- `cargo test --workspace` (includes `astro-core`, `terrain-core`, and `terrain-gpu-test` parity suites)
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo bench -p terrain-core` (`criterion`: naive linear stepping vs. max-mip pyramid latency across ray lengths)
- `cd web && npm run check && npm run build`

---

## 8. Frontend Dual-Canvas Architecture (`web/`)

- **Framework & visual direction:** Svelte 5 + Vite + TypeScript, styled as a **Moonlight-styled Tactical Console** (modified Design 2):
  - **Moonlight palette:** nocturnal midnight-slate surfaces (`#070b14` / `#0c1322`), cool silver-blue/moonlight typography & hairlines (`#cbd5e1` / `#93c5fd`), and luminous **indigo-cyan → lunar-silver → pale moonlight-gold** recommendation iso-contours (`#38bdf8` → `#bae6fd` → `#fef3c7`).
  - **Layout:** full-bleed Map View on the left/main area, a fixed **right-hand control menu rail** (`~300px`, collapsible on narrow viewports) holding locality/landmark pickers, single-day date & horizon altitude band (`0°–5°`), **"Trails & roads only"** toggle, ranked spots list, and the **360° Horizon Profile chart embedded inside the right menu**. The **Unreal-style Camera PiP** docks in the **bottom-right corner of the map viewport** (just left of the right rail, expandable). Along the **bottom of the map viewport** sits a **time-scrubber bar**: when a Camera Pin and Target Landmark are set, the app auto-snaps to the optimal alignment timestamp `t*`, while letting the user scrub manually across the day's horizon window so the azimuth ray and Camera PiP update live.
- **Canvas 1 — Map View (`maplibre-gl = "6.23.0"`, WebGL 2):**
  - Full-bleed map with switchable ČÚZK `ZTM_WM` topo and `ORTOFOTO_WM` WMTS base layers (`EPSG:3857`, CORS verified live), blended with subtle **ENU hillshade relief** derived from the loaded `.lpk` DEM, and visible `© ČÚZK (CC BY 4.0)` attribution.
  - **Contoured recommendation zone overlay:** offscreen WebGPU compute outputs the scored recommendation field and glowing **moonlight iso-contours** (`0.50`, `0.70`, `0.90`) into an RGBA8 buffer → painted to offscreen HTML `<canvas>` → `CanvasSource` / `ImageSource` updated cleanly when target, date, altitude band, or "Trails & roads only" filter changes.
  - Fallback detection: if `navigator.gpu` is unavailable or adapter creation fails, dispatch the same `.lpk` + `TrackSample[]` to a dedicated Web Worker running `terrain-wasm`.
  - Interactive Target Landmark markers, ranked candidate pins, and draggable Camera Pin (with view-cone frustum indicator) rendered as MapLibre GeoJSON layers.
- **Canvas 2 — Unreal-Style Camera PiP (`three = "0.188.0"`, `WebGPURenderer`):**
  - Floating/expandable moonlight-tinted viewfinder window docked at the **bottom-right corner of the map viewport** that updates whenever a Camera Pin is placed, selected, or dragged — automatically locked toward the selected Target Landmark (or free-aimed in Forward Mode), with camera framing reticles, telemetry readout (azimuth, elevation, distance, exact UTC time, Moon/Sun scale ratio), and expand toggle.
  - Follows Three.js r188 rules: `WebGPURenderer` + TSL node materials, `RenderPipeline`, `Timer`, `PCFShadowMap`, `GPUTimer`, `Scene.environment`/`LightProbeGrid`. No legacy removed addons.
  - Renders **on-demand** when camera pin, focal length, time, or landmark changes (no 60 fps idle loop).
  - **Shared curvature parity:** Terrain mesh (`DMR 4G` + `DMP OK` canopy surface) vertex shader applies the same TSL vertical displacement $\Delta z(d) = -(1 - k)\frac{d^2}{2R}$ relative to the camera origin so 3D ridges align precisely with computed horizon angles.
  - **True telephoto FOV (35 mm full-frame 3:2 sensor, 24 mm height):**
    $$\text{vFOV} = 2\arctan\!\left(\frac{24}{2\,f_{\text{mm}}}\right)$$
    supporting `70–600 mm` slider framing (e.g., `400 mm` ⇒ `vFOV ≈ 3.44°`).
  - **True angular Sun/Moon discs:** Placed on a far sky sphere at exact `(azimuth, alt_refracted)` with angular radius `semi_diam_rad`; Moon shader renders illuminated fraction and bright-limb zenith rotation.
  - **Oriented parametric 3D landmark proxies:** Rendered from `METADATA_JSON` primitives (`box`/`cylinder`/`cone`/`wall`) anchored at `z_ground` so narrow silhouettes (Trosky, Děvičky, Vyšehrad, Landštejn) frame accurately at telephoto distances with zero external asset licensing overhead. Optional `gltf_url` override slot remains supported for custom drop-in meshes.

---

## 9. Deployment Topology & Revised Phase 0–4 Roadmap

### 9.1 Hosting Modes
- **Primary (static-first / GitHub Pages):** Build `web/dist` (including compiled `terrain-wasm` pkg and the 4 committed zstd-compressed `web/public/packs/<slug>.v1.lpk` packs, ~32–36 MB total). Zero runtime backend or external storage required; cloning the repo gives working real Czech terrain out of the box while raw ČÚZK TIFF ZIPs stay gitignored.
- **Optional self-hosted (`planner-api`, `axum = "0.8.9"`):**
  - `GET /api/localities` — JSON catalog & manifest metadata
  - `GET /packs/{slug}` — HTTP `Range`-aware static `.lpk` serving (`/{param}` syntax)
  - `POST /api/horizon` — native forward 360° horizon query (reference verification)
  - `POST /api/inverse` — native inverse candidate ranking query

### 9.2 Revised Roadmap
- **Phase 0 — Scaffold & Decisions (next after sign-off):**
  - Sync `AGENTS.md` / `PROJECT_BRIEF.md` with confirmed audit decisions (`solar-ephemeris` spike, `EPSG:3045` feeds, Lunaria name, 4 localities, static-first model).
  - Run `solar-ephemeris` validation spike against golden vectors; lock ephemeris crate.
  - Scaffold Cargo workspace (`astro-core`, `terrain-core`, `terrain-wasm`, `terrain-prep`, `terrain-gpu-test`, `planner-api`), `shaders/`, `data/localities.toml`, `CREDITS.md`, `web/` (Svelte 5 + MapLibre 6.23 + Three 0.188), and CI workflow.
- **Phase 1 — Vertical Slice (`palava`, Math & Prep):**
  - Implement `terrain-prep` (streaming Atom parser, disk cache, pure-Rust `EPSG:3045` → ENU, max-pooled `DMP OK`, ZABAGED® walkability mask, `.lpk` v1 writer) for `palava`.
  - Implement `astro-core` + `terrain-core` (non-POT max-mip pyramid, forward horizon, 1D reverse-ray solver, synthetic fixtures, `criterion` benchmarks).
- **Phase 2 — Interactive Map & Live Compute:**
  - Build `shaders/horizon_360.wgsl` + `shaders/inverse_heatmap.wgsl` + `terrain-gpu-test` automated parity suite.
  - Build Svelte 5 + MapLibre 6.23 UI with ČÚZK WMTS, offscreen WebGPU heatmap + `terrain-wasm` Worker fallback, interactive pins & GPS-radius search.
  - Wire optional `planner-api` (`axum 0.8.9`) endpoints.
- **Phase 3 — 3D Telephoto Viewfinder & Remaining Localities:**
  - Build dedicated Three.js r188 `WebGPURenderer` viewfinder with TSL curvature-matched terrain, focal-length slider, accurate Moon/Sun discs, and optional landmark glTF/LOD2.
  - Run `terrain-prep` for `prague`, `trosky`, and `landstejn` and validate each locality's specific challenge (urban `DMP OK`, far ridge horizon, dense forest canopy).
- **Phase 4 — Portfolio Packaging:**
  - Real-world Czech alignment validation write-up, `criterion` + WebGPU benchmark table in `README.md`, Dockerfile for optional full-stack deploy, and short demo GIF.
