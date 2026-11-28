/**
 * The geometry names a KML writes, in the words the window reads.
 *
 * The collar says "4 areas / 5 lines / 1 point", the table's Type column says
 * `Area`, and the Type filter offers one option per word. A KML spells the same
 * idea several ways — `Polygon` and `MultiPolygon`, `LineString` and
 * `MultiLineString`, a `gx:Track` — so the word, not the spelling, is what the
 * reader picks and what the store is asked for.
 */

/** One option of the Type filter. */
export interface TypeGroup {
  /** What the query carries: `area`, `line`, `point`, or a name as written. */
  key: string;
  label: string;
  count: number;
}

export const plainType = (kind: string | null | undefined): string => {
  if (!kind) return "—";
  const k = kind.toLowerCase();
  if (k.includes("polygon")) return "Area";
  if (k.includes("line") || k.includes("track")) return "Line";
  if (k.includes("point")) return "Point";
  return kind;
};

/** The value the filter sends for one raw name: one of the three words, or the name. */
export const typeKey = (kind: string): string => {
  const k = kind.toLowerCase();
  if (k.includes("polygon")) return "area";
  if (k.includes("line") || k.includes("track")) return "line";
  if (k.includes("point")) return "point";
  return kind;
};

/**
 * One option per plain word, with the counts added.
 *
 * `Polygon` and `MultiPolygon` are the same choice to the reader, and two
 * options both reading `Area` would be a question with no answer. A name the
 * app has not met keeps its own option, spelled as the file spells it.
 */
export function typeGroups(types: [string, number][]): TypeGroup[] {
  const groups = new Map<string, TypeGroup>();
  for (const [kind, count] of types) {
    const key = typeKey(kind);
    const found = groups.get(key);
    if (found) found.count += count;
    else groups.set(key, { key, label: plainType(kind), count });
  }
  return [...groups.values()].sort(
    (a, b) => b.count - a.count || a.label.localeCompare(b.label),
  );
}

/**
 * True when a row's own geometry name belongs to the word being filtered.
 *
 * This is the mirror of the store's `WHERE` clause: the browser demo and the
 * tests use it, and the SQL has to answer the same question the same way.
 */
export function matchesType(
  geomType: string | null | undefined,
  key: string,
): boolean {
  if (!key) return true;
  if (!geomType) return false;
  if (geomType === key) return true;
  const k = geomType.toLowerCase();
  if (key === "area") return k.includes("polygon");
  if (key === "line") return k.includes("line") || k.includes("track");
  if (key === "point") return k.includes("point");
  return false;
}
