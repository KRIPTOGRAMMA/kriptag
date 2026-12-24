<script lang="ts">
  import { taskStore } from "./lib/stores/tasks.svelte";
  import { noteStore } from "./lib/stores/notes.svelte";
  import { projectStore } from "./lib/stores/projects.svelte";
  import { pinnedStore } from "./lib/stores/pinned.svelte";
  import { api } from "./lib/api/tauri";
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import type { AppSettings } from "./lib/types";
  import { applyCachedTheme, applyTheme } from "./lib/theme";
  import { loadUiState, saveUiState, restoreOneOf } from "./lib/uistate";
  import { i18n, t, tErr } from "./lib/i18n.svelte";
  import { parseKeybinds, comboFor, comboMatches, formatCombo, type Keybinds } from "./lib/keybinds";
  import Onboarding from "./views/Onboarding.svelte";
  import Tasks from "./views/Tasks.svelte";
  import Notes from "./views/Notes.svelte";
  import NotesGraph from "./views/NotesGraph.svelte";
  import Settings from "./views/Settings.svelte";
  import Dashboard from "./views/Dashboard.svelte";
  import Calendar from "./views/Calendar.svelte";
  import Today from "./views/Today.svelte";
  import SearchOverlay, { type PaletteCommand } from "./lib/components/SearchOverlay.svelte";
  import PomodoroWidget from "./lib/components/PomodoroWidget.svelte";
  import TrackingWidget from "./lib/components/TrackingWidget.svelte";
  import NotificationPanel from "./lib/components/NotificationPanel.svelte";
  import Icon from "./lib/components/Icon.svelte";
  import WindowControls from "./lib/components/WindowControls.svelte";
  import "./app.css";

  type View = "today" | "tasks" | "notes" | "graph" | "dashboard" | "calendar" | "settings";
  const VIEWS = ["today", "tasks", "notes", "graph", "dashboard", "calendar", "settings"] as const;
  // Continue where you left off (v0.9.79). Restored synchronously, like the cached
  // theme: waiting for anything here would show the default screen first and swap
  // it under the user's hands.
  let activeView: View = $state(restoreOneOf(loadUiState().view, VIEWS, "tasks"));
  $effect(() => { saveUiState({ view: activeView }); });
  let showSearch = $state(false);
  let showNotifications = $state(false);
  let unreadNotifications = $state(0);

  // Onboarding: while the settings are still loading we show nothing, so the main
  // screen does not flash before it
  let loadedSettings: AppSettings | null = $state(null);
  let showOnboarding = $state(false);
  let isWayland = $state(false);
  let keybinds: Keybinds = $state({});
  // A new combination is being recorded in Settings — hotkeys are suspended.
  let keybindRecording = $state(false);

  // The theme: from the cache first (to avoid a flash), then the source of truth from the DB.
  applyCachedTheme();

  onMount(async () => {
    // Notes are needed globally for search (Ctrl+K), even if the section was never opened.
    noteStore.load();
    // Projects are needed by the task modal from any section (the Calendar, for one).
    projectStore.load();
    // Creation in the quick-capture window is picked up globally: the tasks section
    // may not be mounted (the Calendar or Dashboard is open) while the store is shared.
    const unlistenNote = listen("note-created", () => noteStore.load());
    const unlistenTask = listen("task-created", () => taskStore.load());
    // The quick window edits the pinned task.
    void listen("task-updated", () => taskStore.load());
    // A button on a reminder's notification changes the note as well.
    void listen("note-updated", () => noteStore.load());
    void unlistenNote;
    void unlistenTask;
    // Settings.svelte lives in the same webview, so this is an ordinary window event
    // with no Tauri IPC — a rebound hotkey then works at once, without a reload.
    const onKeybindsSaved = (e: Event) => {
      keybinds = parseKeybinds((e as CustomEvent<string>).detail ?? "");
    };
    window.addEventListener("keybinds-saved", onKeybindsSaved);
    // The sidebar shows the AI mode and cycleTheme writes this object back whole:
    // a stale copy would undo whatever was just changed in Settings.
    window.addEventListener("settings-saved", (e) => {
      loadedSettings = (e as CustomEvent<AppSettings>).detail;
    });
    // While a combination is being recorded in Settings the app must not execute it
    // as a hotkey. Otherwise recording Ctrl+K would open the command palette over the
    // recording field and steal focus — a combination clashing with an existing hotkey
    // could not even be entered to see the conflict message.
    const onRecording = (e: Event) => {
      keybindRecording = (e as CustomEvent<boolean>).detail === true;
    };
    window.addEventListener("keybind-recording", onRecording);
    try {
      isWayland = await api.isWayland();
      loadedSettings = await api.getSettings();
      showOnboarding = !loadedSettings.onboarding_complete;
      applyTheme(loadedSettings.theme_mode, loadedSettings);
      // The language before the interface renders: an empty setting means the user
      // never chose one, in which case we take the system locale.
      i18n.init(loadedSettings.language);
      keybinds = parseKeybinds(loadedSettings.keybinds);
    } catch {
      loadedSettings = null;
      showOnboarding = false;
    }
    void pollUnreadNotifications();
    setInterval(pollUnreadNotifications, 30_000);
  });

  async function pollUnreadNotifications() {
    unreadNotifications = await api.getUnreadNotificationCount().catch(() => 0);
  }

  // The labels are translated at render time (`{t(item.label)}` below) rather than
  // here: this is data, not markup. /* i18n-ok */
  const NAV: { view: View; label: string; icon: string; actionId: string }[] = [
    { view: "today",     label: "Сегодня",   actionId: "view_today",     icon: "M12 17a5 5 0 1 0 0-10 5 5 0 0 0 0 10Z M12 1v2 M12 21v2 M4.22 4.22l1.42 1.42 M18.36 18.36l1.42 1.42 M1 12h2 M21 12h2 M4.22 19.78l1.42-1.42 M18.36 5.64l1.42-1.42" },
    { view: "tasks",     label: "Задачи",    actionId: "view_tasks",     icon: "M3 5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z M9 12l2 2 4-4" },
    { view: "notes",     label: "Заметки",   actionId: "view_notes",     icon: "M14 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9Z M14 3v6h6 M8 14h8 M8 17h5" },
    { view: "graph",     label: "Граф",      actionId: "view_graph",     icon: "M6 6a2 2 0 1 0 0-4 2 2 0 0 0 0 4Z M18 8a2 2 0 1 0 0-4 2 2 0 0 0 0 4Z M6 20a2 2 0 1 0 0-4 2 2 0 0 0 0 4Z M17 18a2 2 0 1 0 0-4 2 2 0 0 0 0 4Z M7.5 5.5l6 1 M7 7l8.5 9 M6 16l9.5-9.7" },
    { view: "dashboard", label: "Дашборд",   actionId: "view_dashboard", icon: "M6 20v-4 M12 20V10 M18 20V4" },
    { view: "calendar",  label: "Календарь", actionId: "view_calendar", icon: "M5 5h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2Z M16 3v4 M8 3v4 M3 11h18" },
    { view: "settings",  label: "Настройки", actionId: "view_settings", icon: "M21 5h-7 M10 5H3 M21 12h-9 M8 12H3 M21 19h-5 M12 19H3 M14 3v4 M8 10v4 M16 17v4" },
  ];

  // Where the AI answers from, always in sight. Kept in step with Settings through
  // a window event, the same way the hotkeys are. With the automatic fallback on,
  // a "local" setup may still reach a cloud provider, and the label must admit it.
  const aiMode = $derived.by(() => {
    const s = loadedSettings;
    if (!s || s.ai_provider === "none") return { icon: "lock", label: t("ИИ выключен") };
    if (s.ai_provider !== "local") return { icon: "cloud", label: t("ИИ в облаке") };
    if (s.ai_fallback) return { icon: "cloud", label: t("ИИ локально или в облаке") };
    return { icon: "lock", label: t("ИИ локально") };
  });

  // Command palette: "Switch theme" cycles light -> dark -> system, applying it at
  // once and saving (the same save logic as Settings.svelte::save()).
  async function cycleTheme() {
    if (!loadedSettings) return;
    const order: AppSettings["theme_mode"][] = ["light", "dark", "system"];
    const next = order[(order.indexOf(loadedSettings.theme_mode) + 1) % order.length];
    const before = loadedSettings.theme_mode;
    const show = (mode: AppSettings["theme_mode"]) => {
      if (!loadedSettings) return;
      loadedSettings.theme_mode = mode;
      applyTheme(mode, loadedSettings);
      // Settings may be open with a copy of its own.
      window.dispatchEvent(new CustomEvent("theme-mode", { detail: mode }));
    };
    show(next);
    const settings = $state.snapshot(loadedSettings);
    if (!(await taskStore.guarded(async () => { await api.saveSettings(settings); }))) show(before);
  }

  let lastActivityPing = 0;
  // label and hint are translated in SearchOverlay (`{t(cmd.label)}`); keywords is a
  // search string and is deliberately bilingual. /* i18n-ok */
  const paletteCommands: PaletteCommand[] = $derived([
    { label: "Новая задача", icon: "plus", keywords: "новая задача создать create new task", run: () => { activeView = "tasks"; taskStore.requestCreate(); } },
    { label: "Новая заметка", icon: "plus", keywords: "новая заметка создать create new note", run: () => { activeView = "notes"; noteStore.requestCreate(); } },
    { label: "Заметка дня", icon: "note", combo: shown("daily_note"), keywords: "заметка дня daily note today", run: () => { activeView = "notes"; noteStore.requestDaily(); } },
    { label: "Спланировать день", icon: "zap", hint: "Календарь на неделю и план от ИИ", keywords: "спланировать день план calendar plan day", run: () => { activeView = "calendar"; taskStore.requestPlanDay(); } },
    { label: "Сменить тему", icon: "sun", hint: "Светлая, тёмная, системная", keywords: "сменить тема theme dark light", run: cycleTheme },
    ...NAV.map(item => ({
      label: item.label,
      path: item.icon,
      combo: shown(item.actionId),
      keywords: `перейти go to ${item.label.toLowerCase()} ${item.view}`,
      group: "nav" as const,
      run: () => { activeView = item.view; },
    })),
  ]);

  function shown(actionId: string): string {
    return formatCombo(comboFor(keybinds, actionId)).replaceAll("+", " ");
  }

  function pingActivity() {
    const now = Date.now();
    if (now - lastActivityPing < 10_000) return;
    lastActivityPing = now;
    api.recordInput().catch(() => {});
  }
