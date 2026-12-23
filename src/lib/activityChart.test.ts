import { describe, it, expect } from "vitest";
import { hourTicks, lastDays } from "./activityChart";

describe("график активности", () => {
  it("пропущенные дни остаются на своих местах нулями", () => {
    const now = new Date(2026, 2, 2, 9);
    const rows = [{ date: "2026-02-27", minutes: 40 }, { date: "2026-03-02", minutes: 10 }, { date: "2025-01-01", minutes: 999 }];
    expect(lastDays(rows, 5, now)).toEqual([
      { date: "2026-02-26", minutes: 0 },
      { date: "2026-02-27", minutes: 40 },
      { date: "2026-02-28", minutes: 0 },
      { date: "2026-03-01", minutes: 0 },
      { date: "2026-03-02", minutes: 10 },
    ]);
  });

  it("шкала круглая, накрывает максимум и не дробится", () => {
    expect(hourTicks(343)).toEqual([360, 240, 120, 0]);
    expect(hourTicks(60)).toEqual([60, 45, 30, 15, 0]);
    expect(hourTicks(61)).toEqual([120, 60, 0]);
    expect(hourTicks(0)).toEqual([15, 0]);
    for (let m = 1; m <= 1440; m++) {
      const ticks = hourTicks(m);
      expect(ticks[0]).toBeGreaterThanOrEqual(m);
      expect(ticks.length).toBeLessThanOrEqual(5);
    }
  });
});
