# Lunaria — Mathematical & Real-World Validation Report

All numerical checks run deterministically in CI and locally via `cargo test --workspace`.

---

## 1. Pure-Rust Ephemeris Accuracy (`astro-core`)

`SolarEphemerisProvider` wraps zero-dependency **`solar-ephemeris = "0.2.0"`** (`MIT OR Apache-2.0`) plus pure-Rust Bennett/Saemundsson astronomical refraction, topocentric parallax validation, and bright-limb zenith angle (`χ − q`). Verified against **24 reference vectors** generated offline from `astronomy-engine@2.1.19` across all 4 Czech localities (solstices, equinoxes, perigee/apogee full Moon, low-horizon rise/set at `0 m` vs `650 m` observer elevation) in [`crates/astro-core/tests/golden_ephemeris.rs`](../crates/astro-core/tests/golden_ephemeris.rs):

| Metric | Max Observed Error | Spec Limit | Status |
|---|---:|---:|---|
| Topocentric azimuth | `0.001767°` | `≤ 0.010000°` | **PASS** |
| Geometric (airless) altitude | `0.000744°` | `≤ 0.010000°` | **PASS** |
| Refracted apparent altitude | `0.000732°` | `≤ 0.050000°` | **PASS** |
| Angular semi-diameter | `0.000009°` | `≤ 0.005000°` | **PASS** |
| Distance relative error | `0.003283%` | — | **PASS** |
| Lunar illumination fraction | `0.004580` | `≤ 0.010000` | **PASS** |
| Bright-limb zenith angle | `0.001713°` | `≤ 1.000000°` | **PASS** |
| Elevation parallax (`0 → 650 m`) | `0.000000°` (exact `-0.000098°`) | exact match | **PASS** |

---

## 2. CRS & Local Metric ENU Invariants

- **ČÚZK `EPSG:3045` (`ETRS89/TM33N`) ↔ WGS84/GRS80:** 6th-order Krüger/Karney series in `f64` (`crates/terrain-prep/src/crs.rs`) — sub-millimeter round-trip residual across all Czech localities.
- **WGS84/GRS80 ↔ ECEF ↔ Local ENU:** Bowring + 3 Newton-Raphson iterations (`crates/astro-core/src/coords.rs`) — `≤ 1e-4 m` round-trip error across 50 km offsets.
- **Curvature + Terrestrial Refraction:** Single-pass $\Delta z(d) = -(1 - k)\frac{d^2}{2R}$ ($R = 6\,371\,000\text{ m}$, $k = 0.13$) applied to EVRS/Bpv terrain heights (zero double-counting). At $d = 50\text{ km}$, $\Delta z = -170.7\text{ m}$ (`≈ 0.196°`).

---

## 3. Native Rust vs. WGSL Compute Parity (`terrain-gpu-test`)

Headless `wgpu` test running the exact shared [`shaders/common.wgsl`](../shaders/common.wgsl), [`shaders/horizon_360.wgsl`](../shaders/horizon_360.wgsl), and [`shaders/inverse_heatmap.wgsl`](../shaders/inverse_heatmap.wgsl) kernels on **`NVIDIA GeForce RTX 4060 (Vulkan)`** against `terrain-core` (`crates/terrain-gpu-test/tests/parity.rs`):

| Test Case | Metric | Observed Residual | Limit | Status |
|---|---|---:|---:|---|
| Synthetic `horizon_360` | Max elevation diff | `0.000091°` | `≤ 0.02°` | **PASS** |
| Synthetic `inverse_heatmap` | Max score diff / mismatches | `0.000008` / `0` | `≤ 0.01` / `0` | **PASS** |
| Pálava `horizon_360` (`45 km`) | Max elevation diff | `0.000190°` | `≤ 0.02°` | **PASS** |
| Pálava `inverse_heatmap` (`217` nonzero cells) | Max score diff / mismatches | `0.000033` / `0` | `≤ 0.01` / `0` | **PASS** |

---

## 4. Real-World Czech Locality Alignment Checks

Executed across all 4 committed zstd level-19 ČÚZK packs (`DMR 4G` + `DMP OK` + `ZABAGED®`) in [`crates/terrain-core/tests/real_alignments.rs`](../crates/terrain-core/tests/real_alignments.rs):

