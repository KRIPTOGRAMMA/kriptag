import { describe, it, expect } from "vitest";

// The guard over flat fills.
//
// The interface used to blend its two accents: in the primary button, under the
// active tab, along the sidebar's edge. They now have separate jobs — one is the
// action, the other is time — and a blend shows a third colour that means nothing.
// Two uses are not decoration and stay: the hour grid of the week view, drawn as a
// repeating background, and the two-tone swatch of a colour set.
//
// app.css is checked by palette_guard.rs: ?raw returns an empty string for .css.

const SOURCES = import.meta.glob("/src/**/*.svelte", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

const ALLOWED = [
  "background-image: linear-gradient(to bottom, var(--border) 1px, transparent 1px);",
  "return `linear-gradient(135deg, ${a} 50%, ${b} 50%)`;",
];

describe("заливки без градиентов", () => {
  it("в компонентах нет градиентов, кроме двух оговорённых", () => {
    const found: string[] = [];
    let allowed = 0;
    for (const [path, src] of Object.entries(SOURCES)) {
      for (const line of src.split("\n")) {
        if (!line.includes("gradient(")) continue;
        if (ALLOWED.includes(line.trim())) allowed++;
        else found.push(`${path}: ${line.trim()}`);
      }
    }
    expect(found).toEqual([]);
    // Proves the pattern still matches something.
    expect(allowed).toBe(ALLOWED.length);
  });
});
