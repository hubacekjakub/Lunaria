---
description: Standing architecture, math invariants, stack pins, and verification rules for the Czech terrain-aware Sun & Moon shot planner.
---

# AGENTS.md — Czech Terrain-Aware Sun & Moon Planner

## Role & Quality Bar
Portfolio-grade geospatial compute & graphics project (Rust backend/CLI + lightweight Svelte 5/TS frontend + WebGPU/WASM). Optimize for mathematical accuracy, clean coordinate-system boundaries, determinism, and measurable performance. Never substitute hand-wavy approximations for verified geometry.

## Hard Architectural Boundaries
1. **No WebGL/WebGPU Canvas Sharing:** MapLibre GL JS renders via WebGL 2; Three.js `WebGPURenderer` renders via WebGPU. Keep them on **separate canvases**:
   - **Map View (MapLibre GL JS):** 2D/2.5D navigation, ČÚZK WMTS base maps, and alignment heatmaps rendered via `CanvasSource`/`ImageSource` (fed by offscreen WebGPU compute or WASM fallback).
   - **3D Viewfinder (Three.js `WebGPURenderer`):** Dedicated canvas showing local terrain mesh, optional LOD2/glTF landmark, true telephoto FOV framing, horizon profile, and Sun/Moon discs at accurate angular diameter.
2. **Zero FFI in `terrain-core` & `terrain-wasm`:** `terrain-core` must stay pure Rust so `terrain-wasm` compiles cleanly to `wasm32-unknown-unknown`. Never pull `cc`/`bindgen`/`libproj` into `terrain-core`.
3. **Offline CRS Standardization (Local Metric ENU):** All ČÚZK `S-JTSK` (`EPSG:5514`) / `ETRS89` rasters and `Bpv`/`EVRS` heights are transformed **once offline** in `terrain-prep` into a locality-centered metric **East-North-Up (ENU)** grid (`f32` meters). Runtime math, WASM, and WGSL shaders operate strictly in local ENU meters with explicit WGS84↔ENU conversion at API/UI boundaries.
4. **No ML in MVP:** Ephemeris, parallax, refraction, and ray-marching are deterministic geometry problems. Do not introduce Hugging Face models in MVP.

## Mathematical & Domain Invariants
- **Earth Curvature & Refraction:** All terrain horizon and inverse-alignment rays must apply curvature + standard atmospheric refraction drop: $\Delta z(d) = -(1 - k)\frac{d^2}{2R}$ with $R = 6\,371\,000\text{ m}$ and $k = 0.13$ (configurable).
- **Topocentric Moon Parallax:** Always compute observer-relative horizontal coordinates including observer elevation. Never use geocentric Moon positions for landmark alignment.
- **Surface Obstruction (`DMP OK` only):** Never build on `DMP 1G` (discontinued Jan 1, 2027). Derive obstruction height via `max(0.0, dmp_ok - dmr_4g)` from ČÚZK `DMP OK` and `DMR 4G`.
- **Hierarchical Acceleration:** Build a mipmapped max-elevation pyramid over each locality heightfield for ray-marching; benchmark pyramid-accelerated queries against naive stepping.
- **Cross-Target Parity:** Native Rust (`terrain-core`), WASM (`terrain-wasm`), and WGSL compute shaders must match within documented angular/elevation tolerances, enforced by shared golden fixtures.

## Pinned Stack & API Rules (Dec 2026)
- **Rust:** `axum = "0.8.9"` (`/{param}` and `/{*rest}` route syntax, MSRV 1.80+), `tokio`, `serde`, `tower-http`.
- **Ephemeris:** Use pure-Rust zero-dependency **`solar-ephemeris = "0.2.0"`** (`MIT OR Apache-2.0`) behind an `EphemerisProvider` trait so native + WASM share one implementation (100% pure-Rust zero-FFI policy; implement any missing topocentric parallax, bright-limb tilt, or astronomical refraction formulas directly in `astro-core`).
- **Frontend:** Svelte 5 + Vite + TypeScript. Pin exact versions: `maplibre-gl = "6.23.0"`, `three = "0.188.0"`.
- **Three.js r188 Rules:** Use `WebGPURenderer` + TSL node materials, `RenderPipeline` (not `PostProcessing`), `Timer` (not `Clock`), `PCFShadowMap` (not `PCFSoftShadowMap`), `GPUTimer` (not `trackTimestamp`), and `Scene.environment`/`LightProbeGrid` (not `LightProbe`). Do not import removed legacy addons (`Water2`, `Refractor`, `GTAOPass`, `SSAOPass`).

## Data Sources & Licensing Hygiene
- **ČÚZK Atom Feeds (CC BY 4.0 — must attribute in UI & `CREDITS.md`):**
  - **Primary (`ETRS89/TM33N`, `EPSG:3045`, 2×2 km tiles — pure-Rust zero-FFI reprojection):**
    - `DMR 4G`: `https://atom.cuzk.gov.cz/DMR4G-ETRS89-TIFF/DMR4G-ETRS89-TIFF.xml`
    - `DMP OK`: `https://atom.cuzk.gov.cz/DMPOK-ETRS89-TIFF/DMPOK-ETRS89-TIFF.xml`
  - **Legacy/interop (`S-JTSK`, `EPSG:5514`):**
    - `DMR 4G` (5 m bare terrain, 32-bit float TIFF): `https://atom.cuzk.gov.cz/DMR4G-SJTSK-TIFF/DMR4G-SJTSK-TIFF.xml`
    - `DMP OK` (surface canopy/buildings, TIFF): `https://atom.cuzk.gov.cz/DMPOK-SJTSK-TIFF/DMPOK-SJTSK-TIFF.xml`
  - `ZABAGED®` planimetry (water/roads/trails masking): `https://ags.cuzk.gov.cz/arcgis/rest/services/ZABAGED_POLOHOPIS/MapServer` (or Atom vector downloads).
- **ČÚZK WMTS (`EPSG:3857`):** `ORTOFOTO_WM` and `ZTM_WM` under `https://ags.cuzk.gov.cz/arcgis1/rest/services/`.
- **3D Scans & Raw Data:** Never commit raw ČÚZK dumps or non-commercial/restricted 3D meshes into Git. Compact processed zstd `.lpk` locality packs (`web/public/packs/*.lpk`, ~32–36 MB total across 4 MVP localities) may be committed for zero-setup static hosting. Store locality configs in `data/localities.toml` and provide reproducible fetch/prep scripts + `CREDITS.md`.

## Verification Commands (Keep Green)
- `cargo test --workspace` (unit + golden astronomy/CRS/alignment fixtures)
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo bench -p terrain-core` (naive vs. max-mip pyramid latency)
- `cd web && npm run check && npm run build`
- `cd web && npm run test:e2e` (Playwright E2E tests for layout, attribution, and interactive flows)
