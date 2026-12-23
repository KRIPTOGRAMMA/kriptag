<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { taskStore } from "../lib/stores/tasks.svelte";
  import { routineStore } from "../lib/stores/routines.svelte";
  import { api } from "../lib/api/tauri";
  import TaskModal from "../lib/components/TaskModal.svelte";
  import TaskOpener from "../lib/components/TaskOpener.svelte";
  import RoutinesModal from "../lib/components/RoutinesModal.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import type { Task, CreateTaskPayload, RoutineBlock } from "../lib/types";
  // `t` is taken in this file by the task variable in {#each}, so the translation
  // helper is imported as `tr` — renaming the loops for a function's sake is worse.
  import { t as tr, tErr, i18n } from "../lib/i18n.svelte";
  import { categoryStore } from "../lib/stores/categories.svelte";
  import { weekRange } from "../lib/taskDates";
  import { localDateKey, hhmm, hhmmFromMins, pad2, localeTag } from "../lib/datetime";

  // A task opens right here rather than by switching to the Tasks screen: in the
  // calendar one looks at the week as a whole, and leaving for another section over
  // a single task broke that.
  let openTaskId = $state<string | null>(null);

  // Ticks once a minute: it moves the current-time line, and carries "today" over
  // midnight in a window that stays open for days.
  let now = $state(new Date());
  const todayKey = $derived(localDateKey(now));

  let year = $state(new Date().getFullYear());
  let month = $state(new Date().getMonth()); // 0-11
  let viewMode = $state<"month" | "week">("month");

  // The AI planner: proposed blocks (ghosts in the grid) before "Apply"
  interface PlannedBlock { id: string; title: string; scheduled_at: string; mins: number }
  let planning = $state(false);
  let proposed: PlannedBlock[] | null = $state(null);
  let planError: string | null = $state(null);

  let aiEnabled = $state(false);
  let settingsRead = $state(false);
  let showRoutinesModal = $state(false);

  // The "plan my day" signal from the command palette (Ctrl+K): switch to the week
  // and start the planner, just like the "⚡ Plan my day" button.
  $effect(() => {
    if (!taskStore.planDayRequested) return;
    viewMode = "week";
    // Whether there is an AI to ask is known only once the settings have arrived.
    if (!settingsRead) return;
    taskStore.clearPlanDay();
    if (aiEnabled) untrack(() => void planDay());
  });

  onMount(() => {
    taskStore.load();
    routineStore.load();
    categoryStore.load();
    const clock = setInterval(() => now = new Date(), 60_000);
    // Capability detection: with AI turned off the planner is simply hidden
    api.getSettings().then(s => aiEnabled = s.ai_provider !== "none").catch(() => {}).finally(() => settingsRead = true);
    const unlisteners: UnlistenFn[] = [];
    (async () => {
      unlisteners.push(await listen<{ blocks: PlannedBlock[]; error: string | null }>("ai-plan", (e) => {
        planning = false;
        planError = e.payload.error;
        proposed = e.payload.error ? null : e.payload.blocks;
      }));
    })();
    return () => { clearInterval(clock); unlisteners.forEach(u => u()); };
  });

  async function planDay() {
    // The plan is always for today, so today has to be on screen to show it.
    weekAnchor = new Date();
    planning = true;
    planError = null;
    proposed = null;
    try {
      await api.aiPlanDay();
    } catch (e) {
      planning = false;
      planError = String(e);
    }
  }

  async function applyPlan() {
    if (!proposed) return;
    for (const b of proposed) {
      await taskStore.update(b.id, { scheduled_at: b.scheduled_at, scheduled_mins: b.mins });
    }
    proposed = null;
  }

  // Ghosts per day (a plan is always for today, but we lay them out generically)
  const proposedByDay = $derived.by(() => {
    const map = new Map<string, PlannedBlock[]>();
    for (const b of proposed ?? []) {
      const key = localDateKey(new Date(b.scheduled_at));
      map.set(key, [...(map.get(key) ?? []), b]);
    }
    return map;
  });

  function ghostTop(b: PlannedBlock): number {
    const d = new Date(b.scheduled_at);
    return ((d.getHours() * 60 + d.getMinutes()) / 60) * HOUR_H;
  }

  function ghostLabel(b: PlannedBlock): string {
    const start = new Date(b.scheduled_at);
    const end = new Date(start.getTime() + b.mins * 60_000);
    return `${hhmm(start)}–${hhmm(end)}`;
  }

  // Month and weekday names come from Intl rather than from the dictionary. These
  // are calendar data, not interface strings: putting 19 entries into i18n.en.ts
  // would mean maintaining by hand what the platform already knows for both
  // languages (and would know for a third one, should it appear). A $derived so the
  // list is rebuilt when the language changes, without a reload.
  const locale = $derived(localeTag(i18n.lang));
  const MONTHS = $derived(
    Array.from({ length: 12 }, (_, m) => {
      const name = new Intl.DateTimeFormat(locale, { month: "long" }).format(new Date(2021, m, 1));
      return name.charAt(0).toUpperCase() + name.slice(1);
    })
  );
  // The week starts on Monday (2021-03-01 was one), as everywhere in the app; Intl
  // by itself does not define the order of days.
  const WEEKDAYS = $derived(
    Array.from({ length: 7 }, (_, i) => {
      const name = new Intl.DateTimeFormat(locale, { weekday: "short" })
        .format(new Date(2021, 2, 1 + i));
      return name.charAt(0).toUpperCase() + name.slice(1).replace(/\.$/, "");
    })
  );

  // Tasks by the local date of their deadline (hidden history items are not shown).
  const tasksByDay = $derived.by(() => {
    const map = new Map<string, Task[]>();
    for (const t of taskStore.activeTasks) {
      if (!t.deadline) continue;
      const key = localDateKey(new Date(t.deadline));
      const list = map.get(key) ?? [];
      list.push(t);
      map.set(key, list);
    }
    return map;
  });

  interface DayCell {
    key: string;
    day: number;
    inMonth: boolean;
    isToday: boolean;
    tasks: Task[];
  }

  // The month grid: weeks starting on Monday, always full rows of 7.
  const grid = $derived.by(() => {
    const first = new Date(year, month, 1);
    const lead = (first.getDay() + 6) % 7; // how many days of the previous month to show
    const start = new Date(year, month, 1 - lead);

    const cells: DayCell[] = [];
    const d = new Date(start);
    do {
      const key = localDateKey(d);
      cells.push({
        key,
        day: d.getDate(),
        inMonth: d.getMonth() === month,
        isToday: key === todayKey,
        tasks: tasksByDay.get(key) ?? [],
      });
      d.setDate(d.getDate() + 1);
    } while (d.getMonth() === month || cells.length % 7 !== 0);
    return cells;
  });

  function shiftMonth(delta: number) {
    if (viewMode === "week") {
      weekAnchor = new Date(weekAnchor.getFullYear(), weekAnchor.getMonth(), weekAnchor.getDate() + delta * 7);
      return;
    }
    const d = new Date(year, month + delta, 1);
    year = d.getFullYear();
    month = d.getMonth();
  }

  function goToday() {
    now = new Date();
    year = now.getFullYear();
    month = now.getMonth();
    weekAnchor = new Date();
  }

  // ===== Week: time blocking =====
  const HOUR_H = 48; // px per hour
  const SNAP_MIN = 15;

  let weekAnchor = $state(new Date());

  function mondayOf(d: Date): Date {
    const day = (d.getDay() + 6) % 7;
    return new Date(d.getFullYear(), d.getMonth(), d.getDate() - day);
  }

  const weekDays = $derived.by(() => {
    const start = mondayOf(weekAnchor);
    return Array.from({ length: 7 }, (_, i) => {
      const d = new Date(start.getFullYear(), start.getMonth(), start.getDate() + i);
      const key = localDateKey(d);
      return { key, date: d, label: `${WEEKDAYS[i]} ${d.getDate()}`, isToday: key === todayKey };
    });
  });

  const weekLabel = $derived(weekRange(weekDays[0].date, weekDays[6].date, now, i18n.lang));

  // An in-progress block resize: a live preview without saving on every pixel
  let resizing: { id: string; mins: number } | null = $state(null);

  function blockMins(t: Task): number {
    if (resizing && resizing.id === t.id) return resizing.mins;
    return t.scheduled_mins ?? 60;
  }

  // Blocks by weekday (only tasks that are not hidden)
  const blocksByDay = $derived.by(() => {
    const map = new Map<string, Task[]>();
    for (const t of taskStore.activeTasks) {
      if (!t.scheduled_at) continue;
      const key = localDateKey(new Date(t.scheduled_at));
      const list = map.get(key) ?? [];
      list.push(t);
      map.set(key, list);
    }
    return map;
  });

  // Idle time within blocks: task_id -> idle minutes. Loaded only for the visible
  // week and only in week mode — the month view shows no blocks, so there is
  // nothing to request.
  //
  // The past and present, not the future: a block in the future has no idle time by
  // definition, so zero values mean nothing and are not shown (see the
  // idle_mins > 0 filter in the markup).
  let blockIdle = $state(new Map<string, number>());

  async function loadBlockIdle() {
    if (viewMode !== "week") return;
    const map = new Map<string, number>();
    for (const d of weekDays) {
      const rows = await api.getBlockIdle(d.key).catch(() => []);
      for (const r of rows) {
        if (r.idle_mins > 0) map.set(r.task_id, r.idle_mins);
      }
    }
    blockIdle = map;
  }

  // Reloaded when the week changes and when switching into week mode.
  $effect(() => {
    void viewMode;
    void weekAnchor;
    loadBlockIdle();
  });

  // Routines by weekday: for each day of the week we check the mask
  const routinesByDay = $derived.by(() => {
    const map = new Map<string, { title: string; start_mins: number; duration_mins: number }[]>();
    for (const d of weekDays) {
      const dayOfWeek = d.date.getDay() === 0 ? 6 : d.date.getDay() - 1; // 0 = Monday
      const blocks: RoutineBlock[] = [];
      for (const r of routineStore.active) {
        if (r.days_mask & (1 << dayOfWeek)) {
          blocks.push({ title: r.title, start_mins: r.start_mins, duration_mins: r.duration_mins });
        }
      }
      if (blocks.length > 0) map.set(d.key, blocks);
    }
    return map;
  });

  // The backlog: active tasks with no block (Todo/InProgress)
  const backlog = $derived(
    taskStore.activeTasks.filter(t => !t.scheduled_at && (t.status === "Todo" || t.status === "InProgress"))
  );

  function blockTop(t: Task): number {
    const d = new Date(t.scheduled_at!);
    return ((d.getHours() * 60 + d.getMinutes()) / 60) * HOUR_H;
  }

  // Too short for the time under the title; the tooltip still has it.
  const isShort = (mins: number) => mins < 60;
  const blockHeight = (mins: number) => Math.max((mins / 60) * HOUR_H, 18);

  const nowTop = $derived(((now.getHours() * 60 + now.getMinutes()) / 60) * HOUR_H);

  function blockLabel(t: Task): string {
    const start = new Date(t.scheduled_at!);
    const end = new Date(start.getTime() + blockMins(t) * 60_000);
    return `${hhmm(start)}–${hhmm(end)}`;
  }

  function snap(mins: number): number {
    return Math.round(mins / SNAP_MIN) * SNAP_MIN;
  }

  // --- Drag and drop (HTML5): backlog to slot, block to another slot ---
  // dataTransfer holds only the id; the grab offset lives in a module variable.
  let dragOffsetY = 0;

  function onBlockDragStart(e: DragEvent, t: Task) {
    e.dataTransfer?.setData("text/plain", t.id);
    dragOffsetY = e.offsetY;
  }

  function onBacklogDragStart(e: DragEvent, t: Task) {
    e.dataTransfer?.setData("text/plain", t.id);
    dragOffsetY = 0;
  }

  async function onDayDrop(e: DragEvent, dayKey: string) {
    e.preventDefault();
    const id = e.dataTransfer?.getData("text/plain");
    if (!id) return;
    const task = taskStore.tasks.find(t => t.id === id);
    if (!task) return;

    const col = e.currentTarget as HTMLElement;
    const y = e.clientY - col.getBoundingClientRect().top - dragOffsetY;
    const mins = Math.max(0, Math.min(24 * 60 - SNAP_MIN, snap((y / HOUR_H) * 60)));
    const [yy, mm, dd] = dayKey.split("-").map(Number);
    const start = new Date(yy, mm - 1, dd, Math.floor(mins / 60), mins % 60);

    await taskStore.update(id, {
      scheduled_at: start.toISOString(),
      scheduled_mins: task.scheduled_mins ?? 60,
    });
  }

  async function unschedule(id: string) {
    await taskStore.update(id, { scheduled_at: "" });
  }

  // --- Resizing by the bottom edge ---
  function startResize(e: MouseEvent, t: Task) {
    e.preventDefault();
    e.stopPropagation();
    const startY = e.clientY;
    const startMins = t.scheduled_mins ?? 60;
    resizing = { id: t.id, mins: startMins };

    const move = (ev: MouseEvent) => {
      const delta = ((ev.clientY - startY) / HOUR_H) * 60;
      resizing = { id: t.id, mins: Math.max(SNAP_MIN, snap(startMins + delta)) };
    };
    const up = async () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
      const mins = resizing?.mins ?? startMins;
      resizing = null;
      if (mins !== startMins) await taskStore.update(t.id, { scheduled_mins: mins });
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  }

  // On entering week mode we scroll the grid to 8 in the morning
  let weekScrollEl: HTMLDivElement | undefined = $state();
  $effect(() => {
    if (viewMode === "week" && weekScrollEl) {
      weekScrollEl.scrollTop = 8 * HOUR_H;
    }
  });

  function chipClass(t: Task): string {
    if (t.status === "Done" || t.status === "Archived") return "done";
    if (t.deadline && new Date(t.deadline) < now) return "overdue";
    return "";
  }

  const MAX_CHIPS = 3;
  // The one day showing all of its tasks instead of the first few
  let expandedDay = $state<string | null>(null);

  // Clicking a day creates a task with a deadline on it (the cell's key).
  let createFor = $state<string | null>(null);

  async function handleCreate(data: unknown) {
    return await taskStore.create(data as CreateTaskPayload);
  }
