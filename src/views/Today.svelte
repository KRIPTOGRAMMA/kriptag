<script lang="ts">
  import { onMount } from "svelte";
  import { taskStore } from "../lib/stores/tasks.svelte";
  import { categoryStore } from "../lib/stores/categories.svelte";
  import PomodoroWidget from "../lib/components/PomodoroWidget.svelte";
  import DayFunnel from "../lib/components/DayFunnel.svelte";
  import TaskOpener from "../lib/components/TaskOpener.svelte";
  import type { Task } from "../lib/types";

  // `t` is taken here by a local variable, so the translation helper is imported as `tr`.
  import { t as tr, i18n } from "../lib/i18n.svelte";
  import { hhmm, pad2, localeTag } from "../lib/datetime";
  import { daySpan, type Span } from "../lib/dayFunnel";
  // A task opens right here, without leaving for the Tasks screen
  let openTaskId = $state<string | null>(null);

  const HOUR_H = 48; // px per hour: tighter than the Calendar's week grid but enough for a block's 2 lines

  let now = $state(new Date());
  onMount(() => {
    taskStore.load();
    categoryStore.load();
    const tick = setInterval(() => now = new Date(), 30_000);
    return () => clearInterval(tick);
  });

  function isToday(iso: string): boolean {
    const d = new Date(iso);
    return d.toDateString() === now.toDateString();
  }

  // Today's blocks: the same selection as "day-plan" in Tasks.svelte (the chip
  // list), rendered here on a single day's vertical timeline.
  const todayBlocks = $derived.by(() =>
    taskStore.activeTasks
      .filter(t => t.scheduled_at && isToday(t.scheduled_at))
      .sort((a, b) => a.scheduled_at!.localeCompare(b.scheduled_at!))
  );

  // The timeline shows working hours and stretches to whatever the day holds: a
  // fixed 6-to-midnight grid pushed the first block below the fold, while a block
  // before 6 was drawn above the grid, off the screen.
  const DEFAULT_START_H = 8;
  const DEFAULT_END_H = 21;
  const nowHour = $derived(now.getHours() + now.getMinutes() / 60);
  function hourOf(iso: string): number {
    const d = new Date(iso);
    return d.getHours() + d.getMinutes() / 60;
  }
  const dayStart = $derived(Math.floor(Math.min(DEFAULT_START_H, nowHour, ...todayBlocks.map(b => hourOf(b.scheduled_at!)))));
  const dayEnd = $derived(Math.min(24, Math.ceil(Math.max(
    DEFAULT_END_H, nowHour, ...todayBlocks.map(b => hourOf(b.scheduled_at!) + (b.scheduled_mins ?? 60) / 60),
  ))));

  function blockTop(t: Task): number {
    return (hourOf(t.scheduled_at!) - dayStart) * HOUR_H;
  }
  function blockHeight(t: Task): number {
    // Cut at the bottom of the grid: a block running past midnight ends there.
    const hours = Math.min((t.scheduled_mins ?? 60) / 60, dayEnd - hourOf(t.scheduled_at!));
    return Math.max(hours * HOUR_H, 24);
  }
  function blockPast(t: Task): boolean {
    return new Date(t.scheduled_at!).getTime() + (t.scheduled_mins ?? 60) * 60_000 <= now.getTime();
  }
  function blockRange(t: Task): string {
    const start = new Date(t.scheduled_at!);
    const end = new Date(start.getTime() + (t.scheduled_mins ?? 60) * 60_000);
    return `${hhmm(start)}–${hhmm(end)}`;
  }

  const hours = $derived(Array.from({ length: dayEnd - dayStart + 1 }, (_, i) => dayStart + i));

  const funnelBlocks = $derived.by(() => {
    const out: (Span & { color: string })[] = [];
    for (const b of todayBlocks) {
      const span = daySpan(new Date(b.scheduled_at!), b.scheduled_mins ?? 60);
      if (span) out.push({ ...span, color: categoryStore.color(b.category) });
    }
    return out;
  });

  const leftToday = $derived.by(() => {
    const mins = 24 * 60 - (now.getHours() * 60 + now.getMinutes());
    const h = Math.floor(mins / 60), m = mins % 60;
    return h > 0 ? tr("{h} ч {m} мин", { h, m }) : tr("{n} мин", { n: m });
  });

  // When it was due, in as few characters as the row has. That it is late is said
  // by the colour and, for those who do not see it, by the tooltip.
  function deadlineInfo(iso: string): { label: string; hint: string; overdue: boolean } {
    const d = new Date(iso);
    const startOfDay = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
    const daysAgo = Math.round((startOfDay(now) - startOfDay(d)) / 864e5);
    const overdue = d.getTime() < now.getTime();
    const label = daysAgo === 0 ? hhmm(d)
      : daysAgo === 1 ? tr("вчера {time}", { time: hhmm(d) })
      : d.toLocaleDateString(localeTag(i18n.lang), { day: "numeric", month: "short" });
    const hint = !overdue ? "" : daysAgo === 0 ? tr("просрочено") : tr("просрочено {n} дн", { n: daysAgo });
    return { label, hint, overdue };
  }

  // Deadlines today plus overdue ones: not time blocks but a separate task list.
  const dueTasks = $derived.by(() =>
    taskStore.activeTasks
      .filter(t => t.status !== "Done" && t.deadline)
      .filter(t => isToday(t.deadline!) || new Date(t.deadline!).getTime() < now.getTime())
      .sort((a, b) => a.deadline!.localeCompare(b.deadline!))
  );

  // The day's progress: the share of completed tasks among those that belong to
  // today (due today OR blocked today), plus anything completed today with neither.
  const todayRelevant = $derived.by(() => {
    const ids = new Set<string>();
    const list: Task[] = [];
    for (const t of taskStore.tasks) {
      const blockToday = t.scheduled_at && isToday(t.scheduled_at);
      const deadlineToday = t.deadline && isToday(t.deadline);
      const completedToday = t.completed_at && isToday(t.completed_at);
      if (blockToday || deadlineToday || completedToday) {
        if (!ids.has(t.id)) { ids.add(t.id); list.push(t); }
      }
    }
    return list;
  });
  const dayProgress = $derived.by(() => {
    const total = todayRelevant.length;
    const done = todayRelevant.filter(t => t.status === "Done").length;
    return { total, done };
  });

  async function completeTask(id: string) {
    await taskStore.complete(id);
  }
