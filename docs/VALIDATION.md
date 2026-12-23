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
| Synthetic `horizon_360` | Max elevation diff | `0.000364°` | `≤ 0.02°` | **PASS** |
| Synthetic `inverse_heatmap` | Max score diff / mismatches | `0.000008` / `0` | `≤ 0.01` / `0` | **PASS** |
| Pálava `horizon_360` (`45 km`) | Max elevation diff | `0.000070°` | `≤ 0.02°` | **PASS** |
| Pálava `inverse_heatmap` (`800` nonzero cells) | Max score diff / mismatches | `0.000033` / `0` | `≤ 0.01` / `0` | **PASS** |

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
