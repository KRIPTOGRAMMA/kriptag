<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { backdropClose } from "../lib/backdrop";
  import { listen } from "@tauri-apps/api/event";
  import { taskStore } from "../lib/stores/tasks.svelte";
  import { projectStore } from "../lib/stores/projects.svelte";
  import { categoryStore } from "../lib/stores/categories.svelte";
  import { statusStore } from "../lib/stores/statuses.svelte";
  import { smartListStore } from "../lib/stores/smartLists.svelte";
  import { pinnedStore } from "../lib/stores/pinned.svelte";
  import { api } from "../lib/api/tauri";
  import { parseComposer, parseTaskText, matchCategoryQuery, SUBTASK_PREFIX } from "../lib/composer";
  import { t, tErr, i18n } from "../lib/i18n.svelte";
  import TaskModal from "../lib/components/TaskModal.svelte";
  import ChecklistEditor from "../lib/components/ChecklistEditor.svelte";
  import { parseChecklist, formatChecklist } from "../lib/checklistText";
  import TaskHistoryDetail from "../lib/components/TaskHistoryDetail.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import PriorityBars from "../lib/components/PriorityBars.svelte";
  import Select from "../lib/components/Select.svelte";
  import ContextMenu from "../lib/components/ContextMenu.svelte";
  import type { Task, Subtask, Category, CreateTaskPayload, UpdateTaskPayload, Project, GoalSnapshot, ActiveSession, SmartListFilter } from "../lib/types";
  import { hhmm, localeTag } from "../lib/datetime";
  import { isControl, isTypingTarget, actionForKey, nextIndex, reconcileIndex } from "../lib/listnav";
  import { describeError, runEach } from "../lib/guard";
  import { unblockCounts } from "../lib/blockers";
  import { deadlineInfo, groupByDay } from "../lib/taskDates";
  import { loadUiState, saveUiState, restoreOneOf, restoreValid, restoreNumber, restoreNumberMap } from "../lib/uistate";

  type AiResult = { task_id: string; type: string; result?: string; error?: string };

  let showGoalHistory = $state<Record<string, GoalSnapshot[]>>({});
  let goalHistoryLoading = $state<Record<string, boolean>>({});

  // List/History/Trash is a single mutually exclusive switch. These used to be two
  // independent toggles, so both could be open at once as two nearly
  // indistinguishable blocks under the shared list.
  let listSubView = $state<"active" | "history" | "trash">("active");
  let showCreateModal = $state(false);
  let editingTask: Task | null = $state(null);

  /* How long a single click waits to see whether it is really the first half of a
     double click. The platform's own threshold is not exposed to the web, and this
     matches what other toolkits use; shorter and a slow double click opens the
     editor first, longer and renaming feels laggy. */
  const DBLCLICK_MS = 250;
  let historyDetailTask: Task | null = $state(null);

  // List/Board is a switch in the page head. This used to be a separate
  // Kanban.svelte page and was merged here so the project filter, smart lists and
  // multi-select are shared by both view modes.
  // List/Board survives a restart (v0.9.79); the History/Trash sub-view above does
  // not, on purpose — opening straight into the Trash is disorienting.
  let viewMode = $state<"list" | "board">(restoreOneOf(loadUiState().taskViewMode, ["list", "board"] as const, "list"));

  // Board column widths, dragged by the divider to the column's right (v0.10.06).
  // The bounds are the column's own limits, not taste: below MIN a card's chips
  // wrap onto their own lines and the card stops being scannable, and past MAX a
  // single column crowds the others off a 1600px board.
  //
  // Stored per status id, not as one shared number: the columns are independent,
  // and a status can be added or deleted between launches. A column with no entry
  // simply gets COL_DEFAULT, so a new status needs no migration.
  const COL_MIN = 180, COL_MAX = 520, COL_DEFAULT = 260;
  let colWidths = $state<Record<string, number>>(
    restoreNumberMap(loadUiState().boardColWidths, COL_MIN, COL_MAX),
  );
  let resizing = $state(false);

  // The columns on screen, in order. Derived once rather than filtered at each
  // use: the handles index into this list to find the column they resize, so a
  // second copy filtered differently would move the wrong column.
  const boardColumns = $derived(statusStore.statuses.filter(st => st.id !== "Archived"));

  const widthOf = (statusId: string) => colWidths[statusId] ?? COL_DEFAULT;

  function setColWidth(statusId: string, px: number) {
    colWidths = { ...colWidths, [statusId]: Math.min(COL_MAX, Math.max(COL_MIN, px)) };
  }

  function startColResize(e: PointerEvent, statusId: string) {
    e.preventDefault();
    resizing = true;
    const startX = e.clientX;
    const startW = widthOf(statusId);
    const el = e.currentTarget as HTMLElement;
    // Pointer capture, so the drag survives the cursor leaving the handle —
    // without it a quick pull drops the grab as soon as it outruns the divider.
    el.setPointerCapture(e.pointerId);

    const move = (ev: PointerEvent) => setColWidth(statusId, startW + (ev.clientX - startX));
    const up = () => {
      resizing = false;
      el.releasePointerCapture(e.pointerId);
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      saveUiState({ boardColWidths: colWidths });
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
  }
  $effect(() => { saveUiState({ taskViewMode: viewMode }); });

  // The board only has active tasks. History and the Trash are lists, so they show
  // as lists even while the board is the chosen mode — opening History from the
  // board used to do nothing visible at all.
  const showBoard = $derived(viewMode === "board" && listSubView === "active");

  function setMode(mode: "list" | "board") {
    viewMode = mode;
    if (mode === "board") listSubView = "active";
  }

  // Projects: the list filter ("all" | "none" | id) and the management modal
  let projectFilter = $state<string>("all");

  // Categories: "all" or a category id (v0.9.99). A row of coloured chips rather
  // than a <select> like the project filter — the category's own colour is the
  // thing being picked, and a native option cannot carry it.
  let categoryFilter = $state<string>("all");
  let showProjects = $state(false);
  let newProjectName = $state("");

  // Smart lists: the modal for creating one of your own
  let showSmartListModal = $state(false);
  let newSmartListName = $state("");
  let newSmartListCategory = $state("");
  let newSmartListPriority = $state("");
  let newSmartListTag = $state("");
  let newSmartListHasDeadline = $state<"" | "yes" | "no">("");

  function resetSmartListForm() {
    newSmartListName = "";
    newSmartListCategory = "";
    newSmartListPriority = "";
    newSmartListTag = "";
    newSmartListHasDeadline = "";
  }

  async function createSmartList() {
    const filter: SmartListFilter = {
      category: newSmartListCategory || null,
      priority: newSmartListPriority || null,
      tag: newSmartListTag.trim() || null,
      has_deadline: newSmartListHasDeadline === "" ? null : newSmartListHasDeadline === "yes",
    };
    await smartListStore.create(newSmartListName, filter);
    if (!smartListStore.error) {
      showSmartListModal = false;
      resetSmartListForm();
    }
  }

  async function removeSmartList(id: string) {
    if (activeSmartListId === id) activeSmartListId = null;
    await smartListStore.remove(id);
  }

  onMount(() => {
    // The saved filters are restored after these two have loaded, not on a guess
    // about the stores being non-empty: a user with no projects and no custom smart
    // lists would otherwise never reach the restore at all.
    Promise.all([projectStore.load(), smartListStore.load()]).then(restoreSavedFilters);
    categoryStore.load();
    statusStore.load();
    pinnedStore.load();
    // Capability detection: with AI turned off the "What now?" button is simply hidden
    api.getSettings().then(s => {
      aiEnabled = s.ai_provider !== "none";
      autoExpandSubs = s.show_subtasks_expanded;
    }).catch(() => {});
  });

  let aiEnabled = $state(false);
  // Tasks with subtasks are expanded by default (the "Appearance" setting)
  let autoExpandSubs = $state(true);

  // Smart lists: the built-in ones ("Overdue"/"This week") depend on the current
  // date, so they live entirely on the frontend and are not stored in the DB;
  // user-defined ones come from smartListStore, with a predicate over category,
  // priority, tag and whether a deadline is set.
  type BuiltinSmartList = { id: string; name: string; test: (t: Task) => boolean };
  const BUILTIN_SMART_LISTS: BuiltinSmartList[] = $derived([
    {
      id: "__overdue",
      name: t("Просроченные"),
      test: (t) => !!t.deadline && new Date(t.deadline).getTime() < Date.now(),
    },
    {
      id: "__this_week",
      name: t("На этой неделе"),
      test: (t) => {
        if (!t.deadline) return false;
        const d = new Date(t.deadline).getTime();
        const now = Date.now();
        return d >= now && d <= now + 7 * 864e5;
      },
    },
    {
      // No date involved, unlike the two above, but built-in for the same reason:
      // blocked_by is computed per request rather than stored, so a saved
      // SmartListFilter (category/priority/tag/deadline) cannot express it.
      id: "__blocked",
      name: t("Заблокированные"),
      test: (t) => t.blocked_by.length > 0,
    },
  ]);

  let activeSmartListId: string | null = $state(null);

  // The smart list and the project filter are restored only once their sources have
  // loaded: a list or project deleted between two launches must not survive as a
  // filter that matches nothing — the user cannot tell that from "no tasks here".
  // A single run (restoredFilters) rather than an $effect, or deleting the active
  // smart list during a session would immediately reset the filter under the user.
  // Called from onMount once the projects and smart lists have arrived: validating
  // a saved id against empty stores would discard it as "deleted".
  let restoredFilters = $state(false);
  function restoreSavedFilters() {
    const saved = loadUiState();
    const smartIds = [...BUILTIN_SMART_LISTS.map(l => l.id), ...smartListStore.lists.map(l => l.id)];
    activeSmartListId = restoreValid(saved.smartListId, (id) => smartIds.includes(id), null);
    projectFilter = restoreValid(
      saved.projectFilter,
      (id) => id === "all" || id === "none" || projectStore.projects.some(p => p.id === id),
      "all",
    );
    // A category can be deleted between two launches. restoreValid drops the
    // saved id silently in that case — restoring it blindly would open a list
    // filtered by something that no longer exists, which reads as "I have no
    // tasks" with no way to tell the difference.
    categoryFilter = restoreValid(
      saved.categoryFilter,
      (id) => id === "all" || categoryStore.categories.some(c => c.id === id),
      "all",
    );
    restoredFilters = true;
  }

  // Saving starts only after the restore, otherwise the initial defaults would
  // overwrite the very values still waiting to be read back.
  $effect(() => {
    if (!restoredFilters) return;
    saveUiState({ smartListId: activeSmartListId, projectFilter, categoryFilter });
  });

  // "Unblocks N" — the reverse of blocked_by (v0.9.78). Counted over activeTasks
  // rather than over the visible list on purpose: filtering by project or by a
  // smart list must not shrink the number. The badge answers "how many tasks does
  // finishing this free up", and that is a property of the task, not of the
  // current filter — a count that changed with the filter would be misleading.
  const unblocks = $derived(unblockCounts(taskStore.activeTasks));

  function matchesSmartFilter(t: Task, f: SmartListFilter): boolean {
    if (f.category && t.category !== f.category) return false;
    if (f.priority && t.priority !== f.priority) return false;
    if (f.tag && !t.tags.includes(f.tag)) return false;
    if (f.has_deadline === true && !t.deadline) return false;
    if (f.has_deadline === false && t.deadline) return false;
    return true;
  }

  const activeSmartListTest = $derived.by((): ((t: Task) => boolean) | null => {
    if (!activeSmartListId) return null;
    const builtin = BUILTIN_SMART_LISTS.find(l => l.id === activeSmartListId);
    if (builtin) return builtin.test;
    const custom = smartListStore.lists.find(l => l.id === activeSmartListId);
    if (custom) return (t: Task) => matchesSmartFilter(t, custom.filter);
    return null;
  });

  const filteredActive = $derived(
    taskStore.activeTasks
      .filter(t =>
        projectFilter === "all" ? true :
        projectFilter === "none" ? !t.project_id :
        t.project_id === projectFilter
      )
      .filter(t => categoryFilter === "all" ? true : t.category === categoryFilter)
      .filter(t => activeSmartListTest ? activeSmartListTest(t) : true)
  );

  // The board uses the same project, category and smart-list filters as the list, but over
  // taskStore.tasks rather than activeTasks: completed tasks (hidden=true, the same
  // flag that moves them into History in list mode) must stay visible in their own
  // column rather than vanishing from the whole board.
  const boardTasks = $derived(
    taskStore.tasks
      .filter(t => t.status !== "Archived")
      .filter(t =>
        projectFilter === "all" ? true :
        projectFilter === "none" ? !t.project_id :
        t.project_id === projectFilter
      )
      .filter(t => categoryFilter === "all" ? true : t.category === categoryFilter)
      .filter(t => activeSmartListTest ? activeSmartListTest(t) : true)
  );

  // The multi-selection does not survive a change of the visible list (filter,
  // search, switching smart lists), otherwise a bulk action could quietly affect
  // rows that are no longer on screen.
  $effect(() => {
    const visible = new Set(filteredActive.map(t => t.id));
    if ([...selectedIds].some(id => !visible.has(id))) {
      selectedIds = new Set([...selectedIds].filter(id => visible.has(id)));
    }
  });

  // Grouping by "all projects": one section per project (in the projects' own
  // order) plus "No project".
  const grouped = $derived.by(() => {
    if (projectFilter !== "all" || projectStore.projects.length === 0) return null;
    const groups: { id: string; name: string; done: number; total: number; tasks: Task[]; project: Project | null }[] = [];
    for (const p of projectStore.projects) {
      const tasks = filteredActive.filter(t => t.project_id === p.id);
      if (tasks.length > 0) {
        groups.push({ id: p.id, name: p.name, done: p.task_done, total: p.task_total, tasks, project: p });
      }
    }
    const orphan = filteredActive.filter(t => !t.project_id || !projectStore.projects.some(p => p.id === t.project_id));
    if (orphan.length > 0 && groups.length > 0) {
      groups.push({ id: "", name: t("Без проекта"), done: 0, total: 0, tasks: orphan, project: null });
    }
    return groups.length > 0 ? groups : null;
  });

  // A project's goal: the progress text "done/target tasks · done/target min" and its status
  function goalText(p: Project): string | null {
    if (p.goal_tasks == null && p.goal_mins == null) return null;
    const parts: string[] = [];
    if (p.goal_tasks != null) parts.push(t("{done}/{total} задач", { done: p.goal_done_tasks, total: p.goal_tasks }));
    if (p.goal_mins != null) parts.push(t("{done}/{total} мин", { done: p.goal_done_mins, total: p.goal_mins }));
    return parts.join(" · ");
  }

  function goalMet(p: Project): boolean {
    return (p.goal_tasks == null || p.goal_done_tasks >= p.goal_tasks)
        && (p.goal_mins == null || p.goal_done_mins >= p.goal_mins);
  }

  // The bars of the Projects dialog: one per goal, or the project's own tasks while
  // it has none.
  function projectBars(p: Project): { label: string; share: number; met: boolean }[] {
    const bar = (done: number, total: number, label: string) =>
      ({ label, share: Math.min(1, done / total), met: done >= total });
    const out = [];
    if (p.goal_tasks) out.push(bar(p.goal_done_tasks, p.goal_tasks, t("{done}/{total} задач", { done: p.goal_done_tasks, total: p.goal_tasks })));
    if (p.goal_mins) out.push(bar(p.goal_done_mins, p.goal_mins, t("{done}/{total} мин", { done: p.goal_done_mins, total: p.goal_mins })));
    if (out.length === 0 && p.task_total > 0) {
      out.push({ ...bar(p.task_done, p.task_total, t("{done}/{total} задач", { done: p.task_done, total: p.task_total })), met: false });
    }
    return out;
  }

  async function toggleGoalHistory(projectId: string) {
    if (showGoalHistory[projectId]) {
      const next = { ...showGoalHistory };
      delete next[projectId];
      showGoalHistory = next;
      return;
    }
    goalHistoryLoading = { ...goalHistoryLoading, [projectId]: true };
    try {
      const snapshots = await api.getGoalHistory(projectId);
      showGoalHistory = { ...showGoalHistory, [projectId]: snapshots };
    } finally {
      goalHistoryLoading = { ...goalHistoryLoading, [projectId]: false };
    }
  }

  async function addProject() {
    const name = newProjectName.trim();
    if (!name) return;
    await projectStore.create(name);
    newProjectName = "";
  }

  // The day's schedule: today's time blocks (assigned in Calendar -> Week)
  const todayBlocks = $derived.by(() => {
    const today = new Date().toDateString();
    return taskStore.activeTasks
      .filter(t => t.scheduled_at && new Date(t.scheduled_at).toDateString() === today)
      .sort((a, b) => a.scheduled_at!.localeCompare(b.scheduled_at!));
  });

  function blockTime(t: Task): string {
    const start = new Date(t.scheduled_at!);
    const end = new Date(start.getTime() + (t.scheduled_mins ?? 60) * 60_000);
    return `${hhmm(start)}–${hhmm(end)}`;
  }

  let searchQuery = $state("");
  // Ids rather than the tasks found: the rows are edited right in the results.
  let searchIds = $state<string[]>([]);
  let searchSeq = 0;
  const searchResults = $derived(
    searchIds.map(id => taskStore.tasks.find(t => t.id === id)).filter(t => t !== undefined && !t.hidden) as Task[],
  );
  let isSearching = $state(false);

  let aiLoadingId: string | null = $state(null);
  let aiError: string | null = $state(null);
  let subtasksPreview: { taskId: string; items: string[] } | null = $state(null);

  let trackingId: string | null = $state(null);

  onMount(() => {
    void readTracking();
  });

  // The backend also stops the timer itself, when the tracked task is completed or deleted.
  async function readTracking() {
    await api.getActiveSession().then(s => { trackingId = s?.task_id ?? null; }).catch(() => {});
  }

  async function completeRow(task: Task) {
    // Ticking the last box completes the task by itself. If that write is on its way, wait
    // for it: a repeat would otherwise be completed twice.
    await subsRuns[task.id];
    const fresh = taskStore.tasks.find(t => t.id === task.id);
    if (!fresh || fresh.hidden || fresh.deadline !== task.deadline) return;
    // An unsaved checklist edit is flushed BEFORE completing: the panel's cache is dropped
    // below, and the edit would go with it. It must not complete the task on its own.
    if (!(await flushSubs(task, false))) return;
    if (!(await taskStore.complete(task.id))) return;
    // The panel's cache must go: it lives separately from the store, so after the
    // checklist is reset (a recurring task moving to its next run) the screen would
    // keep ticks that no longer exist in the DB.
    delete subsText[task.id];
    await readTracking();
    projectStore.load();
  }

  async function toggleTracking(taskId: string) {
    const ok = await taskStore.guarded(async () => {
      if (trackingId === taskId) await api.stopTaskTracking();
      else await api.startTaskTracking(taskId);
    });
    if (!ok) return;
    await readTracking();
    await taskStore.load();
  }

  // --- The board: one column per status from statusStore rather than a hardcoded
  // Todo/InProgress/Done, since the user can add their own. ---
  function boardTasksFor(statusId: string): Task[] {
    return boardTasks
      .filter(t => t.status === statusId)
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at));
  }

  // Drag and drop: card to column (not card to card, as in the manual list sorting
  // above) — one dropzone per column, with no manual ordering inside it (sorted by
  // updated_at).
  let boardDragTaskId: string | null = $state(null);
  let boardDropTargetStatus: string | null = $state(null);

  function cardDragStart(e: DragEvent, task: Task) {
    boardDragTaskId = task.id;
    e.dataTransfer?.setData("text/plain", task.id);
    if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
  }

  function columnDragOver(e: DragEvent, statusId: string) {
    if (!boardDragTaskId) return;
    e.preventDefault();
    boardDropTargetStatus = statusId;
  }

  async function columnDrop(e: DragEvent, statusId: string) {
    e.preventDefault();
    const taskId = boardDragTaskId ?? e.dataTransfer?.getData("text/plain");
    boardDragTaskId = null;
    boardDropTargetStatus = null;
    if (!taskId) return;
    const task = taskStore.tasks.find(t => t.id === taskId);
    if (!task || task.status === statusId) return;
    await moveToStatus(task, statusId);
  }

  // InProgress and Done are special cases with side effects (time tracking,
  // completion) — see api.completeTask/startTaskTracking; every other status,
  // including user-defined ones, is a plain update_task.
  async function moveToStatus(task: Task, statusId: string) {
    if (statusId === "Done") return completeRow(task);
    const ok = await taskStore.guarded(async () => {
      if (statusId === "InProgress") {
        await api.startTaskTracking(task.id);
      } else {
        await api.updateTask(task.id, { status: statusId });
        // Only once the move went through: a refused one must not stop the timer.
        if (trackingId === task.id) await api.stopTaskTracking();
      }
    });
    await readTracking();
    if (ok) await taskStore.load();
  }

  let boardCreateStatus = $state("Todo");

  function openBoardCreate(statusId: string) {
    boardCreateStatus = statusId;
    showCreateModal = true;
  }

  // "+ Column" right on the board: a quick way to add a status without going to
  // Settings (renaming and deletion stay there only, see "Task statuses" in
  // Settings.svelte).
  let showStatusQuickAdd = $state(false);
  let newBoardStatusName = $state("");

  async function addBoardStatus() {
    const name = newBoardStatusName.trim();
    if (!name) return;
    await statusStore.create(name, "#888888");
    newBoardStatusName = "";
    showStatusQuickAdd = false;
  }

  // Opening a task on an external signal (global search via Ctrl+K, the day popup
  // in the Dashboard or Calendar). A completed task (hidden) is history, so we open
  // the read-only TaskHistoryDetail rather than the editable TaskModal: otherwise
  // clicking a completed task in the day popup would open it as active for editing,
  // and a deadline or recurrence no longer means anything for something long done.
  //
  // The request may come before the list has loaded, or for a task the list does not
  // have yet, so it is dropped only when a fresh list has no such task either.
  let focusLoading = false;
  $effect(() => {
    const id = taskStore.focusTaskId;
    if (!id) return;
    const task = taskStore.tasks.find(t => t.id === id);
    if (task) {
      if (task.hidden) historyDetailTask = task;
      else editingTask = task;
      taskStore.clearFocus();
    } else if (!focusLoading) {
      focusLoading = true;
      untrack(() => void taskStore.load().then(() => {
        focusLoading = false;
        const wanted = taskStore.focusTaskId;
        if (wanted && !taskStore.tasks.some(t => t.id === wanted)) taskStore.clearFocus();
      }));
    }
  });

  async function handleCreate(data: CreateTaskPayload | UpdateTaskPayload) {
    const payload = data as CreateTaskPayload;
    const created = await taskStore.create(payload);
    // Creating straight into InProgress (via "+ column" on the board, for one): the
    // status is already set by the modal (initialStatus), but the actual tracking
    // timer is started by a separate call, as everywhere else in the app.
    if (created && payload.status === "InProgress") {
      try {
        await api.startTaskTracking(created.id);
        trackingId = created.id;
        await taskStore.load();
      } catch (e) {
        // The task exists by now: failing here would invite creating it once more.
        aiError = String(e);
      }
    }
    return created;
  }

  // --- The inline composer: the first line is the title, Enter inserts a line
  // break, Shift+Enter adds a subtask line (☐), Ctrl+Enter creates the task. ---
  let composerText = $state("");
  let composerEl: HTMLTextAreaElement | undefined = $state();
  let composerBusy = $state(false);
  const composerRows = $derived(Math.min(6, composerText.split("\n").length));

  // Natural language in the title: !priority / @category / #tag and relative
  // dates and times are parsed live from the first line as it is typed.
  const composerDraft = $derived(parseComposer(composerText));
  const composerMeta = $derived(parseTaskText(composerDraft.title));
  const composerCategoryId = $derived(
    composerMeta.categoryQuery ? matchCategoryQuery(categoryStore.categories, composerMeta.categoryQuery) : null
  );

  function composerInsertSubtaskLine() {
    const el = composerEl;
    if (!el) return;
    const start = el.selectionStart;
    const insert = "\n" + SUBTASK_PREFIX;
    composerText = composerText.slice(0, start) + insert + composerText.slice(el.selectionEnd);
    tick().then(() => {
      el.setSelectionRange(start + insert.length, start + insert.length);
    });
  }

  function composerKeydown(e: KeyboardEvent) {
    if (e.key !== "Enter") return;
    if (e.shiftKey) {
      e.preventDefault();
      composerInsertSubtaskLine();
    } else if (e.ctrlKey || e.metaKey) {
      e.preventDefault();
      submitComposer();
    }
    // a plain Enter is the default line break
  }

  async function submitComposer() {
    const draft = parseComposer(composerText);
    if (!draft.title || composerBusy) return;
    const meta = parseTaskText(draft.title);
    composerBusy = true;
    try {
      // The active project filter is a sensible default for a new task
      const projectId = projectFilter !== "all" && projectFilter !== "none" ? projectFilter : null;
      const categoryId = meta.categoryQuery ? matchCategoryQuery(categoryStore.categories, meta.categoryQuery) : null;
      await api.createTask({
        title: meta.title || draft.title,
        description: draft.description || null,
        status: "Todo",
        priority: meta.priority ?? "Medium",
        category: categoryId ?? "Other", // the fallback category always exists (Work can be deleted)
        deadline: meta.deadline ? meta.deadline.toISOString() : null,
        tags: meta.tags,
        recurrence: "None",
        project_id: projectId,
        subtasks: draft.subtasks.map((title) => ({ title, done: false })),
      });
      composerText = "";
      await taskStore.load();
    } catch (e) {
      aiError = typeof e === "string" ? e : t("Не удалось создать задачу");
    }
    composerBusy = false;
    composerEl?.focus();
  }

  async function handleEdit(data: CreateTaskPayload | UpdateTaskPayload) {
    if (!editingTask) return false;
    return taskStore.update(editingTask.id, data as UpdateTaskPayload);
  }

  async function handleSearch() {
    const seq = ++searchSeq;
    if (!searchQuery.trim()) { searchIds = []; isSearching = false; return; }
    isSearching = true;
    const found = await taskStore.search(searchQuery);
    if (seq !== searchSeq) return; // the query has changed since
    if (found.some(f => !taskStore.tasks.some(t => t.id === f.id))) await taskStore.load();
    if (seq !== searchSeq) return;
    searchIds = found.map(f => f.id);
    isSearching = false;
  }

  // The answer comes as an event; only a refusal to start is known here.
  async function askAi(id: string, ask: () => Promise<unknown>) {
    aiLoadingId = id;
    aiError = null;
    try {
      await ask();
    } catch (e) {
      aiLoadingId = null;
      aiError = describeError(e);
    }
  }

  const rewriteTask = (id: string, title: string) => askAi(id, () => api.aiRewrite(id, title));

  function generateSubtasks(id: string, title: string) {
    subtasksPreview = null;
    return askAi(id, () => api.aiSubtasks(id, title));
  }

  // Adds AI-suggested subtasks as checklist items. Each one leaves the preview as soon as
  // it is saved, so nothing is added twice — neither by "accept all" nor by a retry.
  let acceptingSubtasks = $state(false);

  async function acceptSubtasks(parentId: string, items: string[]) {
    if (acceptingSubtasks) return;
    acceptingSubtasks = true;
    try {
      const ok = await taskStore.guarded(async () => {
        for (const title of items) {
          await api.addSubtask(parentId, title);
          if (subtasksPreview?.taskId !== parentId) continue;
          const at = subtasksPreview.items.indexOf(title);
          const rest = subtasksPreview.items.filter((_, i) => i !== at);
          subtasksPreview = rest.length > 0 ? { taskId: parentId, items: rest } : null;
        }
      });
      const failure = ok ? null : taskStore.error;
      await taskStore.load();
      if (failure) await taskStore.guarded(() => Promise.reject(failure));
    } finally {
      acceptingSubtasks = false;
    }
  }

  async function toggleSubtask(id: string) {
    await api.toggleSubtask(id);
    await taskStore.load();
  }

  // --- The checklist in a row's panel. The `[x] ` markup is hidden behind a
  // checkbox inside the line, as in the modal and the quick slot — the requirement
  // was to change it the same way everywhere.
  //
  // Writing here is immediate (the panel is opened to tick something and close),
  // but writing to the DB on every keystroke is not an option, hence a typing pause
  // as in the slot. Each task gets its own pause: several rows can be expanded at once.
  const SUBS_DEBOUNCE_MS = 600;
  let subsText = $state<Record<string, string>>({});
  let subsTimers: Record<string, ReturnType<typeof setTimeout>> = {};
  let subsBusy = $state<Record<string, boolean>>({});
  // Text that could not be saved: kept until the next edit saves it.
  let subsFailed: Record<string, boolean> = {};
  // The write on its way, per task.
  let subsRuns: Record<string, Promise<boolean>> = {};

  // The panel's text is kept separately from the store: while the user types the
  // store is re-read (by a neighbouring task, for instance) and would clobber the
  // edit. It is initialized on expansion rather than in a $derived.
  function subsTextFor(task: Task): string {
    return subsText[task.id]
      ?? formatChecklist(task.subtasks.map(s => ({ title: s.title, done: s.done })));
  }

  function scheduleSubsFlush(task: Task) {
    clearTimeout(subsTimers[task.id]);
    subsTimers[task.id] = setTimeout(() => flushSubs(task), SUBS_DEBOUNCE_MS);
  }

  // A pending deferred write, i.e. the user has typed something not yet saved.
  // The entry is DELETED rather than only cleared: clearTimeout leaves the id in
  // place, so a plain truthiness check would report "pending" forever after the
  // first edit and freeze the cache permanently.
  function subsPending(id: string): boolean {
    return subsBusy[id] === true || subsFailed[id] === true || subsTimers[id] !== undefined;
  }

  // The same positional diff as in the modal and the slot: line i edits subtask i.
  // An error is shown as a banner and the text is left as is, so the edit does not
  // disappear silently.
  // Drops the panel's cached text for a task whose checklist the BACKEND changed
  // underneath it.
  //
  // Ticking the last subtask now completes the task on its own
  // (subtasks.rs::complete_if_all_subtasks_done), and for a recurring task that
  // clears every tick as the plan for the next run. The cache knew nothing about
  // it: the screen kept showing ticked boxes over an untitled DB, and the next
  // edit would have flushed those ticks straight back, undoing the reset.
  //
  // Compared against the store rather than cleared on completion, because the
  // reset happens inside the backend and the frontend never sees the moment.
  function dropStaleSubsCache() {
    for (const id of Object.keys(subsText)) {
      const task = taskStore.tasks.find(t => t.id === id);
      // The task is gone from the list (completed, deleted) — nothing to edit.
      if (!task) { delete subsText[id]; continue; }
      // A pending write is the user's own text; it must win until it lands.
      if (subsPending(id)) continue;
      const cached = parseChecklist(subsText[id]);
      const real = task.subtasks;
      const same =
        cached.length === real.length &&
        cached.every((c, i) => c.title === real[i].title && c.done === real[i].done);
      if (!same) delete subsText[id];
    }
  }

  // The list also changes from outside: the quick window edits the same checklist.
  $effect(() => {
    void taskStore.tasks;
    untrack(dropStaleSubsCache);
  });

  // False means the text is not saved. `complete` is whether ticking the last line may
  // complete the task.
  async function flushSubs(task: Task, complete = true): Promise<boolean> {
    clearTimeout(subsTimers[task.id]);
    delete subsTimers[task.id];
    // Typed while the previous write was on its way: it still has to be written.
    if (subsBusy[task.id]) { scheduleSubsFlush(task); return false; }
    if (subsText[task.id] === undefined) return true;
    const current = parseChecklist(subsText[task.id]);
    const orig = (taskStore.tasks.find(t => t.id === task.id) ?? task).subtasks;
    const same =
      current.length === orig.length &&
      current.every((c, i) => c.title === orig[i].title && c.done === orig[i].done);
    if (same) { delete subsFailed[task.id]; return true; }
    subsRuns[task.id] = writeSubs(task.id, current, complete);
    return subsRuns[task.id];
  }

  async function writeSubs(id: string, lines: ReturnType<typeof parseChecklist>, complete: boolean): Promise<boolean> {
    subsBusy[id] = true;
    try {
      const ok = await taskStore.guarded(async () => { await api.saveSubtasks(id, lines, complete); });
      subsFailed[id] = !ok;
      // Reloading would clear the error, and the text is still here to be saved.
      if (!ok) return false;
      await taskStore.load();
    } finally {
      subsBusy[id] = false;
    }
    // After the write lands: the backend may have completed the task on its own
    // (the last subtask was ticked), and for a recurring one that clears the
    // checklist. Runs outside the finally so the flag is already down.
    dropStaleSubsCache();
    return true;
  }

  let expanded = $state<Record<string, boolean>>({});

  // An explicit click overrides auto-expansion; without one, tasks with subtasks
  // are open when the show_subtasks_expanded setting is on.
  function isExpanded(task: Task): boolean {
    return expanded[task.id] ?? (autoExpandSubs && task.subtasks.length > 0);
  }

  // --- Manual sorting: dragging a row within its own list (group) ---
  let dragTaskId: string | null = $state(null);
  let dropTargetId: string | null = $state(null);

  // --- Multi-select: Ctrl/Shift+click on a row instead of opening the card. Ctrl
  // toggles one row, Shift selects a range from the last selected row within the
  // currently visible list (ignoring grouping — a flat order).
  let selectedIds = $state<Set<string>>(new Set());
  let lastSelectedId: string | null = $state(null);
  let bulkBusy = $state(false);
  let bulkProjectId = $state("");
  let bulkCategory = $state("");

  // The rows in the order they appear on screen. Grouping by project changes that
  // order relative to filteredActive, so a cursor walking the array rather than this
  // would appear to jump around the screen.
  const visibleTasks = $derived.by<Task[]>(() => {
    if (searchQuery.trim()) return searchResults;
    if (grouped) return grouped.flatMap(g => g.tasks);
    return filteredActive;
  });

  function visibleTaskIds(): string[] {
    if (grouped) return grouped.flatMap(g => g.tasks.map(t => t.id));
    return filteredActive.map(t => t.id);
  }

  function toggleSelect(task: Task, e: MouseEvent) {
    const ids = visibleTaskIds();
    if (e.shiftKey && lastSelectedId) {
      const from = ids.indexOf(lastSelectedId);
      const to = ids.indexOf(task.id);
      if (from >= 0 && to >= 0) {
        const [lo, hi] = from < to ? [from, to] : [to, from];
        const next = new Set(selectedIds);
        for (let i = lo; i <= hi; i++) next.add(ids[i]);
        selectedIds = next;
        return;
      }
    }
    const next = new Set(selectedIds);
    if (next.has(task.id)) next.delete(task.id); else next.add(task.id);
    selectedIds = next;
    lastSelectedId = task.id;
  }

  // --- Renaming a task in place ---
  //
  // A single click edits the title, a double click opens the modal. The title is
  // the field that gets corrected most often, and going through a modal for a
  // typo was the slow path.
  //
  // The two gestures share the first click, so opening the editor has to wait long
  // enough to find out whether a second one is coming — otherwise every double
  // click would flash an input on its way to the modal.
  let renamingId: string | null = $state(null);
  let renameText = $state("");
  let renameTimer: ReturnType<typeof setTimeout> | null = null;

  function cancelPendingRename() {
    if (renameTimer !== null) {
      clearTimeout(renameTimer);
      renameTimer = null;
    }
  }

  function startRename(task: Task) {
    cancelPendingRename();
    renamingId = task.id;
    renameText = task.title;
  }

  // Saving is deliberately forgiving: Enter and losing focus both commit, the way
  // the quick slot already behaves. An empty title is not a way to delete a task,
  // so it reverts instead of saving.
  async function commitRename() {
    const id = renamingId;
    if (!id) return;
    const task = taskStore.tasks.find(t => t.id === id);
    const next = renameText.trim();
    renamingId = null;
    if (!task || !next || next === task.title) return;
    await taskStore.update(id, { title: next });
  }

  function cancelRename() {
    renamingId = null;
  }

  function onRowClick(e: MouseEvent, task: Task) {
    if (e.ctrlKey || e.metaKey || e.shiftKey) {
      e.preventDefault();
      toggleSelect(task, e);
      return;
    }
    // Already editing this row: a click inside the input must not restart it.
    if (renamingId === task.id) return;
    // Held back until the double-click window passes; ondblclick clears it.
    cancelPendingRename();
    renameTimer = setTimeout(() => {
      renameTimer = null;
      startRename(task);
    }, DBLCLICK_MS);
  }

  function onRowDblClick(e: MouseEvent, task: Task) {
    if (e.ctrlKey || e.metaKey || e.shiftKey) return;
    // Beats the pending single-click editor to it.
    cancelPendingRename();
    renamingId = null;
    editingTask = task;
  }

  function clearSelection() {
    selectedIds = new Set();
    lastSelectedId = null;
  }

  // --- The row's context menu (v0.9.98) ---
  //
  // These six actions used to be .task-actions, revealed on hover. Hover-only made
  // them undiscoverable and unreachable from the keyboard, and on a long list the
  // icons flickered in and out under the moving pointer. A left click still opens
  // the modal — that gesture is older than this menu and stays where it was.
  let rowMenu = $state<{ x: number; y: number; task: Task } | null>(null);

  function openRowMenu(e: MouseEvent, task: Task) {
    e.preventDefault();
    rowMenu = { x: e.clientX, y: e.clientY, task };
  }

  // Two entries carry state rather than just an action, so their label is the
  // state: "Start tracking" against "Stop tracking". The wording is lifted from
  // the titles the icon buttons used, so nothing new needs translating.
  const rowMenuItems = $derived.by(() => {
    const task = rowMenu?.task;
    if (!task) return [];
    const tracking = trackingId === task.id;
    const pinned = pinnedStore.is("task", task.id);
    // The three AI entries share one in-flight flag, the same one the icon
    // buttons used to read.
    const busy = aiLoadingId === task.id;
    return [
      // The modal is a double click now that one click renames. A double click is
      // not a discoverable gesture, so the menu carries the same thing in words.
      { label: t("Открыть карточку"), onSelect: () => { editingTask = task; } },
      { label: t("Переименовать"), separated: true, onSelect: () => startRename(task) },
      { label: t("Переформулировать в SMART"), disabled: busy, onSelect: () => rewriteTask(task.id, task.title) },
      { label: t("Разбить на подзадачи"), disabled: busy, onSelect: () => generateSubtasks(task.id, task.title) },
      { label: t("Авто-категория"), disabled: busy, onSelect: () => classifyTask(task.id, task.title) },
      { label: tracking ? t("Остановить трекинг") : t("Начать трекинг"), separated: true, onSelect: () => toggleTracking(task.id) },
      { label: pinned ? t("Убрать из быстрого слота") : t("В быстрый слот (Ctrl+Shift+J)"), onSelect: () => pinnedStore.toggle("task", task.id) },
      { label: t("Удалить"), danger: true, separated: true, onSelect: () => taskStore.remove(task.id) },
    ];
  });

  // --- Keyboard navigation over the list (v0.9.77) ---
  //
  // Deliberately separate from selectedIds: the cursor is where the keyboard is
  // pointing, the selection is what a bulk action would affect. Merging them would
  // make every j/k silently rewrite the selection.
  let focusedIndex = $state(-1);
  let focusedId: string | null = $state(null);

  // Completing a task removes it from the list and every save re-sorts it, so the
  // cursor is anchored to the row's id and re-derived whenever the list changes.
  $effect(() => {
    const ids = visibleTasks.map(t => t.id);
    const next = reconcileIndex(focusedId, ids, focusedIndex);
    if (next !== focusedIndex) focusedIndex = next;
    focusedId = next >= 0 ? ids[next] : null;
  });

  let cursorFrom: Element | null = null;

  function moveFocus(delta: number) {
    cursorFrom = document.activeElement;
    const next = nextIndex(focusedIndex, delta, visibleTasks.length);
    focusedIndex = next;
    focusedId = next >= 0 ? visibleTasks[next].id : null;
    if (next >= 0) {
      const el = document.querySelector<HTMLElement>(`[data-task-index="${next}"]`);
      el?.scrollIntoView({ block: "nearest" });
    }
  }

  function closeDialog() {
    // A field reports its change on blur; removed while focused it would report nothing.
    (document.activeElement as HTMLElement | null)?.blur();
    showProjects = false;
    if (showSmartListModal) { showSmartListModal = false; resetSmartListForm(); }
  }

  // "New task" from the palette.
  $effect(() => {
    if (!taskStore.createRequested) return;
    taskStore.clearCreate();
    boardCreateStatus = "Todo";
    showCreateModal = true;
  });

  function onListKeydown(e: KeyboardEvent) {
    // An open dialog owns the keyboard: the list behind it must not move.
    if (showProjects || showSmartListModal) {
      if (e.key === "Escape" && !e.defaultPrevented) closeDialog();
      return;
    }
    if (showCreateModal || rowMenu) return;
    // Ctrl+Tab toggles List/Board. Handled before every guard below: those exist to
    // protect the list cursor, but this shortcut belongs to the screen and has to
    // work from the board too — which the cursor guards would otherwise block.
    // A modal still wins: Tab inside one is moving between its fields.
    if (e.ctrlKey && !e.altKey && e.code === "Tab" && !editingTask && !historyDetailTask) {
      e.preventDefault();
      setMode(showBoard ? "list" : "board");
      return;
    }

    // Only the active list has a cursor. In History and the Trash the actions would
    // mean something else (Delete there is "purge forever"), and the board is
    // two-dimensional — j/k cannot express a move across columns.
    if (viewMode !== "list" || listSubView !== "active") return;
    // A modal on top owns the keyboard; otherwise Escape would clear the cursor
    // behind a card the user is actually closing.
    if (editingTask || historyDetailTask) return;
    if (isTypingTarget(document.activeElement)) return;

    const action = actionForKey(e);
    if (!action) return;

    if (action === "down" || action === "up") {
      e.preventDefault();
      moveFocus(action === "down" ? 1 : -1);
      return;
    }
    if (action === "escape") {
      focusedIndex = -1;
      focusedId = null;
      return;
    }

    const task = focusedIndex >= 0 ? visibleTasks[focusedIndex] : null;
    if (!task) return;
    if (action !== "delete" && isControl(document.activeElement, cursorFrom)) return;
    e.preventDefault();
    if (action === "open") {
      // Enter renames, matching what one click now does with the mouse. The modal
      // is the double click, or "Редактировать" in the row's context menu.
      startRename(task);
    } else if (action === "complete") {
      // The blocked-task prohibition lives in the backend (v0.9.56) and the row's
      // checkmark is disabled — the keyboard must not become the one path that
      // bypasses both and produces an error instead of doing nothing.
      if (task.blocked_by.length === 0) completeRow(task);
    } else if (action === "delete") {
      taskStore.remove(task.id);
    }
  }

  // Tasks that failed stay selected, with the reason in the banner.
  async function bulk(op: (id: string) => Promise<unknown>) {
    bulkBusy = true;
    try {
      const { failed, error } = await runEach(selectedIds, op);
      await taskStore.load();
      if (error) await taskStore.guarded(() => Promise.reject(error));
      clearSelection();
      selectedIds = new Set(failed);
      await readTracking();
    } finally {
      bulkBusy = false;
    }
  }

  const bulkComplete = () => bulk(async (id) => {
    const task = taskStore.tasks.find(t => t.id === id);
    if (task && !(await flushSubs(task, false))) throw taskStore.error;
    await api.completeTask(id);
  });
  const bulkDelete = () => bulk(id => api.deleteTask(id));

  async function bulkMoveToProject() {
    if (!bulkProjectId) return;
    const project_id = bulkProjectId === "none" ? "" : bulkProjectId;
    await bulk(id => api.updateTask(id, { project_id }));
    bulkProjectId = "";
  }

  async function bulkSetCategory() {
    if (!bulkCategory) return;
    const category = bulkCategory as Category;
    await bulk(id => api.updateTask(id, { category }));
    bulkCategory = "";
  }

  function listForTask(task: Task): Task[] {
    if (grouped) {
      const g = grouped.find(g => g.tasks.some(t => t.id === task.id));
      return g ? g.tasks : [];
    }
    return filteredActive;
  }

  function rowDragStart(e: DragEvent, task: Task) {
    dragTaskId = task.id;
    e.dataTransfer?.setData("text/plain", task.id);
    if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
  }

  function rowDragOver(e: DragEvent, task: Task) {
    if (!dragTaskId || dragTaskId === task.id) return;
    e.preventDefault();
    dropTargetId = task.id;
  }

  async function rowDrop(e: DragEvent, target: Task) {
    e.preventDefault();
    const sourceId = dragTaskId ?? e.dataTransfer?.getData("text/plain");
    dragTaskId = null;
    dropTargetId = null;
    if (!sourceId || sourceId === target.id) return;
    const ids = listForTask(target).map(t => t.id);
    const from = ids.indexOf(sourceId);
    const to = ids.indexOf(target.id);
    if (from < 0 || to < 0) return; // dragging between groups is not sorting
    ids.splice(from, 1);
    ids.splice(to, 0, sourceId);
    await taskStore.reorder(ids);
  }
  const doneCount = (t: Task) => t.subtasks.filter((s) => s.done).length;

  const classifyTask = (id: string, title: string) => askAi(id, () => api.aiClassify(id, title));

  const PRIORITY_LABELS: Record<string, string> = $derived({
    Low: t("Низкий"), Medium: t("Средний"), High: t("Высокий"), Critical: t("Критический"),
  });

  function recurrenceLabel(r: unknown): string | null {
    if (!r || r === "None") return null;
    if (r === "Hourly") return t("Каждый час");
    if (r === "Daily")  return t("Каждый день");
    if (r === "Weekly") return t("Каждую неделю");
    if (typeof r === "object" && r !== null && "Custom" in r) {
      const [n, unit] = (r as any).Custom;
      const unitLabel =
        unit === "Minutes" ? t("мин.") :
        unit === "Hours"   ? t("ч.") :
        unit === "Days"    ? t("дн.") : t("нед.");
      return t("раз в {n} {unit}", { n, unit: unitLabel });
    }
    if (typeof r === "object" && r !== null && "Weekdays" in r) {
      const labels = [t("Пн"), t("Вт"), t("Ср"), t("Чт"), t("Пт"), t("Сб"), t("Вс")];
      const mask = (r as any).Weekdays as number;
      const days = labels.filter((_, i) => mask & (1 << i));
      return t("по {days}", { days: days.join(", ") });
    }
    return null;
  }

  const due = (iso: string) => deadlineInfo(iso, new Date(), i18n.lang);

  const historyGroups = $derived(
    groupByDay(taskStore.historyTasks, task => task.completed_at, new Date(), i18n.lang)
  );

  taskStore.load();

  onMount(() => {
    const unlistenAi = listen<AiResult>("ai-result", async ({ payload }) => {
      if (payload.error) {
        aiLoadingId = null;
        aiError = payload.error;
        return;
      }
      if (!payload.result) { aiLoadingId = null; return; }

      if (payload.type === "rewrite") {
        await taskStore.update(payload.task_id, { title: payload.result });
        aiLoadingId = null;
      } else if (payload.type === "subtasks") {
        const items = payload.result.split("|||").filter(Boolean);
        subtasksPreview = { taskId: payload.task_id, items };
        aiLoadingId = null;
      } else if (payload.type === "classify") {
        if (categoryStore.categories.some(c => c.id === payload.result)) {
          await taskStore.update(payload.task_id, { category: payload.result as Category });
        }
        aiLoadingId = null;
      }
    });

    const unlistenWhatNow = listen<{ result: string | null; error: string | null }>("ai-what-now", ({ payload }) => {
      whatNowPending = false;
      whatNow = payload.result;
      if (payload.error) aiError = payload.error;
    });

    return () => {
      unlistenAi.then(fn => fn());
      unlistenWhatNow.then(fn => fn());
    };
  });

  // "What should I do now": AI advice from the current context (blocks, deadlines, priorities)
  let whatNow: string | null = $state(null);
  let whatNowPending = $state(false);

  async function askWhatNow() {
    whatNowPending = true;
    whatNow = null;
    aiError = null;
    try {
      await api.aiWhatNow();
    } catch (e) {
      whatNowPending = false;
      aiError = String(e);
    }
  }
