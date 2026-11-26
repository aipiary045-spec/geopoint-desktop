/*
 * Coordinates typed by hand.
 *
 * The map can be clicked, but someone with a coordinate from a report, a GPS
 * unit or a colleague's email needs to paste it. Those arrive in several
 * spellings, and a wrong parse is dangerous: 41.8781, 87.6298 read the wrong
 * way round puts the centre in Kazakhstan rather than Chicago. So this module
 * accepts a fixed, documented set of forms and refuses everything else with a
 * message that says what was wrong, rather than guessing.
 *
 * Accepted:
 *   decimal           41.8781, -87.6298        41.8781 -87.6298
 *   with hemisphere   41.8781N, 87.6298W         N41.8781 W87.6298
 *   degrees-minutes   41°52.687'N 87°37.788'W    41 52.687 N, 87 37.788 W
 *   degrees-min-sec   41°52'41.2"N 87°37'47.3"W  41 52 41.2 N 87 37 47.3 W
 *
 * Bare numbers are read latitude first, longitude second — the order every
 * coordinate picker and map link uses. A hemisphere letter overrides the
 * position: `87.6298W 41.8781N` is the same point, longitude first, because
 * the letters say which number is which. Minutes and seconds are only read
 * from the second and third numbers of a coordinate; a number with a degree
 * sign is degrees whatever its position.
 *
 * Signs and hemisphere letters must agree: `-41.8781 N` is refused instead of
 * being silently turned into either one.
 */

export interface Coordinates {
  lat: number;
  lon: number;
}

/** Which of the three shapes the input had; shown back to the user. */
export type CoordinateFormat = "decimal" | "dm" | "dms";

export type CoordinateParse =
  | { ok: true; value: Coordinates; format: CoordinateFormat }
  | { ok: false; error: string };

type Hemisphere = "N" | "S" | "E" | "W";

type Token =
  | { kind: "number"; value: number }
  | { kind: "hemisphere"; value: Hemisphere }
  | { kind: "degree" }
  | { kind: "minute" }
  | { kind: "second" }
  | { kind: "separator" };

/** One coordinate's worth of numbers, before it is given an axis. */
interface Component {
  numbers: number[];
  hemisphere: Hemisphere | null;
  /** A hemisphere letter after the number ends the component. */
  closed: boolean;
}

const NUMBER = /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)/;
const HEMISPHERES: Record<string, Hemisphere> = { N: "N", S: "S", E: "E", W: "W" };
const DEGREE_MARKS = "°º˚";
const MINUTE_MARKS = "'′’";
const SECOND_MARKS = '"″”';

function fail(error: string): CoordinateParse {
  return { ok: false, error };
}

function emptyComponent(): Component {
  return { numbers: [], hemisphere: null, closed: false };
}

function scanned(text: string): Token[] | { error: string } {
  const tokens: Token[] = [];
  let i = 0;
  while (i < text.length) {
    const ch = text[i];
    if (/\s/.test(ch)) {
      i += 1;
      continue;
    }
    if (ch === "," || ch === ";") {
      tokens.push({ kind: "separator" });
      i += 1;
      continue;
    }
    if (DEGREE_MARKS.includes(ch)) {
      tokens.push({ kind: "degree" });
      i += 1;
      continue;
    }
    if (MINUTE_MARKS.includes(ch)) {
      tokens.push({ kind: "minute" });
      i += 1;
      continue;
    }
    if (SECOND_MARKS.includes(ch)) {
      tokens.push({ kind: "second" });
      i += 1;
      continue;
    }
    const hemisphere = HEMISPHERES[ch.toUpperCase()];
    if (hemisphere) {
      tokens.push({ kind: "hemisphere", value: hemisphere });
      i += 1;
      continue;
    }
    const match = NUMBER.exec(text.slice(i));
    if (match) {
      tokens.push({ kind: "number", value: Number(match[0]) });
      i += match[0].length;
      continue;
    }
    return {
      error: `Cannot read "${ch}". Use numbers, N/S/E/W, ° ' " and commas.`,
    };
  }
  return tokens;
}

