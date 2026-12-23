import { describe, it, expect } from "vitest";
import { DAY_END, DAY_START, clampHour, daySpan, pointAt, ring } from "./dayFunnel";

const at = (h: number, m = 0) => new Date(2026, 11, 23, h, m);

describe("воронка дня", () => {
  it("к вечеру сужается", () => {
    const width = (h: number) => Math.hypot(
      pointAt(h, 0).x - pointAt(h, Math.PI).x,
      pointAt(h, 0).y - pointAt(h, Math.PI).y,
    );
    for (let h = DAY_START; h < DAY_END; h++) expect(width(h + 1), `${h + 1}:00`).toBeLessThan(width(h));
  });

  it("час вне дня прижимается к краю, а не рисуется за воронкой", () => {
    expect(clampHour(3)).toBe(DAY_START);
    expect(ring(3)).toBe(ring(DAY_START));
    expect(ring(25)).toBe(ring(DAY_END));
  });

  it("блок режется по полуночи", () => {
    expect(daySpan(at(10), 90)).toEqual({ from: 10, to: 11.5 });
    expect(daySpan(at(23), 180)).toEqual({ from: 23, to: 24 });
  });

  it("блок целиком до начала дня не рисуется", () => {
    expect(daySpan(at(4), 60)).toBeNull();
    expect(daySpan(at(5), 120)).toEqual({ from: 6, to: 7 });
  });
});
