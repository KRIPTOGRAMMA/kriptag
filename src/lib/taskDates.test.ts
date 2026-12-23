import { describe, it, expect } from "vitest";
import { deadlineInfo, dayHeading, groupByDay, stampLabel, weekRange } from "./taskDates";

// Wednesday, 23 December 2026, 14:00 local.
const now = new Date(2026, 11, 23, 14, 0);
const at = (day: number, h = 0, m = 0) => new Date(2026, 11, day, h, m).toISOString();
const label = (iso: string) => deadlineInfo(iso, now, "ru").label;

describe("deadlineInfo", () => {
  it("сегодня — только время, ближайшие дни — словом, дальше — датой", () => {
    expect(label(at(23, 18))).toBe("18:00");
    expect(label(at(24, 9, 5))).toBe("завтра 09:05");
    expect(label(at(25, 20))).toBe("пт 20:00");
    expect(label(at(29, 20))).toBe("вт 20:00");
    expect(label(at(30, 20))).toContain("30");
    expect(label(at(22, 12))).toBe("вчера 12:00");
  });

  it("просрочка сегодняшним утром тоже просрочка и названа словами", () => {
    const d = deadlineInfo(at(23, 9), now, "ru");
    expect(d.overdue).toBe(true);
    expect(d.label).toBe("09:00");
    expect(d.hint).toBe("просрочено");
    expect(deadlineInfo(at(20, 9), now, "ru").hint).toBe("просрочено 3 дн");
    expect(deadlineInfo(at(23, 18), now, "ru").hint).toBe("");
  });

  it("чужой год виден в подписи", () => {
    expect(label(new Date(2025, 11, 23, 9).toISOString())).toContain("25");
  });

  it("говорит на языке интерфейса", () => {
    expect(deadlineInfo(at(24, 9), now, "en").label).toBe("tomorrow 09:00");
  });
});

describe("dayHeading", () => {
  it("сегодня и вчера словом, остальные — днём недели с заглавной", () => {
    expect(dayHeading(new Date(2026, 11, 23), now, "ru")).toBe("Сегодня, 23 декабря");
    expect(dayHeading(new Date(2026, 11, 22), now, "ru")).toBe("Вчера, 22 декабря");
    expect(dayHeading(new Date(2026, 11, 21), now, "ru")).toBe("Понедельник, 21 декабря");
  });
});

describe("groupByDay", () => {
  it("новые дни первыми, без даты — в конце, ничего не теряется", () => {
    const items = [
      { id: "старая", d: at(21, 9) },
      { id: "без даты", d: null },
      { id: "утро", d: at(23, 9) },
      { id: "ещё без даты", d: null },
      { id: "день", d: at(23, 13) },
    ];
    const groups = groupByDay(items, x => x.d, now, "ru");
    expect(groups.map(g => g.items.map(i => i.id))).toEqual([
      ["день", "утро"], ["старая"], ["без даты", "ещё без даты"],
    ]);
    expect(groups[2].heading).toBe("Без даты");
  });
});

describe("stampLabel", () => {
  it("сегодня — время, раньше — дата", () => {
    expect(stampLabel(at(23, 9, 5), now, "ru")).toBe("09:05");
    expect(stampLabel(at(12, 9), now, "ru")).toContain("12");
    expect(stampLabel(at(12, 9), now, "ru")).not.toContain(":");
  });
});

describe("weekRange", () => {
  const now = new Date(2026, 11, 23);
  const range = (a: Date, b: Date) => weekRange(a, b, now, "ru").replace(/\s/g, " ");

  it("общий месяц не повторяется, год только чужой", () => {
    expect(range(new Date(2026, 11, 21), new Date(2026, 11, 27))).toMatch(/^21.27 декабря$/);
    expect(range(new Date(2026, 10, 30), new Date(2026, 11, 6))).toMatch(/^30 ноября . 6 декабря$/);
    expect(range(new Date(2026, 11, 28), new Date(2027, 0, 3))).toMatch(/2026.*2027/);
  });
});