/**
 * Group tokens into one component per coordinate. A hemisphere letter after a
 * number closes it; one before a number belongs to it. Commas close a
 * component too, and a letter starts a new one, so both `41.8N 87.6W` and
 * `N41.8 W87.6` split in the right place.
 */
function group(tokens: Token[]): Component[] | { error: string } {
  const groups: Component[] = [];
  let current = emptyComponent();
  for (const token of tokens) {
    switch (token.kind) {
      case "separator":
        if (current.hemisphere !== null && current.numbers.length === 0) {
          return { error: `The ${current.hemisphere} has no number to go with it.` };
        }
        if (current.numbers.length > 0) {
          groups.push(current);
          current = emptyComponent();
        }
        break;
      case "degree":
      case "minute":
      case "second":
        if (current.numbers.length === 0) {
          return { error: "A degree, minute or second mark has no number before it." };
        }
        break;
      case "number":
        if (current.closed) {
          groups.push(current);
          current = emptyComponent();
        }
        current.numbers.push(token.value);
        break;
      case "hemisphere":
        if (current.closed || current.hemisphere !== null) {
          if (current.hemisphere !== null && current.numbers.length === 0) {
            return { error: `Two hemisphere letters (${current.hemisphere}${token.value}) share one number.` };
          }
          if (current.numbers.length > 0) groups.push(current);
          current = emptyComponent();
        }
        current.hemisphere = token.value;
        current.closed = current.numbers.length > 0;
        break;
    }
  }
  if (current.hemisphere !== null && current.numbers.length === 0) {
    return { error: `The ${current.hemisphere} has no number to go with it.` };
  }
  if (current.numbers.length > 0) groups.push(current);
  return groups;
}

/** A component without hemisphere letters may hold both coordinates. */
function splitBare(component: Component): Component[] | { error: string } {
  const count = component.numbers.length;
  if (component.hemisphere !== null) {
    return { error: "One coordinate is not enough; a point needs a latitude and a longitude." };
  }
  const size = count / 2;
  if (count % 2 === 0 && size >= 1 && size <= 3) {
    return [
      { numbers: component.numbers.slice(0, size), hemisphere: null, closed: true },
      { numbers: component.numbers.slice(size), hemisphere: null, closed: true },
    ];
  }
  const hint =
    count === 1
      ? "a point needs two coordinates"
      : "expected two coordinates: 2 numbers for decimal, 4 for degrees-minutes, 6 for degrees-minutes-seconds";
  return { error: `Found ${count} number${count === 1 ? "" : "s"}; ${hint}.` };
}

interface Signed {
  ok: true;
  value: number;
}
interface Bad {
  ok: false;
  error: string;
}

const AXIS: Record<Hemisphere, "latitude" | "longitude"> = {
  N: "latitude",
  S: "latitude",
  E: "longitude",
  W: "longitude",
};

function signed(component: Component): Signed | Bad {
  const numbers = component.numbers;
  const deg = numbers[0];
  const hemisphere = component.hemisphere;
  if (!Number.isFinite(deg)) {
    return { ok: false, error: "That number is not a finite value." };
  }
  if (numbers.length > 1 && !Number.isInteger(deg)) {
    return { ok: false, error: `Minutes and seconds need whole degrees (got ${deg}).` };
  }
  const min = numbers[1] ?? 0;
  const sec = numbers[2] ?? 0;
  if (min < 0 || min >= 60) {
    return { ok: false, error: `Minutes must be between 0 and 59 (got ${min}).` };
  }
  if (sec < 0 || sec >= 60) {
    return { ok: false, error: `Seconds must be between 0 and 59 (got ${sec}).` };
  }
  if (hemisphere !== null && deg < 0) {
    return {
      ok: false,
      error: `${hemisphere} is paired with a negative number (${deg}); use a sign or a hemisphere letter, not both.`,
    };
  }
  const magnitude = Math.abs(deg) + min / 60 + sec / 3600;
  const negative = hemisphere === "S" || hemisphere === "W" || (hemisphere === null && deg < 0);
  return { ok: true, value: negative ? -magnitude : magnitude };
}

