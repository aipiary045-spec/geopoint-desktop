import { describe, expect, it } from "vitest";
import { formatCoordinates, formatDms, parseCoordinates, type Coordinates } from "./coords";

function parsed(text: string) {
  const result = parseCoordinates(text);
  if (!result.ok) throw new Error(`expected "${text}" to parse, got: ${result.error}`);
  return result;
}

function error(text: string) {
  const result = parseCoordinates(text);
  if (result.ok) throw new Error(`expected "${text}" to fail, got ${result.value.lat}, ${result.value.lon}`);
  return result.error;
}

const CHICAGO: Coordinates = { lat: 41.8781, lon: -87.6298 };

describe("parseCoordinates", () => {
  it("reads a decimal pair with a comma", () => {
    expect(parsed("41.8781, -87.6298").value).toEqual(CHICAGO);
  });

  it("reads a decimal pair separated only by spaces", () => {
    expect(parsed("41.8781 -87.6298").value).toEqual(CHICAGO);
  });

  it("reads hemisphere letters after the numbers", () => {
    expect(parsed("41.8781 N, 87.6298 W").value).toEqual(CHICAGO);
  });

  it("reads hemisphere letters before the numbers", () => {
    expect(parsed("N41.8781 W87.6298").value).toEqual(CHICAGO);
  });

  it("lets the hemisphere letters decide the order", () => {
    // Longitude first: the letters say which is which, so position is not order.
    expect(parsed("87.6298W 41.8781N").value).toEqual(CHICAGO);
  });

  it("reads degrees, minutes and seconds with symbols", () => {
    const result = parsed(`41°52'41.2"N 87°37'47.3"W`);
    expect(result.format).toBe("dms");
    expect(result.value.lat).toBeCloseTo(41.878111, 6);
    expect(result.value.lon).toBeCloseTo(-87.629806, 6);
  });

  it("reads degrees, minutes and seconds without symbols", () => {
    expect(parsed("41 52 41.2 N, 87 37 47.3 W").value.lat).toBeCloseTo(41.878111, 6);
    expect(parsed("41 52 41.2 N, 87 37 47.3 W").value.lon).toBeCloseTo(-87.629806, 6);
  });

  it("reads degrees and decimal minutes", () => {
    const result = parsed(`51°30.5'N 0°7.5'W`);
    expect(result.format).toBe("dm");
    expect(result.value.lat).toBeCloseTo(51.508333, 6);
    expect(result.value.lon).toBeCloseTo(-0.125, 6);
  });

  it("reads signed decimal degrees in the southern and western hemispheres", () => {
    expect(parsed("-33.8688, 151.2093").value).toEqual({ lat: -33.8688, lon: 151.2093 });
    expect(parsed("33.8688S 151.2093E").value).toEqual({ lat: -33.8688, lon: 151.2093 });
  });

  it("tolerates tabs, newlines and unicode primes", () => {
    expect(parsed("41.8781\tN,\n87.6298\tW").value).toEqual(CHICAGO);
    expect(parsed("41°52′41.2″N 87°37′47.3″W").value.lat).toBeCloseTo(41.878111, 6);
  });

  it("reports the shape it read", () => {
    expect(parsed("41.8781, -87.6298").format).toBe("decimal");
    expect(parsed("41 52.7 N, 87 37.8 W").format).toBe("dm");
    expect(parsed("41 52 41.2 N, 87 37 47.3 W").format).toBe("dms");
  });

  it("accepts the poles and the antimeridian", () => {
    expect(parsed("90, 180").value).toEqual({ lat: 90, lon: 180 });
    expect(parsed("-90, -180").value).toEqual({ lat: -90, lon: -180 });
  });

  it("round-trips through formatCoordinates", () => {
    const again = parsed(formatCoordinates(CHICAGO));
    expect(again.value.lat).toBeCloseTo(CHICAGO.lat, 6);
    expect(again.value.lon).toBeCloseTo(CHICAGO.lon, 6);
  });

  it("round-trips through formatDms", () => {
    expect(formatDms(CHICAGO)).toBe(`41°52′41.2″N 87°37′47.3″W`);
    const again = parsed(formatDms(CHICAGO));
    expect(again.value.lat).toBeCloseTo(CHICAGO.lat, 4);
    expect(again.value.lon).toBeCloseTo(CHICAGO.lon, 4);
  });
});

describe("parseCoordinates refusals", () => {
  it("says what to type when the field is empty", () => {
    expect(error("   ")).toMatch(/Type or paste coordinates/);
  });

  it("refuses text it cannot read", () => {
    expect(error("somewhere near the river")).toMatch(/Cannot read/);
  });

  it("refuses one coordinate", () => {
    expect(error("41.8781")).toMatch(/two coordinates/);
  });

  it("refuses three numbers", () => {
    expect(error("41 52 41.2")).toMatch(/Found 3 numbers/);
  });

  it("refuses more than two coordinates", () => {
    expect(error("41, -87, 12, 5")).toMatch(/Found 4 coordinates/);
  });

  it("refuses a latitude outside the pole", () => {
    expect(error("91.2, 0")).toMatch(/Latitude 91\.2 is outside -90 to 90/);
  });

  it("refuses a longitude outside the antimeridian", () => {
    expect(error("0, 180.5")).toMatch(/Longitude 180\.5 is outside -180 to 180/);
  });

  it("refuses minutes of sixty or more", () => {
    expect(error("41 75 N, 87 10 W")).toMatch(/Minutes must be between 0 and 59 \(got 75\)/);
  });

  it("refuses seconds of sixty or more", () => {
    expect(error(`41 52 61 N, 87 10 10 W`)).toMatch(/Seconds must be between 0 and 59 \(got 61\)/);
  });

  it("refuses a sign that disagrees with a hemisphere letter", () => {
    expect(error("-41.8781 N, 87.6298 W")).toMatch(/use a sign or a hemisphere letter, not both/);
  });

  it("refuses two latitudes", () => {
    expect(error("41.8781N, 41.9N")).toMatch(/Both coordinates are latitudes/);
  });

  it("refuses a hemisphere letter with no number", () => {
    expect(error("N")).toMatch(/has no number/);
  });

  it("refuses fractional degrees followed by minutes", () => {
    expect(error("41.5 52 N, 87 10 W")).toMatch(/whole degrees/);
  });
});
