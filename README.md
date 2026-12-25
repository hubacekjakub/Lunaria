# Lunaria — Czech Terrain-Aware Moon Shot Planner

**Live Demo:** [https://hubacekjakub.github.io/Lunaria/](https://hubacekjakub.github.io/Lunaria/)

A deterministic geospatial compute and 3D telephoto planning tool for Czech Republic photography localities. Combines official **ČÚZK** terrain, surface, and planimetry data (`DMR 4G`, `DMP OK`, `ZABAGED®`) with pure-Rust ephemeris (`solar-ephemeris = "0.2.0"`), local metric **East-North-Up (ENU)** hierarchical ray-marching, **WebGPU WGSL / WASM** compute parity, a Moonlight-styled **MapLibre GL JS `6.23.0`** map (with automatic 2D Canvas fallback), and an Unreal-style **Three.js `0.188.0` `WebGPURenderer`** telephoto viewfinder.

### 1. Real-Date Lunar Calendar & 24h Horizon Timeline
Instant open/hide (`< 16 ms`) left calendar drawer with real `Europe/Prague` dates, Moon phases, Full Moon jump, off-thread terrain-visibility month sweep, glowing **Moonrise** (warm gold) and **Moonset** (blue) horizon windows, `Zoom ±90m`, and live 3D viewfinder scrubbing around `t*`.

![Lunaria Lunar Calendar, 24h horizon timeline, and 3D viewfinder scrubbing](docs/assets/lunaria-calendar-timeline.gif)

### 2. 22 Czech Localities, KČT Trails, Ortofoto & Dual-Pin UX
Toggleable KČT tourist trail overlay, `Stand Here` / `Shoot This` dual-pin placement with magnetic snapping, `70–600 mm` telephoto lens presets, and instant switching between `ZTM Topo` and `Ortofoto` across 22 committed Czech localities.

![Lunaria 8 localities, KČT trails, Ortofoto base map, and telephoto zoom](docs/assets/lunaria-localities-trails.gif)

| Prague — `Vyšehrad Basilica` (`1.19 km`, `300 mm`) | Pálava — `Hrad Děvičky` (`3.20 km`, `300 mm`) | Český ráj — `Hrad Trosky` (`3.87 km`, `300 mm`) |
| :---: | :---: | :---: |
| ![Prague Vyšehrad](docs/assets/lunaria-prague-vysehrad.png) | ![Pálava Děvičky](docs/assets/lunaria-palava-pip.png) | ![Hrad Trosky](docs/assets/lunaria-trosky-pip.png) |

---

## Key Capabilities

1. **Forward Mode ("What happens from my spot?")** — 360° terrain- and `DMP OK` canopy-adjusted horizon profile embedded in the right control rail, live topocentric Moon azimuth & refracted altitude, illumination fraction, angular semi-diameter, and elevation parallax.
2. **Inverse Mode ("Where should I stand?")** — Select a landmark, date, and horizon altitude band (`0°–5°` default). Solves visibility across a `1200×1200` 10 m grid with Earth curvature, terrestrial refraction (`k = 0.13`), `DMP OK` surface obstruction, and `ZABAGED®` walkability masking (`WATER`, `BUILDING`, `HIGHWAY_RAIL`, `RESTRICTED` hard-excluded; **Turistická trasa / footpath / road** boosted `+15%` with a strict *Trails & roads only* toggle).
3. **Real-Date Lunar Calendar (`Europe/Prague`)** — Permanently anchored below `LUNARIA · <Target>` with instant open/hide (`14.6 ms` / `8.4 ms` live), daily Moon phase icons, **Today / Full Moon / Best Day** quick jumps, and an off-thread chunked terrain-visibility month sweep with live progress bar and per-month caching.
4. **Full-Width 24h Horizon Timeline** — Pre-calculated **Moonrise** (warm gold, `↗`) and **Moonset** (blue, `↘`) horizon-proximity zones, clickable window pills, `Zoom ±90m` focus mode, and `t*` auto-snap while rotating the azimuth ray and updating the 3D viewfinder.
5. **Dual-Pin UX, KČT Trails & Magnetism** — Tactical `Stand Here` / `Shoot This` / `Snap` / `Trails` bar with typed landmark markers, custom target placement, toggleable KČT tourist trail GeoJSON overlay, and magnetic snapping to ranked spots, KČT trails, and paths (hold `Alt` to bypass).
6. **3D Telephoto Camera PiP** — Dedicated, strictly separate canvas (`three = "0.188.0"` `WebGPURenderer` + TSL node materials) simulating full-frame `70–600 mm` focal lengths, curvature-displaced inner/outer ridges, oriented parametric castle proxies (with optional `GLTFLoader` override), glowing 360° computed horizon silhouette line, and true angular-diameter Moon disc with lunar phase terminator and bright-limb tilt.

---

## Architecture

```mermaid
flowchart LR
    subgraph Offline["Offline ETL (terrain-prep)"]
        CUZK["ČÚZK EPSG:3045\nDMR 4G · DMP OK · ZABAGED®"] --> CRS["Pure-Rust Krüger/Karney\nTM33N → Local ENU"]
        CRS --> LPK[".lpk v1 Compact Packs\n(Delta Q16 + u8 canopy, zstd-19)"]
    end

    subgraph Browser["Static-First Browser App (web/)"]
        LPK --> WORKER["Dedicated Web Worker\nterrain-wasm (sole LocalityEngine)"]
        WORKER --> GPU["Offscreen WebGPU\n(shaders/*.wgsl)"]
        GPU --> MAP["MapLibre GL JS 6.23\n(WebGL 2 / 2D Fallback)"]
        WORKER --> MAP
        WORKER --> PIP["Three.js r188\nWebGPURenderer PiP Canvas"]
    end

    subgraph Optional["Optional Self-Hosted Backend"]
        LPK --> API["planner-api (axum 0.8.9)\nHTTP Range + REST"]
    end
```

### Hard Architectural & Math Invariants
- **Separate WebGL2 / WebGPU canvases:** MapLibre renders via WebGL 2 (with an automatic interactive Web Mercator 2D Canvas fallback if WebGL2 context creation fails); Three.js `WebGPURenderer` renders in its own non-nested `<canvas>` inside the Camera PiP.
- **Zero main-thread heavy WASM & zero duplicate `.lpk` RAM:** A dedicated Web Worker owns the sole `LocalityEngine` instance (decode, pyramids, hillshade, ephemeris sweeps, sky clearances, candidate ranking, trail snapping, and CPU fallback solves) using zero-copy `ArrayBuffer` transfers. The main thread keeps only stateless `body_state_json` / `next_full_moon_utc_ms` and pure-TS GRS80 ENU math for 60 fps time scrubbing.
- **Single shared `GPUDevice` + transparent CPU fallback:** Offscreen WGSL compute and Three.js `WebGPURenderer` share one `GPUDevice` when WebGPU is available; otherwise compute runs in the `terrain-wasm` Web Worker and the viewfinder falls back to `WebGPURenderer`'s WebGL2 backend.
- **100% pure Rust (zero FFI) in `astro-core`, `terrain-core`, `terrain-wasm`, and `terrain-prep`:** No GDAL, PROJ, `libclang`, or native C bindings.
- **Single-pass curvature & terrestrial refraction:** $\Delta z(d) = -(1 - k)\frac{d^2}{2R}$ with $R = 6\,371\,000\text{ m}$, $k = 0.13$ applied once to EVRS/Bpv normal heights; astronomical refraction (Bennett/Saemundsson) is applied strictly to the Moon disc.
- **Surface obstruction (`DMP OK` only):** `h_obs = max(0.0, dmp_ok - dmr_4g)` conservatively **max-pooled** from `0.5 m → 5 m` and zeroed on all `ZABAGED® WATER` cells. (`DMP 1G` is never used.)

---

## Performance & Optimization

### 1. Acceleration Benchmarks (`cargo bench -p terrain-core --bench raymarch -- --quick`)
| Workload | Baseline | Optimized | Speedup |
|---|---:|---:|---:|
| `horizon_360_flat_45km/pyramid` | `2.75 ms` (`3.19 ms` naive) | **`1.33 ms`** | **2.1×** (**2.4×** vs naive) |
| `horizon_360_palava_45km/pyramid` | `4.22 ms` (`3.36 ms` naive) | **`1.23 ms`** | **3.4×** (**2.7×** vs naive) |
| `inverse_grid_palava_1200x1200` | `17.59 ms` (dynamic) | **`1.49 ms`** (precalc) | **11.8×** |
| `calendar_31d_palava` (terrain) | `143.75 ms` (dynamic) | **`12.77 ms`** (precalc) | **11.3×** |
| `calendar_31d_e2e_palava` (`stride=3` UI) | `2,143.5 ms` (exact + dynamic) | **`47.72 ms`** (`FastEphemerisWindow` + precalc) | **44.9×** |

### 2. Native Rust vs. WGSL Compute Parity (`NVIDIA GeForce RTX 4060`, Vulkan)
| Kernel / Dataset | Metric | Max Residual | Limit |
|---|---|---:|---:|
| Synthetic `horizon_360` | Elevation delta | `0.000091°` | `≤ 0.02°` |
| Synthetic `inverse_heatmap` | Score delta / mismatches | `0.000008` / `0` | `≤ 0.01` / `0` |
| Pálava `horizon_360` (`45 km`) | Elevation delta | `0.000190°` | `≤ 0.02°` |
| Pálava `inverse_heatmap` (`217` cells) | Score delta / mismatches | `0.000033` / `0` | `≤ 0.01` / `0` |

### 3. Live Browser Responsiveness (`https://hubacekjakub.github.io/Lunaria/`)
- **Lunar Calendar open (first frame):** **`14.6 ms`** *(off-thread single-sweep worker + cached months)*
- **Lunar Calendar hide (first frame):** **`8.4 ms`** *(immediate guard + in-flight cancellation)*
- **WebGPU PCIe readback:** **`~6.0 MB`** *(down from `17.28 MB` via `extract_candidates` GPU compaction)*

### 4. Committed `.lpk` v1 Compact Locality Packs (2D Lorenzo/MED + Precalc `k15` + Zstd-22)
| Pack | Size | Locality / Region |
|---|---:|---|
| `palava.v1.lpk` | **`1.23 MiB`** | Pálava (`Hrad Děvičky`, `Děvín`) |
| `prague.v1.lpk` | **`1.99 MiB`** | Prague (`Vyšehrad`, `St. Vitus`) |
| `trosky.v1.lpk` | **`1.90 MiB`** | Český ráj (`Hrad Trosky`, outer horizon captures **Sněžka**) |
| `landstejn.v1.lpk` | **`1.13 MiB`** | Česká Kanada (`Hrad Landštejn`) |
| `jested.v1.lpk` | **`1.94 MiB`** | Liberec (`Ještěd`) |
| `karlstejn.v1.lpk` | **`1.66 MiB`** | Český kras (`Hrad Karlštejn`) |
| `bezdez.v1.lpk` | **`1.78 MiB`** | Máchův kraj (`Hrad Bezděz`, `Malý Bezděz`) |
| `brno.v1.lpk` | **`1.90 MiB`** | Brno (`Špilberk`, `Petrov`) |
| `snezka.v1.lpk` | **`1.28 MiB`** | Krkonoše (`Sněžka Summit`, 1,603 m) |
| `praded.v1.lpk` | **`2.03 MiB`** | Jeseníky (`Praděd TV Tower`, 1,637.5 m) |
| `lysahora.v1.lpk` | **`2.02 MiB`** | Beskydy (`Lysá hora Tower`) |
| `radhost.v1.lpk` | **`2.02 MiB`** | Beskydy (`Radhošť Chapel`) |
| `rip.v1.lpk` | **`1.44 MiB`** | Ústí (`Hora Říp — Rotunda sv. Jiří`) |
| `hazmburk.v1.lpk` | **`1.35 MiB`** | Ústí (`Hrad Hazmburk`) |
| `milesovka.v1.lpk` | **`1.75 MiB`** | České středohoří (`Milešovka Observatory`) |
| `kuneticka.v1.lpk` | **`1.51 MiB`** | Pardubice (`Hrad Kunětická hora`) |
| `hluboka.v1.lpk` | **`1.48 MiB`** | South Bohemia (`Zámek Hluboká`) |
| `krumlov.v1.lpk` | **`1.67 MiB`** | South Bohemia (`Český Krumlov Tower`) |
| `pernstyn.v1.lpk` | **`1.93 MiB`** | Vysočina (`Hrad Pernštejn`) |
| `bouzov.v1.lpk` | **`1.74 MiB`** | Olomouc (`Hrad Bouzov`) |
| `buchlov.v1.lpk` | **`1.78 MiB`** | Zlín / Chřiby (`Hrad Buchlov`) |
| `sovinec.v1.lpk` | **`1.71 MiB`** | Moravian-Silesian (`Hrad Sovinec`) |
| **Total (22 localities, 26 landmarks)** | **`37.23 MiB`** | Zstd-22 compressed (`k12`/`k13` Lorenzo + `k14` MED + `k15` precalc viewsheds) |

### 5. Frontend Bundle Code Splitting (`vite build`)
- App code chunk (`index.js`): **`192.66 kB`** (`61.30 kB` gzip)
- App stylesheet (`index.css`): **`23.20 kB`** (`4.72 kB` gzip)
- Dedicated compute worker (`wasm-worker.js`): **`19.88 kB`**
- Cacheable vendor chunks: `vendor-three` (`907.20 kB` / `246.31 kB` gzip), `vendor-maplibre` (`986.06 kB` / `261.22 kB` gzip)
- Pure-Rust WASM binary (`terrain_wasm_bg.wasm`, `+simd128`): **`842.31 kB`** (`494.13 kB` gzip)

See [`docs/VALIDATION.md`](docs/VALIDATION.md) for the full 24-vector ephemeris table, compression breakdown, and real-world Czech alignment results.

---

## Quick Start

### Local Development
```powershell
cd web
npm install
npm run build:wasm
npm run dev
```
Open `http://localhost:5173`. All 22 `.lpk` locality packs and KČT trail GeoJSONs are committed under `web/public/`.

### Single-Container Docker (Frontend + Optional `planner-api`)
```bash
docker build -t lunaria .
docker run --rm -p 8080:8080 lunaria
```
Serves `web/dist`, HTTP `Range`-enabled `/packs/{slug}`, and REST endpoints (`/api/health`, `/api/localities`, `/api/horizon`, `/api/inverse`) on `http://localhost:8080`.

### Rebuilding Locality Packs from Official ČÚZK Feeds
```powershell
cargo run --release -p terrain-prep -- build --locality palava --out web/public/packs/palava.v1.lpk
node scripts/recompress_lpk.mjs web/public/packs/palava.v1.lpk
cargo run --release -p terrain-prep -- inspect web/public/packs/palava.v1.lpk
```

---

## Verification Commands
```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo check -p terrain-wasm --target wasm32-unknown-unknown
cargo bench -p terrain-core --bench raymarch -- --quick
cd web && npm run check && npm run build && npm run test:e2e
```

---

## Credits & Licensing
Official ČÚZK elevation, surface, planimetry, and base-map datasets are used under **[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)**: `© ČÚZK (CC BY 4.0) · DMR 4G, DMP OK, ZABAGED®, ORTOFOTO_WM, ZTM_WM`. See [`CREDITS.md`](CREDITS.md) for full dataset links and open-source dependency licenses.