</script>

<div class="today-view">
  <header class="today-header">
    <h2 class="today-date">{now.toLocaleDateString(localeTag(i18n.lang), { weekday: "long", day: "numeric", month: "long" })}</h2>
    <span class="muted">{tr("Блоки: {blocks}, дедлайны: {due}", { blocks: todayBlocks.length, due: dueTasks.length })}</span>
  </header>

  <div class="today-body">
    <section class="today-timeline-col">
      <h3 class="section-title">{tr("Блоки на сегодня")}</h3>
      {#if todayBlocks.length === 0}
        <p class="muted empty-hint">{tr("На сегодня блоков не запланировано.")}</p>
      {:else}
        <div class="timeline" style="height:{(dayEnd - dayStart) * HOUR_H + 24}px">
          {#each hours as h}
            <div class="hour-line" style="top:{(h - dayStart) * HOUR_H}px">
              <span class="hour-label">{pad2(h)}:00</span>
            </div>
          {/each}
          {#each todayBlocks as t (t.id)}
            <button
              class="tl-block"
              class:past={blockPast(t)}
              class:short={blockHeight(t) < 34}
              style="top:{blockTop(t)}px; height:{blockHeight(t)}px;"
              onclick={() => openTaskId = t.id}
              title="{blockRange(t)} — {t.title}"
            >
              <span class="cat-dot" style="background:{categoryStore.color(t.category)}"></span>
              <span class="tl-block-title">{t.title}</span>
              <span class="tl-block-time">{blockRange(t)}</span>
            </button>
          {/each}
          <div class="now-line" style="top:{(nowHour - dayStart) * HOUR_H}px"><span>{hhmm(now)}</span></div>
        </div>
      {/if}
    </section>

    <section class="today-side-col">
      <div class="card day-card">
        <DayFunnel blocks={funnelBlocks} {now} />
        <div class="day-figures">
          <div><strong>{leftToday}</strong><span class="muted">{tr("до конца дня")}</span></div>
          {#if dayProgress.total > 0}
            <div class="day-progress"><strong>{tr("{done} из {total}", dayProgress)}</strong><span class="muted">{tr("выполнено")}</span></div>
          {/if}
        </div>
      </div>

      <PomodoroWidget prominent />

      <div>
        <h3 class="section-title">{tr("Дедлайны и просрочка")}</h3>
        {#if dueTasks.length === 0}
          <p class="muted empty-hint">{tr("Ничего срочного.")}</p>
        {:else}
          <ul class="due-list">
            {#each dueTasks as t (t.id)}
              {@const dl = deadlineInfo(t.deadline!)}
              <li class="due-row">
                <button
                  class="task-check"
                  onclick={() => completeTask(t.id)}
                  title={tr("Выполнить")}
                  aria-label={tr("Выполнить задачу")}
                ></button>
                <button class="due-main" onclick={() => openTaskId = t.id}>
                  <span class="due-title">{t.title}</span>
                  <span class="due-cat"><span class="cat-dot" style="background:{categoryStore.color(t.category)}"></span>{categoryStore.name(t.category)}</span>
                </button>
                <span class="due-time" class:overdue={dl.overdue} title={dl.hint}>{dl.label}</span>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    </section>
  </div>
</div>

{#if openTaskId}
  <TaskOpener taskId={openTaskId} onClose={() => openTaskId = null} />
{/if}

<style>
  /* The same ceiling as Tasks: this screen is a list of cards too, and letting
     it run to 1900px would put it out of step with the view it mirrors. The
     padding stays outside the limit so the content is centred, not the padding. */
  .today-view {
    padding: 12px;
    display: flex;
    flex-direction: column;
    gap: 24px;
    container-type: inline-size;
  }

  .today-view > * {
    width: 100%;
    max-width: 1200px;
    margin-inline: auto;
  }

  .today-header {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 4px 12px;
  }

  .today-date {
    margin: 0;
    font-size: 26px;
    line-height: 32px;
    font-weight: 500;
    letter-spacing: -.01em;
  }

  /* "среда, 23 декабря" opens the line, so it takes a capital — the first letter
     only: text-transform: capitalize would also do it to the month. */
  .today-date::first-letter { text-transform: uppercase; }

  .today-body {
    display: grid;
    grid-template-columns: minmax(0, 1fr) clamp(228px, 36%, 380px);
    gap: 24px 28px;
    align-items: start;
  }

  .today-side-col {
    display: flex;
    flex-direction: column;
    gap: 20px;
    min-width: 0;
  }

  /* Too narrow for two columns: the short column first, or the deadlines would
     end up below a whole day of timeline. */
  @container (max-width: 520px) {
    .today-body { grid-template-columns: minmax(0, 1fr); }
    .today-side-col { order: -1; }
  }

  /* In the default 800px window a block is 220px wide. Its hours are readable off
     the grid and in the tooltip; its name is not readable off anything. */
  @container (max-width: 640px) {
    .tl-block-time { display: none; }
  }

  .empty-hint { margin: 0; }

  .cat-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex-shrink: 0;
  }

  .timeline { position: relative; }

  .hour-line {
    position: absolute;
    left: 0;
    right: 0;
    border-top: 1px solid var(--border);
  }

  .hour-label {
    display: block;
    padding-top: 4px;
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 16px;
    color: var(--text-secondary);
  }

  /* Above the blocks but out of the way of clicks: it crosses whatever is on now. */
  .now-line {
    position: absolute;
    left: 0;
    right: 0;
    height: 2px;
    background: var(--time);
    pointer-events: none;
  }

  .now-line span {
    position: absolute;
    left: 0;
    bottom: 2px;
    padding-right: 6px;
    background: var(--bg-primary);
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 16px;
    font-weight: 500;
    color: var(--time);
  }

  .tl-block {
    position: absolute;
    left: 52px;
    right: 0;
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 5px 12px;
    background: var(--bg-hover);
    text-align: left;
    line-height: 18px;
    overflow: hidden;
  }

  /* A 24px block has room for exactly one line between its borders. */
  .tl-block.short { padding-block: 2px; }

  .tl-block .cat-dot { margin-top: 5px; }
  .tl-block:hover { border-color: var(--text-secondary); }
  .tl-block.past .tl-block-title { color: var(--text-secondary); }

  .tl-block-title {
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .tl-block-time, .due-time {
    flex-shrink: 0;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
  }

  .day-card { padding: 20px; }

  .day-figures {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 8px 16px;
    margin-top: 16px;
  }

  .day-figures > div {
    display: flex;
    flex-direction: column;
  }

  .day-figures strong {
    font-size: 22px;
    line-height: 28px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .due-list {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .due-row {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 52px;
    border-top: 1px solid var(--border);
  }

  .due-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    padding: 6px 0;
    border: none;
    background: transparent;
    text-align: left;
  }

  .due-main:hover { background: transparent; }
  .due-main:hover .due-title { text-decoration: underline; text-underline-offset: 3px; }

  .due-title {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .due-cat {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .due-time.overdue { color: var(--time); }

  .task-check {
    width: 18px;
    height: 18px;
    flex-shrink: 0;
    padding: 0;
    border-radius: 50%;
    border: 1.5px solid var(--text-secondary);
    background: transparent;
  }

  .task-check:hover {
    border-color: var(--success);
    background: color-mix(in srgb, var(--success) 15%, transparent);
  }
</style>
