import { describe, expect, it } from "vitest";
import { matchesType, plainType, typeGroups } from "./geometry";
import type { ExplorerQuery } from "./api";
import { demoExplorerPage } from "./demo";

describe("typeGroups", () => {
  it("offers one option per plain word, with the counts added", () => {
    const groups = typeGroups([
      ["Point", 11],
      ["Polygon", 6],
      ["MultiPolygon", 2],
      ["LineString", 5],
      ["MultiLineString", 1],
    ]);
    expect(groups.map((g) => `${g.label} (${g.count})`)).toEqual([
      "Point (11)",
      "Area (8)",
      "Line (6)",
    ]);
    expect(groups.map((g) => g.key)).toEqual(["point", "area", "line"]);
  });

  it("keeps a name it has not met as its own option, as written", () => {
    const groups = typeGroups([
      ["GeometryCollection", 2],
      ["Model", 1],
    ]);
    expect(groups.map((g) => [g.key, g.label])).toEqual([
      ["GeometryCollection", "GeometryCollection"],
      ["Model", "Model"],
    ]);
  });

  it("says the same word for a prefixed name", () => {
    expect(plainType("kml:Polygon")).toBe("Area");
    expect(typeGroups([["kml:Polygon", 3]])[0]).toEqual({
      key: "area",
      label: "Area",
      count: 3,
    });
  });
});

describe("matchesType", () => {
  it("covers every spelling of the word", () => {
    expect(matchesType("Polygon", "area")).toBe(true);
    expect(matchesType("MultiPolygon", "area")).toBe(true);
    expect(matchesType("LineString", "line")).toBe(true);
    expect(matchesType("MultiLineString", "line")).toBe(true);
    expect(matchesType("Point", "point")).toBe(true);
    expect(matchesType("MultiPoint", "point")).toBe(true);
    expect(matchesType("Polygon", "line")).toBe(false);
    expect(matchesType("LineString", "area")).toBe(false);
    // A set that mixes shapes has no single word, so no word claims it.
    expect(matchesType("MultiGeometry", "area")).toBe(false);
    expect(matchesType("MultiGeometry", "line")).toBe(false);
  });

  it("matches a name it has not met by that name, and nothing else", () => {
    expect(matchesType("Model", "Model")).toBe(true);
    expect(matchesType("Model", "model")).toBe(false);
    expect(matchesType("Polygon", "Model")).toBe(false);
    expect(matchesType(null, "area")).toBe(false);
    expect(matchesType("Polygon", "")).toBe(true);
  });
});

describe("the demo table", () => {
  const page = (geomType: string, offset = 0) => {
    const query: ExplorerQuery = {
      datasetId: 1,
      text: null,
      geomType,
      folder: null,
      sort: "name",
      descending: false,
      limit: 50,
      offset,
    };
    return demoExplorerPage(query);
  };

  it("filters by the word, not by the spelling", () => {
    const areas = page("area");
    expect(areas.rows.length).toBeGreaterThan(0);
    expect(
      areas.rows.every((r) => (r.geom_type ?? "").toLowerCase().includes("polygon")),
    ).toBe(true);

    const lines = page("line");
    expect(lines.rows.length).toBeGreaterThan(0);
    expect(
      lines.rows.every((r) => (r.geom_type ?? "").toLowerCase().includes("line")),
    ).toBe(true);

    // A word matches fewer rows than no filter at all, and the total describes
    // the same selection as the rows.
    const all = page("");
    expect(all.total).toBeGreaterThan(areas.total);
    expect(areas.total).toBe(areas.rows.length);
  });

  it("matches the count the filter offered", () => {
    const counts = new Map<string, number>();
    for (const row of page("").rows) {
      const key = row.geom_type ?? "";
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    for (const group of typeGroups([...counts.entries()])) {
      expect(page(group.key).total).toBe(group.count);
    }
  });
});
