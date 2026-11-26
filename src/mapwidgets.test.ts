import { describe, expect, it } from "vitest";
import { graticuleStep, metresBetween, scaleBar } from "./mapwidgets";

describe("graticuleStep", () => {
  it("thins out to whole degrees at continental zooms", () => {
    expect(graticuleStep(0)).toBe(30);
    expect(graticuleStep(1.9)).toBe(30);
    expect(graticuleStep(3)).toBe(10);
    expect(graticuleStep(5)).toBe(5);
    expect(graticuleStep(7)).toBe(1);
  });

  it("tightens to the spacing a parcel is measured at", () => {
    expect(graticuleStep(10)).toBe(0.1);
    expect(graticuleStep(13.9)).toBe(0.01);
    expect(graticuleStep(15)).toBe(0.001);
  });

  it("never returns zero or a negative step", () => {
    for (const zoom of [-3, 0, 4, 8, 11, 14, 22]) {
      expect(graticuleStep(zoom)).toBeGreaterThan(0);
    }
  });
});

describe("scaleBar", () => {
  it("names a round distance and keeps the bar near 150 px", () => {
    const bar = scaleBar(0.5);
    expect(bar.label).toBe("50 m");
    expect(bar.px).toBe(100);
  });

  it("switches to kilometres when metres get long", () => {
    expect(scaleBar(20).label).toBe("2 km");
    expect(scaleBar(20).px).toBe(100);
  });

  it("stays inside its budget whatever the scale", () => {
    for (const mpp of [0.01, 0.1, 0.5, 2, 20, 400, 50_000]) {
      const bar = scaleBar(mpp);
      expect(bar.px).toBeGreaterThan(0);
      expect(bar.px).toBeLessThanOrEqual(150);
      expect(bar.label).toMatch(/^\d+(\.\d+)? (m|km)$/);
    }
  });

  it("says nothing rather than lying when the projection is unusable", () => {
    expect(scaleBar(0)).toEqual({ px: 60, label: "—" });
    expect(scaleBar(-4)).toEqual({ px: 60, label: "—" });
    expect(scaleBar(Number.NaN)).toEqual({ px: 60, label: "—" });
  });
});

describe("metresBetween", () => {
  it("is zero for the same point", () => {
    expect(metresBetween([-1.5, 53.4], [-1.5, 53.4])).toBe(0);
  });

  it("matches the WGS84 mean sphere a degree apart at the equator", () => {
    // 2πR / 360 = 111,195.08 m, within a metre.
    const metres = metresBetween([0, 0], [1, 0]);
    expect(Math.abs(metres - 111_195.08)).toBeLessThan(1);
  });

  it("shrinks a degree of longitude towards the pole", () => {
    const atEquator = metresBetween([0, 0], [1, 0]);
    const atSixty = metresBetween([0, 60], [1, 60]);
    expect(atSixty).toBeLessThan(atEquator);
    expect(atSixty / atEquator).toBeCloseTo(0.5, 1);
  });
});