</script>

<svelte:window
  onmousemove={pingActivity}
  onkeydown={(e) => {
    pingActivity();
    if (keybindRecording) return;
    if (!e.ctrlKey) return;
    // The duplicate global combinations were removed from here. This used to hold
    // hardcoded Ctrl+Shift+N/M/B — a second copy of values that are now rebindable in
    // Settings (and Ctrl+Shift+J never made it here at all, exactly the kind of
    // mistake a copy invites). Global hotkeys are registered by the OS (see
    // register_global_hotkeys in lib.rs); inside the window they fire through that
    // same system mechanism.
    if (comboMatches(comboFor(keybinds, "palette"), e)) {
      e.preventDefault();
      showSearch = true;
    } else if (comboMatches(comboFor(keybinds, "daily_note"), e)) {
      e.preventDefault();
      activeView = "notes";
      noteStore.requestDaily();
    } else {
      const viewActions: [string, View][] = [
        ["view_today", "today"], ["view_tasks", "tasks"], ["view_notes", "notes"], ["view_dashboard", "dashboard"],
        ["view_calendar", "calendar"], ["view_settings", "settings"], ["view_graph", "graph"],
      ];
      for (const [actionId, view] of viewActions) {
        if (comboMatches(comboFor(keybinds, actionId), e)) {
          e.preventDefault();
          activeView = view;
          break;
        }
      }
    }
  }}