| Locality / Landmark | Date & Body | Alt Band | Mode | Top Spot (UTC, WGS84, Dist, Az, Alt, Clearance) | Mask / Finding |
|---|---|---|---|---|---|
| **Pálava — Hrad Děvičky** | 2026-12-23 Moonset | `0°–5°` | Open | `84%` · `05:42 UTC` · `48.85864°N, 16.69696°E` · `3,203 m` · `306.6°` · `4.67°` · `+4.81°` | 5 ranked spots SE of ridge; zero `WATER`/`BUILDING` |
| **Prague — Vyšehrad Basilica** | 2026-12-23 Moonrise | `0°–5°` | Open | `77%` · `14:30 UTC` · `50.05730°N, 14.40673°E` · `1,189 m` · `49.8°` · `3.06°` · `+2.46°` | On `ROAD_PATH` (`0x08`); clears Vltava & buildings |
| **Prague — St. Vitus Cathedral** | 2026-09-22 Equinox Sun | `0°–8°` | Open (`65 m` self-clr) | `#1` `77%` · `16:19 UTC` · `50.09218°N, 14.41720°E` · `1,203 m` · `263.2°` · `6.06°` · `+4.93°` | Both sunset (`ROAD_PATH`) and sunrise (`#2 05:05 UTC`, `1,115 m`) validated |
| **Český ráj — Hrad Trosky** | 2026-12-23 Moonset | `0°–5°` | Open / Trails | `87%` · `06:10 UTC` · `50.49415°N, 15.27271°E` · `3,874 m` · `310.3°` · `3.01°` · `+3.24°` | 5 open + 2 strict `trails_only` spots (`ROAD_PATH` only) |
| **Trosky Far-Horizon (Krkonoše)** | Outer ring `R=50 km` | `45°–80°` | Bare DEM | **6/8 azimuth bins** hit mountains `≥ 25 km` (Sněžka `1,602.9 m` captured) | Refraction `k=0.13` strictly exceeds `k=0.0` by `> 0.01°` |
| **South Bohemia — Hrad Landštejn** | 2026-06-21 Solstice Sun | `0°–8°` | Canopy test | `ground_z = 651.1 m`; **36/36** horizon bins elevated by `DMP OK` forest canopy | Correctly returns `0` obstructed low-horizon spots in `67.8%` dense forest |

> **Architectural note on large complexes:** `St. Vitus Cathedral` spans ~110 m in length atop Hradčany ridge; using `target_clearance_radius_m = 65 m` prevents the target-to-sky ray from self-occluding on the cathedral's own 96 m south tower while preserving surrounding urban `DMP OK` obstruction checks.

---

## 5. Performance Acceleration Benchmarks (`terrain-core` + `astro-core` + WebGPU)

