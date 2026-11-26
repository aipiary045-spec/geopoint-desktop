import { describe, expect, it } from "vitest";

import {
  AREA_UNITS,
  LENGTH_UNITS,
  areaFromSi,
  areaInSi,
  areaUnitLabel,
  formatArea,
  formatLength,
  isAreaUnit,
  isLengthUnit,
  lengthFromSi,
  lengthInSi,
  lengthUnitLabel,
  radiusPresets,
  type AreaUnit,
  type LengthUnit,
} from "./units";

/** A round trip through a float factor is never bit-exact; compare relatively. */
function expectClose(actual: number, expected: number) {
  const scale = Math.max(Math.abs(expected), 1);
  expect(Math.abs(actual - expected) / scale).toBeLessThan(1e-12);
}

const LENGTH_VALUES = [0, 0.001, 0.3048, 12.5, 1_000, 1_609.344, 123_456.789];
const AREA_VALUES = [
  0, 1, 10_000, 4_046.856_422_4, 25_000.5, 1_000_000, 2_589_988.110_336,
];

describe("unit conversions", () => {
  it.each(LENGTH_UNITS)("lengths round-trip through SI in %s", (unit: LengthUnit) => {
    for (const metres of LENGTH_VALUES) {
      // metres → unit → metres
      expectClose(lengthInSi(lengthFromSi(metres, unit), unit), metres);
      // unit → metres → unit
      const inUnit = lengthFromSi(metres, unit);
      expectClose(lengthFromSi(lengthInSi(inUnit, unit), unit), inUnit);
    }
  });

  it.each(AREA_UNITS)("areas round-trip through SI in %s", (unit: AreaUnit) => {
    for (const squareMetres of AREA_VALUES) {
      expectClose(areaInSi(areaFromSi(squareMetres, unit), unit), squareMetres);
      const inUnit = areaFromSi(squareMetres, unit);
      expectClose(areaFromSi(areaInSi(inUnit, unit), unit), inUnit);
    }
  });

  // The factors are definitions, so these are equalities rather than
  // approximations. If someone "simplifies" 0.3048 or 4046.8564224, this fails.
  const EXACT_LENGTHS: [number, LengthUnit, number][] = [
    [1, "m", 1],
    [1, "km", 1_000],
    [1, "ft", 0.3048],
    [1, "mi", 1_609.344],
  ];
  it.each(EXACT_LENGTHS)("one %s %s is that many metres", (value, unit, metres) => {
    expect(lengthInSi(value, unit)).toBe(metres);
  });

  const EXACT_AREAS: [number, AreaUnit, number][] = [
    [1, "m2", 1],
    [1, "ha", 10_000],
    [1, "acre", 4_046.856_422_4],
    [1, "km2", 1_000_000],
    [1, "sqmi", 2_589_988.110_336],
  ];
  it.each(EXACT_AREAS)("one %s %s is that many square metres", (value, unit, m2) => {
    expect(areaInSi(value, unit)).toBe(m2);
  });

  it("agrees with the definitions people actually use", () => {
    // 5,280 feet in a mile, 640 acres in a square mile, 100 hectares in a km².
    expectClose(lengthFromSi(lengthInSi(1, "mi"), "ft"), 5_280);
    expectClose(areaFromSi(areaInSi(1, "sqmi"), "acre"), 640);
    expectClose(areaFromSi(areaInSi(1, "km2"), "ha"), 100);
    // 1 km is 0.621371… mi, the number the two systems have always disagreed on.
    expectClose(lengthFromSi(1_000, "mi"), 0.621_371_192_237_334);
  });
});