/>

{#if showSearch}
  <SearchOverlay
    commands={paletteCommands}
    onClose={() => showSearch = false}
    onSelectTask={(id) => { activeView = "tasks"; taskStore.requestFocus(id); showSearch = false; }}
    onSelectNote={(id) => { activeView = "notes"; noteStore.requestFocus(id); showSearch = false; }}
  />
{/if}

<!-- Outside the {#if}: with no decorations there is nothing to close the window
     with and nothing to drag it by, and the onboarding is as much a fullscreen
     view as any other. -->
<WindowControls />

{#if showOnboarding && loadedSettings}
  <Onboarding
    settings={loadedSettings}
    {isWayland}
    onDone={() => showOnboarding = false}
  />
{:else}
<div class="shell">
  <aside class="sidebar">
    <div class="brand">KRIPTAG</div>

    <button class="nav-item search-item" onclick={() => showSearch = true} title="{t('Поиск')} (Ctrl+K)">
      <svg viewBox="0 0 24 24" width="16" height="16" fill="none"
        stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">
        <path d="M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16Z M21 21l-4.35-4.35" />
      </svg>
      <span>{t("Поиск")}</span>
      <kbd>Ctrl K</kbd>
    </button>

    <nav class="nav">
      {#each NAV as item (item.view)}
        <button
          class="nav-item"
          class:active={activeView === item.view}
          onclick={() => activeView = item.view}
          title="{t(item.label)} ({formatCombo(comboFor(keybinds, item.actionId))})"
        >
          <svg viewBox="0 0 24 24" width="16" height="16" fill="none"
            stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">
            <path d={item.icon} />
          </svg>
          <span>{t(item.label)}</span>
        </button>
      {/each}
    </nav>

    <div class="side-foot">
    <PomodoroWidget />
    <TrackingWidget />

    <button class="nav-item bell-item" onclick={() => showNotifications = true} title={t("Уведомления")}>
      <Icon name="bell" size={16} />
      <span>{t("Уведомления")}</span>
      {#if unreadNotifications > 0}
        <span class="unread-badge">{unreadNotifications > 99 ? "99+" : unreadNotifications}</span>
      {/if}
    </button>

    <div class="ai-mode"><Icon name={aiMode.icon} size={16} /> <span>{aiMode.label}</span></div>
    </div>
  </aside>

  {#if showNotifications}
    <NotificationPanel
      onClose={() => { showNotifications = false; pollUnreadNotifications(); }}
      onOpenNote={(id) => { activeView = "notes"; noteStore.requestFocus(id); showNotifications = false; pollUnreadNotifications(); }}
    />
  {/if}

  <main class="content" class:flush={activeView === "notes"}>
    {#if taskStore.error}
      <div class="banner">
        <span>{tErr(taskStore.error)}</span>
        <button class="btn-icon" title={t("Закрыть")} aria-label={t("Закрыть")} onclick={() => taskStore.clearError()}><Icon name="x" /></button>
      </div>
    {/if}

    {#if noteStore.error}
      <div class="banner">
        <span>{tErr(noteStore.error)}</span>
        <button class="btn-icon" title={t("Закрыть")} aria-label={t("Закрыть")} onclick={() => noteStore.clearError()}><Icon name="x" /></button>
      </div>
    {/if}

    <!-- The quick slot is driven from Tasks, from Notes and from a global hotkey,
         so its failure belongs in the global banner rather than on one screen. -->
    {#if pinnedStore.error}
      <div class="banner pinned-error">
        <span>{tErr(pinnedStore.error)}</span>
        <button class="btn-icon" title={t("Закрыть")} aria-label={t("Закрыть")} onclick={() => pinnedStore.clearError()}><Icon name="x" /></button>
      </div>
    {/if}

    {#if activeView === "today"}
      <Today />
    {:else if activeView === "tasks"}
      <Tasks />
    {:else if activeView === "notes"}
      <Notes />
    {:else if activeView === "graph"}
      <NotesGraph onOpenNote={(id) => { activeView = "notes"; noteStore.requestFocus(id); }} />
    {:else if activeView === "settings"}
      <Settings />
    {:else if activeView === "dashboard"}
      <Dashboard />
    {:else if activeView === "calendar"}
      <Calendar />
    {/if}
  </main>
</div>
{/if}

<style>
  .shell {
    display: flex;
    height: 100vh;
  }

  .sidebar {
    /* WindowControls.svelte starts its drag strip at this width. */
    width: 208px;
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 14px 12px;
    background: var(--bg-secondary);
    border-right: 1px solid var(--border);
    overflow-y: auto;
  }

  /* The wordmark. Written out in capitals in the markup rather than set with
     text-transform: the bundled face carries only the seven letters of KRIPTAG,
     so a lowercase source string would have no glyphs to render.

     Space Grotesk is already wide and squared off, so the tracking is small —
     the .08em that a system font needs to read as a wordmark would pull these
     letters apart. */
  .brand {
    font-family: "Kriptag Wordmark", system-ui, sans-serif;
    font-size: 15px;
    font-weight: 700;
    padding: 0 10px;
    letter-spacing: .04em;
  }

  .nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
    flex: 1 0 auto;
  }

  .side-foot {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-top: 12px;
    border-top: 1px solid var(--border);
  }

  .nav-item, .ai-mode {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    height: 32px;
    flex-shrink: 0;
    padding: 0 10px;
    color: var(--text-secondary);
    font-size: 13px;
    text-align: left;
  }

  .nav-item {
    border: none;
    border-radius: var(--radius);
    background: transparent;
  }

  .nav-item:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  /* One surface step. No marker and no second colour: seven rows need a "you are
     here", not a signal. */
  .nav-item.active {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .search-item { border: 1px solid var(--border); }
  .search-item kbd { margin-left: auto; }

  .unread-badge {
    margin-left: auto;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-primary);
  }

  .content {
    flex: 1;
    overflow-y: auto;
    padding: 16px 20px;
    /* Content starts below the window buttons, which float over the top-right
       corner (WindowControls is position:fixed and transparent).
       One rule here rather than a workaround in every view: the strip belongs to
       the titlebar, so nothing has to dodge it.

       32px is the titlebar's height, but the buttons inside it are 24px and
       vertically centred, so they end at y=28 and the last 4px are empty. The
       content starts right below the bar. */
    padding-top: 32px;
  }

  /* Notes runs edge to edge: its list and its editor are two full-height panes
     with a rule between them, and each keeps clear of the titlebar itself. */
  .content.flush { padding: 0; }
  .content.flush .banner { margin: 32px 20px 0; }

  .banner .btn-icon { color: inherit; }

  .banner {
    background: color-mix(in srgb, var(--danger) 12%, var(--bg-primary));
    color: var(--danger);
    padding: 8px 12px;
    border-radius: var(--radius);
    margin-bottom: 10px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
  }
</style>