</script>

<div class="cal">
  <div class="page-head">
    <h1 class="page-title">{viewMode === "week" ? weekLabel : `${MONTHS[month]} ${year}`}</h1>
    <div class="nav-buttons">
      <button class="btn-icon back" onclick={() => shiftMonth(-1)} title={viewMode === "week" ? tr("Предыдущая неделя") : tr("Предыдущий месяц")}><Icon name="chevron" size={16} /></button>
      <button class="btn-icon" onclick={() => shiftMonth(1)} title={viewMode === "week" ? tr("Следующая неделя") : tr("Следующий месяц")}><Icon name="chevron" size={16} /></button>
      <button onclick={goToday}>{tr("Сегодня")}</button>
    </div>
    <div class="head-right">
      {#if viewMode === "week"}
        <button onclick={() => showRoutinesModal = true}>{tr("Рутины")}</button>
      {/if}
      <div class="seg">
        <button class:active={viewMode === "month"} onclick={() => viewMode = "month"}>{tr("Месяц")}</button>
        <button class:active={viewMode === "week"} onclick={() => viewMode = "week"}>{tr("Неделя")}</button>
      </div>
    </div>
  </div>

  {#if viewMode === "week"}
  <div class="week-layout">
    <div class="week-scroll" bind:this={weekScrollEl}>
      <!-- Inside the scroller, so its columns match the grid's whatever the width
           of the scrollbar. -->
      <div class="week-head">
        <div></div>
        {#each weekDays as d (d.key)}
          <div class="week-day-head" class:today={d.isToday}>{d.label}</div>
        {/each}
      </div>

      <div class="week-grid" style="height:{24 * HOUR_H}px; background-size:100% {HOUR_H}px;">
        <div class="hour-gutter">
          {#each Array(24) as _, h}
            <div class="hour-mark" style="height:{HOUR_H}px;">{pad2(h)}:00</div>
          {/each}
        </div>

        {#each weekDays as d (d.key)}
          <div
            class="week-col"
            class:today={d.isToday}
            role="list"
            ondragover={(e) => e.preventDefault()}
            ondrop={(e) => onDayDrop(e, d.key)}
          >
            {#if d.isToday}
              <div class="now-line" style="top:{nowTop}px;" aria-hidden="true"></div>
            {/if}

            {#each blocksByDay.get(d.key) ?? [] as t (t.id)}
              <div
                class="block"
                class:short={isShort(blockMins(t))}
                role="listitem"
                draggable="true"
                ondragstart={(e) => onBlockDragStart(e, t)}
                style="top:{blockTop(t)}px; height:{blockHeight(blockMins(t))}px; --cat:{categoryStore.color(t.category)};"
                title="{blockLabel(t)}, {t.title}"
              >
                <button class="block-body" onclick={() => openTaskId = t.id}>
                  <span class="block-title dotted">{t.title}</span>
                  <span class="block-time">{blockLabel(t)}</span>
                  <!-- Idle time: shown only when there is any. Zero is not drawn —
                       for future blocks it is zero by definition, and "0 min idle"
                       would read as a statement of fact. -->
                  {#if blockIdle.get(t.id)}
                    <span class="block-idle" title={tr("Простой внутри блока по данным мониторинга")}>
                      {tr("простой {n} мин", { n: blockIdle.get(t.id) ?? 0 })}
                    </span>
                  {/if}
                </button>
                <button class="block-x" title={tr("Снять блок")} aria-label={tr("Снять блок")} onclick={(e) => { e.stopPropagation(); unschedule(t.id); }}><Icon name="x" size={12} /></button>
                <div class="resize-handle" role="presentation" onmousedown={(e) => startResize(e, t)}></div>
              </div>
            {/each}

            {#each routinesByDay.get(d.key) ?? [] as rb, ri (ri)}
              <div
                class="block routine"
                class:short={isShort(rb.duration_mins)}
                role="presentation"
                style="top:{(rb.start_mins / 60) * HOUR_H}px; height:{blockHeight(rb.duration_mins)}px;"
              >
                <div class="block-body">
                  <span class="block-title">{rb.title}</span>
                  <span class="block-time">{hhmmFromMins(rb.start_mins)}–{hhmmFromMins(rb.start_mins + rb.duration_mins)}</span>
                </div>
              </div>
            {/each}

            {#each proposedByDay.get(d.key) ?? [] as b (b.id)}
              <div
                class="block ghost"
                class:short={isShort(b.mins)}
                role="listitem"
                style="top:{ghostTop(b)}px; height:{blockHeight(b.mins)}px;"
                title="{tr('Предложение ИИ')}: {ghostLabel(b)}, {b.title}"
              >
                <div class="block-body">
                  <span class="block-title">{b.title}</span>
                  <span class="block-time">{ghostLabel(b)}</span>
                </div>
              </div>
            {/each}
          </div>
        {/each}
      </div>
    </div>

    <aside class="backlog">
      {#if aiEnabled}
        {#if proposed}
          <div class="plan-bar">
            <span>{tr("Предложено блоков: {n}. В сетке они пунктиром", { n: proposed.length })}</span>
            <div class="plan-actions">
              <button class="btn-primary" onclick={applyPlan}>{tr("Применить")}</button>
              <button class="btn-ghost" onclick={() => proposed = null}>{tr("Отмена")}</button>
            </div>
          </div>
        {:else}
          <button class="plan-btn" onclick={planDay} disabled={planning || backlog.length === 0}
            title={tr("ИИ разложит важные задачи из бэклога по свободному времени сегодня")}>
            {#if planning}{tr("Планирую…")}{:else}<Icon name="zap" size={14} /> {tr("Спланировать день")}{/if}
          </button>
        {/if}
        {#if planError}
          <div class="plan-error">
            <span>{tErr(planError)}</span>
            <button class="btn-icon" title={tr("Закрыть")} aria-label={tr("Закрыть")} onclick={() => planError = null}><Icon name="x" size={12} /></button>
          </div>
        {/if}
      {/if}

      <h2 class="section-title">{tr("Без времени")}</h2>
      {#if backlog.length === 0}
        <p class="hint">{tr("Все активные задачи уже в расписании")}</p>
      {:else}
        <div class="backlog-list" role="list">
          {#each backlog as t (t.id)}
            <div
              class="backlog-item"
              style="--cat:{categoryStore.color(t.category)};"
              draggable="true"
              role="listitem"
              ondragstart={(e) => onBacklogDragStart(e, t)}
              title={t.title}
            ><span class="dotted">{t.title}</span></div>
          {/each}
        </div>
        <p class="hint">
          {tr("Перетащите задачу в сетку, шаг {n} минут. Нижний край блока меняет длительность", { n: SNAP_MIN })}
        </p>
      {/if}
    </aside>
  </div>
  {:else}
  <div class="month-grid">
    {#each WEEKDAYS as wd}
      <div class="weekday">{wd}</div>
    {/each}

    {#each grid as cell (cell.key)}
      {@const all = expandedDay === cell.key}
      <div
        class="day"
        class:today={cell.isToday}
        class:out={!cell.inMonth}
        onclick={() => createFor = cell.key}
        onkeydown={(e) => { if (e.key === "Enter" && e.target === e.currentTarget) createFor = cell.key; }}
        role="button"
        tabindex="0"
        title={tr("Создать задачу на этот день")}
      >
        <div class="day-num">{cell.day}</div>
        {#each all ? cell.tasks : cell.tasks.slice(0, MAX_CHIPS) as t (t.id)}
          <button
            class="task-chip dotted {chipClass(t)}"
            style="--cat:{categoryStore.color(t.category)};"
            onclick={(e) => { e.stopPropagation(); openTaskId = t.id; }}
            title={t.title}
          ><span>{t.title}</span></button>
        {/each}
        {#if cell.tasks.length > MAX_CHIPS}
          <button class="more" aria-expanded={all} onclick={(e) => { e.stopPropagation(); expandedDay = all ? null : cell.key; }}>
            {all ? tr("Свернуть") : tr("+{n} ещё", { n: cell.tasks.length - MAX_CHIPS })}
          </button>
        {/if}
      </div>
    {/each}
  </div>

  <p class="hint">{tr("Задачи стоят на дне дедлайна. Щелчок по дню создаёт задачу")}</p>
  {/if}
</div>

{#if createFor}
  <TaskModal
    initialDeadline={`${createFor}T09:00`}
    onSave={handleCreate}
    onClose={() => createFor = null}
  />
{/if}

{#if openTaskId}
  <TaskOpener taskId={openTaskId} onClose={() => openTaskId = null} />
{/if}

{#if showRoutinesModal}
  <RoutinesModal onClose={() => showRoutinesModal = false} />
{/if}

<style>
  .page-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
    margin-bottom: 16px;
  }

  .page-title { font-size: 24px; }

  .nav-buttons,
  .head-right {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .head-right { margin-left: auto; }

  .nav-buttons .btn-icon { padding: 6px; }
  .back { transform: rotate(180deg); }

  .hint {
    margin: 16px 0 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--text-secondary);
  }

  /* A category dot in front of a title that may run to a second line: the dot
     belongs to the first one. */
  .dotted {
    position: relative;
    padding-left: 16px;
  }

  .dotted::before {
    content: "";
    position: absolute;
    left: 0;
    top: 4px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--cat, var(--text-secondary));
  }

  /* ===== Month ===== */
  .month-grid {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
  }

  .weekday {
    padding: 0 12px 8px;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .day {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
    min-width: 0;
    min-height: 116px;
    padding: 6px 8px 10px;
    border-top: 1px solid var(--border);
    border-left: 1px solid var(--border);
    cursor: pointer;
  }

  /* The seven weekday names come first, so the first day of a week is 7n+1. */
  .day:nth-child(7n + 1) { border-left: none; }
  .day:nth-last-child(-n + 7) { border-bottom: 1px solid var(--border); }

  .day:hover { background: color-mix(in srgb, var(--bg-hover) 50%, transparent); }

  .day-num {
    display: grid;
    place-items: center;
    min-width: 26px;
    height: 26px;
    font-family: var(--font-mono);
    font-size: 12px;
  }

  .day.out .day-num,
  .day.out .task-chip { opacity: 0.55; }

  .day.today .day-num {
    border-radius: 50%;
    background: var(--time);
    color: var(--bg-primary);
    font-weight: 600;
  }

  .task-chip,
  .more {
    max-width: 100%;
    border: none;
    background: transparent;
    font-size: 12px;
    line-height: 16px;
    text-align: left;
  }

  .task-chip {
    margin-left: 6px;
    padding: 0 0 0 16px;
    color: var(--text-primary);
  }

  .task-chip span,
  .block-title {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
    overflow-wrap: anywhere;
  }

  .task-chip:hover {
    background: transparent;
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .task-chip.overdue { color: var(--time); }

  .task-chip.done {
    color: var(--text-secondary);
    text-decoration: line-through;
  }

  .more {
    margin-left: 6px;
    padding: 0;
    color: var(--text-secondary);
  }

  .more:hover {
    background: transparent;
    color: var(--text-primary);
  }

  /* ===== Week ===== */
  .week-layout {
    display: flex;
    gap: 24px;
    align-items: flex-start;
  }

  .week-scroll {
    flex: 1;
    min-width: 0;
    max-height: calc(100vh - 128px);
    overflow-y: auto;
    border-bottom: 1px solid var(--border);
  }

  .week-head,
  .week-grid {
    display: grid;
    grid-template-columns: 48px repeat(7, minmax(0, 1fr));
  }

  .week-head {
    position: sticky;
    top: 0;
    z-index: 4;
    background: var(--bg-primary);
    border-bottom: 1px solid var(--border);
  }

  .week-day-head {
    padding: 4px 0 8px;
    text-align: center;
    font-size: 12px;
    color: var(--text-secondary);
    white-space: nowrap;
  }

  .week-day-head.today {
    color: var(--time);
    font-weight: 500;
  }

  /* Hour lines, one per tile; the tile's height comes from HOUR_H. */
  .week-grid {
    background-image: linear-gradient(to bottom, var(--border) 1px, transparent 1px);
  }

  .hour-mark {
    box-sizing: border-box;
    padding-top: 6px;
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-secondary);
  }

  .week-col {
    position: relative;
    border-left: 1px solid var(--border);
  }

  .now-line {
    position: absolute;
    left: 0;
    right: 0;
    height: 2px;
    margin-top: -1px;
    background: var(--time);
    /* Above the blocks, or it would vanish during the very block it is in. */
    z-index: 3;
    pointer-events: none;
  }

  .block {
    position: absolute;
    left: 2px;
    right: 2px;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-hover);
    cursor: grab;
    z-index: 1;
  }

  .block:hover {
    border-color: var(--text-secondary);
    z-index: 2;
  }

  /* A routine is background: it repeats, and nothing can be done to it here. */
  .block.routine {
    background: var(--bg-primary);
    pointer-events: none;
    z-index: 0;
  }

  .block.routine .block-title { color: var(--text-secondary); }

  /* An AI proposal, until it is applied */
  .block.ghost {
    background: var(--bg-primary);
    border: 1px dashed var(--text-secondary);
    cursor: default;
  }

  .block-body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow: hidden;
    padding: 5px 6px 0;
    border: none;
    background: transparent;
    color: inherit;
    text-align: left;
    cursor: inherit;
  }

  .block-body:hover { background: transparent; }

  .block-title {
    flex-shrink: 0;
    font-size: 12px;
    line-height: 16px;
  }

  .block-title.dotted { padding-left: 14px; }

  .block-time,
  .block-idle {
    flex-shrink: 0;
    font-size: 11px;
    color: var(--text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .block-time { font-family: var(--font-mono); }

  .block.short .block-body { padding-top: 0; }
  .block.short .block-title { -webkit-line-clamp: 1; line-clamp: 1; }
  .block.short .block-time,
  .block.short .block-idle { display: none; }

  .block-x {
    position: absolute;
    top: 2px;
    right: 2px;
    display: grid;
    padding: 2px;
    border: none;
    border-radius: 4px;
    background: var(--bg-hover);
    color: var(--text-secondary);
    opacity: 0;
  }

  .block-x:hover { color: var(--text-primary); }
  .block:hover .block-x,
  .block-x:focus-visible { opacity: 1; }

  /* Over the block rather than under its text: a 15-minute block has room for one
     line and nothing else. */
  .resize-handle {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 5px;
    cursor: ns-resize;
  }

  /* ===== Tasks without a time ===== */
  /* Scrolls on its own: a long list must not push the grid, the drop target, out
     of reach. */
  .backlog {
    width: 248px;
    flex-shrink: 0;
    max-height: calc(100vh - 128px);
    overflow-y: auto;
  }

  @media (max-width: 1100px) {
    .week-layout { gap: 16px; }
    .backlog { width: 176px; }
  }

  /* Side by side, seven columns would be 45px each and hold two letters. */
  @media (max-width: 900px) {
    .week-layout { flex-direction: column; }
    .week-scroll {
      width: 100%;
      max-height: calc(100vh - 380px);
      min-height: 240px;
    }
    .backlog {
      width: 100%;
      max-height: 200px;
    }
  }

  .backlog-list { border-top: 1px solid var(--border); }

  .backlog-item {
    padding: 10px 0;
    border-bottom: 1px solid var(--border);
    font-size: 13px;
    line-height: 18px;
    cursor: grab;
  }

  .backlog-item:hover { background: var(--bg-hover); }
  .backlog-item:active { cursor: grabbing; }

  .backlog-item span {
    display: block;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .backlog-item .dotted::before { top: 5px; }

  .plan-btn {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    width: 100%;
    margin-bottom: 20px;
  }

  .plan-bar {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin-bottom: 20px;
    padding: 12px;
    border: 1px dashed var(--text-secondary);
    border-radius: var(--radius);
    font-size: 13px;
  }

  .plan-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .plan-error {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 4px;
    margin-bottom: 16px;
    font-size: 12px;
    color: var(--danger);
  }
</style>
