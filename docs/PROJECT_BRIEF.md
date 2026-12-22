# Project Brief: Czech Terrain-Aware Sun & Moon Planner (MVP)

## 1. Objective
Build a photography planning tool for Czech Republic localities that combines official ČÚZK terrain/surface data with accurate Sun & Moon ephemeris to answer two questions:
1. **Forward Mode ("What happens from my spot?"):** 360° terrain- and canopy-adjusted horizon profile, true sunrise/sunset/moonrise/moonset, golden/blue hour windows, Moon phase, lit-limb tilt, and angular size.
2. **Inverse Mode ("Where should I stand?"):** Given a target landmark (castle, peak, tower), time window, and focal-length / Moon-to-subject scale band, project reverse rays (`azimuth + 180°`) from the target, check line-of-sight to both target and celestial body (including curvature, refraction, and `DMP OK` canopy clearance), mask unwalkable surfaces via ZABAGED®, and render ranked ground shooting zones. Also support open GPS-radius search ("best unobstructed spot near me").
3. **Telephoto Viewfinder Preview:** Select any candidate ground pin to inspect a 3D Three.js `WebGPURenderer` camera simulation at a chosen focal length (e.g., 70–600 mm) showing terrain, horizon ridge, optional LOD2/landmark glTF, and the Sun/Moon disc at true angular scale.

## 2. Proposed Workspace Layout
```text
/
├── AGENTS.md
├── CREDITS.md
├── docs/
│   ├── PROJECT_BRIEF.md
│   └── ARCHITECTURE.md          # Written in Phase 0 after decisions are confirmed
├── crates/
│   ├── astro-core/              # EphemerisProvider trait, WGS84<->ENU, refraction/curvature math
│   ├── terrain-core/            # Pure Rust: ENU heightfield, max-mip pyramid, viewshed, reverse-ray solver
│   ├── terrain-prep/            # Offline CLI: ČÚZK Atom fetch/reproject -> compact binary locality packs
│   ├── terrain-wasm/            # wasm-bindgen bindings for terrain-core (browser CPU fallback)
│   └── planner-api/             # axum 0.8 server: locality manifests, Range-served packs, inverse API
├── web/                         # Svelte 5 + Vite + TS + MapLibre 6.23 + Three.js r188 + WGSL compute
├── data/localities.toml         # Handpicked MVP bounding boxes & target landmarks
└── tests/fixtures/              # Golden astronomy vectors & synthetic/real terrain shadow cases
```

## 3. Phased MVP Plan
- **Phase 0 — Scaffold & Decisions:** Confirm repo name, 3–4 MVP localities, and ephemeris crate choice (`open-ephemeris` vs. native+JS parity). Write `docs/ARCHITECTURE.md` and binary locality pack format spec. Scaffold Cargo workspace + Svelte 5 Vite app + CI.
- **Phase 1 — Vertical Slice (1 Locality, Math & Prep):** Implement `terrain-prep` for 1 locality (e.g., Pálava or Prague Vyšehrad) producing ENU `DMR 4G` + `DMP OK` + max-mip pyramid + ZABAGED® walkability mask. Implement `astro-core` + `terrain-core` forward horizon + 1D reverse-ray inverse solver with golden tests and `criterion` benchmarks.
- **Phase 2 — Interactive Map & Live Compute:** Wire `planner-api` + Svelte 5 + MapLibre GL JS (ČÚZK WMTS) + live reverse-alignment ribbon heatmap via offscreen WebGPU compute (WGSL) with `terrain-wasm` CPU fallback. Assert parity between Rust, WASM, and WGSL outputs.
- **Phase 3 — 3D Telephoto Viewfinder & Polish:** Add dedicated Three.js r188 `WebGPURenderer` viewfinder panel (focal-length slider, true Moon angular scale, terrain + municipal LOD2 / optional licensed glTF landmark). Expand to remaining 2–3 localities.
- **Phase 4 — Portfolio Packaging:** Add real-world Czech alignment validation checks, benchmark table in `README.md`, Dockerfile for one-command deploy, and short demo GIF.

## 4. Out of Scope (MVP)
- Full nationwide Czech preprocessing (keep ETL strictly config-driven per locality).
- Live ČHMÚ ALADIN cloud/weather forecast overlay (leave a clean `WeatherProvider` trait stub for Phase 2).
- User accounts, social sharing, native mobile apps, or ML photo analysis.

## 5. Confirmed Decisions (See [ARCHITECTURE.md](./ARCHITECTURE.md))
1. **Final project/repo name:** **`Lunaria`**
2. **Exact 4 MVP localities:** **`palava`** (Děvičky/Děvín — Phase 1 vertical slice), **`prague`** (Vyšehrad/Hradčany), **`trosky`** (Hrad Trosky), and **`landstejn`** (Hrad Landštejn).
3. **Deployment target:** **Static-first frontend + committed zstd-compressed `.lpk` locality packs** (`web/public/packs/*.lpk`, ~32–36 MB total, WebGPU/WASM compute, zero server cost), with `planner-api` (`axum = "0.8.9"`) as an optional self-hosted backend/API.
4. **Ephemeris & CRS policy:** 100% pure Rust using `solar-ephemeris = "0.2.0"` behind `EphemerisProvider` and ČÚZK `ETRS89/TM33N` (`EPSG:3045`) 2×2 km Atom TIFF feeds.
5. **UI layout:** Moonlight-styled Tactical Console — full-bleed map with right-hand control menu (embedding the 360° horizon profile) and a floating bottom-right Unreal-style Camera PiP.
