import { localDateKey } from "./datetime";

export interface DayMinutes {
  date: string;
  minutes: number;
}

// The last `count` local days ending today, oldest first. The backend returns only
// days that have something recorded; drawn as columns, a missing day has to keep
// its place, or the days around it would look adjacent.
export function lastDays(rows: DayMinutes[], count: number, now: Date): DayMinutes[] {
  const byDate = new Map(rows.map(r => [r.date, r.minutes]));
  return Array.from({ length: count }, (_, i) => {
    const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - (count - 1 - i));
    const date = localDateKey(d);
    return { date, minutes: byDate.get(date) ?? 0 };
  });
}

// Quarter hours or whole hours only: "1 ч 30 мин" does not fit an axis label.
const STEPS = [15, 60, 120, 180, 240, 360];
const MAX_INTERVALS = 4;

// Axis ticks in minutes, top first, ending in 0. The first one is the axis height.
export function hourTicks(maxMinutes: number): number[] {
  const max = Math.max(1, maxMinutes);
  const step = STEPS.find(s => max / s <= MAX_INTERVALS) ?? STEPS[STEPS.length - 1];
  const n = Math.ceil(max / step);
  return Array.from({ length: n + 1 }, (_, i) => (n - i) * step);
}
