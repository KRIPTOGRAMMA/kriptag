import { describe, it, expect } from "vitest";
import { splitMarks, splitMatches } from "./highlight";

describe("подсветка совпадений в поиске", () => {
  it("метки из базы становятся частями, а не текстом", () => {
    expect(splitMarks("цифры <mark>отчёта</mark> к среде")).toEqual([
      { text: "цифры ", hit: false },
      { text: "отчёта", hit: true },
      { text: " к среде", hit: false },
    ]);
  });

  it("разметка из самой заметки остаётся текстом", () => {
    expect(splitMarks("<b>жирный</b> <mark>текст</mark>")).toEqual([
      { text: "<b>жирный</b> ", hit: false },
      { text: "текст", hit: true },
    ]);
  });

  it("запрос находится в заголовке без учёта регистра", () => {
    expect(splitMatches("Отчёт и ещё отчёт", "отчёт").filter(p => p.hit).map(p => p.text))
      .toEqual(["Отчёт", "отчёт"]);
  });

  it("спецсимволы запроса не ломают поиск", () => {
    expect(splitMatches("c++ (черновик)", "c++ (")).toEqual([
      { text: "c++ (", hit: true },
      { text: "черновик)", hit: false },
    ]);
    expect(splitMatches("текст", "  ")).toEqual([{ text: "текст", hit: false }]);
  });
});