Measured via `cargo bench -p terrain-core --bench raymarch -- --quick` (release profile with `opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, WASM `+simd128`):

| Benchmark | Baseline / Reference | Optimized | Speedup | Notes |
|---|---:|---:|---:|---|
| `horizon_360_flat_45km/pyramid` | `2.75 ms` (prev) / `3.19 ms` (naive) | **`1.33 ms`** | **2.1×** vs prev (**2.4×** vs naive) | Concave-safe geometric probe seeding + grid-space traversal + O(1) `leading_zeros` promotion |
| `horizon_360_palava_45km/pyramid` | `4.22 ms` (prev) / `3.36 ms` (naive) | **`1.23 ms`** | **3.4×** vs prev (**2.7×** vs naive) | Eliminates valley `lvl=0` drill-down across downhill cells |
| `inverse_grid_palava_1200x1200` | `17.59 ms` (dynamic) | **`1.49 ms`** (precalculated) | **11.8×** | Precalculated 720-bin CSR viewshed + per-bin slope culling + `fmodf`-free angular diff (includes allocating/zeroing 11.52 MB output buffers) |
| `calendar_31d_palava` (terrain only) | `143.75 ms` (dynamic) | **`12.77 ms`** (precalculated) | **11.3×** | Zero-allocation CSR visibility sector scoring (zero ray-marches) |
| `calendar_31d_e2e_palava` (`stride = 1`) | `2,144.6 ms` (exact + dynamic) | **`50.29 ms`** (`FastEphemerisWindow` + precalc) | **42.6×** | 2 h Moon / 6 h Sun Lagrange cubic tables + interpolated `sun_lon_unwrapped` |
| `calendar_31d_e2e_palava` (`stride = 3` UI) | `2,143.5 ms` (exact + dynamic) | **`47.72 ms`** (`FastEphemerisWindow` + precalc) | **44.9×** | Matches `CalendarDrawer.svelte` workload fused into one worker pass |

**Browser / WebGPU pipeline optimizations (`crates/terrain-wasm`, `web/src/**`):**
- **PCIe readback reduction:** `17.28 MB` (`rgba` + `scores` + `best_t`) → **`~6.0 MB`** (`rgba` + `256 KB` GPU-compacted candidate buffer via `extract_candidates` `@group(1)`).
- **Persistent GPU buffer pooling & ROI culling:** Zero per-solve `createBuffer`/`destroy` allocations on repeat solves; packed `roi_x_packed`/`roi_y_packed` uniforms skip out-of-range cells immediately.
- **Zero-JSON hot paths:** `body_state_vec` replaces JSON serialization during 60 fps time-scrubber dragging; `day_ephemeris_and_track_json` and `month_calendar_sweep_json` eliminate duplicate ephemeris sweeps; `App.svelte` caches `targetPatch` across date/band/trail changes; `MapView.svelte` passes a zero-copy `Uint8ClampedArray` view to `ImageData`; `compute_hillshade_rgba` uses precomputed `[u8; 256]` gamma LUTs; `render_moonlight_contours` updates only the expanded `dirty_rect`.

---

## 6. Lossless 2D Spatial Prediction & Precalculated Viewshed Compression (`.lpk` v1)

All 8 committed packs were upgraded from `flags=1` (`k9`/`k10`/`k11` 1D row-deltas) to `flags=5` (`FLAG_HAS_OUTER_RING | FLAG_HAS_PRECALC_LANDMARKS`) with **bit-exact** roundtrip verification:
- **`INNER_DEM_Q16_LORENZO` (`k12`) / `OUTER_DEM_Q16_LORENZO` (`k13`):** 2D clamped Lorenzo planar predictor + 1/3-byte varint (~50% smaller raw input to WASM `ruzstd`).
- **`INNER_CANOPY_U8_MED` (`k14`):** 2D LOCO-I MED predictor + ZigZag `u8`.
- **`PRECALC_LANDMARKS` (`k15`):** 1440-bin (`0.25°`) far-sky horizon slopes + cropped `min_clear_half_m` viewshed encoded via 2D MED + ZigZag (30×–203× Zstd-22 compression ratio).
- **Recompression:** `scripts/recompress_lpk.mjs` using Zstd level `22` (`windowLog = 20`, 1 MB streaming window).

| Pack | Before (bytes) | Final Zstd-22 (bytes) | Net Δ (bytes) | Net % | Precalc `k15` (stored / raw B) | Visible Cells |
|---|---:|---:|---:|---:|---:|---:|
| `bezdez.v1.lpk` | 1,985,072 | 1,869,136 | -115,936 | -5.8% | 49,807 / 2,821,489 | 314,294 (2 lm) |
| `brno.v1.lpk` | 2,168,728 | 1,987,744 | -180,984 | -8.3% | 31,808 / 2,774,198 | 42,701 (2 lm) |
| `jested.v1.lpk` | 2,248,712 | 2,033,736 | -214,976 | -9.6% | 42,879 / 1,442,924 | 180,298 (1 lm) |
| `karlstejn.v1.lpk` | 1,956,976 | 1,742,968 | -214,008 | -10.9% | 7,094 / 1,442,927 | 19,071 (1 lm) |
| `landstejn.v1.lpk` | 1,340,504 | 1,181,104 | -159,400 | -11.9% | 8,064 / 1,002,927 | 12,972 (1 lm) |
| `palava.v1.lpk` | 1,365,712 | 1,290,160 | -75,552 | -5.5% | 94,702 / 2,885,844 | 671,949 (2 lm) |
| `prague.v1.lpk` | 2,253,944 | 2,089,536 | -164,408 | -7.3% | 12,699 / 2,473,576 | 8,324 (2 lm) |
| `trosky.v1.lpk` | 2,176,136 | 1,996,312 | -179,824 | -8.3% | 48,088 / 1,442,924 | 206,478 (1 lm) |
| **8-pack subtotal** | **15,495,784** (14.78 MiB) | **14,190,696** (13.53 MiB) | **-1,305,088** | **-8.4%** | **295,141 / 16,286,809** (**55.2×**) | **1,456,087 (12 lm)** |

**Phase 6 expansion — 12 additional Czech localities (20 total, 24 landmarks, all Zstd-22 `flags=5`):**

| Pack | Final Zstd-22 (bytes) | Size (MiB) | Precalc `k15` (stored / raw B) | Visible Cells |
|---|---:|---:|---:|---:|
| `snezka.v1.lpk` | 1,338,008 | 1.28 MiB | 25,363 / 1,442,924 | 85,640 |
| `praded.v1.lpk` | 2,132,072 | 2.03 MiB | 15,993 / 1,442,924 | 36,762 |
| `lysahora.v1.lpk` | 2,120,528 | 2.02 MiB | 24,833 / 1,442,926 | 51,004 |
| `radhost.v1.lpk` | 2,121,856 | 2.02 MiB | 18,025 / 1,442,925 | 26,479 |
| `rip.v1.lpk` | 1,508,136 | 1.44 MiB | 36,403 / 1,442,921 | 279,831 |
| `hazmburk.v1.lpk` | 1,417,168 | 1.35 MiB | 72,577 / 1,442,926 | 714,884 |
| `milesovka.v1.lpk` | 1,835,496 | 1.75 MiB | 53,725 / 1,442,927 | 218,036 |
| `kuneticka.v1.lpk` | 1,580,512 | 1.51 MiB | 49,036 / 1,442,927 | 235,358 |
| `hluboka.v1.lpk` | 1,549,344 | 1.48 MiB | 15,806 / 1,442,925 | 42,832 |
| `krumlov.v1.lpk` | 1,748,216 | 1.67 MiB | 6,658 / 1,442,925 | 6,315 |
| `pernstyn.v1.lpk` | 2,020,024 | 1.93 MiB | 5,316 / 1,442,926 | 4,438 |
| `bouzov.v1.lpk` | 1,819,608 | 1.74 MiB | 4,030 / 1,442,924 | 3,622 |
| **TOTAL (20 packs)** | **35,381,664** | **33.74 MiB** | **622,906 / 33,601,909** (**53.9×**) | **3,161,288 (24 lm)** |
