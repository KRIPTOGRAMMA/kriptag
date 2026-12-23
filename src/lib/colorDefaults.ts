// The CSS defaults behind each configurable colour (v0.9.95).
//
// A settings key holds an empty string until the user picks something, and an
// `<input type="color">` cannot show "unset" — it always displays some colour.
// Until now every empty field fell back to a single literal #6366f1, so an
// untouched "Background" swatch showed indigo while the actual background was
// white. The swatch was not just uninformative, it was wrong.
//
// These values mirror the token blocks in app.css. They are duplicated rather
// than read from the stylesheet because getComputedStyle would return the
// *current* value — including the user's own override, which is precisely what
// the placeholder must not show. palette_guard.rs keeps the two in step.

import { deriveSurfaces } from "./surfaces";

export type ColorKey =
  | "color_accent"
  | "color_accent_secondary"
  | "color_bg"
  | "color_bg_secondary"
  | "color_bg_hover"
  | "color_bg_card"
  | "color_text_secondary"
  | "color_text"
  | "color_border";

const LIGHT: Record<ColorKey, string> = {
  color_accent: "#171717",
  color_accent_secondary: "#c23a18",
  color_bg: "#fafafa",
  color_bg_secondary: "#f1f1f2",
  color_bg_hover: "#e6e6e8",
  color_bg_card: "#ffffff",
  color_text_secondary: "#55555a",
  color_text: "#171717",
  color_border: "#dededf",
};

const DARK: Record<ColorKey, string> = {
  color_accent: "#ededed",
  color_accent_secondary: "#ff7352",
  color_bg: "#141415",
  color_bg_secondary: "#0f0f10",
  color_bg_hover: "#232325",
  color_bg_card: "#19191b",
  color_text_secondary: "#a0a0a6",
  color_text: "#ededed",
  color_border: "#2b2b2d",
};

// What the swatch shows: the user's value when set, otherwise what the screen
// actually renders. `bg` is the chosen background — when it is set, the surface
// colours come from it (see surfaces.ts) rather than from the theme token, and a
// swatch showing the token would contradict what is on screen.
export function colorSwatch(key: ColorKey, value: string, dark: boolean, bg = ""): string {
  const own = value.trim();
  if (own) return own;

  const derived = bg.trim() ? deriveSurfaces(bg) : null;
  if (derived) {
    if (key === "color_bg_secondary") return derived.bgSecondary;
    if (key === "color_bg_hover") return derived.bgHover;
    if (key === "color_bg_card") return derived.bgCard;
    if (key === "color_text_secondary") return derived.textSecondary;
    if (key === "color_border") return derived.border;
    if (key === "color_text") return derived.textPrimary;
  }
  return (dark ? DARK : LIGHT)[key];
}

// True when the field carries no explicit choice, so the UI can label it as
// following the default instead of implying the shown colour was chosen.
export function isDefaultColor(value: string): boolean {
  return value.trim() === "";
}
