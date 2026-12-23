// How a task's dates read on screen: a deadline in as few characters as a row has,
// and the day headings History is grouped under. `now` and `lang` are arguments
// rather than read from outside, so the wording can be tested.
import { translate, type Lang } from "./i18n";
import { hhmm, localDateKey, localeTag } from "./datetime";

export interface DeadlineInfo {
  label: string;
  /** Says "overdue" in words, for whoever does not see the colour. Empty while on time. */
  hint: string;
  /** The whole date, for a tooltip: the label drops whatever is obvious. */
  full: string;
  overdue: boolean;
}

const startOfDay = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();

/** Whole local days from `now` to `d`; negative in the past. Rounded, because a day
 *  with a clock change in it is 23 or 25 hours long. */
function dayDiff(d: Date, now: Date): number {
  return Math.round((startOfDay(d) - startOfDay(now)) / 864e5);
}

const dayMonth = (d: Date, now: Date, lang: Lang) =>
  d.toLocaleDateString(localeTag(lang), {
    day: "numeric",
    month: "short",
    ...(d.getFullYear() !== now.getFullYear() ? { year: "2-digit" } : {}),
  });

export function deadlineInfo(iso: string, now: Date, lang: Lang): DeadlineInfo {
  const d = new Date(iso);
  const days = dayDiff(d, now);
  const overdue = d.getTime() < now.getTime();
  const time = hhmm(d);

  let label: string;
  if (days === 0) label = time;
  else if (days === -1) label = translate("вчера {time}", lang, { time });
  else if (days === 1) label = translate("завтра {time}", lang, { time });
  else if (days > 1 && days < 7) {
    label = `${d.toLocaleDateString(localeTag(lang), { weekday: "short" })} ${time}`;
  } else label = dayMonth(d, now, lang);

  return {
    label,
    hint: !overdue ? ""
      : days === 0 ? translate("просрочено", lang)
      : translate("просрочено {n} дн", lang, { n: -days }),
    full: d.toLocaleString(localeTag(lang), {
      day: "numeric", month: "long", year: "numeric", hour: "2-digit", minute: "2-digit",
    }),
    overdue,
  };
}

/** When something was last touched: the time today, the date before that. */
export function stampLabel(iso: string, now: Date, lang: Lang): string {
  const d = new Date(iso);
  return dayDiff(d, now) === 0 ? hhmm(d) : dayMonth(d, now, lang);
}

/** "21–27 декабря", "28 декабря – 3 января"; the year only when it is not the current one. */
export function weekRange(from: Date, to: Date, now: Date, lang: Lang): string {
  const otherYear = from.getFullYear() !== now.getFullYear() || to.getFullYear() !== now.getFullYear();
  return new Intl.DateTimeFormat(localeTag(lang), {
    day: "numeric",
    month: "long",
    ...(otherYear ? { year: "numeric" } : {}),
  }).formatRange(from, to);
}

/** "Сегодня, 23 декабря", "Вчера, 22 декабря", "Понедельник, 21 декабря". */
export function dayHeading(d: Date, now: Date, lang: Lang): string {
  const tag = localeTag(lang);
  const days = dayDiff(d, now);
  const date = d.toLocaleDateString(tag, {
    day: "numeric",
    month: "long",
    ...(d.getFullYear() !== now.getFullYear() ? { year: "numeric" } : {}),
  });
  const name = days === 0 ? translate("Сегодня", lang)
    : days === -1 ? translate("Вчера", lang)
    : d.toLocaleDateString(tag, { weekday: "long" });
  return `${name.charAt(0).toUpperCase()}${name.slice(1)}, ${date}`;
}

export interface DayGroup<T> { key: string; heading: string; items: T[] }

/** Newest day first, newest item first inside a day. Items without a date go last
 *  under their own heading rather than vanishing. */
export function groupByDay<T>(
  items: T[], dateOf: (item: T) => string | null, now: Date, lang: Lang,
): DayGroup<T>[] {
  const time = (x: T) => { const iso = dateOf(x); return iso ? new Date(iso).getTime() : -Infinity; };
  const groups: DayGroup<T>[] = [];
  // Compared rather than subtracted: -Infinity minus itself is NaN.
  const sorted = [...items].sort((a, b) => { const x = time(a), y = time(b); return x === y ? 0 : x < y ? 1 : -1; });
  for (const item of sorted) {
    const iso = dateOf(item);
    const d = iso ? new Date(iso) : null;
    const key = d ? localDateKey(d) : "";
    if (groups.at(-1)?.key !== key) {
      groups.push({ key, heading: d ? dayHeading(d, now, lang) : translate("Без даты", lang), items: [] });
    }
    groups.at(-1)!.items.push(item);
  }
  return groups;
}
