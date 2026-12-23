// Matched text in search results, as data rather than HTML: the text comes from the
// user's notes, and rendering it as markup would mean escaping it first — which is
// how the markers themselves once got escaped and showed up on screen as "<mark>".

export interface Part { text: string; hit: boolean }

/** Splits what SQLite's snippet() returns: matches wrapped in <mark>…</mark>. */
export function splitMarks(s: string): Part[] {
  const out: Part[] = [];
  s.split(/<mark>(.*?)<\/mark>/gs).forEach((text, i) => {
    if (text) out.push({ text, hit: i % 2 === 1 });
  });
  return out;
}

/** Finds the query itself in a text the database did not mark, such as a title. */
export function splitMatches(s: string, query: string): Part[] {
  const q = query.trim();
  if (!q) return s ? [{ text: s, hit: false }] : [];
  const re = new RegExp(`(${q.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")})`, "gi");
  return s.split(re)
    .map((text, i) => ({ text, hit: i % 2 === 1 }))
    .filter(p => p.text !== "");
}
