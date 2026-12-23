import { describe, it, expect } from "vitest";
import { deriveSurfaces, luminance, parseHex, onAccentText, readableOn } from "./surfaces";

// The guard over the built-in presets.
//
// A preset is three hex values typed by hand, and nothing about the way they are
// written says whether the result is legible. The originals these are taken from
// (Nord, Dracula, Solarized…) were tuned for syntax highlighting on one flat
// colour — not for an interface that derives a stack of surfaces from the
// background. Solarized's own #268bd2 lands at 3.56 on a card here, below
// legibility, purely because a card sits lighter than the ground it came from.
//
// So every pair is measured against the surfaces this app actually builds. The
// list is parsed out of Settings.svelte rather than duplicated: a copy would let
// a new preset be added without ever reaching this test.

const SOURCE = Object.values(
  import.meta.glob("/src/views/Settings.svelte", {
    query: "?raw",
    import: "default",
    eager: true,
  }) as Record<string, string>,
)[0];

interface Preset {
  name: string;
  accent: string;
  accentSecondary: string;
  bg?: string;
}

function parsePresets(src: string): Preset[] {
  const block = src.slice(src.indexOf("const THEME_PRESETS"));
  const end = block.indexOf("]);");
  const body = block.slice(0, end);

  const out: Preset[] = [];
  const row = /\{\s*name:\s*(?:t\()?"([^"]+)"\)?,\s*accent:\s*"([^"]*)",\s*accentSecondary:\s*"([^"]*)"(?:,\s*bg:\s*"([^"]*)")?\s*\}/g;
  for (const m of body.matchAll(row)) {
    out.push({ name: m[1], accent: m[2], accentSecondary: m[3], bg: m[4] });
  }
  return out;
}

const ALL = parsePresets(SOURCE);
// The stock preset stores nothing at all; its colours live in app.css and are
// covered by palette_guard.rs.
const PRESETS = ALL.filter(p => p.accent);

function contrast(a: string, b: string): number {
  const [x, y] = [luminance(parseHex(a)!), luminance(parseHex(b)!)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

// WCAG AA for small text.
const MIN_TEXT = 4.5;

describe("пресеты тем", () => {
  it("страж видит список пресетов", () => {
    // A broken pattern would silently check nothing.
    expect(PRESETS.length).toBeGreaterThanOrEqual(7);
    expect(PRESETS.map(p => p.name)).toContain("Ember");
    expect(ALL.length - PRESETS.length, "набор без цветов ровно один, стандартный").toBe(1);
  });

  it("акцент читается и на фоне, и на карточке", () => {
    const bad: string[] = [];
    for (const p of PRESETS) {
      if (!p.bg) continue;
      const s = deriveSurfaces(p.bg)!;
      const onBg = contrast(p.accent, p.bg);
      const onCard = contrast(p.accent, s.bgCard);
      if (onBg < MIN_TEXT) bad.push(`${p.name}: акцент на фоне ${onBg.toFixed(2)}`);
      if (onCard < MIN_TEXT) bad.push(`${p.name}: акцент на карточке ${onCard.toFixed(2)}`);
    }
    expect(bad).toEqual([]);
  });

  it("цвет времени читается и не путается с цветом действия", () => {
    const bad: string[] = [];
    for (const p of PRESETS) {
      if (!p.bg) continue;
      const s = deriveSurfaces(p.bg)!;
      // As painted: theme.ts fits the hue to the ground before using it.
      const time = readableOn(p.accentSecondary, [p.bg, s.bgCard]);
      for (const g of [p.bg, s.bgCard]) {
        if (contrast(time, g) < MIN_TEXT) bad.push(`${p.name}: время ${contrast(time, g).toFixed(2)}`);
      }
      const [a, b] = [parseHex(p.accent)!, parseHex(time)!];
      const distance = Math.hypot(a.r - b.r, a.g - b.g, a.b - b.b);
      if (distance < 60) bad.push(`${p.name}: время почти как действие (${distance.toFixed(0)})`);
    }
    expect(bad).toEqual([]);
  });

  it("текст на заливке акцента читается", () => {
    const bad: string[] = [];
    for (const p of PRESETS) {
      const c = contrast(onAccentText(p.accent), p.accent);
      if (c < 4.4) bad.push(`${p.name}: текст на акценте ${c.toFixed(2)}`);
    }
    expect(bad).toEqual([]);
  });

  it("подписи читаются на выведенных поверхностях", () => {
    const bad: string[] = [];
    for (const p of PRESETS) {
      if (!p.bg) continue;
      const s = deriveSurfaces(p.bg)!;
      const c = contrast(s.textSecondary, s.bgCard);
      if (c < MIN_TEXT) bad.push(`${p.name}: подписи на карточке ${c.toFixed(2)}`);
    }
    expect(bad).toEqual([]);
  });
});