function plain(value: number): string {
  return String(Number(value.toFixed(6)));
}

/** Two coordinates of the same kind cannot make a point. */
function axisOf(component: Component, fallback: "latitude" | "longitude") {
  return component.hemisphere === null ? fallback : AXIS[component.hemisphere];
}

export function parseCoordinates(text: string): CoordinateParse {
  const trimmed = text.trim();
  if (trimmed === "") {
    return fail("Type or paste coordinates, for example 41.8781, -87.6298.");
  }
  const tokens = scanned(trimmed);
  if ("error" in tokens) return fail(tokens.error);

  const groups = group(tokens);
  if ("error" in groups) return fail(groups.error);
  if (groups.length === 0) {
    return fail("No coordinates found; type or paste two numbers.");
  }
  if (groups.length > 2) {
    return fail(`Found ${groups.length} coordinates; a point needs exactly two.`);
  }

  let parts: Component[];
  if (groups.length === 2) {
    parts = groups;
  } else {
    const split = splitBare(groups[0]);
    if ("error" in split) return fail(split.error);
    parts = split;
  }

  const [first, second] = parts;
  // A letter fixes the axis wherever the number sits; without letters the
  // order is latitude then longitude.
  const firstAxis = axisOf(first, "latitude");
  const secondAxis = axisOf(second, "longitude");
  if (firstAxis === secondAxis) {
    return fail(
      firstAxis === "latitude"
        ? "Both coordinates are latitudes; a point needs one latitude and one longitude."
        : "Both coordinates are longitudes; a point needs one latitude and one longitude.",
    );
  }

  const firstValue = signed(first);
  if (!firstValue.ok) return fail(firstValue.error);
  const secondValue = signed(second);
  if (!secondValue.ok) return fail(secondValue.error);

  const lat = firstAxis === "latitude" ? firstValue.value : secondValue.value;
  const lon = firstAxis === "longitude" ? firstValue.value : secondValue.value;

  if (Math.abs(lat) > 90) {
    return fail(`Latitude ${plain(lat)} is outside -90 to 90.`);
  }
  if (Math.abs(lon) > 180) {
    return fail(`Longitude ${plain(lon)} is outside -180 to 180.`);
  }

  const format: CoordinateFormat =
    parts.some((part) => part.numbers.length === 3)
      ? "dms"
      : parts.some((part) => part.numbers.length === 2)
        ? "dm"
        : "decimal";
  return { ok: true, value: { lat, lon }, format };
}

/**
 * The six-decimal decimal form, latitude first. Pasting the output of this
 * function back in returns the same point, which is what the tests check.
 */
export function formatCoordinates({ lat, lon }: Coordinates): string {
  return `${lat.toFixed(6)}, ${lon.toFixed(6)}`;
}

/** Degrees-minutes-seconds for display: 41°52′41.2″N. */
export function formatDms({ lat, lon }: Coordinates): string {
  const one = (value: number, positive: Hemisphere, negative: Hemisphere) => {
    const hemisphere = value < 0 ? negative : positive;
    const total = Math.abs(value);
    const degrees = Math.floor(total);
    const minutesTotal = (total - degrees) * 60;
    const minutes = Math.floor(minutesTotal);
    // 59.96″ rounds to 60.0″; carry it instead of printing 60.
    let seconds = Math.round((minutesTotal - minutes) * 600) / 10;
    let shownMinutes = minutes;
    let shownDegrees = degrees;
    if (seconds >= 60) {
      seconds = 0;
      shownMinutes += 1;
      if (shownMinutes === 60) {
        shownMinutes = 0;
        shownDegrees += 1;
      }
    }
    return `${shownDegrees}°${String(shownMinutes).padStart(2, "0")}′${seconds
      .toFixed(1)
      .padStart(4, "0")}″${hemisphere}`;
  };
  return `${one(lat, "N", "S")} ${one(lon, "E", "W")}`;
}
