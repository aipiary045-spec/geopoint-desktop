/*
 * The two measurements GeoPoint reports, in the unit the person reading wants.
 *
 * The index stores land as square metres and length as metres — those are the
 * numbers in `area_m2` and `length_m` everywhere in the app, and they never
 * change with a display preference. This module is the only place a stored
 * value becomes a number and a label someone reads, and the only place a unit
 * becomes SI again, so the preview, the explorer and the inspector cannot
 * disagree about what "1.00 mi" means.
 *
 * The factors are exact definitions, not approximations: the international
 * foot is 0.3048 m, the mile is 1609.344 m, the acre is 4046.8564224 m², a
 * hectare is 10 000 m² and a square mile is 1609.344² m². That is what makes
 * the round-trip tests exact rather than hopeful.
 */

export type LengthUnit = "m" | "km" | "ft" | "mi";
export type AreaUnit = "m2" | "ha" | "acre" | "km2" | "sqmi";

interface UnitDef {
  /** What the picker calls it. */
  label: string;
  /** What is printed after the number. */
  suffix: string;
  /** How many base units (metres, square metres) one of this unit is. */
  base: number;
  /** Digits after the point; chosen per unit so the number stays readable. */
  decimals: number;
}

const LENGTH: Record<LengthUnit, UnitDef> = {
  m: { label: "Metres (m)", suffix: "m", base: 1, decimals: 0 },
  km: { label: "Kilometres (km)", suffix: "km", base: 1_000, decimals: 2 },
  ft: { label: "Feet (ft)", suffix: "ft", base: 0.3048, decimals: 0 },
  mi: { label: "Miles (mi)", suffix: "mi", base: 1_609.344, decimals: 2 },
};

const AREA: Record<AreaUnit, UnitDef> = {
  m2: { label: "Square metres (m²)", suffix: "m²", base: 1, decimals: 0 },
  ha: { label: "Hectares (ha)", suffix: "ha", base: 10_000, decimals: 2 },
  acre: { label: "Acres (ac)", suffix: "ac", base: 4_046.856_422_4, decimals: 2 },
  km2: { label: "Square kilometres (km²)", suffix: "km²", base: 1_000_000, decimals: 3 },
  sqmi: {
    label: "Square miles (sq mi)",
    suffix: "sq mi",
    base: 1_609.344 * 1_609.344,
    decimals: 3,
  },
};

/** The order the length picker lists them in: metric first, then imperial. */
export const LENGTH_UNITS: LengthUnit[] = ["m", "km", "ft", "mi"];
export const AREA_UNITS: AreaUnit[] = ["m2", "ha", "acre", "km2", "sqmi"];

export function lengthUnitLabel(unit: LengthUnit): string {
  return LENGTH[unit].label;
}

export function areaUnitLabel(unit: AreaUnit): string {
  return AREA[unit].label;
}

/** True for a value that came out of a preferences file, of unknown age. */
export function isLengthUnit(value: unknown): value is LengthUnit {
  return typeof value === "string" && value in LENGTH;
}

export function isAreaUnit(value: unknown): value is AreaUnit {
  return typeof value === "string" && value in AREA;
}

/** Metres → the chosen unit. */
export function lengthFromSi(metres: number, unit: LengthUnit): number {
  return metres / LENGTH[unit].base;
}

/** The chosen unit → metres. */
export function lengthInSi(value: number, unit: LengthUnit): number {
  return value * LENGTH[unit].base;
}

/** Square metres → the chosen unit. */
export function areaFromSi(squareMetres: number, unit: AreaUnit): number {
  return squareMetres / AREA[unit].base;
}

/** The chosen unit → square metres. */
export function areaInSi(value: number, unit: AreaUnit): number {
  return value * AREA[unit].base;
}

/**
 * Fixed decimals, grouped. The grouping is the only reason this is not a plain
 * `toFixed`: a 100 km route in metres is "123,456 m", which is readable at a
 * glance, where "123456 m" is not.
 */
function number(value: number, decimals: number): string {
  return new Intl.NumberFormat("en-US", {
    minimumFractionDigits: decimals,
    maximumFractionDigits: decimals,
  }).format(value);
}

/**
 * Four radius sizes worth one click, in metres, for the chosen length unit.
 *
 * The sizes are round numbers *in the unit being read* — a quarter mile and
 * 25 miles for an imperial reader, 250 m and 25 km for a metric one — not one
 * set of metric values converted and printed with awkward decimals. All four
 * sit inside the radius control's 100 m – 50 km range in every unit.
 */
export function radiusPresets(unit: LengthUnit): number[] {
  const sizes: Record<LengthUnit, number[]> = {
    m: [250, 1_000, 5_000, 25_000],
    km: [0.25, 1, 5, 25],
    ft: [1_000, 5_000, 10_000, 25_000],
    mi: [0.25, 1, 5, 25],
  };
  // Exactly converted, not rounded: 1,000 ft is 304.8 m, and rounding it to
  // 305 m would print back as "1,001 ft" — a preset that does not say what it is.
  return sizes[unit].map((value) => lengthInSi(value, unit));
}

/**
 * A line length for display. Nothing measured reads "0", so zero and negative
 * values (a point has no length) print a dash instead of a fake number.
 */
export function formatLength(metres: number, unit: LengthUnit = "km"): string {
  if (!(metres > 0)) return "—";
  const def = LENGTH[unit];
  return `${number(lengthFromSi(metres, unit), def.decimals)} ${def.suffix}`;
}

/** A land area for display; same dash rule as [`formatLength`]. */
export function formatArea(squareMetres: number, unit: AreaUnit = "ha"): string {
  if (!(squareMetres > 0)) return "—";
  const def = AREA[unit];
  return `${number(areaFromSi(squareMetres, unit), def.decimals)} ${def.suffix}`;
}
