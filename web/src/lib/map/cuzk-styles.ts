import type { StyleSpecification } from 'maplibre-gl';

export type BasemapKind = 'ztm' | 'ortho';

export const CUZK_ATTRIBUTION = '© ČÚZK (CC BY 4.0) · DMR 4G, DMP OK, ZABAGED®';

export function cuzkTileUrl(kind: BasemapKind): string {
  if (kind === 'ortho') {
    return 'https://ags.cuzk.gov.cz/arcgis1/rest/services/ORTOFOTO_WM/MapServer/tile/{z}/{y}/{x}';
  }
  return 'https://ags.cuzk.gov.cz/arcgis1/rest/services/ZTM_WM/MapServer/tile/{z}/{y}/{x}';
}

/**
 * Create a minimal nocturnal MapLibre GL JS 6.23 style using ČÚZK WMTS (EPSG:3857).
 * Overlaid DEM hillshade and moonlight iso-contour zones are added dynamically once `.lpk` loads.
 */
export function buildCuzkStyle(kind: BasemapKind): StyleSpecification {
  return {
    version: 8,
    name: `Lunaria Moonlight (${kind.toUpperCase()})`,
    sources: {
      'cuzk-base': {
        type: 'raster',
        tiles: [cuzkTileUrl(kind)],
        tileSize: 256,
        minzoom: 6,
        maxzoom: 18,
        attribution: CUZK_ATTRIBUTION,
      },
    },
    layers: [
      {
        id: 'lunaria-bg',
        type: 'background',
        paint: {
          'background-color': '#050811',
        },
      },
      {
        id: 'cuzk-base-layer',
        type: 'raster',
        source: 'cuzk-base',
        paint:
          kind === 'ortho'
            ? {
                'raster-brightness-max': 0.56,
                'raster-contrast': 0.25,
                'raster-saturation': -0.35,
                'raster-hue-rotate': 195,
              }
            : {
                'raster-brightness-max': 0.48,
                'raster-contrast': 0.35,
                'raster-saturation': -0.65,
                'raster-hue-rotate': 190,
              },
      },
    ],
  };
}
