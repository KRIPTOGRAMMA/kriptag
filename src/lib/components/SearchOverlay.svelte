<script module lang="ts">
  export interface PaletteCommand {
    label: string;
    hint?: string;
    /** Always lowercase, in both languages. */
    keywords: string;
    /** A name from Icon.svelte, or `path` for an icon drawn elsewhere. */
    icon?: string;
    path?: string;
    combo?: string;
    group?: "nav";
    run: () => void;
  }
</script>

<script lang="ts">
  import { onMount, tick } from "svelte";
  import { api } from "../api/tauri";
  import type { TaskSnippet, NoteSnippet } from "../types";

  import { t, tErr, i18n } from "../i18n.svelte";
  import Icon from "./Icon.svelte";
  import { backdropClose } from "../backdrop";
  import { projectStore } from "../stores/projects.svelte";
  import { deadlineInfo } from "../taskDates";
  import { describeError } from "../guard";
  import { splitMarks, splitMatches, type Part } from "../highlight";

  let { commands = [] as PaletteCommand[], onClose, onSelectTask, onSelectNote }: {
    commands?: PaletteCommand[];
    onClose: () => void;
    onSelectTask: (id: string) => void;
    onSelectNote: (id: string) => void;
  } = $props();

  let query = $state("");
  let taskResults: TaskSnippet[] = $state([]);
  let noteResults: NoteSnippet[] = $state([]);
  let inputEl: HTMLInputElement | undefined = $state();
  let activeIndex = $state(0);
  let items: Array<{ type: "command"; i: number } | { type: "task"; i: number } | { type: "note"; i: number }> = $state([]);
  // Commands that passed the current query's filter: items of type "command" index
  // INTO THIS list rather than into the original commands[] (otherwise the indices
  // shift after filtering and a click or render lands on a different command — that
  // was a real bug).
  let filteredCommands: PaletteCommand[] = $state([]);

  let searchToken = 0;
  let searching = $state(false);
  let searchError: string | null = $state(null);
  async function runSearch() {
    const q = query.trim();
    const token = ++searchToken;
    searchError = null;
    searching = q !== "";
    // At once, before the search answers: Enter acts on what is listed, and that must
    // never be what the previous query had found.
    show(q, [], []);
    if (!q) return;
    try {
      const [tasks, notes] = await Promise.all([
        api.searchTasksSnippet(q),
        api.searchNotesSnippet(q),
      ]);
      if (token !== searchToken) return;
      // The commands stand first and stay as they are, so the cursor keeps its place.
      const at = activeIndex;
      show(q, tasks, notes);
      if (at > 0) activeIndex = at;
    } catch (e) {
      if (token === searchToken) searchError = describeError(e);
    } finally {
      if (token === searchToken) searching = false;
    }
  }

  function show(q: string, tasks: TaskSnippet[], notes: NoteSnippet[]) {
    taskResults = tasks;
    noteResults = notes;
    rebuild(q, tasks, notes);
  }

  function rebuild(q: string, tasks: TaskSnippet[], notes: NoteSnippet[]) {
    const lq = q.toLowerCase();
    filteredCommands = commands.filter(c => !lq || c.keywords.includes(lq) || c.label.toLowerCase().includes(lq) || t(c.label).toLowerCase().includes(lq));
    items = [
      ...filteredCommands.map((_, i) => ({ type: "command" as const, i })),
      ...tasks.map((_, i) => ({ type: "task" as const, i })),
      ...notes.map((_, i) => ({ type: "note" as const, i })),
    ];
    // A new query starts from its best match, not from wherever the cursor was.
    activeIndex = items.length > 0 ? 0 : -1;
  }

  $effect(() => { inputEl?.focus(); });
  // The initial build, once. As an effect watching `items` it also ran whenever a query
  // found nothing, and the full list came back in place of "nothing found".
  onMount(() => rebuild("", [], []));

  function execute(idx: number) {
    const item = items[idx];
    if (!item) return;
    if (item.type === "command") { filteredCommands[item.i].run(); onClose(); }
    else if (item.type === "task") { onSelectTask(taskResults[item.i].item.id); }
    else if (item.type === "note") { onSelectNote(noteResults[item.i].item.id); }
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") { e.preventDefault(); onClose(); }
    else if (e.key === "ArrowDown") { e.preventDefault(); move(activeIndex + 1); }
    else if (e.key === "ArrowUp") { e.preventDefault(); move(activeIndex - 1); }
    else if (e.key === "Enter" && activeIndex >= 0 && !(e.target as HTMLElement).closest?.(".btn-icon")) { e.preventDefault(); execute(activeIndex); }
  }

  // What stands under a task's title: the place in its description that matched, or
  // where it belongs and when it is due.
  function taskSub(r: TaskSnippet): Part[] {
    if (r.snippet?.trim()) return splitMarks(r.snippet);
    const project = projectStore.projects.find(p => p.id === r.item.project_id)?.name;
    const due = r.item.deadline ? deadlineInfo(r.item.deadline, new Date(), i18n.lang).label : "";
    const text = [project, due].filter(Boolean).join(", ");
    return text ? [{ text, hit: false }] : [];
  }

  function groupOf(item: (typeof items)[number]): string {
    if (item.type === "task") return t("Задачи");
    if (item.type === "note") return t("Заметки");
    return filteredCommands[item.i]?.group === "nav" ? t("Перейти") : t("Действия");
  }

  let resultsEl: HTMLElement | undefined = $state();
  function move(to: number) {
    activeIndex = Math.max(0, Math.min(to, items.length - 1));
    void tick().then(() => resultsEl?.querySelector(".result.active")?.scrollIntoView({ block: "nearest" }));
  }