describe("formatting", () => {
  const LENGTH_FORMATS: [number, LengthUnit, string][] = [
    [0, "km", "—"],
    [-12, "m", "—"],
    [812, "m", "812 m"],
    [812, "km", "0.81 km"],
    [812, "ft", "2,664 ft"],
    [812, "mi", "0.50 mi"],
    [1_000, "ft", "3,281 ft"],
    [1_609.344, "mi", "1.00 mi"],
    [123_456.789, "km", "123.46 km"],
  ];
  it.each(LENGTH_FORMATS)("formats %s m as %s", (metres, unit, expected) => {
    expect(formatLength(metres, unit)).toBe(expected);
  });

  const AREA_FORMATS: [number, AreaUnit, string][] = [
    [0, "ha", "—"],
    [-1, "acre", "—"],
    [500, "m2", "500 m²"],
    [25_000, "ha", "2.50 ha"],
    [25_000, "acre", "6.18 ac"],
    [25_000, "km2", "0.025 km²"],
    [25_000, "sqmi", "0.010 sq mi"],
    [4_046.856_422_4, "acre", "1.00 ac"],
    [1_000_000, "km2", "1.000 km²"],
    [2_589_988.110_336, "sqmi", "1.000 sq mi"],
  ];
  it.each(AREA_FORMATS)("formats %s m² as %s", (squareMetres, unit, expected) => {
    expect(formatArea(squareMetres, unit)).toBe(expected);
  });

  it("defaults to the metric pair the app has always shown", () => {
    expect(formatLength(1_500)).toBe("1.50 km");
    expect(formatArea(25_000)).toBe("2.50 ha");
  });
});

describe("reading a preference back", () => {
  // The units are saved as plain strings in prefs.json, which may have been
  // written by any earlier version; an unknown value has to fall back, not throw.
  it("accepts only known units", () => {
    expect(isLengthUnit("mi")).toBe(true);
    expect(isLengthUnit("m")).toBe(true);
    expect(isLengthUnit("acre")).toBe(false);
    expect(isLengthUnit("")).toBe(false);
    expect(isLengthUnit(null)).toBe(false);
    expect(isLengthUnit(7)).toBe(false);

    expect(isAreaUnit("sqmi")).toBe(true);
    expect(isAreaUnit("ha")).toBe(true);
    expect(isAreaUnit("km")).toBe(false);
    expect(isAreaUnit(undefined)).toBe(false);
  });

  it("labels every unit the pickers can offer", () => {
    for (const unit of LENGTH_UNITS) {
      expect(lengthUnitLabel(unit).length).toBeGreaterThan(0);
    }
    for (const unit of AREA_UNITS) {
      expect(areaUnitLabel(unit).length).toBeGreaterThan(0);
    }
  });
});

describe("radiusPresets", () => {
  it("gives round sizes in the unit being read", () => {
    expect(radiusPresets("m").map((m) => formatLength(m, "m"))).toEqual([
      "250 m",
      "1,000 m",
      "5,000 m",
      "25,000 m",
    ]);
    expect(radiusPresets("km").map((m) => formatLength(m, "km"))).toEqual([
      "0.25 km",
      "1.00 km",
      "5.00 km",
      "25.00 km",
    ]);
    expect(radiusPresets("mi").map((m) => formatLength(m, "mi"))).toEqual([
      "0.25 mi",
      "1.00 mi",
      "5.00 mi",
      "25.00 mi",
    ]);
    expect(radiusPresets("ft").map((m) => formatLength(m, "ft"))).toEqual([
      "1,000 ft",
      "5,000 ft",
      "10,000 ft",
      "25,000 ft",
    ]);
  });

  it("converts exactly, so a preset reads back as the number on the chip", () => {
    expectClose(radiusPresets("mi")[1], 1_609.344);
    expectClose(radiusPresets("ft")[0], 304.8);
  });

  it("stays inside the radius control's range in every unit", () => {
    for (const unit of LENGTH_UNITS) {
      for (const metres of radiusPresets(unit)) {
        expect(metres).toBeGreaterThanOrEqual(100);
        expect(metres).toBeLessThanOrEqual(50_000);
      }
    }
  });

  it("is ordered smallest first", () => {
    for (const unit of LENGTH_UNITS) {
      const presets = radiusPresets(unit);
      expect([...presets].sort((a, b) => a - b)).toEqual(presets);
    }
  });
});
