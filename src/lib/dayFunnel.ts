// The geometry of the day funnel on "Today" — the app's own mark, used as a chart.
//
// A surface of revolution seen at an angle. Each ring is one hour: the wide mouth
// is the morning, the neck is midnight, so the day visibly narrows as it runs out.
// Pure functions of the hour, kept out of the component so they can be tested.

export const DAY_START = 6;
export const DAY_END = 24;

const TILT = 0.62;
const TURN = 0.62;
const SEGMENTS = 48;

export interface Point { x: number; y: number }

export function clampHour(h: number): number {
  return Math.max(DAY_START, Math.min(DAY_END, h));
}

export function pointAt(hour: number, angle: number): Point {
  const u = (clampHour(hour) - DAY_START) / (DAY_END - DAY_START);
  const r = 9 + 126 * Math.pow(1 - u, 2.3);
  const z = 250 * Math.pow(u, 0.8);
  const x = r * Math.cos(angle);
  const y = r * Math.sin(angle) * TILT + z * 0.86;
  const c = Math.cos(TURN), s = Math.sin(TURN);
  return { x: Math.round((x * c - y * s) * 10) / 10, y: Math.round((x * s + y * c) * 10) / 10 };
}

const path = (points: Point[]) => "M" + points.map(p => `${p.x} ${p.y}`).join("L");

// The outline of the funnel at one hour.
export function ring(hour: number): string {
  return path(Array.from({ length: SEGMENTS }, (_, i) => pointAt(hour, (i / SEGMENTS) * 2 * Math.PI))) + "Z";
}

// A line down the wall from one hour to another.
export function meridian(angle: number, from: number, to: number): string {
  return path(Array.from({ length: 25 }, (_, i) => pointAt(from + ((to - from) * i) / 24, angle)));
}

// The strip of wall between two hours; fill it with fill-rule="evenodd".
export function band(from: number, to: number): string {
  return ring(from) + ring(to);
}

export interface Span { from: number; to: number }

// A block's hours on the given day, cut at midnight. Null when nothing of it falls
// inside the drawn part of the day.
export function daySpan(start: Date, minutes: number): Span | null {
  const from = start.getHours() + start.getMinutes() / 60;
  const to = from + minutes / 60;
  const span = { from: clampHour(from), to: clampHour(to) };
  return span.to > span.from ? span : null;
}