</script>

<svelte:window onkeydown={onKeydown} />

{#snippet parts(list: Part[])}{#each list as p}{#if p.hit}<mark>{p.text}</mark>{:else}{p.text}{/if}{/each}{/snippet}

<div
  role="presentation"
  class="overlay backdrop"
  use:backdropClose={onClose}
>
  <div class="modal panel" role="dialog" aria-modal="true" aria-label={t("Поиск")}>
    <div class="search-head">
      <Icon name="search" size={16} />
      <input
        class="search-input"
        bind:this={inputEl}
        bind:value={query}
        oninput={runSearch}
        placeholder={t("Поиск задач и заметок")}
      />
      <button class="btn-icon" title={t("Закрыть")} aria-label={t("Закрыть")} onclick={onClose}><Icon name="x" size={16} /></button>
    </div>

    <div class="results" bind:this={resultsEl}>
      {#each items as item, i (item)}
        {@const group = groupOf(item)}
        {#if i === 0 || group !== groupOf(items[i - 1])}
          <div class="group">{group}</div>
        {/if}
        <!-- mousemove, not mouseenter: scrolling the list with the arrow keys slides rows
             under a resting pointer, and that must not steal the cursor. -->
        <button
          class="result" class:active={i === activeIndex}
          onclick={() => execute(i)}
          onmousemove={() => activeIndex = i}
        >
          {#if item.type === "command"}
            {@const cmd = filteredCommands[item.i]}
            <span class="result-icon">
              {#if cmd.path}
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor"
                  stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d={cmd.path} /></svg>
              {:else}
                <Icon name={cmd.icon ?? "chevron"} size={16} />
              {/if}
            </span>
            <span class="result-text">
              <span class="result-title">{t(cmd.label)}</span>
              {#if cmd.hint}<span class="result-sub">{t(cmd.hint)}</span>{/if}
            </span>
            {#if cmd.combo}<kbd>{cmd.combo}</kbd>{/if}
          {:else if item.type === "task"}
            {@const r = taskResults[item.i]}
            {@const sub = taskSub(r)}
            <span class="result-icon"><Icon name="task" size={16} /></span>
            <span class="result-text">
              <span class="result-title">{@render parts(splitMatches(r.item.title, query))}</span>
              {#if sub.length > 0}<span class="result-sub">{@render parts(sub)}</span>{/if}
            </span>
          {:else}
            {@const r = noteResults[item.i]}
            <span class="result-icon"><Icon name="note" size={16} /></span>
            <span class="result-text">
              <span class="result-title">{@render parts(splitMatches(r.item.title, query))}</span>
              {#if r.snippet || r.item.content}
                <span class="result-sub">{@render parts(splitMarks(r.snippet || r.item.content.slice(0, 200)))}</span>
              {/if}
            </span>
          {/if}
        </button>
      {:else}
        {#if !searching && !searchError}<p class="empty">{t("Ничего не найдено")}</p>{/if}
      {/each}
      {#if searchError}<p class="alert" role="alert">{tErr(searchError)}</p>{/if}
    </div>

    <div class="keys">
      <span><kbd>↑ ↓</kbd> {t("выбрать")}</span>
      <span><kbd>Enter</kbd> {t("открыть")}</span>
      <span><kbd>Esc</kbd> {t("закрыть")}</span>
    </div>
  </div>
</div>

<style>
  .backdrop {
    align-items: flex-start;
    padding-top: 10vh;
    z-index: 1000;
  }

  .panel {
    display: flex;
    flex-direction: column;
    width: min(600px, 92vw);
    max-height: 76vh;
    overflow: hidden;
  }

  .search-head {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: 12px;
    padding: 12px 12px 12px 20px;
    border-bottom: 1px solid var(--border);
    color: var(--text-secondary);
  }

  .search-head .btn-icon { padding: 6px; }

  /* No ring: this is the only field, and the caret is always in it. */
  .search-input {
    flex: 1;
    min-width: 0;
    padding: 4px 0;
    border: none;
    background: transparent;
    font-size: 15px;
  }
  .search-input:focus { outline: none; }

  .results {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 8px;
  }

  .group {
    padding: 8px 12px 4px;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .group:not(:first-child) { margin-top: 8px; }

  .result {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    min-height: 36px;
    padding: 6px 12px;
    border: none;
    background: transparent;
    text-align: left;
  }

  /* One highlight for the mouse and the keyboard: two on screen would read as two
     cursors. */
  .result:hover { background: transparent; }
  .result.active { background: var(--bg-hover); }

  .result-icon {
    display: inline-flex;
    flex-shrink: 0;
    color: var(--text-secondary);
  }

  .result-text {
    flex: 1;
    min-width: 0;
  }

  .result-title,
  .result-sub {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .result-sub {
    font-size: 12px;
    color: var(--text-secondary);
  }

  mark {
    background: none;
    color: var(--text-primary);
    font-weight: 600;
  }

  .keys {
    display: flex;
    flex-shrink: 0;
    flex-wrap: wrap;
    gap: 4px 16px;
    padding: 10px 20px;
    border-top: 1px solid var(--border);
    font-size: 12px;
    color: var(--text-secondary);
  }
</style>