</script>

<svelte:window onkeydown={onListKeydown} />

<!-- One resize handle. Rendered between every pair of columns and once more
     after the last one, always driving the column named here. Its own element
     rather than a border on .column, because a 1px border is far too small a
     target to grab. -->
{#snippet colHandle(target: { id: string })}
  <!-- role=slider, not separator: this one is focusable and driven by the arrow
       keys, and a separator is non-interactive by definition — the a11y lint
       flags a tabindex on it for exactly that reason. A slider is what a
       draggable value with a min/max actually is. -->
  <div
    class="col-resize"
    role="slider"
    aria-label={t("Ширина колонки «{name}»", { name: statusStore.name(target.id) })}
    aria-orientation="vertical"
    aria-valuenow={widthOf(target.id)}
    aria-valuemin={COL_MIN}
    aria-valuemax={COL_MAX}
    tabindex="0"
    onpointerdown={(e) => startColResize(e, target.id)}
    onkeydown={(e) => {
      // Keyboard is not a nicety here: a pointer drag is the only other way to
      // reach this, and it is unusable without a mouse.
      const step = e.shiftKey ? 40 : 10;
      if (e.key === "ArrowLeft") { e.preventDefault(); setColWidth(target.id, widthOf(target.id) - step); saveUiState({ boardColWidths: colWidths }); }
      else if (e.key === "ArrowRight") { e.preventDefault(); setColWidth(target.id, widthOf(target.id) + step); saveUiState({ boardColWidths: colWidths }); }
    }}
  ></div>
{/snippet}

{#snippet dueLabel(iso: string | null)}
  {@const dl = iso ? due(iso) : null}
  <!-- Rendered even without a deadline: the empty cell keeps the category column
       on one line down the list. -->
  <span class="due" class:overdue={dl?.overdue} title={dl ? [dl.full, dl.hint].filter(Boolean).join(", ") : undefined}>{dl?.label ?? ""}</span>
{/snippet}

{#snippet taskRow(task: Task)}
  {@const busy = aiLoadingId === task.id}
  {@const blocked = task.blocked_by.length > 0}
  {@const blockerNames = task.blocked_by.map(b => b.title).join(", ")}
  <!-- The keyboard cursor is matched by id rather than by a positional index passed
       in: the snippet is rendered from three different branches (search, grouped,
       flat), and only the flat one has an index that matches the screen order. -->
  {@const kbIndex = visibleTasks.findIndex(v => v.id === task.id)}
  {@const unblocksCount = unblocks.get(task.id) ?? 0}
  <li
    class="task-row"
    class:dragging={dragTaskId === task.id}
    class:drop-target={dropTargetId === task.id}
    class:selected={selectedIds.has(task.id)}
    class:kb-focused={kbIndex >= 0 && kbIndex === focusedIndex}
    data-task-index={kbIndex}
    class:blocked
    draggable={!searchQuery.trim() && !task.hidden}
    ondragstart={(e) => rowDragStart(e, task)}
    ondragover={(e) => rowDragOver(e, task)}
    ondrop={(e) => rowDrop(e, task)}
    ondragend={() => { dragTaskId = null; dropTargetId = null; }}
    oncontextmenu={(e) => openRowMenu(e, task)}
  >
    <!-- A blocked task cannot be completed. The backend forbids it too, but
         disabled here keeps a click from producing an error. -->
    <button
      class="task-check"
      onclick={() => completeRow(task)}
      disabled={blocked}
      title={blocked ? t("Заблокирована: {tasks}", { tasks: blockerNames }) : t("Выполнить")}
      aria-label={t("Выполнить задачу")}
    ></button>

    <PriorityBars priority={task.priority} />

    <div
      class="task-main"
      onclick={(e) => onRowClick(e, task)}
      ondblclick={(e) => onRowDblClick(e, task)}
      onkeydown={(e) => { if (e.key === "Enter") startRename(task); }}
      role="button"
      tabindex="0"
    >
      {#if renamingId === task.id}
        <input
          class="task-title-edit"
          bind:value={renameText}
          {@attach (el) => {
            // Focus from an attachment rather than the autofocus attribute: the
            // browser only honours autofocus for the first such element after a
            // page load, so it worked when the editor was opened from the keyboard
            // and silently did nothing when opened by a click.
            el.focus();
            el.select();
          }}
          onblur={commitRename}
          onkeydown={(e) => {
            // stopPropagation, not just preventDefault: the row's own onkeydown
            // sits on the ancestor .task-main and would catch this same Enter and
            // start the rename over, throwing away what was just typed.
            if (e.key === "Enter") { e.preventDefault(); e.stopPropagation(); commitRename(); }
            // Stops the list's own Escape handler from also clearing the selection.
            else if (e.key === "Escape") { e.stopPropagation(); cancelRename(); }
          }}
          aria-label={t("Название задачи")}
        />
      {:else}
        <div class="task-line">
          <div class="task-title" title="{task.title}&#10;{t('Приоритет')}: {PRIORITY_LABELS[task.priority]}">{task.title}</div>
          {#if recurrenceLabel(task.recurrence)}
            <span class="muted" title={recurrenceLabel(task.recurrence)}>↻</span>
          {/if}
          {#if trackingId === task.id}
            <span class="tracking-dot" title={t("Идёт трекинг")}><Icon name="play" size={10} /></span>
          {/if}
          {#if task.tags.length > 0}
            <span class="task-tags">{#each task.tags as tag}<span class="task-tag">#{tag}</span>{/each}</span>
          {/if}
        </div>
      {/if}
      {#if task.description}
        <div class="task-desc">{task.description}</div>
      {/if}
      <!-- The reason is spelled out rather than only dimmed: otherwise it is
           unclear why the task's checkmark will not click. -->
      {#if blocked}
        <div class="task-blocked-by">{t("Заблокирована: {tasks}", { tasks: blockerNames })}</div>
      {/if}
      <!-- The other direction: what finishing this task frees up. It is the answer
           to "which one do I take first", so it sits on the blocker's own row. -->
      {#if unblocksCount > 0}
        <div class="task-unblocks" title={t("Эту задачу ждут другие — выполните её, чтобы снять блокировку")}>
          {t("разблокирует {count}", { count: unblocksCount })}
        </div>
      {/if}
    </div>

    <div class="task-meta">
      <button
        class="chip-sub"
        class:has-subs={task.subtasks.length > 0}
        class:subs-done={task.subtasks.length > 0 && doneCount(task) === task.subtasks.length}
        class:open={isExpanded(task)}
        aria-expanded={isExpanded(task)}
        onclick={() => expanded[task.id] = !isExpanded(task)}
        title={task.subtasks.length > 0 ? t("Подзадачи") : t("Добавить подзадачу")}
      >{#if task.subtasks.length > 0}{doneCount(task)}/{task.subtasks.length}<span class="chevron"><Icon name="chevron" size={12} /></span>{:else}<Icon name="plus" size={14} />{/if}</button>
      <span class="cat-label" style="--cat: {categoryStore.color(task.category)}"><span class="cat-name">{categoryStore.name(task.category)}</span></span>
      {@render dueLabel(task.deadline)}
    </div>
  </li>

  {#if subtasksPreview && subtasksPreview.taskId === task.id}
    <li class="task-sub-panel">
      <div class="sub-preview">
        <span class="muted">{t("ИИ предлагает подзадачи")}</span>
        {#each subtasksPreview.items as subtask}
          <div class="sub-line">
            <span style="flex:1;">{subtask}</span>
            <button class="btn-sm" disabled={acceptingSubtasks} onclick={() => acceptSubtasks(task.id, [subtask])}>{t("+ Добавить")}</button>
          </div>
        {/each}
        <div class="sub-preview-actions">
          <button class="btn-sm" disabled={acceptingSubtasks} onclick={() => acceptSubtasks(task.id, subtasksPreview!.items)}>{t("Принять все")}</button>
          <button class="btn-sm btn-ghost" onclick={() => subtasksPreview = null}>{t("Закрыть")}</button>
        </div>
      </div>
    </li>
  {/if}

  {#if isExpanded(task)}
    <li class="task-sub-panel checklist" class:blank={!subsTextFor(task).trim()}>
      <ChecklistEditor
        value={subsTextFor(task)}
        placeholder={t("Подзадача на строку (Enter — ещё строка)")}
        onchange={(text) => { subsText[task.id] = text; scheduleSubsFlush(task); }}
      />
    </li>
  {/if}
{/snippet}

<!-- Modals -->
{#if showCreateModal}
  <TaskModal
    initialStatus={boardCreateStatus}
    onSave={handleCreate}
    onClose={() => showCreateModal = false}
  />
{/if}

{#if editingTask}
  <TaskModal
    task={editingTask}
    onSave={handleEdit}
    onClose={() => editingTask = null}
  />
{/if}

{#if rowMenu}
  <ContextMenu
    x={rowMenu.x}
    y={rowMenu.y}
    items={rowMenuItems}
    onClose={() => rowMenu = null}
  />
{/if}

{#if historyDetailTask}
  <TaskHistoryDetail
    task={historyDetailTask}
    onClose={() => historyDetailTask = null}
  />
{/if}

{#if showProjects}
  <div role="presentation" class="overlay backdrop"
    use:backdropClose={closeDialog}>
    <div class="modal dialog" role="dialog" aria-modal="true" aria-labelledby="projects-title">
      <div class="dialog-head">
        <h2 class="dialog-title" id="projects-title">{t("Проекты")}</h2>
        <button class="btn-icon" title={t("Закрыть")} aria-label={t("Закрыть")} onclick={closeDialog}><Icon name="x" size={16} /></button>
      </div>

      {#if projectStore.error}
        <div class="alert" style="margin:0;">{tErr(projectStore.error)}</div>
      {/if}

      <div class="proj-list">
        {#each projectStore.projects as p (p.id)}
          <div class="proj">
            <div class="proj-row">
              {#if p.archived}
                <span class="proj-archived" title={p.name}>{t("{name}, в архиве", { name: p.name })}</span>
              {:else}
                <input
                  class="proj-name"
                  aria-label={t("Название проекта")}
                  value={p.name}
                  onchange={(e) => {
                    const name = e.currentTarget.value.trim();
                    if (name) projectStore.update(p.id, { name });
                    else e.currentTarget.value = p.name;
                  }}
                />
                {#if goalText(p)}
                  <button class="btn-ghost btn-sm" aria-expanded={!!showGoalHistory[p.id]} onclick={() => toggleGoalHistory(p.id)}>
                    {showGoalHistory[p.id] ? t("Скрыть") : t("История")}
                  </button>
                {/if}
              {/if}
              <button class={p.archived ? "btn-sm" : "btn-ghost btn-sm"}
                onclick={() => projectStore.update(p.id, { archived: !p.archived })}>
                {p.archived ? t("Вернуть") : t("В архив")}
              </button>
              <button class="btn-icon proj-del" title={t("Удалить проект (задачи останутся без проекта)")}
                aria-label={t("Удалить")} onclick={() => projectStore.remove(p.id)}><Icon name="trash" /></button>
            </div>
            {#if !p.archived}
              {#each projectBars(p) as bar (bar.label)}
                <div class="proj-bar" class:met={bar.met}>
                  <div class="proj-track"><div class="proj-fill" style="width:{bar.share * 100}%;"></div></div>
                  <span class="proj-figure">{bar.label}</span>
                </div>
              {/each}
              <div class="proj-goal">
                <span>{t("Цель")}</span>
                <input class="goal-num" type="number" min="0" placeholder="—" aria-label={t("Цель: задач")}
                  value={p.goal_tasks || ""}
                  onchange={(e) => projectStore.update(p.id, { goal_tasks: Number(e.currentTarget.value) || 0 })}
                />
                <span>{t("задач и")}</span>
                <input class="goal-num" type="number" min="0" step="15" placeholder="—" aria-label={t("Цель: минут")}
                  value={p.goal_mins || ""}
                  onchange={(e) => projectStore.update(p.id, { goal_mins: Number(e.currentTarget.value) || 0 })}
                />
                <span>{t("мин в")}</span>
                <span class="goal-period">
                  <Select
                    value={p.goal_period}
                    ariaLabel={t("Период цели")}
                    onChange={(v) => projectStore.update(p.id, { goal_period: v as "week" | "month" })}
                    options={[{ value: "week", label: t("неделю") }, { value: "month", label: t("месяц") }]}
                  />
                </span>
              </div>
              {#if goalHistoryLoading[p.id]}
                <p class="proj-note">{t("Загрузка…")}</p>
              {:else if showGoalHistory[p.id]}
                {#each showGoalHistory[p.id] as snap (snap.id)}
                  <div class="goal-history-row">
                    <span>{new Date(snap.recorded_at).toLocaleDateString(localeTag(i18n.lang), { day: "numeric", month: "long" })}</span>
                    {#if snap.goal_tasks}<span>{t("{done}/{total} задач", { done: snap.done_tasks, total: snap.goal_tasks })}</span>{/if}
                    {#if snap.goal_mins}<span>{t("{done}/{total} мин", { done: snap.done_mins, total: snap.goal_mins })}</span>{/if}
                  </div>
                {:else}
                  <p class="proj-note">{t("Нет записей")}</p>
                {/each}
              {/if}
            {/if}
          </div>
        {:else}
          <p class="proj-note">{t("Проектов пока нет")}</p>
        {/each}
      </div>

      <div class="proj-new">
        <input
          bind:value={newProjectName}
          placeholder={t("Название нового проекта")}
          onkeydown={(e) => { if (e.key === "Enter") addProject(); }}
        />
        <button class="btn-primary" onclick={addProject} disabled={!newProjectName.trim()}>{t("Создать")}</button>
      </div>
    </div>
  </div>
{/if}

{#if showSmartListModal}
  <div role="presentation" class="overlay backdrop"
    use:backdropClose={closeDialog}>
    <div class="modal dialog" role="dialog" aria-modal="true" aria-labelledby="smart-title">
      <div class="dialog-head">
        <h2 class="dialog-title" id="smart-title">{t("Новый умный список")}</h2>
        <button class="btn-icon" title={t("Закрыть")} aria-label={t("Закрыть")} onclick={closeDialog}><Icon name="x" size={16} /></button>
      </div>

      {#if smartListStore.error}
        <div class="alert" style="margin:0;">{tErr(smartListStore.error)}</div>
      {/if}

      <p class="proj-note">{t("В список попадёт задача, которая подходит под все условия")}</p>

      <label class="field">
        <span class="label">{t("Название")}</span>
        <input bind:value={newSmartListName} placeholder={t("Например: Важное")} />
      </label>

      <div class="pair">
        <div class="field">
          <span class="label">{t("Категория")}</span>
          <Select
            value={newSmartListCategory}
            ariaLabel={t("Категория")}
            onChange={(v) => newSmartListCategory = v}
            options={[{ value: "", label: t("Любая") }, ...categoryStore.categories.map(c => ({ value: c.id, label: categoryStore.name(c.id) }))]}
          />
        </div>
        <div class="field">
          <span class="label">{t("Приоритет")}</span>
          <Select
            value={newSmartListPriority}
            ariaLabel={t("Приоритет")}
            onChange={(v) => newSmartListPriority = v}
            options={[{ value: "", label: t("Любой") }, ...Object.entries(PRIORITY_LABELS).map(([value, label]) => ({ value, label }))]}
          />
        </div>
      </div>

      <div class="pair">
        <label class="field">
          <span class="label">{t("Тег")}</span>
          <input bind:value={newSmartListTag} placeholder={t("без #")} />
        </label>
        <div class="field">
          <span class="label">{t("Дедлайн")}</span>
          <Select
            value={newSmartListHasDeadline}
            ariaLabel={t("Дедлайн")}
            onChange={(v) => newSmartListHasDeadline = v as typeof newSmartListHasDeadline}
            options={[{ value: "", label: t("Не важно") }, { value: "yes", label: t("Есть дедлайн") }, { value: "no", label: t("Без дедлайна") }]}
          />
        </div>
      </div>

      <div class="actions">
        <button class="btn-ghost" onclick={closeDialog}>{t("Отмена")}</button>
        <button class="btn-primary" onclick={createSmartList} disabled={!newSmartListName.trim()}>{t("Создать")}</button>
      </div>
    </div>
  </div>
{/if}

<div class="page">
  <div class="page-head">
    <h1 class="page-title">{t("Задачи")}</h1>
    <span class="muted count">
      {#if listSubView === "history"}
        {t("В истории: {n}", { n: taskStore.historyTasks.length })}
      {:else if listSubView === "trash"}
        {t("В корзине: {n}", { n: taskStore.deletedTasks.length })}
      {:else}
        {t("Активные: {n}", { n: taskStore.activeTasks.length })}
      {/if}
    </span>
    <span style="flex:1 0 0;"></span>
    <input
      bind:value={searchQuery}
      oninput={handleSearch}
      placeholder={t("Поиск задач…")}
      class="head-search"
    />
    {#if projectStore.projects.length > 0}
      <select bind:value={projectFilter} class="project-filter" title={t("Фильтр по проекту")}>
        <option value="all">{t("Все проекты")}</option>
        <option value="none">{t("Без проекта")}</option>
        {#each projectStore.active as p (p.id)}
          <option value={p.id}>{p.name}</option>
        {/each}
      </select>
    {/if}
    {#if aiEnabled}
      <button onclick={askWhatNow} disabled={whatNowPending}
        title={t("ИИ посоветует, чем заняться сейчас — по блокам, дедлайнам и приоритетам")}>
        {#if whatNowPending}{t("Думаю…")}{:else}{t("Что сейчас?")}{/if}
      </button>
    {/if}
    <button onclick={() => { showProjects = true; projectStore.load(); }}>{t("Проекты")}</button>
    <button class="btn-primary" onclick={() => { boardCreateStatus = "Todo"; showCreateModal = true; }}>{t("+ Новая")}</button>

    <div class="head-tabs">
      <div class="seg sub-seg">
        <button class:active={listSubView === "active"} onclick={() => listSubView = "active"}>{t("Активные")}</button>
        <button class:active={listSubView === "history"} onclick={() => listSubView = "history"}>{t("История")}</button>
        <button class:active={listSubView === "trash"} onclick={() => { listSubView = "trash"; taskStore.loadDeleted(); }}>{t("Корзина")}</button>
      </div>
      <div class="seg mode-seg">
        <button class:active={!showBoard} onclick={() => setMode("list")}>{t("Список")}</button>
        <button class:active={showBoard} onclick={() => setMode("board")}>{t("Доска")}</button>
      </div>
    </div>
  </div>

  {#if selectedIds.size > 0}
    <div class="bulk-bar card">
      <span class="bulk-count">{t("{n} выбрано", { n: selectedIds.size })}</span>
      <select bind:value={bulkProjectId} disabled={bulkBusy} title={t("Перенести в проект")}>
        <option value="" disabled selected>{t("В проект…")}</option>
        <option value="none">{t("Без проекта")}</option>
        {#each projectStore.active as p (p.id)}
          <option value={p.id}>{p.name}</option>
        {/each}
      </select>
      {#if bulkProjectId}
        <button class="btn-sm" disabled={bulkBusy} onclick={bulkMoveToProject}>{t("Перенести")}</button>
      {/if}
      <select bind:value={bulkCategory} disabled={bulkBusy} title={t("Сменить категорию")}>
        <option value="" disabled selected>{t("Категория…")}</option>
        {#each categoryStore.categories as c (c.id)}
          <option value={c.id}>{categoryStore.name(c.id)}</option>
        {/each}
      </select>
      {#if bulkCategory}
        <button class="btn-sm" disabled={bulkBusy} onclick={bulkSetCategory}>{t("Применить")}</button>
      {/if}
      <button class="btn-sm" disabled={bulkBusy} onclick={bulkComplete}>{t("Выполнить")}</button>
      <button class="btn-sm btn-danger" disabled={bulkBusy} onclick={bulkDelete}>{t("Удалить")}</button>
      <span style="flex:1;"></span>
      <button class="btn-icon" title={t("Снять выбор")} aria-label={t("Снять выбор")} onclick={clearSelection}><Icon name="x" size={14} /></button>
    </div>
  {/if}

  {#if aiError}
    <div class="alert ai-error" role="alert">
      <span>{tErr(aiError)}</span>
      <button class="btn-icon" title={t("Скрыть")} aria-label={t("Скрыть")} onclick={() => aiError = null}><Icon name="x" size={14} /></button>
    </div>
  {/if}

  {#if whatNow}
    <div class="what-now card">
      <span class="what-now-icon"><Icon name="target" size={16} /></span>
      <span class="what-now-text">{whatNow}</span>
      <button class="btn-icon" title={t("Скрыть")} aria-label={t("Скрыть")} onclick={() => whatNow = null}><Icon name="x" size={14} /></button>
    </div>
  {/if}

  {#if showBoard}
    <!-- The board reports its own distance from the top of the window, so the
         columns can reach the bottom edge exactly. It cannot be a constant: the
         header wraps at narrow widths, and the filter chips, the error bar and
         the bulk-selection bar all appear and disappear above the board. -->
    <div
      class="board"
      class:resizing
      {@attach (el) => {
        const sync = () => el.style.setProperty("--board-top", `${Math.round(el.getBoundingClientRect().top)}px`);
        sync();
        // Observed rather than measured once: everything above the board can change
        // height without the board itself re-rendering.
        const ro = new ResizeObserver(sync);
        ro.observe(el);
        ro.observe(document.documentElement);
        window.addEventListener("resize", sync);
        return () => { ro.disconnect(); window.removeEventListener("resize", sync); };
      }}
    >
      {#each boardColumns as col, i (col.id)}
        {#if i > 0}
          {@render colHandle(boardColumns[i - 1])}
        {/if}
        <div
          class="column"
          style="--col-w: {widthOf(col.id)}px"
          role="list"
          class:drop-target={boardDropTargetStatus === col.id}
          ondragover={(e) => columnDragOver(e, col.id)}
          ondrop={(e) => columnDrop(e, col.id)}
          ondragleave={() => { if (boardDropTargetStatus === col.id) boardDropTargetStatus = null; }}
        >
          <div class="column-head">
            <span class="column-title" style="--cat: {col.color}">{statusStore.name(col.id)}</span>
            <span class="muted column-count">{boardTasksFor(col.id).length}</span>
            <button class="btn-icon" title={t("Новая задача")} aria-label={t("Новая задача")} onclick={() => openBoardCreate(col.id)}><Icon name="plus" size={14} /></button>
          </div>

          <div class="column-body">
            {#each boardTasksFor(col.id) as task (task.id)}
              {@const cardBlocked = task.blocked_by.length > 0}
              <button
                class="board-card"
                title={cardBlocked
                  ? t("Заблокирована: {tasks}", { tasks: task.blocked_by.map(b => b.title).join(", ") })
                  : `${t('Приоритет')}: ${PRIORITY_LABELS[task.priority]}`}
                class:blocked={cardBlocked}
                class:dragging={boardDragTaskId === task.id}
                draggable="true"
                ondragstart={(e) => cardDragStart(e, task)}
                ondragend={() => { boardDragTaskId = null; boardDropTargetStatus = null; }}
                onclick={() => editingTask = task}
                oncontextmenu={(e) => openRowMenu(e, task)}
              >
                <div class="board-card-title">
                  <span class="board-card-text">{task.title}</span>
                  {#if trackingId === task.id}
                    <span class="tracking-dot" title={t("Идёт трекинг")}><Icon name="play" size={10} /></span>
                  {/if}
                </div>
                {#if task.tags.length > 0}
                  <div class="board-card-tags">{#each task.tags as tag}<span class="task-tag">#{tag}</span>{/each}</div>
                {/if}
                <div class="board-card-meta">
                  <PriorityBars priority={task.priority} />
                  <span class="cat-label" style="--cat: {categoryStore.color(task.category)}"><span class="cat-name">{categoryStore.name(task.category)}</span></span>
                  <!-- Only the count: in the list it is a button that unfolds the
                       subtask editor below the row, and a card has nowhere to
                       unfold into. Without subtasks a card simply says nothing. -->
                  {#if task.subtasks.length > 0}
                    <span
                      class="chip-subs"
                      class:subs-done={doneCount(task) === task.subtasks.length}
                      title={t("Подзадачи")}
                    >{doneCount(task)}/{task.subtasks.length}</span>
                  {/if}
                  {#if task.deadline}{@render dueLabel(task.deadline)}{/if}
                </div>
              </button>
            {:else}
              <p class="empty-col muted">{t("Пусто")}</p>
            {/each}
          </div>
        </div>
      {/each}
      {#if boardColumns.length > 0}
        <!-- The last column's handle, on its right. Without it that column was the
             one you could not resize: the handles sit between columns and each one
             drives the column to its left, so the rightmost had nothing after it. -->
        {@render colHandle(boardColumns[boardColumns.length - 1])}
      {/if}
      <div class="add-column">
        <button class="btn-sm" onclick={() => showStatusQuickAdd = true}>{t("+ Колонка")}</button>
        {#if showStatusQuickAdd}
          <!-- svelte-ignore a11y_autofocus -->
          <input
            bind:value={newBoardStatusName}
            placeholder={t("Название статуса")}
            autofocus
            onkeydown={(e) => { if (e.key === "Enter") addBoardStatus(); if (e.key === "Escape") { showStatusQuickAdd = false; newBoardStatusName = ""; } }}
            onblur={() => { if (!newBoardStatusName.trim()) showStatusQuickAdd = false; }}
          />
        {/if}
      </div>
    </div>
  {:else}
  {#if listSubView === "active"}
  {#if todayBlocks.length > 0 && !searchQuery.trim()}
    <div class="day-plan">
      <span class="day-plan-label">{t("Сегодня:")}</span>
      {#each todayBlocks as t (t.id)}
        <button class="day-plan-chip" onclick={() => editingTask = t} title={t.title}>
          <span class="day-plan-time">{blockTime(t)}</span> {t.title}
        </button>
      {/each}
    </div>
  {/if}

  {#if !searchQuery.trim()}
    <div class="filters">
      <div class="smart-lists">
        <button
          class="smart-list-chip"
          class:active-toggle={activeSmartListId === null}
          onclick={() => activeSmartListId = null}
        >{t("Все")}</button>
        {#each BUILTIN_SMART_LISTS as l (l.id)}
          <button
            class="smart-list-chip"
            class:active-toggle={activeSmartListId === l.id}
            onclick={() => activeSmartListId = activeSmartListId === l.id ? null : l.id}
          >{t(l.name)}</button>
        {/each}
        {#each smartListStore.lists as l (l.id)}
          <span class="smart-list-chip custom" class:active-toggle={activeSmartListId === l.id}>
            <button class="smart-list-name" onclick={() => activeSmartListId = activeSmartListId === l.id ? null : l.id}>{l.name}</button>
            <button class="smart-list-remove" title={t("Удалить список")} aria-label={t("Удалить список")} onclick={() => removeSmartList(l.id)}><Icon name="x" size={12} /></button>
          </span>
        {/each}
        <button class="smart-list-chip smart-list-add" title={t("Создать умный список")} aria-label={t("Создать умный список")} onclick={() => showSmartListModal = true}><Icon name="plus" size={14} /></button>
      </div>

      <!-- A separate group from the smart lists: those are saved queries, these are
           one attribute of a task, and merging them would suggest picking one
           cancels the other. The second click on a category, or the cross that
           appears in it, takes the filter off. -->
      {#if categoryStore.categories.length > 0}
        <div class="cat-filter">
          {#each categoryStore.categories as c (c.id)}
            {@const on = categoryFilter === c.id}
            <button
              class="cat-label cat-filter-item"
              class:active={on}
              aria-pressed={on}
              style="--cat: {c.color}"
              onclick={() => categoryFilter = on ? "all" : c.id}
            >{categoryStore.name(c.id)}{#if on}<Icon name="x" size={12} />{/if}</button>
          {/each}
        </div>
      {/if}
    </div>
  {/if}

  {#if !searchQuery.trim()}
    <div class="composer">
      <span class="composer-plus"><Icon name="plus" size={16} /></span>
      <textarea
        class="composer-input"
        bind:this={composerEl}
        bind:value={composerText}
        onkeydown={composerKeydown}
        rows={composerRows}
        placeholder={t("Быстрая задача")}
      ></textarea>
      {#if composerDraft.title}
        <button class="btn-primary btn-sm composer-send" disabled={composerBusy} onclick={submitComposer}>
          {composerBusy ? "…" : t("Создать")}
        </button>
      {/if}
      <!-- The syntax while the field is idle, the keys once it is being typed in. -->
      {#if !composerText}
        <span class="composer-hint idle">{t("!приоритет @категория #тег завтра 15:00")}</span>
      {/if}
      <span class="composer-hint typing"><kbd>Shift Enter</kbd> {t("подзадача")} <kbd>Ctrl Enter</kbd> {t("создать")}</span>
    </div>
    {#if composerDraft.title && (composerMeta.priority || composerMeta.categoryQuery || composerMeta.tags.length > 0 || composerMeta.deadline)}
      <div class="composer-preview">
        {#if composerMeta.priority}
          <span class="chip">
            <PriorityBars priority={composerMeta.priority} /> {PRIORITY_LABELS[composerMeta.priority]}
          </span>
        {/if}
        {#if composerMeta.categoryQuery}
          {#if composerCategoryId}
            <span class="cat-label" style="--cat: {categoryStore.color(composerCategoryId)}">{categoryStore.name(composerCategoryId)}</span>
          {:else}
            <span class="chip chip-danger" title={t("Категория «{q}» не найдена — будет «Другое»", { q: composerMeta.categoryQuery })}>@{composerMeta.categoryQuery} ?</span>
          {/if}
        {/if}
        {#each composerMeta.tags as tag}
          <span class="chip chip-tag">#{tag}</span>
        {/each}
        {#if composerMeta.deadline}
          <span class="chip"><Icon name="flag" size={11} /> {composerMeta.deadline.toLocaleString(localeTag(i18n.lang), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" })}</span>
        {/if}
      </div>
    {/if}
  {/if}

  {#if searchQuery.trim()}
    <div class="group-head">{t("Результаты поиска")}</div>
    {#if isSearching}
      <div class="empty">{t("Поиск…")}</div>
    {:else if searchResults.length === 0}
      <div class="empty">{t("Ничего не найдено")}</div>
    {:else}
      <ul class="task-list">
        {#each searchResults as task (task.id)}
          {@render taskRow(task)}
        {/each}
      </ul>
    {/if}
  {:else}
    {#if taskStore.activeTasks.length === 0}
      <div class="empty empty-first">
        <strong>{t("Нет активных задач")}</strong>
        <span>{t("Создайте первую здесь или из любого окна:")} <kbd>Ctrl Shift N</kbd></span>
        <button onclick={() => { boardCreateStatus = "Todo"; showCreateModal = true; }}>{t("Создать задачу")}</button>
      </div>
    {:else if filteredActive.length === 0}
      <div class="empty">{activeSmartListId ? t("В этом списке нет задач") : t("В этом проекте нет активных задач")}</div>
    {:else if grouped}
      {#each grouped as group (group.id)}
        <div class="group-head project-head">
          <span>{group.name}</span>
          {#if group.total > 0}
            <span class="group-note">{t("{done} из {total}", { done: group.done, total: group.total })}</span>
          {/if}
          {#if group.project}
            {@const goal = goalText(group.project)}
            {#if goal}
              <span class="group-note goal-chip" class:met={goalMet(group.project)}
                title={group.project.goal_period === "month" ? t("Цель месяца") : t("Цель недели")}>
                {goal}
              </span>
            {/if}
          {/if}
        </div>
        <ul class="task-list">
          {#each group.tasks as task (task.id)}
            {@render taskRow(task)}
          {/each}
        </ul>
      {/each}
    {:else}
      <ul class="task-list">
        {#each filteredActive as task (task.id)}
          {@render taskRow(task)}
        {/each}
      </ul>
    {/if}
  {/if}

  {:else if listSubView === "history"}
    <p class="view-hint">{t("Повторяющиеся задачи сюда не попадают, они остаются активными")}</p>
    {#if taskStore.historyTasks.length === 0}
      <div class="empty">{t("История пуста")}</div>
    {:else}
      {#each historyGroups as group (group.key)}
        <div class="group-head">{group.heading}</div>
        <ul class="task-list history">
          {#each group.items as task (task.id)}
            <li class="task-row">
              <span class="task-check done"><Icon name="check" size={12} /></span>
              <div
                class="task-main"
                onclick={() => historyDetailTask = task}
                onkeydown={(e) => { if (e.key === "Enter") historyDetailTask = task; }}
                role="button"
                tabindex="0"
              >
                <div class="task-title">{task.title}</div>
                {#if task.description}
                  <div class="task-desc">{task.description}</div>
                {/if}
              </div>
              <div class="task-actions">
                <button class="btn-icon btn-danger" title={t("Удалить")} aria-label={t("Удалить")} onclick={() => taskStore.remove(task.id)}><Icon name="trash" size={14} /></button>
              </div>
              <div class="task-meta">
                {#if task.subtasks.length > 0}
                  <span class="meta-count">{doneCount(task)}/{task.subtasks.length}</span>
                {/if}
                <!-- Everything here is finished; a status is worth the space only
                     when it says something else. -->
                {#if task.status !== "Done"}
                  <span class="meta-count">{statusStore.name(task.status)}</span>
                {/if}
                <span class="cat-label" style="--cat: {categoryStore.color(task.category)}"><span class="cat-name">{categoryStore.name(task.category)}</span></span>
                <span class="due">{task.completed_at ? hhmm(new Date(task.completed_at)) : ""}</span>
              </div>
            </li>
          {/each}
        </ul>
      {/each}
    {/if}

  {:else}
    <p class="view-hint">{t("Задачу можно восстановить в любой момент, пока она не удалена навсегда")}</p>
    {#if taskStore.deletedTasks.length === 0}
      <div class="empty">{t("Корзина пуста")}</div>
    {:else}
      <ul class="task-list trash">
        {#each taskStore.deletedTasks as task (task.id)}
          <li class="task-row">
            <div class="task-main">
              <div class="task-title">{task.title}</div>
              {#if task.description}
                <div class="task-desc">{task.description}</div>
              {/if}
            </div>
            <div class="task-meta">
              {#if task.subtasks.length > 0}
                <span class="meta-count">{doneCount(task)}/{task.subtasks.length}</span>
              {/if}
              <span class="cat-label" style="--cat: {categoryStore.color(task.category)}"><span class="cat-name">{categoryStore.name(task.category)}</span></span>
              {#if task.deleted_at}
                <span class="due" title={t("Удалена")}>{new Date(task.deleted_at).toLocaleDateString(localeTag(i18n.lang), { day: "numeric", month: "short" })}</span>
              {/if}
            </div>
            <button class="btn-sm" onclick={() => taskStore.restore(task.id)}>{t("Восстановить")}</button>
            <button class="btn-icon btn-danger" title={t("Удалить навсегда")} aria-label={t("Удалить навсегда")} onclick={() => taskStore.purge(task.id)}><Icon name="trash" size={14} /></button>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
  {/if}
</div>

<style>
  /* The shell for the two dialogs in this view — Projects and the new smart list.
     Both carried class="modal dialog" while only .modal was ever defined (in
     app.css), so they got a card with no padding: the title sat 1px from the
     border and the buttons ran into the edges, which read as a window cut off
     rather than a dialog.

     The numbers match .dialog in TaskModal, which is what these two sit next to.
     Deliberately duplicated rather than lifted into app.css: five components
     declare their own .dialog and four differ only in max-width and gap, so
     merging them is its own change, not a side effect of this fix. */
  .dialog {
    width: 100%;
    max-width: 680px;
    max-height: 90vh;
    overflow-y: auto;
    padding: 24px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .dialog-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .dialog-head .btn-icon { padding: 6px; margin-right: -6px; }

  .dialog-title {
    margin: 0;
    font-size: 18px;
    font-weight: 500;
  }

  /* Buttons on the trailing edge, pushed down off the content above. */
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 16px;
    border-top: 1px solid var(--border);
  }

  /* One ceiling for the header, the list and the board, on the page itself: every
     child starts and ends on the same lines, and past the ceiling the free space is
     split between both sides. Capping the children instead left the page as wide as
     the window, so its auto margins had nothing to centre. */
  .page {
    max-width: 1600px;
    margin: 0 auto;
  }

  .page-head {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 16px;
    flex-wrap: wrap;
  }

  .page-title { font-size: 24px; margin-right: 8px; }

  /* The second line of the header: where you are on the left, how it is drawn on
     the right. A full-width child rather than a sibling of .page-head, so both
     lines share the header's width in either mode. */
  .head-tabs {
    flex: 1 0 100%;
    display: flex;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 8px;
  }

  .count { font-size: 13px; }

  /* .alert sets the background, colour and padding globally (app.css); only the
     layout for the close button is here. */
  /* Starts small and grows into the free space: a wrapping row breaks by the
     starting size, before anything shrinks. The header must not wrap its main button onto a second line
     while the search field sits there at full width. */
  .head-search { flex: 1 1 120px; min-width: 0; max-width: 200px; }


  .project-filter {
    max-width: 160px;
  }

  .group-head {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 4px 12px;
    margin: 24px 0 8px;
    font-size: 15px;
    font-weight: 500;
  }

  .group-note {
    font-family: var(--font-mono);
    font-size: 12px;
    font-weight: 400;
    color: var(--text-secondary);
  }



  .proj-list { border-bottom: 1px solid var(--border); }

  .proj {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 14px 0;
    border-top: 1px solid var(--border);
  }

  .proj-row,
  .proj-goal,
  .proj-new {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  /* Reads as a heading until it is edited. */
  .proj-name {
    flex: 1;
    min-width: 0;
    margin-left: -11px;
    border-color: transparent;
    background: transparent;
    font-size: 14px;
    font-weight: 500;
    text-overflow: ellipsis;
  }
  .proj-name:hover { border-color: var(--border); }

  .proj-archived {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-secondary);
  }

  .proj-del { padding: 6px; margin-right: -6px; }
  .proj-del:hover { color: var(--danger); }

  .proj-bar {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 120px;
    align-items: center;
    gap: 16px;
  }

  .proj-track {
    height: 4px;
    border-radius: 2px;
    background: var(--bg-hover);
    overflow: hidden;
  }

  .proj-fill {
    height: 100%;
    background: var(--accent);
  }
  .met .proj-fill { background: var(--success); }

  .proj-figure {
    font-family: var(--font-mono);
    font-size: 12px;
    text-align: right;
    color: var(--text-secondary);
  }
  .met .proj-figure { color: var(--success); }

  .proj-goal {
    flex-wrap: wrap;
    color: var(--text-secondary);
  }

  .proj-goal .goal-num {
    width: 72px;
    font-family: var(--font-mono);
  }

  .goal-period { width: 112px; }

  .proj-note {
    margin: 0;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .proj-list > .proj-note { padding: 14px 0; border-top: 1px solid var(--border); }

  .proj-new input { flex: 1; min-width: 0; }

  .goal-chip {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
    white-space: nowrap;
  }

  .goal-chip.met { color: var(--success); }

  .goal-history-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    gap: 16px;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
  }

  .day-plan {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
    margin-bottom: 8px;
  }

  .task-row.dragging { opacity: 0.5; }
  .task-row.drop-target { box-shadow: inset 0 2px 0 var(--accent); }
  .task-row.selected {
    background: color-mix(in srgb, var(--accent) 10%, transparent);
  }

  /* An outline rather than a fill: multi-select already uses the fill, and a row can be selected and under the cursor at the same time. */
  .task-row.kb-focused {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }

  .bulk-bar {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    padding: 8px 12px;
    margin-bottom: 12px;
  }

  .bulk-count { font-weight: 500; }

  .composer {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px 12px;
    padding: 8px 16px;
    margin-bottom: 16px;
    min-height: 44px;
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
  }

  .composer:focus-within { border-color: var(--text-secondary); }

  .composer-plus { display: inline-flex; color: var(--text-secondary); }

  .composer-hint {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
  }

  .composer-hint.typing { display: none; font-family: inherit; }
  .composer:focus-within .composer-hint.typing { display: inline; }
  .composer:focus-within .composer-hint.idle { display: none; }

  .composer-input {
    flex: 1 1 200px;
    min-width: 0;
    border: none;
    outline: none;
    resize: none;
    background: transparent;
    font-family: inherit;
    font-size: 13px;
    line-height: 1.5;
    padding: 2px 0;
  }
  .composer-input:focus { outline: none; }

  .composer-send { flex-shrink: 0; }

  .composer-preview {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    padding: 0 16px;
    margin: -8px 0 16px;
  }

  .what-now {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 12px 16px;
    margin-bottom: 16px;
    font-size: 13px;
  }

  .what-now-text { flex: 1; }

  .day-plan-label {
    font-size: 13px;
    color: var(--text-secondary);
  }

  .day-plan-chip {
    border: none;
    background: transparent;
    padding: 4px 8px;
    max-width: 260px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .day-plan-chip:hover { background: var(--bg-hover); }

  .day-plan-time {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
    margin-right: 4px;
  }

  .filters {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 4px 16px;
    margin-bottom: 16px;
  }

  .smart-lists,
  .cat-filter {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
  }

  .smart-list-chip,
  .cat-filter-item {
    padding: 4px 8px;
    border: none;
    background: transparent;
    font-size: 13px;
    line-height: 20px;
    border-radius: var(--radius);
    color: var(--text-secondary);
  }

  .smart-list-chip:hover,
  .cat-filter-item:hover { color: var(--text-primary); background: transparent; }

  .smart-list-chip.active-toggle,
  .cat-filter-item.active {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .smart-list-chip.custom {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding-right: 4px;
  }

  .smart-list-name {
    border: none;
    background: transparent;
    padding: 0;
    font: inherit;
    color: inherit;
    cursor: pointer;
  }

  .smart-list-remove {
    border: none;
    background: transparent;
    padding: 2px;
    display: inline-flex;
    color: var(--text-secondary);
    cursor: pointer;
  }

  .smart-list-remove:hover {
    color: var(--danger);
  }

  .smart-list-add { display: inline-flex; padding: 7px; }

  .pair {
    display: flex;
    gap: 10px;
  }

  .pair .field {
    flex: 1;
  }

  .hint {
    font-size: 11px;
    color: var(--text-secondary);
    margin: 8px 0 0 0;
  }

  /* --- The board --- */
  .board {
    display: flex;
    /* No gap: the resize handle sits in each gap and provides the spacing itself.
       With both, the columns would drift 12px further apart per divider. */
    gap: 0;
    align-items: flex-start;
    overflow-x: auto;
    padding-bottom: 8px;
  }

  /* The grab area is 12px wide — the same space the gap used to be — while the
     visible line inside it is 1px. A handle only as wide as its line would be a
     1px target. */
  .col-resize {
    flex: 0 0 12px;
    align-self: stretch;
    cursor: col-resize;
    position: relative;
    background: none;
    border: none;
    padding: 0;
  }

  .col-resize::before {
    content: "";
    position: absolute;
    top: 8px;
    bottom: 8px;
    left: 50%;
    width: 1px;
    background: transparent;
    transform: translateX(-50%);
    transition: background 0.12s, width 0.12s;
  }

  /* The columns have no box of their own, so a permanent rule between them would
     be the loudest line on the board. It shows once the pointer is over it. */
  .board:hover .col-resize::before { background: var(--border); }

  .board .col-resize:hover::before,
  .board .col-resize:focus-visible::before,
  .board.resizing .col-resize::before {
    background: var(--accent);
    width: 3px;
  }

  .col-resize:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }

  /* While dragging, the cursor is the resize arrow everywhere and text stops
     selecting — otherwise a pull across a column highlights every card title. */
  .board.resizing {
    cursor: col-resize;
    user-select: none;
  }

  .column {
    flex: 0 0 var(--col-w, 260px);
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--border);
    /* Room to drop a card into a column that has none. */
    min-height: 200px;
    /* Fill the window down to its bottom edge, rather than stopping at a guessed
       height. This was `calc(100vh - 220px)`: 220 stood for everything above the
       board, but the real offset depends on the header wrapping, the filter chips
       and the error and bulk bars, which appear and disappear. Measured at a
       940px window it left the column ending at 794 with 146px of empty page
       below — and those 146px were unreachable, because the cards are scrolled by
       .column-body inside the column, not by the page.

       The 8px keeps .board's own padding-bottom off the window edge. */
    max-height: calc(100vh - var(--board-top, 74px) - 8px);
  }

  .column.drop-target {
    background: var(--bg-hover);
    border-radius: var(--radius);
  }

  .column-head {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 12px 4px 8px;
  }

  .column-title {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    font-weight: 500;
    font-size: 13px;
  }

  .column-title::before {
    content: "";
    width: 8px;
    height: 8px;
    flex-shrink: 0;
    border-radius: 50%;
    background: var(--cat, var(--text-secondary));
  }

  .column-count {
    font-family: var(--font-mono);
    font-size: 12px;
  }

  .column-head .btn-icon {
    margin-left: auto;
  }

  .column-body {
    flex: 1;
    overflow-y: auto;
    padding: 0 0 8px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .empty-col {
    font-size: 12px;
    text-align: center;
    margin: 12px 0;
  }

  .board-card {
    display: block;
    width: 100%;
    text-align: left;
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 12px;
    cursor: pointer;
    font: inherit;
    color: inherit;
    position: relative;
  }

  .board-card:hover {
    background: var(--bg-hover);
  }

  .board-card.dragging {
    opacity: 0.5;
  }

  .chip-subs,
  .meta-count {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
  }
  .chip-subs.subs-done { color: var(--success); }

  /* Blocked, dimmed the same way as .task-row.blocked and for the same reason:
     the contents fade, never the card itself, so it keeps its frame. The blocker's name is in the card's title attribute rather than
     spelled out as a line — the list has the row's full width for that, while a
     column is narrow enough that the extra line would make cards jump in height. */
  .board-card.blocked .board-card-title,
  .board-card.blocked .board-card-meta { opacity: .55; }

  .board-card-title {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    font-size: 13px;
    font-weight: 500;
    margin-bottom: 8px;
  }

  /* A pasted link has no spaces to break at and would run out of the card. */
  .board-card-text { min-width: 0; overflow-wrap: anywhere; }

  .board-card-tags {
    display: flex;
    flex-wrap: wrap;
    gap: 0 8px;
    margin-bottom: 8px;
    overflow-wrap: anywhere;
  }

  .tracking-dot {
    margin-left: auto;
    color: var(--accent);
    display: inline-flex;
  }

  .board-card-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px 8px;
  }

  .board-card-meta .due { margin-left: auto; }

  .add-column {
    flex: 0 0 180px;
  }

  .add-column input {
    width: 100%;
    margin-top: 4px;
  }

  .ai-error {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }

  .task-list {
    list-style: none;
    margin: 0;
    padding: 0;
    border-top: 1px solid var(--border);
  }

  .task-row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 4px;
    min-height: 44px;
    border-bottom: 1px solid var(--border);
  }

  .task-row:hover {
    background: var(--bg-hover);
  }

  /* The round completion checkbox */
  .task-check {
    width: 18px;
    height: 18px;
    flex-shrink: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    border-radius: 50%;
    border: 1.5px solid var(--text-secondary);
    background: transparent;
  }

  .task-check:hover:not(:disabled) {
    border-color: var(--success);
    background: color-mix(in srgb, var(--success) 15%, transparent);
  }

  .task-check.done,
  .task-check.done:hover {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--on-accent);
    cursor: default;
  }

  .task-main {
    flex: 1;
    min-width: 0;
    cursor: pointer;
  }

  .task-line {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
  }

  .task-title {
    font-size: 13px;
    font-weight: 500;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* Tags give way first: the title is what the row is for. */
  .task-tags {
    flex: 0 9999 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .task-tag { font-size: 12px; color: var(--text-secondary); }
  .task-tags .task-tag + .task-tag { margin-left: 8px; }

  /* The rename field stands where the title was and keeps its type, so the row
     does not jump when the editor opens. Only the frame says it is editable:
     matching the title's own size and weight is what makes this read as editing
     the row rather than as a form appearing inside it. */
  .task-title-edit {
    width: 100%;
    font-size: 13px;
    font-weight: 500;
    padding: 1px 6px;
    /* Cancels the 5px 10px from app.css, which would push the row taller than its
       neighbours for as long as the editor is open. */
    margin: -2px 0;
  }



  /* A blocked task is dimmed but readable: it stays in the list so it is not
     forgotten. Only the contents are dimmed; the priority bars keep their weight. */
  .task-row.blocked .task-main,
  .task-row.blocked .task-meta { opacity: .55; }
  .task-row.blocked .task-check { cursor: not-allowed; }

  .task-blocked-by {
    font-size: 11px;
    color: var(--text-secondary);
    margin-top: 2px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* Deliberately louder than .task-blocked-by: being blocked is a passive state to
     read, while blocking others is a call to act — this is the row to pick up. */
  .task-unblocks {
    font-size: 11px;
    color: var(--accent);
    margin-top: 2px;
  }

  .task-desc {
    font-size: 12px;
    color: var(--text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    margin-top: 1px;
  }

  .task-meta {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-shrink: 0;
  }

  /* Fixed widths, so categories and dates each stand in a column of their own. */
  .task-meta .cat-label { width: 112px; }
  .cat-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  .due {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
    white-space: nowrap;
  }
  .task-meta .due { min-width: 100px; text-align: right; }
  .due.overdue { color: var(--time); }

  .chip-sub {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 4px;
    border: none;
    background: transparent;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
  }
  .chip-sub:hover { background: transparent; color: var(--text-primary); }
  .chip-sub.subs-done { color: var(--success); }
  .chevron { display: inline-flex; transition: transform 0.12s; }
  .chip-sub.open .chevron { transform: rotate(90deg); }

  /* "Add a subtask" on a task that has none: there when the row is being looked
     at, not repeated down the whole list. */
  .chip-sub:not(.has-subs):not(.open) { opacity: 0; }
  .task-row:hover .chip-sub,
  .task-row:focus-within .chip-sub,
  .task-row.kb-focused .chip-sub { opacity: 1; }

  /* Narrow window: the category keeps its colour and gives its name to the title. */
  @media (max-width: 860px) {
    .task-meta .cat-label { width: 88px; }
    .task-meta .due { min-width: 88px; }
    .composer-hint.idle { display: none; }

    /* The search gets a line of its own, so the main button stays on the first. */
    .count { display: none; }
    .head-search { order: 1; flex-basis: 100%; max-width: none; }
    .head-tabs { order: 2; }
  }

  /* Only History still uses .task-actions, and there it is a single
     button per row. The active list moved its six actions into the row's context
     menu (v0.9.98) — hover-only made them undiscoverable and unreachable from the
     keyboard, which a one-button row does not suffer from nearly as much. */
  .task-actions {
    display: flex;
    gap: 1px;
    flex-shrink: 0;
    opacity: 0;
    transition: opacity 0.12s;
  }

  .task-row:focus-within .task-actions,
  .task-row:hover .task-actions {
    opacity: 1;
  }

  /* The subtasks panel / AI preview below the row */
  .task-sub-panel {
    list-style: none;
    padding: 8px 4px 12px 59px;
    border-bottom: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  /* The checklist belongs to the row above it: no line between them, and no box
     around a few short lines. The frame comes back when there is something to edit,
     and stays on an empty one: without it there is no sign of a field at all. */
  .task-row:has(+ .task-sub-panel) { border-bottom-color: transparent; }

  /* 52px and the editor's own 7px put the text under the title. */
  .task-sub-panel.checklist { padding: 0 4px 10px 52px; }

  .checklist:not(.blank) :global(.checklist-editor:not(:hover, :focus-within)) {
    border-color: transparent;
    background: transparent;
  }

  .sub-preview {
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-width: 560px;
    padding: 12px 16px;
    border: 1px dashed var(--border);
    border-radius: var(--radius);
  }

  .sub-preview-actions { display: flex; gap: 8px; }

  .sub-line {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
  }

  /* The checklist rows moved into ChecklistEditor: striking through completed
     items and the field styling live there now. .sub-line remains — it is used
     by the AI suggestion rows above. */

  .history .task-title { color: var(--text-secondary); font-weight: 400; }

  .view-hint {
    margin: 0 0 16px;
    color: var(--text-secondary);
  }

  .empty-first {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    padding: 96px 16px;
  }

  .empty-first strong {
    font-size: 18px;
    font-weight: 500;
    color: var(--text-primary);
  }
</style>
