/**
 * The numbers behind the map's chrome: graticule spacing, scale-bar choice and
 * great-circle distance.
 *
 * Kept out of `App.tsx` so they can be tested without a map or a browser: they
 * are the only part of the drawing chrome that can be wrong silently, and a
 * scale bar that lies is worse than no scale bar.
 */

/** Graticule spacing for a zoom level: continents down to hectares. */
export function graticuleStep(zoom: number): number {
  if (zoom < 2) return 30;
  if (zoom < 4) return 10;
  if (zoom < 6) return 5;
  if (zoom < 8) return 1;
  if (zoom < 11) return 0.1;
  if (zoom < 14) return 0.01;
  return 0.001;
}

/**
 * A round scale bar for a given metres-per-pixel.
 *
 * The largest 1/2/5 × 10ⁿ distance that still fits inside 150 px, so the bar
 * changes size smoothly instead of jumping, and always names a round number.
 */
export function scaleBar(metresPerPixel: number): { px: number; label: string } {
  if (!Number.isFinite(metresPerPixel) || metresPerPixel <= 0) {
    return { px: 60, label: "—" };
  }
  const candidates = [
    1, 2, 5, 10, 20, 50, 100, 200, 500, 1_000, 2_000, 5_000, 10_000, 20_000, 50_000,
    100_000, 200_000, 500_000, 1_000_000, 2_000_000,
  ];
  let metres = candidates[0];
  for (const candidate of candidates) {
    if (candidate / metresPerPixel > 150) break;
    metres = candidate;
  }
  const label = metres >= 1_000 ? `${metres / 1_000} km` : `${metres} m`;
  return { px: Math.round(metres / metresPerPixel), label };
}

/** Great-circle metres between two lon/lat pairs, on the WGS84 mean sphere. */
export function metresBetween(a: [number, number], b: [number, number]): number {
  const R = 6_371_008.8;
  const rad = Math.PI / 180;
  const dLat = (b[1] - a[1]) * rad;
  const dLon = (b[0] - a[0]) * rad;
  const h =
    Math.sin(dLat / 2) ** 2 +
    Math.cos(a[1] * rad) * Math.cos(b[1] * rad) * Math.sin(dLon / 2) ** 2;
  return 2 * R * Math.asin(Math.min(1, Math.sqrt(h)));
}
