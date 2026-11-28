import { describe, expect, it } from "vitest";
import {
  CLICK_SLOP_PX,
  graticuleStep,
  handleHitBox,
  isClick,
  metresBetween,
  scaleBar,
} from "./mapwidgets";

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
  it("names a round distance in feet and keeps the bar near 150 px", () => {
    const bar = scaleBar(0.5);
    expect(bar.label).toBe("200 ft");
    expect(bar.px).toBe(122);
  });

  it("switches to miles once the bar is a mile or more", () => {
    expect(scaleBar(20).label).toBe("1 mi");
    expect(scaleBar(20).px).toBe(80);
    expect(scaleBar(400).label).toBe("20 mi");
  });

  it("stays inside its budget whatever the scale", () => {
    for (const mpp of [0.01, 0.1, 0.5, 2, 20, 400, 50_000]) {
      const bar = scaleBar(mpp);
      expect(bar.px).toBeGreaterThan(0);
      expect(bar.px).toBeLessThanOrEqual(150);
      expect(bar.label).toMatch(/^[\d,]+(\.\d+)? (ft|mi)$/);
    }
  });

  it("says nothing rather than lying when the projection is unusable", () => {
    expect(scaleBar(0)).toEqual({ px: 60, label: "—" });
    expect(scaleBar(-4)).toEqual({ px: 60, label: "—" });
    expect(scaleBar(Number.NaN)).toEqual({ px: 60, label: "—" });
  });
});

describe("isClick", () => {
  it("counts a press that never moved as a click", () => {
    expect(isClick({ x: 10, y: 10 }, { x: 10, y: 10 })).toBe(true);
    expect(isClick({ x: 10, y: 10 }, { x: 12, y: 11 })).toBe(true);
  });

  it("forgives the drift of a trackpad click, which used to be read as a pan", () => {
    expect(CLICK_SLOP_PX).toBeGreaterThan(4);
    // 7.2 px away: more than the old 4 px slop, still a click.
    expect(isClick({ x: 10, y: 10 }, { x: 16, y: 14 })).toBe(true);
  });

  it("counts a press that moved as a pan, so no corner is left behind", () => {
    expect(isClick({ x: 10, y: 10 }, { x: 40, y: 10 })).toBe(false);
    expect(isClick({ x: 10, y: 10 }, { x: 22, y: 18 })).toBe(false);
  });

  it("takes a slop for the hand that shakes", () => {
    expect(isClick({ x: 0, y: 0 }, { x: 9, y: 0 }, 10)).toBe(true);
  });
});

describe("handleHitBox", () => {
  it("wraps the point in a square wide enough for a trackpad", () => {
    expect(handleHitBox({ x: 100, y: 50 })).toEqual([
      [91, 41],
      [109, 59],
    ]);
  });

  it("keeps the point at its centre whatever the slop", () => {
    const [[left, top], [right, bottom]] = handleHitBox({ x: 7, y: -3 }, 20);
    expect((left + right) / 2).toBe(7);
    expect((top + bottom) / 2).toBe(-3);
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
