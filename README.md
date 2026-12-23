# Lunaria — Czech Terrain-Aware Sun & Moon Shot Planner

**Live Demo:** [https://hubacekjakub.github.io/Lunaria/](https://hubacekjakub.github.io/Lunaria/)

A deterministic geospatial compute and 3D telephoto planning tool for Czech Republic photography localities. Combines official **ČÚZK** terrain, surface, and planimetry data (`DMR 4G`, `DMP OK`, `ZABAGED®`) with pure-Rust ephemeris (`solar-ephemeris = "0.2.0"`), local metric **East-North-Up (ENU)** hierarchical ray-marching, **WebGPU WGSL / WASM** compute parity, a Moonlight-styled **MapLibre GL JS `6.23.0`** map, and an Unreal-style **Three.js `0.188.0` `WebGPURenderer`** telephoto viewfinder.

![Lunaria interactive workflow — Pálava Děvičky, Prague Vyšehrad, and Hrad Trosky](docs/assets/lunaria-demo.gif)

| Prague — `Vyšehrad Basilica` (`1.19 km`, `300 mm`) | Pálava — `Hrad Děvičky` (`3.20 km`, `300 mm`) | Český ráj — `Hrad Trosky` (`3.87 km`, `300 mm`) |
| :---: | :---: | :---: |
| ![Prague Vyšehrad](docs/assets/lunaria-prague-vysehrad.png) | ![Pálava Děvičky](docs/assets/lunaria-palava-pip.png) | ![Hrad Trosky](docs/assets/lunaria-trosky-pip.png) |

---

## Key Capabilities

1. **Forward Mode ("What happens from my spot?")** — 360° terrain- and `DMP OK` canopy-adjusted horizon profile embedded in the right control rail, live topocentric Sun/Moon azimuth & refracted altitude, illumination fraction, angular semi-diameter, and elevation parallax.
2. **Inverse Mode ("Where should I stand?")** — Select a landmark, date, celestial body, and horizon altitude band (`0°–5°` default). Solves visibility across a `1200×1200` 10 m grid with Earth curvature, terrestrial refraction (`k = 0.13`), `DMP OK` surface obstruction, and `ZABAGED®` walkability masking (`WATER`, `BUILDING`, `HIGHWAY_RAIL`, `RESTRICTED` hard-excluded; **Turistická trasa / footpath / road** boosted `+15%` with a strict *Trails & roads only* toggle).
3. **Interactive Time Scrubber** — Auto-snaps to the optimal alignment timestamp `t*` when selecting a spot or clicking the map, and scrubs live across the horizon window while rotating the celestial azimuth ray and updating the 3D viewfinder.
4. **3D Telephoto Camera PiP** — Dedicated, strictly separate canvas (`three = "0.188.0"` `WebGPURenderer` + TSL node materials) simulating full-frame `70–600 mm` focal lengths, curvature-displaced inner/outer ridges, oriented parametric castle proxies (with optional `GLTFLoader` override), glowing 360° computed horizon silhouette line, and true angular-diameter Sun/Moon discs with lunar phase terminator and bright-limb tilt.

---

## Architecture

```mermaid
flowchart LR
    subgraph Offline["Offline ETL (terrain-prep)"]
        CUZK["ČÚZK EPSG:3045\nDMR 4G · DMP OK · ZABAGED®"] --> CRS["Pure-Rust Krüger/Karney\nTM33N → Local ENU"]
        CRS --> LPK[".lpk v1 Packs\n(zstd level 19, CRC32)"]
    end

    subgraph Browser["Static-First Browser App (web/)"]
        LPK --> WASM["terrain-wasm (pure Rust)\nLocalityEngine + Worker fallback"]
        LPK --> GPU["Offscreen WebGPU\n(shaders/*.wgsl)"]
        GPU --> MAP["MapLibre GL JS 6.23\n(WebGL 2 Canvas)"]
        WASM --> MAP
        WASM --> PIP["Three.js r188\nWebGPURenderer PiP Canvas"]
    end

    subgraph Optional["Optional Self-Hosted Backend"]
        LPK --> API["planner-api (axum 0.8.9)\nHTTP Range + REST"]
    end
```

### Hard Architectural & Math Invariants
- **Separate WebGL2 / WebGPU canvases:** MapLibre renders via WebGL 2; Three.js `WebGPURenderer` renders in its own non-nested `<canvas>` inside the Camera PiP.
- **Single shared `GPUDevice` + transparent CPU fallback:** Offscreen WGSL compute and Three.js `WebGPURenderer` share one `GPUDevice` when WebGPU is available; otherwise compute runs in a dedicated `terrain-wasm` Web Worker and the viewfinder falls back to `WebGPURenderer`'s WebGL2 backend.
- **100% pure Rust (zero FFI) in `astro-core`, `terrain-core`, `terrain-wasm`, and `terrain-prep`:** No GDAL, PROJ, `libclang`, or native C bindings.
- **Single-pass curvature & terrestrial refraction:** $\Delta z(d) = -(1 - k)\frac{d^2}{2R}$ with $R = 6\,371\,000\text{ m}$, $k = 0.13$ applied once to EVRS/Bpv normal heights; astronomical refraction (Bennett/Saemundsson) is applied strictly to celestial discs.
- **Surface obstruction (`DMP OK` only):** `h_obs = max(0.0, dmp_ok - dmr_4g)` conservatively **max-pooled** from `0.5 m → 5 m` and zeroed on all `ZABAGED® WATER` cells. (`DMP 1G` is never used.)

---

## Performance & Optimization

### 1. Conservative Max-Mip Pyramid Ray-Marching (`cargo bench -p terrain-core --bench raymarch -- --quick`)
| Benchmark (360° horizon, `R = 45 km`) | Naive Linear Stepping | Max-Mip Pyramid | Speedup |
|---|---:|---:|---:|
| `horizon_360_flat_45km` | `4.24 ms` | **`2.58 ms`** | **1.64×** |
| `horizon_360_palava_45km` | `10.35 ms` | **`9.33 ms`** | **1.11×** *(1.44× full-sample baseline)* |

### 2. Native Rust vs. WGSL Compute Parity (`NVIDIA GeForce RTX 4060`, Vulkan)
| Kernel / Dataset | Metric | Max Residual | Limit |
|---|---|---:|---:|
| Synthetic `horizon_360` | Elevation delta | `0.000364°` | `≤ 0.02°` |
| Synthetic `inverse_heatmap` | Score delta / mismatches | `0.000008` / `0` | `≤ 0.01` / `0` |
| Pálava `horizon_360` (`45 km`) | Elevation delta | `0.000070°` | `≤ 0.02°` |
| Pálava `inverse_heatmap` (`800` cells) | Score delta / mismatches | `0.000033` / `0` | `≤ 0.01` / `0` |

### 3. Live Browser Compute (Pálava `1200×1200` 10 m grid)
- **WebGPU WGSL:** `~302–349 ms` (offscreen `shaders/inverse_heatmap.wgsl` + iso-contour rasterizer)
- **WASM CPU Worker fallback:** `~111–217 ms` (pure-Rust `terrain-wasm` off main thread)

### 4. Committed `.lpk` v1 Locality Packs (Zstd Level 19, `windowLog=20`)
| Pack | Level 1 Size | Zstd-19 Size | Savings | Key Landmarks & Horizon |
|---|---:|---:|---:|---|
| `palava.v1.lpk` | `17.48 MB` | **`11.25 MB`** | `-35.6%` | `Hrad Děvičky` (`428.4 m`), `Děvín` (`546.8 m`) |
| `prague.v1.lpk` | `23.53 MB` | **`16.13 MB`** | `-31.4%` | `Vyšehrad` (`231.4 m`), `St. Vitus` (`257.8 m`), max canopy `220 m` |
| `trosky.v1.lpk` | `24.35 MB` | **`16.77 MB`** | `-31.1%` | `Hrad Trosky` (`464.3 m`), outer `R=50 km` captures **Sněžka (`1,602.9 m`)** |
| `landstejn.v1.lpk` | `15.70 MB` | **`10.70 MB`** | `-31.9%` | `Hrad Landštejn` (`651.2 m`), `67.8%` dense forest canopy stress test |
| **Total** | `81.06 MB` | **`54.85 MB`** | **`-32.3%`** | Decoded natively by zero-FFI `ruzstd` in Rust & WASM |

### 5. Frontend Bundle Code Splitting (`vite build`)
- App code chunk (`index.js`): **`137.83 kB`** (`45.19 kB` gzip — **-93%** vs unsplit `2,033 kB`)
- App stylesheet (`index.css`): **`11.65 kB`** (`2.71 kB` gzip)
- Cacheable vendor chunks: `vendor-three` (`907.20 kB` / `246.31 kB` gzip), `vendor-maplibre` (`986.06 kB` / `261.22 kB` gzip)
- Pure-Rust WASM binary (`terrain_wasm_bg.wasm`): **`789.22 kB`** (`474.64 kB` gzip)

See [`docs/VALIDATION.md`](docs/VALIDATION.md) for the full 24-vector ephemeris table and real-world Czech alignment results.

---

## Quick Start

### Local Development
```powershell
cd web
npm install
npm run build:wasm
npm run dev
```
Open `http://localhost:5173`. All 4 `.lpk` locality packs are already committed under `web/public/packs/`.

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
