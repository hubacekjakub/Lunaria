# Credits & Data Attribution

## Official Geospatial Data (ČÚZK — CC BY 4.0)
All elevation, surface, planimetry, and base-map layers are provided by **Český úřad zeměměřický a katastrální (ČÚZK)** under the Creative Commons Attribution 4.0 International license ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)).

- **DMR 4G** (Digital Terrain Model of the Czech Republic, 4th Generation, 5 m grid, `EPSG:3045` / `ETRS89/TM33N`):
  `https://atom.cuzk.gov.cz/DMR4G-ETRS89-TIFF/DMR4G-ETRS89-TIFF.xml`
- **DMP OK** (Digital Surface Model from Image Correlation, 0.5 m grid, `EPSG:3045` / `ETRS89/TM33N`):
  `https://atom.cuzk.gov.cz/DMPOK-ETRS89-TIFF/DMPOK-ETRS89-TIFF.xml`
- **ZABAGED® Planimetry** (water, buildings, roads, trails masking):
  `https://ags.cuzk.gov.cz/arcgis/rest/services/ZABAGED_POLOHOPIS/MapServer`
- **ORTOFOTO_WM** (WMTS `EPSG:3857` aerial imagery):
  `https://ags.cuzk.gov.cz/arcgis1/rest/services/ORTOFOTO_WM/MapServer`
- **ZTM_WM** (WMTS `EPSG:3857` base topographic map):
  `https://ags.cuzk.gov.cz/arcgis1/rest/services/ZTM_WM/MapServer`

*Required UI attribution:* `© ČÚZK (CC BY 4.0)`

## Open-Source Libraries
- **Rust backend & pure-Rust core:** `solar-ephemeris` (MIT/Apache-2.0), `axum` (MIT), `tokio` (MIT), `tower-http` (MIT), `wgpu` (MIT/Apache-2.0), `ruzstd` (MIT), `tiff` (MIT), `quick-xml` (MIT), `bytemuck` (Zlib/Apache-2.0/MIT), `crc32fast` (MIT/Apache-2.0), `serde` (MIT/Apache-2.0), `criterion` (MIT/Apache-2.0).
- **Frontend:** `svelte` (MIT), `vite` (MIT), `maplibre-gl` (BSD-3-Clause), `three` (MIT).
- **Test fixture generation (dev only):** `astronomy-engine` by Don Cross (MIT) — used strictly offline to generate `tests/fixtures/golden_ephemeris.json`.
