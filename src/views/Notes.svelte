<script lang="ts">
  import { onMount, onDestroy, untrack } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { noteStore } from "../lib/stores/notes.svelte";
  import { taskStore } from "../lib/stores/tasks.svelte";
  import { projectStore } from "../lib/stores/projects.svelte";
  import { pinnedStore } from "../lib/stores/pinned.svelte";
  import { api } from "../lib/api/tauri";
  import { extractWikiLinks, renderMarkdown } from "../lib/markdown";
  import { t, tErr, i18n } from "../lib/i18n.svelte";
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { save as saveDialog } from "@tauri-apps/plugin-dialog";
  import Icon from "../lib/components/Icon.svelte";
  import VoiceButton from "../lib/components/VoiceButton.svelte";
  import Select from "../lib/components/Select.svelte";
  import AskNotes from "../lib/components/AskNotes.svelte";
  import ContextMenu, { type MenuItem } from "../lib/components/ContextMenu.svelte";
  import type { Note, NoteRevision, UpdateNotePayload } from "../lib/types";
  import { describeError, runEach } from "../lib/guard";
  import { backdropClose } from "../lib/backdrop";
  import { localDateKey, toLocalInput, localeTag } from "../lib/datetime";
  import { stampLabel } from "../lib/taskDates";
  import { isControl, isTypingTarget, actionForKey, nextIndex, reconcileIndex } from "../lib/listnav";
  import { loadUiState, saveUiState, restoreOneOf } from "../lib/uistate";
  type EditorExports = { focus: () => void; formatBold: () => void; formatItalic: () => void; formatCode: () => void; formatHeading: () => void; formatChecklist: () => void; formatWikiLink: () => void; formatQuote: () => void; formatOrderedList: () => void; formatLink: () => void; insertTable: () => void; replaceRange: (from: number, to: number, text: string, expected: string) => boolean; insertAtCursor: (text: string) => void };
  let editorRef: EditorExports | undefined = $state();

  let selectedId: string | null = $state(null);
  let editTitle = $state("");
  let editContent = $state("");
  let editTags: string[] = $state([]);
  let editLinkedTaskId: string | null = $state(null);
  let editProjectId: string | null = $state(null);
  // Reminder: datetime-local holds local time, "" means no reminder.
  let editReminderAt = $state("");
  let tagInput = $state("");
  let saveTimeout: ReturnType<typeof setTimeout> | null = null;
  let saving = $state(false);
  let renameToast: string | null = $state(null);
  let renameToastTimeout: ReturnType<typeof setTimeout> | null = null;
  let zenMode = $state(false);
  // The list and the Trash are mutually exclusive, like the segmented toggle in Tasks.
  let listSubView = $state<"notes" | "trash">("notes");
  // "tiles" is an overview of ALL notes across the full width, with the editor
  // hidden: the list pane is 210px, and a grid of previews cannot live there.
  // Clicking a tile opens the note and returns to the list view — the grid is a
  // gallery you pick from, not a place to work in.
  let noteViewMode = $state<"list" | "tiles">(
    restoreOneOf(loadUiState().noteViewMode, ["list", "tiles"] as const, "list"),
  );
  let showAsk = $state(false);

  $effect(() => { saveUiState({ noteViewMode: noteViewMode }); });

  // Tiles apply to the notes themselves only. Derived rather than checked in
  // three places, so the list pane, the grid and the editor cannot disagree
  // about which mode is showing.
  // A note opened from the grid stays in the tiles layout: shown full width with
  // the list pane hidden, and closing it returns to the grid.
  //
  // The first version switched back to "list" instead, dropping the user into the
  // narrow-pane layout they had deliberately left — the grid exists precisely to
  // read a note with the whole window.
  let tileNoteOpen = $state(false);

  // Tiles apply to the notes themselves only. Derived rather than checked in
  // three places, so the list pane, the grid and the editor cannot disagree
  // about which mode is showing.
  const tilesView = $derived(noteViewMode === "tiles" && listSubView === "notes" && !zenMode);
  // The grid itself: not while one of its notes is open full width.
  const tilesMode = $derived(tilesView && !tileNoteOpen);


  // A preview for a tile: the note's text without markdown noise, trimmed to a
  // few lines. Headings, emphasis and link syntax are stripped rather than
  // rendered — a tile is a glance, and "## " in it reads as a typo.
  function tilePreview(content: string): string {
    return content
      .replace(/^```[\s\S]*?```$/gm, "")
      .replace(/^\s*#{1,6}\s+/gm, "")
      .replace(/!\[[^\]]*\]\([^)]*\)/g, "")
      .replace(/\[\[([^\]]+)\]\]/g, "$1")
      .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
      .replace(/[*_`>]/g, "")
      .split("\n")
      .map(l => l.trim())
      .filter(Boolean)
      .join(" ")
      .slice(0, 300);
  }

  // Opening from a tile IS selecting a note — it must go through selectNote, not
  // reimplement a part of it.
  //
  // The first version only assigned selectedId, and that was wrong twice over.
  // The editor renders editTitle/editContent, which stayed on the PREVIOUS note,
  // so a tile opened somebody else's text; and scheduleSave then took
  // id = selectedId (the new note) with editContent (the old one) and wrote the
  // old text over the note just opened. A display bug on the surface, data loss
  // underneath.
  //
  // Every deliberate opening comes through here: from the Trash or the tiles the
  // editor is not on screen, and selecting alone would look like nothing happened.
  async function openNote(note: Note) {
    listSubView = "notes";
    if (!(await selectNote(note))) return;
    tileNoteOpen = noteViewMode === "tiles";
  }

  function backToTiles() {
    tileNoteOpen = false;
  }

  // The flag is only meaningful while the tiles view is on and a note is open.
  // Without this it survives switching to the list (where it would hide the pane
  // for no reason) and deleting the open note (leaving an empty full-width
  // editor with a "back to tiles" button and nothing else).
  $effect(() => {
    if (noteViewMode !== "tiles" || listSubView !== "notes" || !selectedId) {
      tileNoteOpen = false;
    }
  });

  const selected = $derived(noteStore.notes.find(n => n.id === selectedId) ?? null);
  const otherTitles = $derived(noteStore.notes.filter(n => n.id !== selectedId).map(n => n.title));

  // The notes list filter
  let noteFilter = $state("");
  let filterTag = $state("");
  let filterProjectId = $state("");
  const allTags = $derived([...new Set(noteStore.notes.flatMap(n => n.tags))].sort());
  // Pinned notes always come first, and stably: otherwise the order within a group
  // would jump around for equal pinned values. Array.prototype.sort is guaranteed
  // stable since ES2019, so the backend's order (updated_at DESC) is preserved
  // inside each group.
  const filteredNotes = $derived(noteStore.notes.filter(n => {
    if (noteFilter && !n.title.toLowerCase().includes(noteFilter.toLowerCase())) return false;
    if (filterTag && !n.tags.includes(filterTag)) return false;
    if (filterProjectId && n.project_id !== filterProjectId) return false;
    return true;
  }).sort((a, b) => Number(b.pinned) - Number(a.pinned)));

  async function togglePin(note: Note, e: MouseEvent) {
    e.stopPropagation(); // clicking the pin button must not open the note
    await noteStore.update(note.id, { pinned: !note.pinned });
  }

  // --- Multi-select for notes, following the one for tasks: the same pattern,
  // where Ctrl toggles a row and Shift selects a range from the last selected row
  // in the order of the visible (filtered) list.
  let selectedNoteIds = $state<Set<string>>(new Set());
  let lastSelectedNoteId: string | null = $state(null);
  let bulkNotesBusy = $state(false);
  let bulkNotesProjectId = $state("");

  $effect(() => {
    const visible = new Set(filteredNotes.map(n => n.id));
    if ([...selectedNoteIds].some(id => !visible.has(id))) {
      selectedNoteIds = new Set([...selectedNoteIds].filter(id => visible.has(id)));
    }
  });

  function toggleNoteSelect(note: Note, e: MouseEvent) {
    const ids = filteredNotes.map(n => n.id);
    if (e.shiftKey && lastSelectedNoteId) {
      const from = ids.indexOf(lastSelectedNoteId);
      const to = ids.indexOf(note.id);
      if (from >= 0 && to >= 0) {
        const [lo, hi] = from < to ? [from, to] : [to, from];
        const next = new Set(selectedNoteIds);
        for (let i = lo; i <= hi; i++) next.add(ids[i]);
        selectedNoteIds = next;
        return;
      }
    }
    const next = new Set(selectedNoteIds);
    if (next.has(note.id)) next.delete(note.id); else next.add(note.id);
    selectedNoteIds = next;
    lastSelectedNoteId = note.id;
  }

  function onNoteRowClick(e: MouseEvent, note: Note) {
    if (e.ctrlKey || e.metaKey || e.shiftKey) {
      e.preventDefault();
      toggleNoteSelect(note, e);
      return;
    }
    selectNote(note);
  }

  function clearNoteSelection() {
    selectedNoteIds = new Set();
    lastSelectedNoteId = null;
  }

  // Notes that failed stay selected, with the reason in the banner. Returns the others.
  async function bulkNotes(op: (id: string) => Promise<unknown>): Promise<string[]> {
    const ids = [...selectedNoteIds];
    const { failed, error } = await runEach(ids, op);
    await noteStore.load();
    if (error) await noteStore.guarded(() => Promise.reject(error));
    clearNoteSelection();
    selectedNoteIds = new Set(failed);
    return ids.filter(id => !failed.includes(id));
  }

  async function bulkDeleteNotes() {
    bulkNotesBusy = true;
    try {
      const open = selectedId;
      const deleted = await bulkNotes(id => api.deleteNote(id));
      if (open && selectedId === open && deleted.includes(open)) selectedId = null;
    } finally {
      bulkNotesBusy = false;
    }
  }

  async function bulkMoveNotesToProject() {
    if (!bulkNotesProjectId) return;
    bulkNotesBusy = true;
    try {
      const project_id = bulkNotesProjectId === "none" ? null : bulkNotesProjectId;
      await bulkNotes(id => api.updateNote(id, { project_id }));
      bulkNotesProjectId = "";
    } finally {
      bulkNotesBusy = false;
    }
  }

  // Notes referring to the current one via [[title]] (case-insensitively).
  const backlinks = $derived.by<Note[]>(() => {
    if (!selectedId) return [];
    const title = editTitle.trim().toLowerCase();
    if (!title) return [];
    return noteStore.notes.filter(n =>
      n.id !== selectedId && extractWikiLinks(n.content).some(l => l.toLowerCase() === title)
    );
  });

  function findByTitle(title: string): Note | null {
    const key = title.trim().toLowerCase();
    return noteStore.notes.find(n => n.title.trim().toLowerCase() === key) ?? null;
  }

  // What the open note held when it was last read or written. The editor differs from it
  // exactly when there is something to save.
  let stored = { title: "", content: "" };
  const dirty = () => editTitle !== stored.title || editContent !== stored.content;

  // Only the changed field is sent: the quick window writes to the same note.
  async function writeNote(): Promise<boolean> {
    const id = selectedId;
    let ok = true;
    if (id && dirty()) {
      const patch: UpdateNotePayload = {};
      if (editTitle !== stored.title) patch.title = editTitle;
      if (editContent !== stored.content) patch.content = editContent;
      ok = await noteStore.update(id, patch);
      if (ok && selectedId === id) {
        if (patch.title !== undefined) {
          stored.title = patch.title;
          rememberRename(id, patch.title);
        }
        if (patch.content !== undefined) stored.content = patch.content;
        // Typed, or typed back, while the write was on its way.
        if (dirty() && !saveTimeout) scheduleSave();
      }
    }
    if (!saveTimeout) saving = false;
    return ok;
  }

  // Writes what is typed right now, after any write already on its way. False means the
  // text is still only on the screen, and the note must not be left.
  let saveRun: Promise<boolean> = Promise.resolve(true);
  function flushPendingSave(): Promise<boolean> {
    if (saveTimeout) clearTimeout(saveTimeout);
    saveTimeout = null;
    saveRun = saveRun.then(writeNote);
    return saveRun;
  }

  // The title that links in the other notes point to. They follow only when the title
  // is finished (the field is left, another note or section is opened): autosave would
  // rename them to every half-typed word, and a half-typed title may be another note's.
  let linkedTitle = "";
  let titleRun: Promise<boolean> = Promise.resolve(true);

  // The application may be closed before the field is left. The old title is therefore
  // kept outside memory, and the links are finished on the next visit.
  function pendingRenames(): Record<string, string> {
    const saved: unknown = loadUiState().pendingRenames;
    if (typeof saved !== "object" || saved === null) return {};
    return Object.fromEntries(Object.entries(saved).filter(([, title]) => typeof title === "string"));
  }

  function rememberRename(id: string, title: string) {
    const { [id]: _drop, ...rest } = pendingRenames();
    const same = title.trim().toLowerCase() === linkedTitle.trim().toLowerCase();
    saveUiState({ pendingRenames: same || !linkedTitle.trim() ? rest : { ...rest, [id]: linkedTitle } });
  }

  async function finishPendingRenames() {
    for (const [id, from] of Object.entries(pendingRenames())) {
      const note = noteStore.notes.find(n => n.id === id);
      // Another note took the old title since then: the links are its own now.
      if (note?.title.trim() && !findByTitle(from)) {
        await noteStore.guarded(() => renameLinks(id, from, note.title.trim()));
      } else {
        const { [id]: _drop, ...rest } = pendingRenames();
        saveUiState({ pendingRenames: rest });
      }
    }
  }

  // One at a time: leaving the field by clicking another note asks for it twice.
  function finishTitle(): Promise<boolean> {
    titleRun = titleRun.then(async () => {
      if (!(await flushPendingSave())) return false;
      const id = selectedId;
      const title = editTitle.trim();
      if (id && title && title.toLowerCase() !== linkedTitle.trim().toLowerCase()) {
        // The note itself is saved by now; failed links are tried again next time.
        await noteStore.guarded(() => renameLinks(id, linkedTitle, title));
      }
      return true;
    });
    return titleRun;
  }

  async function renameLinks(id: string, from: string, to: string) {
    const count = from.trim() ? await api.renameNoteLinks(from, to) : 0;
    if (selectedId === id) linkedTitle = to;
    const { [id]: _drop, ...rest } = pendingRenames();
    saveUiState({ pendingRenames: rest });
    if (count > 0) {
      await noteStore.load();
      if (renameToastTimeout) clearTimeout(renameToastTimeout);
      renameToast = t("Обновлено ссылок: {n}", { n: count });
      renameToastTimeout = setTimeout(() => { renameToast = null; }, 4000);
    }
  }

  onDestroy(() => {
    void finishTitle().then((ok) => {
      if (!ok && selectedId) noteStore.keepDraft({ id: selectedId, title: editTitle, content: editContent });
    });
  });

  // Remembered on selection rather than through an $effect on selectedId: deleting
  // a note sets selectedId to null, and an effect would then erase the memory
  // instead of leaving the previous note to be reopened next time.
  //
  // False means the open note could not be saved and stays open.
  async function selectNote(note: Note): Promise<boolean> {
    if (!(await finishTitle())) return false;
    // Typed while the links were being renamed.
    if (dirty() && !(await flushPendingSave())) return false;
    saveUiState({ noteId: note.id });
    // The row was drawn before that: its text may still hold the old links, and
    // autosave would write them back.
    note = noteStore.notes.find((n) => n.id === note.id) ?? note;
    const draft = noteStore.takeDraft(note.id);
    selectedId = note.id;
    stored = { title: note.title, content: note.content };
    linkedTitle = pendingRenames()[note.id] ?? note.title;
    editTitle = draft?.title ?? note.title;
    editContent = draft?.content ?? note.content;
    showMeta(note);
    editReminderAt = note.reminder_at ? toLocalInput(note.reminder_at) : "";
    linkSuggesting = false;
    linkSuggestions = null;
    selectionMenu = null;
    selectionResult = null;
    // An answer about the previous note must not arrive in this one.
    selectionBusy = false;
    selectionRequestId = null;
    closeSummary();
    extractRequestId = null;
    extractingTasks = false;
    extractedTasks = null;
    if (dirty()) scheduleSave();
    return true;
  }

  function showMeta(note: Note) {
    editTags = [...note.tags];
    editLinkedTaskId = note.linked_task_id;
    editProjectId = note.project_id;
  }

  // The open note also changes from outside: the quick window, a bulk move, renamed links.
  // A field the user has edited keeps the user's text.
  $effect(() => {
    const note = selected;
    if (!note) return;
    untrack(() => {
      if (editTitle === stored.title) editTitle = note.title;
      if (editContent === stored.content) editContent = note.content;
      stored = { title: note.title, content: note.content };
      showMeta(note);
    });
  });

  // CodeMirror changes editContent directly through bind:value (with no oninput
  // hook), so autosave hangs off an $effect.
  $effect(() => {
    editContent;
    untrack(() => { if (dirty()) scheduleSave(); });
  });

  async function openWikiLink(title: string) {
    const existing = findByTitle(title);
    if (existing) {
      selectNote(existing);
      return;
    }
    const created = await noteStore.create({ title, content: "" });
    if (created) selectNote(created);
  }

  async function openDailyNote() {
    // The request can arrive before this screen has loaded anything, and an empty list
    // would mean a second note for today.
    await noteStore.load();
    const today = new Date();
    const title = localDateKey(today);
    const existing = findByTitle(title);
    if (existing) { openNote(existing); return; }
    // Yesterday's date
    const yesterday = new Date(today);
    yesterday.setDate(yesterday.getDate() - 1);
    const created = await noteStore.create({ title, content: `[[${localDateKey(yesterday)}]]\n\n` });
    if (created) openNote(created);
  }

  // Opening a note on a signal from global search (Ctrl+K) or from the answer's
  // sources in "Ask my notes".
  //
  // The signal is cleared only once the note has actually been found. Clearing it
  // unconditionally lost the request whenever this section had just mounted and
  // noteStore.notes was still empty — the effect ran, found nothing, and threw the
  // id away before the list arrived. Ctrl+K mostly hid the bug because the user
  // was usually already in Notes; asking from another section hits it every time.
  // Keeping the id lets the effect re-run when the list loads.
  $effect(() => {
    const id = noteStore.focusNoteId;
    if (!id) return;
    const note = noteStore.notes.find(n => n.id === id);
    if (!note) return;
    untrack(() => void openNote(note));
    noteStore.clearFocus();
  });

  // The "open today's note" signal (Ctrl+D from another section).
  $effect(() => {
    if (!noteStore.dailyRequested) return;
    noteStore.clearDaily();
    untrack(() => void openDailyNote());
  });

  // "New note" from the palette.
  $effect(() => {
    if (!noteStore.createRequested) return;
    noteStore.clearCreate();
    untrack(() => void newNote());
  });

  async function newNote() {
    const note = await noteStore.create({ title: t("Без названия"), content: "" });
    if (note) openNote(note);
  }

  function scheduleSave() {
    if (!selectedId) return;
    if (saveTimeout) clearTimeout(saveTimeout);
    saving = true;
    saveTimeout = setTimeout(() => void flushPendingSave(), 800);
  }

  // Tags and the task link are saved immediately (no debounce).
  // The reminder is saved on its own: a button on its notification changes it too, and
  // sending it along with every tag would put the old time back.
  async function saveReminder() {
    if (!selectedId) return;
    await noteStore.update(selectedId, {
      reminder_at: editReminderAt ? new Date(editReminderAt).toISOString() : null,
    });
  }

  const storedReminder = $derived(noteStore.notes.find((n) => n.id === selectedId)?.reminder_at ?? null);
  $effect(() => {
    editReminderAt = storedReminder ? toLocalInput(storedReminder) : "";
  });

  // Only the changed field: the others may have been changed elsewhere meanwhile.
  async function saveMeta(patch: UpdateNotePayload) {
    if (!selectedId) return;
    await noteStore.update(selectedId, patch);
  }

  function addTag() {
    const t = tagInput.trim();
    if (t && !editTags.includes(t)) {
      editTags = [...editTags, t];
      saveMeta({ tags: editTags });
    }
    tagInput = "";
  }

  function removeTag(tag: string) {
    editTags = editTags.filter(t => t !== tag);
    saveMeta({ tags: editTags });
  }

  function onTagKeydown(e: KeyboardEvent) {
    if (e.key === "Enter") { e.preventDefault(); addTag(); }
  }

  async function deleteSelected() {
    if (!selectedId) return;
    // A deferred save of a note being deleted is pointless — we just clear the timer.
    if (saveTimeout) { clearTimeout(saveTimeout); saveTimeout = null; }
    saving = false;
    // The revisions panel may have been open on this very note. Its revisions now
    // survive the Trash (they are only dropped by purge), but the note itself
    // leaves the list, so the panel has nothing left to point at — close it.
    revisionsOpen = false;
    viewingRevisionId = null;
    if (!(await noteStore.remove(selectedId))) {
      if (dirty()) scheduleSave();
      return;
    }
    selectedId = null;
    stored = { title: "", content: "" };
    editTitle = "";
    editContent = "";
    editTags = [];
    editLinkedTaskId = null;
  }

  // Zen mode: a fullscreen editor with no list or meta panel, toggled by
  // Ctrl+Shift+Z (not one of the rebindable KEYBIND_ACTIONS — it is local to the
  // Notes section rather than global navigation) and left with Escape. Selecting
  // another note or leaving the section closes the mode silently via the $effect
  // below, otherwise one could get "stuck" in zen with someone else's note.
  function toggleZen() {
    zenMode = !zenMode;
  }
  // One window listener for the whole screen, not two: zen mode and list navigation
  // both watch Escape, and two independent handlers would have raced over it.
  function onZenKeydown(e: KeyboardEvent) {
    // An open window or menu owns the keyboard: the list behind it must not move.
    if (showAsk || noteMenu) return;
    if (revisionsOpen || summarizing || summaryResult) {
      if (e.key === "Escape" && !e.defaultPrevented) { closeRevisions(); closeSummary(); }
      return;
    }
    if (e.ctrlKey && e.shiftKey && e.code === "KeyZ" && selected) {
      e.preventDefault();
      toggleZen();
      return;
    }
    if (e.key === "Escape" && zenMode) {
      zenMode = false;
      return;
    }
    // Checked AFTER zen: in zen mode Escape leaves zen, not the note. Otherwise
    // one Escape would undo two states at once and the note would vanish from
    // under the user.
    if (e.key === "Escape" && tileNoteOpen) {
      backToTiles();
      return;
    }
    onListKeydown(e);
  }

  // --- Keyboard navigation over the list (v0.9.77) ---
  //
  // The cursor is a separate thing from `selectedId`: moving it must not open a
  // note, or every j/k would fire a load and a debounced save cycle. Enter opens.
  let focusedIndex = $state(-1);

  // Following the row through re-sorts: pinning or renaming a note reorders the
  // list, and a bare index would silently point at a different note afterwards.
  let focusedId: string | null = $state(null);
  $effect(() => {
    const ids = filteredNotes.map(n => n.id);
    const next = reconcileIndex(focusedId, ids, focusedIndex);
    if (next !== focusedIndex) focusedIndex = next;
    focusedId = next >= 0 ? ids[next] : null;
  });

  let cursorFrom: Element | null = null;

  function moveFocus(delta: number) {
    cursorFrom = document.activeElement;
    const next = nextIndex(focusedIndex, delta, filteredNotes.length);
    focusedIndex = next;
    focusedId = next >= 0 ? filteredNotes[next].id : null;
    if (next >= 0) {
      // The row must be brought into view; "nearest" scrolls the minimum amount, so
      // stepping down a long list does not jerk the row to the middle each time.
      const el = document.querySelector<HTMLElement>(`[data-note-index="${next}"]`);
      el?.scrollIntoView({ block: "nearest" });
    }
  }

  // Delete goes through selectNote first, on purpose: deleteSelected() also cancels
  // the pending autosave and closes the revisions panel, and those must apply to the
  // note actually being deleted. Deleting straight from the row would leave a
  // debounced save in flight for a note that is on its way to the Trash.
  async function deleteFocused(note: Note) {
    if (await selectNote(note)) await deleteSelected();
  }

  function onListKeydown(e: KeyboardEvent) {
    // The Trash has no cursor: its rows have no "open", and Delete there would mean
    // purging forever — too destructive to sit under a bare keystroke.
    if (listSubView !== "notes" || zenMode) return;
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

    const note = focusedIndex >= 0 ? filteredNotes[focusedIndex] : null;
    if (!note) return;
    // Space opens too: a note has nothing to "complete", and leaving it unhandled
    // would scroll the page instead.
    if (action === "open" || action === "complete") {
      if (isControl(document.activeElement, cursorFrom)) return;
      e.preventDefault();
      openNote(note);
    } else if (action === "delete") {
      e.preventDefault();
      deleteFocused(note);
    }
  }
  $effect(() => {
    if (!selectedId) zenMode = false;
  });

  // The date locale follows the chosen language rather than being hardcoded to
  // "ru-RU": otherwise dates would stay Russian in an English interface. Elsewhere
  // the project formats through `[]`, i.e. the system locale; here the chosen
  // language is what matters, because it may have been switched by hand.
  function formatDate(iso: string) {
    return new Date(iso).toLocaleDateString(localeTag(i18n.lang),
      { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
  }

  const stamp = (iso: string) => stampLabel(iso, new Date(), i18n.lang);

  const projectOf = (note: Note) => projectStore.projects.find(p => p.id === note.project_id) ?? null;

  // Three places a note can be looked for, in one switch. They used to be two
  // toggles stacked on each other, and the second one vanished with the first.
  function showNotes(mode: "list" | "tiles") {
    listSubView = "notes";
    noteViewMode = mode;
  }

  // Without an editor beside it the list has the whole width to itself.
  const wideList = $derived(listSubView === "trash" || noteStore.notes.length === 0);

  // --- AI auto-linking: "Suggest links" ---
  let aiEnabled = $state(false);
  let linkSuggesting = $state(false);
  let linkSuggestions: { noteId: string; titles: string[]; error: string | null } | null = $state(null);

  async function suggestLinks() {
    if (!selectedId) return;
    linkSuggesting = true;
    linkSuggestions = null;
    try {
      await api.aiSuggestLinks(selectedId);
    } catch (e) {
      linkSuggesting = false;
      linkSuggestions = { noteId: selectedId, titles: [], error: String(e) };
    }
  }

  function acceptLinkSuggestion(title: string) {
    const sep = editContent && !editContent.endsWith("\n") ? "\n" : "";
    editContent = `${editContent}${sep}[[${title}]]`; // saving happens via the $effect on editContent
    linkSuggestions = linkSuggestions
      ? { ...linkSuggestions, titles: linkSuggestions.titles.filter(t => t !== title) }
      : null;
  }

  // --- AI on an editor selection: select text -> an action menu appears beside it
  // -> the model proposes a replacement -> confirm or cancel. The same
  // suggest-then-confirm pattern as auto-linking above, only with a choice among
  // four actions and a preview of the result instead of a list of chips.
  type SelectionMenu = { text: string; from: number; to: number; left: number; top: number };
  type SelectionAction = "rewrite" | "shorten" | "expand" | "grammar";
  const SELECTION_ACTION_LABELS: Record<SelectionAction, string> = $derived({
    rewrite: t("Переписать"), shorten: t("Сократить"), expand: t("Развернуть"), grammar: t("Грамматика"),
  });
  let selectionMenu: SelectionMenu | null = $state(null);
  let selectionBusy = $state(false);
  let selectionResult: { requestId: string; text: string; error: string | null } | null = $state(null);
  let selectionRequestId: string | null = null;

  function onEditorSelectionChange(sel: SelectionMenu | null) {
    // While a request is in flight or a result is shown, the selection menu must
    // not jump to a new range under the cursor.
    if (selectionBusy || selectionResult) return;
    selectionMenu = sel;
  }

  async function runSelectionAction(action: SelectionAction) {
    if (!selectionMenu || !aiEnabled) return;
    const requestId = crypto.randomUUID();
    selectionRequestId = requestId;
    selectionBusy = true;
    selectionResult = null;
    try {
      await api.aiEditSelection(requestId, selectionMenu.text, action);
    } catch (e) {
      selectionBusy = false;
      selectionResult = { requestId, text: "", error: String(e) };
    }
  }

  function acceptSelectionResult() {
    if (!selectionMenu || !selectionResult || selectionResult.error) return;
    const { from, to, text } = selectionMenu;
    if (!editorRef?.replaceRange(from, to, selectionResult.text, text)) {
      selectionResult = { ...selectionResult, error: t("Текст изменился, пока ИИ отвечал. Выделите его заново.") };
      return;
    }
    selectionMenu = null;
    selectionResult = null;
  }

  function dismissSelectionResult() {
    selectionResult = null;
    selectionMenu = null;
  }

  // --- AI note summary: a small window with 3-5 bullet points, where clicking the
  // text copies it to the clipboard and closes the window. A read-only result with
  // no confirm-into-document step (unlike auto-linking or AI on a selection): the
  // summary is not inserted into the note, it is simply there to be copied
  // anywhere — a chat, another note, a task.
  let summarizing = $state(false);
  let summaryResult: { requestId: string; text: string; error: string | null } | null = $state.raw(null);
  let summaryRequestId: string | null = null;
  let summaryCopied = $state(false);
  let summaryCopyFailed = $state(false);

  async function summarizeNote() {
    if (!selected) return;
    const requestId = crypto.randomUUID();
    summaryRequestId = requestId;
    summarizing = true;
    summaryResult = null;
    summaryCopied = false;
    summaryCopyFailed = false;
    try {
      await api.aiSummarizeNote(requestId, editContent);
    } catch (e) {
      summarizing = false;
      summaryResult = { requestId, text: "", error: String(e) };
    }
  }

  async function copySummaryAndClose() {
    if (!summaryResult || summaryResult.error) return;
    try {
      const { writeText } = await import("@tauri-apps/plugin-clipboard-manager");
      await writeText(summaryResult.text);
    } catch {
      // The window stays: closed, it would take the text with it.
      summaryCopyFailed = true;
      return;
    }
    summaryCopied = true;
    const shown = summaryResult;
    setTimeout(() => { if (summaryResult === shown) closeSummary(); }, 400);
  }

  function closeSummary() {
    summaryRequestId = null;
    summarizing = false;
    summaryResult = null;
    summaryCopied = false;
    summaryCopyFailed = false;
  }

  // --- AI extraction of tasks from a note: suggest-then-confirm, like auto-linking
  // and the summary. The model only proposes a list; every task is created by an
  // explicit click (or all at once via "Accept all"), and nothing is created
  // automatically.
  let extractingTasks = $state(false);
  // A list of plain strings was replaced by rows with state: each item has its own
  // id, a checkbox and editable text.
  //
  // The key is an id rather than the text: the model often produces two similar
  // items, and the previous filter `items.filter(t => t !== title)` deleted both.
  //
  // The model's wording is almost always a draft ("call the workshop" instead of
  // "call the workshop and book Thursday"), so the text is edited right here,
  // before creation, rather than afterwards through the task modal.
  type ExtractedTask = { id: string; title: string; checked: boolean };
  type ExtractedState = { requestId: string; items: ExtractedTask[]; error: string | null };
  let extractedTasks = $state<ExtractedState | null>(null);
  let extractRequestId: string | null = null;
  let creatingExtractedTask = $state(false);

  const extractedChecked = $derived(
    extractedTasks?.items.filter((i: ExtractedTask) => i.checked && i.title.trim()) ?? [],
  );

  async function extractTasks() {
    if (!selected) return;
    const requestId = crypto.randomUUID();
    extractRequestId = requestId;
    extractingTasks = true;
    extractedTasks = null;
    try {
      await api.aiExtractTasks(requestId, editContent);
    } catch (e) {
      extractingTasks = false;
      extractedTasks = { requestId, items: [], error: String(e) };
    }
  }

  // Creates only what is ticked. Items leave the list as they are created, so an
  // operation interrupted halfway does not create duplicates when retried.
  async function createSelectedExtracted() {
    if (!extractedTasks || creatingExtractedTask) return;
    creatingExtractedTask = true;
    try {
      const { items } = extractedTasks;
      const project_id = editProjectId;
      await noteStore.guarded(async () => {
        for (const item of items) {
          const title = item.title.trim();
          if (!item.checked || !title) continue;
          await api.createTask({
            title, description: null, status: "Todo", priority: "Medium",
            category: "Other", deadline: null, tags: [], recurrence: "None",
            project_id,
          });
          extractedTasks = extractedTasks
            ? { ...extractedTasks, items: extractedTasks.items.filter((i) => i.id !== item.id) }
            : null;
        }
      });
      await taskStore.load();
      // An empty list closes itself: there is no point keeping a "0 of 0 created" panel.
      if (extractedTasks && extractedTasks.items.length === 0) extractedTasks = null;
    } finally {
      creatingExtractedTask = false;
    }
  }

  function toggleExtracted(id: string) {
    if (!extractedTasks) return;
    extractedTasks = {
      ...extractedTasks,
      items: extractedTasks.items.map((i) => (i.id === id ? { ...i, checked: !i.checked } : i)),
    };
  }

  function setExtractedTitle(id: string, title: string) {
    if (!extractedTasks) return;
    extractedTasks = {
      ...extractedTasks,
      items: extractedTasks.items.map((i) => (i.id === id ? { ...i, title } : i)),
    };
  }

  function toggleAllExtracted() {
    if (!extractedTasks) return;
    const allOn = extractedTasks.items.every((i) => i.checked);
    extractedTasks = {
      ...extractedTasks,
      items: extractedTasks.items.map((i) => ({ ...i, checked: !allOn })),
    };
  }

  function closeExtractedTasks() {
    extractedTasks = null;
  }

  // --- Note revisions ---
  let revisionsOpen = $state(false);
  let revisions: NoteRevision[] = $state([]);
  let viewingRevisionId: string | null = $state(null);
  let viewingRevisionContent = $state("");
  let revisionsBusy = $state(false);
  let revisionsError = $state("");

  // --- Exporting a note to HTML ---
  // Images are stored as files on disk (images_dir/<uuid>.<ext>) and resolved in the
  // editor through asset:// (convertFileSrc). An export must be a self-contained
  // file, so instead of asset:// we embed the images' contents as data: URIs
  // directly in the HTML.
  let exporting = $state(false);

  // The editor header's overflow menu. Anchored under the "…" button rather than
  // at a cursor position: it is opened by a click on a control, not by a right
  // click on a row, so it has to line up with that control on every open.
  let noteMenu = $state<{ x: number; y: number } | null>(null);

  function openNoteMenu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    // Left edge of the button, just below it. ContextMenu flips this back into
    // the window itself if the menu would not fit.
    noteMenu = { x: r.left, y: r.bottom + 4 };
  }

  // Built where it is used rather than inlined in the markup: the disabled flags
  // come from four separate in-flight states, and repeating those conditions in
  // the template is what made the icon row hard to read in the first place.
  const noteMenuItems: MenuItem[] = $derived([
    ...(aiEnabled ? [{
      label: t("ИИ предложит заметки для связи"),
      disabled: linkSuggesting,
      onSelect: suggestLinks,
    }] : []),
    { label: t("Версии заметки"), onSelect: openRevisions },
    ...(aiEnabled ? [
      { label: t("ИИ: резюме заметки"), disabled: summarizing, onSelect: summarizeNote },
      { label: t("ИИ: извлечь задачи из заметки"), disabled: extractingTasks, onSelect: extractTasks },
    ] : []),
    { label: t("Экспорт в HTML"), disabled: exporting, separated: true, onSelect: exportNoteAsHtml },
    { label: t("Удалить заметку"), danger: true, separated: true, onSelect: deleteSelected },
  ]);

  async function embedImages(html: string): Promise<string> {
    const filenames = new Set<string>();
    for (const m of html.matchAll(/<img[^>]+src="([^"]+)"/g)) {
      filenames.add(m[1]);
    }
    if (filenames.size === 0) return html;

    const imagesDir = await api.getImagesDir().catch(() => null);
    if (!imagesDir) return html;

    const replacements = new Map<string, string>();
    await Promise.all(
      [...filenames].map(async (filename) => {
        try {
          const assetUrl = convertFileSrc(`${imagesDir}/${filename}`);
          const res = await fetch(assetUrl);
          const blob = await res.blob();
          const dataUrl = await new Promise<string>((resolve, reject) => {
            const reader = new FileReader();
            reader.onload = () => resolve(reader.result as string);
            reader.onerror = reject;
            reader.readAsDataURL(blob);
          });
          replacements.set(filename, dataUrl);
        } catch {
          // the image is unavailable — the original src is left as is
        }
      })
    );

    let out = html;
    for (const [filename, dataUrl] of replacements) {
      out = out.split(`src="${filename}"`).join(`src="${dataUrl}"`);
    }
    return out;
  }

  function exportHtmlDocument(title: string, bodyHtml: string): string {
    const escapedTitle = title.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
    return `<!DOCTYPE html>
<html lang="${i18n.lang}">
<head>
<meta charset="UTF-8">
<title>${escapedTitle}</title>
<style>
  body { max-width: 780px; margin: 2rem auto; padding: 0 1.5rem; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; line-height: 1.6; color: #1a1a1a; }
  h1, h2, h3 { line-height: 1.3; }
  img { max-width: 100%; }
  pre { background: #f4f4f5; padding: 0.75rem 1rem; border-radius: 6px; overflow-x: auto; }
  code { background: #f4f4f5; padding: 0.15em 0.4em; border-radius: 4px; }
  pre code { background: none; padding: 0; }
  blockquote { border-left: 3px solid #d4d4d8; margin-left: 0; padding-left: 1rem; color: #52525b; }
  table { border-collapse: collapse; width: 100%; }
  th, td { border: 1px solid #d4d4d8; padding: 0.4rem 0.6rem; text-align: left; }
  a.wikilink { color: #6366f1; text-decoration: none; }
  @media print { body { margin: 0; } }
</style>
</head>
<body>
<h1>${escapedTitle}</h1>
${bodyHtml}
</body>
</html>
`;
  }

  async function exportNoteAsHtml() {
    if (!selected) return;
    exporting = true;
    const title = editTitle || selected.title;
    await noteStore.guarded(async () => {
      const rendered = renderMarkdown(editContent);
      const withImages = await embedImages(rendered);
      const html = exportHtmlDocument(title, withImages);
      const path = await saveDialog({
        defaultPath: `${(title || t("Без названия")).replace(/[/\\:*?"<>|]/g, "_")}.html`,
        filters: [{ name: "HTML", extensions: ["html"] }],
      });
      if (!path) return;
      await api.exportNoteHtml(path, html);
    });
    exporting = false;
  }

  async function openRevisions() {
    if (!selectedId) return;
    await flushPendingSave();
    revisionsOpen = true;
    revisionsError = "";
    viewingRevisionId = null;
    revisions = await api.getNoteRevisions(selectedId).catch(() => []);
  }

  function closeRevisions() {
    revisionsOpen = false;
    viewingRevisionId = null;
  }

  async function viewRevision(rev: NoteRevision) {
    viewingRevisionId = rev.id;
    viewingRevisionContent = await api.getNoteRevisionContent(rev.id).catch(() => "");
  }

  async function restoreRevision(rev: NoteRevision) {
    if (!selectedId) return;
    if (!confirm(t("Восстановить эту версию? Текущий текст тоже сохранится в версиях."))) return;
    revisionsBusy = true;
    revisionsError = "";
    try {
      const updated = await api.restoreNoteRevision(rev.id);
      if (selectedId === updated.id) {
        editContent = updated.content;
        stored.content = updated.content;
      }
      await noteStore.load();
      revisionsOpen = false;
    } catch (e) {
      revisionsError = describeError(e);
    } finally {
      revisionsBusy = false;
    }
  }

  onMount(() => {
    // Reopen the last note (v0.9.79), but only once the list has arrived and only
    // if nothing is selected yet: opening the section from global search or from
    // "today's note" sets selectedId first, and those requests must win over a
    // remembered one. A note deleted since last time simply does not open.
    noteStore.load().then(async () => {
      await finishPendingRenames();
      if (selectedId) return;
      const saved = loadUiState().noteId;
      const note = saved ? noteStore.notes.find(n => n.id === saved) : undefined;
      if (note) selectNote(note);
    });
    taskStore.load();
    pinnedStore.load();
    // Capability detection: with AI turned off the "Suggest links" button is hidden
    api.getSettings().then(s => aiEnabled = s.ai_provider !== "none").catch(() => {});
    const unlisteners: UnlistenFn[] = [];
    (async () => {
      unlisteners.push(await listen<{ note_id: string; titles: string[]; error: string | null }>("ai-links", (e) => {
        if (e.payload.note_id !== selectedId) return;
        linkSuggesting = false;
        linkSuggestions = { noteId: e.payload.note_id, titles: e.payload.titles, error: e.payload.error };
      }));
      unlisteners.push(await listen<{ request_id: string; result: string | null; error: string | null }>("ai-selection-result", (e) => {
        if (e.payload.request_id !== selectionRequestId) return; // a reply to an already closed or superseded request
        selectionBusy = false;
        selectionResult = { requestId: e.payload.request_id, text: e.payload.result ?? "", error: e.payload.error };
      }));
      unlisteners.push(await listen<{ request_id: string; result: string | null; error: string | null }>("ai-note-summary", (e) => {
        if (e.payload.request_id !== summaryRequestId) return;
        summarizing = false;
        summaryResult = { requestId: e.payload.request_id, text: e.payload.result ?? "", error: e.payload.error };
      }));
      unlisteners.push(await listen<{ request_id: string; items: string[]; error: string | null }>("ai-extract-tasks", (e) => {
        if (e.payload.request_id !== extractRequestId) return;
        extractingTasks = false;
        extractedTasks = {
          requestId: e.payload.request_id,
          // ticked by default: the usual case is accepting nearly everything rather
          // than picking items one by one
          items: e.payload.items.map((title) => ({ id: crypto.randomUUID(), title, checked: true })),
          error: e.payload.error,
        };
      }));
    })();
    return () => unlisteners.forEach(u => u());
  });
</script>

<svelte:window onkeydown={onZenKeydown} />

<div class="notes" class:tiles-mode={tilesMode} class:tile-note={tileNoteOpen && tilesView} class:wide-list={wideList && !zenMode}>
  <!-- The notes list -->
  <div class="list-pane">
    <div class="list-head">
      <h1 class="page-title">{t("Заметки")}</h1>
      <span class="muted list-count">
        {listSubView === "trash"
          ? t("В корзине: {n}", { n: noteStore.deletedNotes.length })
          : t("Всего: {n}", { n: noteStore.notes.length })}
      </span>
      <button class="btn-primary new-note" title={t("Новая заметка")} aria-label={t("Новая заметка")} onclick={newNote}><Icon name="plus" size={16} /></button>
      <input class="filter-input" bind:value={noteFilter} placeholder={t("Поиск...")} />
      <div class="seg seg-list">
        <button class:active={listSubView === "notes" && noteViewMode === "list"} onclick={() => showNotes("list")}>{t("Список")}</button>
        <button class:active={listSubView === "notes" && noteViewMode === "tiles"} onclick={() => showNotes("tiles")}>{t("Плитки")}</button>
        <button class:active={listSubView === "trash"} onclick={() => { listSubView = "trash"; noteStore.loadDeleted(); }}>{t("Корзина")}</button>
      </div>
      <!-- The Trash is a short list one restores from; the filters do not act on it. -->
      {#if listSubView === "notes"}
        <div class="filter-row">
          <select bind:value={filterTag} class="filter-select" aria-label={t("Теги")}>
            <option value="">{t("Все теги")}</option>
            {#each allTags as t}
              <option value={t}>#{t}</option>
            {/each}
          </select>
          <select bind:value={filterProjectId} class="filter-select" aria-label={t("Проект")}>
            <option value="">{t("Все проекты")}</option>
            {#each projectStore.active as p (p.id)}
              <option value={p.id}>{p.name}</option>
            {/each}
          </select>
        </div>
      {/if}
    </div>

    {#if selectedNoteIds.size > 0}
      <div class="bulk-notes-bar">
        <span class="bulk-notes-count">{t("{n} выбрано", { n: selectedNoteIds.size })}</span>
        <select bind:value={bulkNotesProjectId} disabled={bulkNotesBusy} title={t("Перенести в проект")}>
          <option value="" disabled selected>{t("В проект…")}</option>
          <option value="none">{t("Без проекта")}</option>
          {#each projectStore.active as p (p.id)}
            <option value={p.id}>{p.name}</option>
          {/each}
        </select>
        {#if bulkNotesProjectId}
          <button class="btn-sm" disabled={bulkNotesBusy} onclick={bulkMoveNotesToProject}>{t("Перенести")}</button>
        {/if}
        <button class="btn-sm btn-danger" disabled={bulkNotesBusy} onclick={bulkDeleteNotes}>{t("Удалить")}</button>
        <span style="flex:1;"></span>
        <button class="btn-icon" title={t("Снять выбор")} aria-label={t("Снять выбор")} onclick={clearNoteSelection}><Icon name="x" size={14} /></button>
      </div>
    {/if}

    {#if listSubView === "trash"}
      <p class="view-hint">{t("Заметку можно восстановить в любой момент, пока она не удалена навсегда")}</p>
      {#if noteStore.deletedNotes.length === 0}
        <div class="empty">{t("Корзина пуста")}</div>
      {:else}
        <ul class="note-list trash-list">
          {#each noteStore.deletedNotes as note (note.id)}
            <li class="note-row trashed">
              <div class="note-title">{note.title}</div>
              <span class="note-date">{stamp(note.updated_at)}</span>
              <button class="btn-sm" title={t("Восстановить")} onclick={() => noteStore.restore(note.id)}>{t("Восстановить")}</button>
              <button class="btn-icon btn-danger" title={t("Удалить навсегда")} aria-label={t("Удалить навсегда")} onclick={() => noteStore.purge(note.id)}><Icon name="trash" size={14} /></button>
            </li>
          {/each}
        </ul>
      {/if}
    {:else if noteStore.notes.length === 0}
      <div class="empty empty-first">
        <strong>{t("Заметок пока нет")}</strong>
        <span>{t("Начните с заметки дня или с чистого листа")}</span>
        <button onclick={openDailyNote}>{t("Заметка дня")}</button>
      </div>
    {:else if tilesMode}
      <!-- The grid beside this pane shows the notes, or says that none match. -->
    {:else if filteredNotes.length === 0}
      <div class="empty">{t("Нет заметок по фильтру")}</div>
    {:else}
      <ul class="note-list">
        {#each filteredNotes as note, i (note.id)}
          <li
            class="note-row"
            class:pinned={note.pinned}
            class:selected={selectedNoteIds.has(note.id)}
            class:kb-focused={focusedIndex === i}
            data-note-index={i}
          >
            <button class="note-item" class:active={selectedId === note.id} onclick={(e) => onNoteRowClick(e, note)}>
              <span class="note-line">
                <span class="note-title">{note.title}</span>
                <span class="note-date">{stamp(note.updated_at)}</span>
              </span>
              <span class="note-preview">{tilePreview(note.content)}</span>
            </button>
            <span class="row-actions">
              <button
                class="pin-btn"
                class:pinned={note.pinned}
                title={note.pinned ? t("Открепить") : t("Закрепить")}
                onclick={(e) => togglePin(note, e)}
              >
                <Icon name="pin" size={13} />
              </button>
              <!-- The "quick slot" — not to be confused with pinning above. The pin
                   raises a note to the top of the list, the bolt puts it under a
                   global hotkey. Different icons and different labels precisely
                   because the buttons sit next to each other. -->
              <button
                class="slot-btn"
                class:pinned={pinnedStore.is("note", note.id)}
                title={pinnedStore.is("note", note.id) ? t("Убрать из быстрого слота") : t("В быстрый слот (Ctrl+Shift+J)")}
                onclick={(e) => { e.stopPropagation(); pinnedStore.toggle("note", note.id); }}
              >
                <Icon name="zap" size={13} />
              </button>
            </span>
          </li>
        {/each}
      </ul>
    {/if}

    <!-- Asking lives here rather than only behind Ctrl+K: the question "where did I
         write about..." belongs to the section the notes are in, and a palette-only
         entry is invisible to anyone who does not already know the command exists. -->
    {#if listSubView === "notes"}
    <div class="list-foot">
      <button class="btn-ghost" onclick={openDailyNote}><Icon name="calendar" size={14} /> {t("Заметка дня")}</button>
      <button class="btn-ghost" onclick={() => showAsk = true}><Icon name="sparkles" size={14} /> {t("Спросить заметки")}</button>
    </div>
    {/if}
  </div>

  <!-- The editor. In zen mode the same markup becomes a fullscreen overlay via CSS
       (class:zen on .editor-pane) rather than a separate copy of the editor: two
       LiveMarkdownEditor instances over one bind:value would mean two independent
       CodeMirror states and undo histories for the very same text — the same class
       of bug that was fixed for switching between notes. -->
  <div class="editor-pane" class:zen={zenMode}>
    {#if tilesMode}
      <!-- The overview. It replaces the editor rather than sitting beside it:
           tiles need the full width, and the list pane is hidden in this mode
           (see .notes.tiles-mode), so nothing is competing for the room. -->
      {#if filteredNotes.length === 0}
        <div class="empty empty-editor">
          {noteStore.notes.length === 0 ? t("Нет заметок") : t("Нет заметок по фильтру")}
        </div>
      {:else}
        <div class="note-tiles">
          {#each filteredNotes as note (note.id)}
            <button class="note-tile" class:pinned={note.pinned} onclick={() => openNote(note)}>
              <span class="tile-head">
                <span class="tile-title">{note.title}</span>
                {#if note.pinned}<Icon name="pin" size={13} />{/if}
              </span>
              <span class="tile-preview">{tilePreview(note.content)}</span>
              <span class="tile-foot">
                {#if projectOf(note)}
                  <span class="cat-label" style="--cat: {projectOf(note)!.color}"><span class="tile-project">{projectOf(note)!.name}</span></span>
                {/if}
                <span class="tile-date">{stamp(note.updated_at)}</span>
              </span>
            </button>
          {/each}
        </div>
      {/if}
    {:else if !selected}
      <div class="empty empty-editor">{t("Выберите заметку или создайте новую")}</div>
    {:else}
      <div class="editor-head">
        <!-- Only when the note was opened from the grid: in the ordinary layout
             the list is right there, so there is nothing to go back TO. Escape
             does the same thing. -->
        {#if tileNoteOpen && tilesView}
          <button class="btn-ghost back-btn" title={t("К плиткам")} onclick={backToTiles}>
            <span class="back-chevron"><Icon name="chevron" size={14} /></span> {t("К плиткам")}
          </button>
        {/if}
        <span class="muted save-state">
          {saving ? t("Сохранение…") : t("Изменено {when}", { when: formatDate(selected.updated_at) })}
        </span>
        {#if renameToast}
          <span class="rename-toast">{renameToast}</span>
        {/if}
        <span style="flex:1;"></span>
        <!-- Six icons in a row used to sit directly under the three window buttons,
             at the same size and spacing: the two groups read as one strip and it
             was not clear which belonged to the note. Everything but zen mode now
             lives behind "…", which shows the actions as words — a hover-only
             panel was considered and rejected for the same reason the task row's
             icons were dropped in v0.9.98: it hides them from the keyboard and
             from anyone who does not happen to point at the right corner. -->
        {#if !zenMode}
          <button
            class="btn-icon note-more"
            title={t("Действия с заметкой")}
            aria-label={t("Действия с заметкой")}
            aria-haspopup="menu"
            onclick={openNoteMenu}
          ><Icon name="more" /></button>
        {/if}
        <!-- Zen stays outside the menu: it is the one action used while reading
             rather than while managing the note, and it has to toggle back from
             inside zen mode, where the rest of the header is hidden. -->
        <button class="btn-icon" title={zenMode ? t("Выйти из zen-режима (Esc)") : t("Zen-режим (Ctrl+Shift+Z)")} onclick={toggleZen}>
          <Icon name={zenMode ? "collapse" : "expand"} />
        </button>
      </div>

      <input class="title-input" bind:value={editTitle} oninput={scheduleSave} onchange={() => void finishTitle()} placeholder={t("Название")} aria-label={t("Название")} />

      {#if !zenMode}
        <div class="editor-side">
      <!-- What the note is attached to. A column of its own where the window has room
           for one, a compact block under the title where it does not. -->
        <div class="editor-meta">
          <!-- A div, not a label: the control is a button, and a label wrapping it
               would reopen the dropdown on every click of the caption.
               "" stands in for null across the component boundary — Select works in
               strings, while an unlinked note stores null. -->
          <div class="meta-label">
            <span>{t("Задача")}</span>
            <Select
              value={editLinkedTaskId ?? ""}
              ariaLabel={t("Задача")}
              onChange={(v) => { editLinkedTaskId = v || null; saveMeta({ linked_task_id: editLinkedTaskId }); }}
              options={[
                { value: "", label: t("— не привязана —") },
                // A finished task is no longer offered, but the one linked here has to keep its name.
                ...taskStore.tasks.filter(x => !x.hidden || x.id === editLinkedTaskId).map(x => ({ value: x.id, label: x.title })),
              ]}
            />
          </div>
          {#if projectStore.projects.length > 0}
            <div class="meta-label">
              <span>{t("Проект")}</span>
              <Select
                value={editProjectId ?? ""}
                ariaLabel={t("Проект")}
                onChange={(v) => { editProjectId = v || null; saveMeta({ project_id: editProjectId }); }}
                options={[
                  { value: "", label: t("— без проекта —") },
                  ...projectStore.projects.filter(p => !p.archived || p.id === editProjectId).map(p => ({ value: p.id, label: p.name })),
                ]}
              />
            </div>
          {/if}
          <label class="meta-label">
            <span>{t("Напоминание")}</span>
            <span class="meta-reminder">
              <input type="datetime-local" bind:value={editReminderAt} onchange={saveReminder} />
              {#if editReminderAt}
                <button class="btn-icon" title={t("Убрать напоминание")} aria-label={t("Убрать напоминание")} onclick={() => { editReminderAt = ""; saveReminder(); }}><Icon name="x" size={14} /></button>
              {/if}
            </span>
          </label>

          <div class="meta-label">
            <span>{t("Теги")}</span>
            <div class="tags">
              {#each editTags as tag (tag)}
                <span class="note-tag">
                  #{tag}
                  <button class="tag-remove" title={t("Убрать тег")} aria-label={t("Убрать тег")} onclick={() => removeTag(tag)}><Icon name="x" size={11} /></button>
                </span>
              {/each}
              <input class="tag-input" bind:value={tagInput} onkeydown={onTagKeydown} placeholder={t("+ тег")} />
            </div>
          </div>
        </div>
      {#if linkSuggestions && linkSuggestions.noteId === selectedId}
        <div class="link-suggest">
          {#if linkSuggestions.error}
            <span class="alert" style="margin:0;">{tErr(linkSuggestions.error)}</span>
          {:else if linkSuggestions.titles.length === 0}
            <span class="muted">{t("Связей не найдено")}</span>
          {:else}
            <span class="muted">{t("ИИ предлагает связать")}</span>
            <!-- The loop variable is called title rather than t: a short `t` would
                 shadow the translation function inside the block. -->
            {#each linkSuggestions.titles as title (title)}
              <button class="link-chip" onclick={() => acceptLinkSuggestion(title)} title="{t('Добавить связь')}: [[{title}]]">
                {title} <Icon name="plus" size={12} />
              </button>
            {/each}
          {/if}
          <button class="btn-icon" title={t("Закрыть")} onclick={() => linkSuggestions = null}><Icon name="x" size={14} /></button>
        </div>
      {/if}

      <!-- A list of rows rather than chips: the model's wording is long and almost
           always needs editing, and it did not fit into a chip. -->
      {#if extractedTasks}
        <div class="extracted">
          {#if extractedTasks.error}
            <span class="alert" style="margin:0;">{tErr(extractedTasks.error)}</span>
            <button class="btn-icon" title={t("Закрыть")} onclick={closeExtractedTasks}><Icon name="x" size={14} /></button>
          {:else if extractedTasks.items.length === 0}
            <span class="muted">{t("Задач в заметке не найдено")}</span>
            <button class="btn-icon" title={t("Закрыть")} onclick={closeExtractedTasks}><Icon name="x" size={14} /></button>
          {:else}
            <div class="extracted-head">
              <span class="muted">{t("Задачи из заметки")}</span>
              <button class="btn-sm" onclick={toggleAllExtracted} disabled={creatingExtractedTask}>
                {extractedTasks.items.every((i) => i.checked) ? t("Снять все") : t("Выбрать все")}
              </button>
              <span style="flex:1;"></span>
              <button class="btn-icon" title={t("Закрыть")} onclick={closeExtractedTasks}><Icon name="x" size={14} /></button>
            </div>

            <ul class="extracted-list">
              {#each extractedTasks.items as item (item.id)}
                <li class="extracted-row" class:off={!item.checked}>
                  <input
                    type="checkbox"
                    checked={item.checked}
                    disabled={creatingExtractedTask}
                    onchange={() => toggleExtracted(item.id)}
                    aria-label={t("Создать эту задачу")}
                  />
                  <input
                    class="extracted-title"
                    value={item.title}
                    disabled={creatingExtractedTask}
                    oninput={(e) => setExtractedTitle(item.id, e.currentTarget.value)}
                    placeholder={t("Название задачи")}
                  />
                </li>
              {/each}
            </ul>

            <div class="extracted-foot">
              <button
                class="btn-sm btn-primary"
                disabled={creatingExtractedTask || extractedChecked.length === 0}
                onclick={createSelectedExtracted}
              >
                {t("Создать: {n}", { n: extractedChecked.length })}
              </button>
              {#if editProjectId}
                <span class="muted extracted-hint">{t("в проект заметки")}</span>
              {/if}
            </div>
          {/if}
        </div>
      {/if}
        </div>
      {/if}

      <!-- The formatting toolbar: the buttons wrap the selection in markdown
           markers through editorRef, the same path the hotkeys take
           (Ctrl+B / Ctrl+I / Ctrl+Shift+K) as registered inside the editor's CM6
           keymap — one shared implementation rather than two copies. Hidden in zen
           mode along with the rest of the chrome; the hotkeys keep working there,
           so the toolbar is not needed. -->
      {#if !zenMode}
        <div class="format-toolbar">
          <button class="btn-icon" title={t("Жирный (Ctrl+B)")} onclick={() => editorRef?.formatBold()}><Icon name="bold" /></button>
          <button class="btn-icon" title={t("Курсив (Ctrl+I)")} onclick={() => editorRef?.formatItalic()}><Icon name="italic" /></button>
          <button class="btn-icon" title={t("Заголовок")} onclick={() => editorRef?.formatHeading()}><Icon name="heading" /></button>
          <button class="btn-icon" title={t("Чек-лист")} onclick={() => editorRef?.formatChecklist()}><Icon name="checklist" /></button>
          <button class="btn-icon" title={t("Нумерованный список")} onclick={() => editorRef?.formatOrderedList()}><Icon name="orderlist" /></button>
          <button class="btn-icon" title={t("Цитата")} onclick={() => editorRef?.formatQuote()}><Icon name="quote" /></button>
          <button class="btn-icon" title={t("Вики-ссылка (Ctrl+Shift+K)")} onclick={() => editorRef?.formatWikiLink()}><Icon name="wikilink" /></button>
          <button class="btn-icon" title={t("Ссылка")} onclick={() => editorRef?.formatLink()}><Icon name="link" /></button>
          <button class="btn-icon" title={t("Код")} onclick={() => editorRef?.formatCode()}><Icon name="code" /></button>
          <button class="btn-icon" title={t("Таблица")} onclick={() => editorRef?.insertTable()}><Icon name="table" /></button>
          <!-- Dictation (v0.9.65). The component renders nothing when voice input is
               unavailable, so the toolbar simply looks as it did before. -->
          <VoiceButton onText={(text) => editorRef?.insertAtCursor(text)} />
        </div>
      {/if}

      <div class="editor-body">
        {#key selectedId}
          {#await import("../lib/components/LiveMarkdownEditor.svelte") then { default: Editor }}
            <Editor
              bind:this={editorRef}
              bind:value={editContent}
              placeholder={t("Начните писать... (Markdown, чек-листы: - [ ] пункт, ссылки: [[заметка]])")}
              knownTitles={otherTitles}
              resolveExists={(t) => findByTitle(t) !== null}
              onWikiLinkClick={openWikiLink}
              onSubmitShortcut={() => {}}
              onSelectionChange={aiEnabled && !zenMode ? onEditorSelectionChange : undefined}
            />
          {/await}
        {/key}

        {#if selectionMenu && aiEnabled && !zenMode}
          <!-- position: fixed because coordsAtPos returns viewport-relative
               coordinates and .editor-body is not the only positioned ancestor in
               the tree (zen mode makes .editor-pane a fixed overlay), so fixed is
               more reliable than recomputing into the nearest relative parent's
               coordinate system. -->
          <div
            class="selection-menu"
            class:selection-menu--actions={!selectionBusy && !selectionResult}
            style="left:{selectionMenu.left}px; top:{selectionMenu.top}px;"
          >
            {#if selectionBusy}
              <span class="muted" style="padding:4px 8px;">{t("Думаю…")}</span>
            {:else if selectionResult}
              {#if selectionResult.error}
                <span class="alert" style="margin:0; padding:4px 8px;">{tErr(selectionResult.error)}</span>
                <button class="btn-icon" title={t("Закрыть")} onclick={dismissSelectionResult}><Icon name="x" size={14} /></button>
              {:else}
                <div class="selection-preview">{selectionResult.text}</div>
                <button class="btn-icon" title={t("Заменить выделение")} onclick={acceptSelectionResult}><Icon name="check" size={14} /></button>
                <button class="btn-icon" title={t("Отмена")} onclick={dismissSelectionResult}><Icon name="x" size={14} /></button>
              {/if}
            {:else}
              <!-- No close button on the action list: the menu is tied to the
                   selection, and dropping the selection (a click anywhere, Escape,
                   typing) already removes it. A ✕ next to the last action read as
                   part of that action rather than as "close". The two states below
                   keep theirs — a result has to be dismissed explicitly. -->
              {#each Object.entries(SELECTION_ACTION_LABELS) as [action, label] (action)}
                <button class="selection-item" onclick={() => runSelectionAction(action as SelectionAction)}>{label}</button>
              {/each}
            {/if}
          </div>
        {/if}
      </div>

      {#if !zenMode && backlinks.length > 0}
        <div class="backlinks">
          <span class="backlinks-label">{t("Ссылаются сюда")}</span>
          {#each backlinks as b (b.id)}
            <button class="backlink" onclick={() => selectNote(b)}><Icon name="link" size={12} /> {b.title}</button>
          {/each}
        </div>
      {/if}
    {/if}
  </div>
</div>

{#if noteMenu}
  <ContextMenu
    x={noteMenu.x}
    y={noteMenu.y}
    items={noteMenuItems}
    onClose={() => noteMenu = null}
  />
{/if}

{#if revisionsOpen}
  <div class="backdrop" role="presentation" use:backdropClose={closeRevisions}>
    <div class="dialog modal revisions-dialog" role="dialog">
      <h3 class="dialog-title">{t("Версии заметки")}</h3>
      {#if revisionsError}<p class="alert">{tErr(revisionsError)}</p>{/if}

      {#if revisions.length === 0}
        <p class="muted">{t("Ещё нет сохранённых версий — они появляются при правках с интервалом от 10 минут.")}</p>
      {:else}
        <div class="revisions-body">
          <ul class="revisions-list">
            {#each revisions as rev (rev.id)}
              <li>
                <button class="revision-item" class:active={viewingRevisionId === rev.id} onclick={() => viewRevision(rev)}>
                  <span>{formatDate(rev.created_at)}</span>
                  <span class="revision-size">{t("{n} симв.", { n: rev.size })}</span>
                </button>
              </li>
            {/each}
          </ul>
          <div class="revision-preview">
            {#if viewingRevisionId}
              <pre>{viewingRevisionContent}</pre>
            {:else}
              <span class="muted">{t("Выберите версию слева для просмотра")}</span>
            {/if}
          </div>
        </div>
      {/if}

      <div class="actions">
        <button class="btn-ghost" onclick={closeRevisions}>{t("Закрыть")}</button>
        {#if viewingRevisionId}
          <button class="btn-primary" disabled={revisionsBusy}
            onclick={() => restoreRevision(revisions.find(r => r.id === viewingRevisionId)!)}>
            {revisionsBusy ? t("Восстановление…") : t("Восстановить")}
          </button>
        {/if}
      </div>
    </div>
  </div>
{/if}

{#if summarizing || summaryResult}
  <div class="backdrop" role="presentation" use:backdropClose={closeSummary}>
    <div class="dialog modal summary-dialog" role="dialog">
      <h3 class="dialog-title">{t("Резюме заметки")}</h3>
      {#if summarizing}
        <p class="muted">{t("Сжимаю заметку…")}</p>
      {:else if summaryResult?.error}
        <p class="alert">{tErr(summaryResult.error)}</p>
        <div class="actions">
          <button class="btn-ghost" onclick={closeSummary}>{t("Закрыть")}</button>
        </div>
      {:else if summaryResult}
        <div class="summary-text">{summaryResult.text}</div>
        {#if summaryCopyFailed}<p class="alert">{t("Не удалось скопировать. Выделите текст и скопируйте его сами.")}</p>{/if}
        <div class="actions">
          <button class="btn-ghost" onclick={closeSummary}>{t("Закрыть")}</button>
          <button class="btn-primary" onclick={copySummaryAndClose}>{summaryCopied ? t("Скопировано") : t("Скопировать и закрыть")}</button>
        </div>
      {/if}
    </div>
  </div>
{/if}

{#if showAsk}
  <!-- The list filter carries over as the question: if the user typed something
       there and did not find it, that text is exactly what they want to ask. -->
  <AskNotes
    initialQuestion={noteFilter}
    onClose={() => showAsk = false}
    onSelectNote={(id) => { noteStore.requestFocus(id); showAsk = false; }}
  />
{/if}

<style>
  .notes {
    display: flex;
    height: 100%;
    overflow: hidden;
  }

  /* ===== The list pane ===== */
  .list-pane {
    width: clamp(216px, 25vw, 320px);
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    border-right: 1px solid var(--border);
    padding-top: 32px;
  }

  .list-head {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: 12px 8px;
    padding: 0 16px 12px;
  }

  .page-title { font-size: 24px; }
  .list-count { display: none; }
  .new-note { display: inline-flex; padding: 7px; }

  .filter-input,
  .seg-list,
  .filter-row { grid-column: 1 / -1; }

  /* The toggle fills the column like the fields around it. */
  .seg-list { display: grid; }
  .seg-list button { padding-inline: 4px; }

  .filter-input { width: 100%; }

  .filter-row { display: flex; gap: 8px; }

  .filter-select {
    flex: 1;
    min-width: 0;
    padding: 4px 6px;
    font-size: 12px;
    color: var(--text-secondary);
    text-overflow: ellipsis;
  }

  .list-foot {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-top: auto;
    padding: 8px;
    border-top: 1px solid var(--border);
  }

  .list-foot button {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 8px;
    color: var(--text-secondary);
  }
  .list-foot button:hover { color: var(--text-primary); }

  /* With the whole width to itself — the grid, the Trash, no notes yet — the
     pane's head and foot lie down into one row. display: contents puts their
     children into that row together, so the search, the switch and the daily note
     are the same elements in either layout rather than a second copy. */
  .notes.tiles-mode,
  .notes.wide-list { flex-direction: column; }

  .tiles-mode .list-pane,
  .wide-list .list-pane {
    width: auto;
    border-right: none;
    flex-direction: row;
    flex-wrap: wrap;
    align-items: center;
    align-content: flex-start;
    gap: 8px;
    padding: 32px 20px 0;
  }

  .wide-list .list-pane { flex: 1; min-height: 0; overflow-y: auto; }
  .wide-list .editor-pane { display: none; }

  .tiles-mode .list-head,
  .wide-list .list-head,
  .tiles-mode .list-foot,
  .wide-list .list-foot { display: contents; }

  .tiles-mode .list-count,
  .wide-list .list-count { display: inline; margin: 0 auto 0 8px; font-size: 13px; }

  .tiles-mode .filter-input,
  .wide-list .filter-input { flex: 1 1 120px; max-width: 200px; }
  .tiles-mode .filter-select,
  .wide-list .filter-select { flex: none; width: 136px; }
  .tiles-mode .seg-list button,
  .wide-list .seg-list button { padding-inline: 10px; }

  /* Two lines: what is shown, then what narrows it. The empty full-width item is
     the line break. */
  .tiles-mode .new-note,
  .wide-list .new-note { order: 1; }
  .tiles-mode .list-pane::before,
  .wide-list .list-pane::before { content: ""; order: 2; flex: 0 0 100%; }
  .tiles-mode .filter-row,
  .wide-list .filter-row { order: 3; margin-right: auto; }
  .tiles-mode .list-foot button,
  .wide-list .list-foot button { order: 4; }

  .wide-list .list-pane > :global(*:not(.list-head):not(.list-foot)),
  .tiles-mode .bulk-notes-bar { order: 5; flex: 1 0 100%; }

  /* With a note open from the grid the pane goes entirely: the point of opening
     from tiles is to read with the whole window. */
  .notes.tile-note .list-pane { display: none; }

  .note-list {
    list-style: none;
    margin: 0;
    padding: 0 8px 8px;
    overflow-y: auto;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .note-row {
    position: relative;
    flex-shrink: 0;
    border-radius: var(--radius);
  }

  .note-row.selected { background: color-mix(in srgb, var(--accent) 10%, transparent); }

  /* The keyboard cursor is an outline, not a fill: multi-select and the open note
     both use the background, so a third state needs its own visual channel. */
  .note-row.kb-focused {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }

  .note-item {
    display: block;
    width: 100%;
    text-align: left;
    padding: 8px;
    border: none;
    background: transparent;
  }

  .note-item:hover,
  .note-item.active { background: var(--bg-hover); }

  .note-line {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .note-title {
    flex: 1;
    min-width: 0;
    font-size: 13px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .note-date,
  .tile-date {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
    white-space: nowrap;
  }

  /* The right padding is where the pin and the bolt sit. Reserved always, or the
     text would reflow under the pointer. min-height keeps an empty note's row as
     tall as the rest. */
  .note-preview {
    display: block;
    min-height: 18px;
    padding-right: 52px;
    font-size: 12px;
    line-height: 18px;
    color: var(--text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .row-actions {
    position: absolute;
    right: 4px;
    bottom: 5px;
    display: flex;
  }

  .pin-btn,
  .slot-btn {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    opacity: 0;
  }

  .note-row:hover .row-actions button,
  .note-row:focus-within .row-actions button,
  .row-actions button.pinned { opacity: 1; }

  .row-actions button:hover,
  .row-actions button.pinned { background: transparent; color: var(--text-primary); }

  .bulk-notes-bar {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    padding: 8px 16px;
    border-top: 1px solid var(--border);
    border-bottom: 1px solid var(--border);
    margin-bottom: 8px;
  }

  .bulk-notes-count { font-weight: 500; }

  /* The Trash: rows with rules between them, like the one in Tasks. */
  .view-hint { margin: 8px 0; color: var(--text-secondary); }

  .trash-list {
    padding: 0;
    gap: 0;
    border-top: 1px solid var(--border);
  }

  .note-row.trashed {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 44px;
    padding: 8px 4px;
    border-bottom: 1px solid var(--border);
    border-radius: 0;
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

  /* ===== The grid ===== */
  .note-tiles {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
    gap: 16px;
    padding: 16px 20px;
    overflow-y: auto;
    align-content: start;
    height: 100%;
  }

  .note-tile {
    display: flex;
    flex-direction: column;
    gap: 8px;
    /* Fixed height so the grid stays a grid: tiles sized by their text turn the
       rows into a ragged staircase and the eye loses the columns. */
    height: 176px;
    padding: 16px;
    text-align: left;
    background: var(--bg-card);
    border-radius: var(--radius-lg);
    overflow: hidden;
  }

  .tile-head,
  .tile-foot {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .tile-title {
    flex: 1;
    min-width: 0;
    font-weight: 500;
    font-size: 14px;
    /* One line: a long title must not eat the preview it introduces. */
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* Clamped to whole lines with an ellipsis: plain overflow: hidden cuts the last
     line through the middle of its letters. The clamp limits LINES and max-height
     limits HEIGHT, and the two have to agree (4 x line-height), or a fifth line
     renders below the ellipsis. */
  .tile-preview {
    font-size: 13px;
    line-height: 20px;
    color: var(--text-secondary);
    display: -webkit-box;
    -webkit-line-clamp: 4;
    line-clamp: 4;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: anywhere;
    flex: none;
    max-height: 80px;
  }

  /* Pushed to the bottom edge, so it sits at one height in every tile. */
  .tile-foot { margin-top: auto; }
  .tile-date { margin-left: auto; }
  .tile-project { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  /* ===== The editor ===== */
  /* One grid whose children are the note's parts. Narrow, they stack in reading
     order; with room, .editor-side becomes a column of its own (see the media
     query below) without the markup changing.

     min-height: 0 down the whole chain: a flex or grid item's default
     min-height: auto would let it grow to its content instead of being bounded by
     the window. The editor's scroller can only work if every ancestor between it
     and .notes is allowed to shrink. */
  .editor-pane {
    --pad: 32px;
    --editor-size: 15px;
    --editor-pad: 8px var(--pad) 32px;
    flex: 1;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    min-width: 0;
    min-height: 0;
  }

  .empty-editor { margin: auto; }

  .editor-head {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 32px;
    margin-top: 32px;
    padding: 0 calc(var(--pad) - 6px) 0 var(--pad);
  }

  .save-state { font-size: 12px; white-space: nowrap; }

  .back-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-left: -8px;
    padding: 5px 8px;
    color: var(--text-secondary);
  }
  .back-chevron { display: inline-flex; transform: rotate(180deg); }

  .title-input {
    flex-shrink: 0;
    margin: 8px 0;
    padding: 4px var(--pad);
    font-size: 26px;
    font-weight: 500;
    line-height: 1.3;
    border: none;
    border-radius: 0;
    background: transparent;
    min-width: 0;
  }
  .title-input:focus,
  .title-input:focus-visible { outline: none; }

  .rename-toast {
    font-size: 12px;
    color: var(--text-primary);
    white-space: nowrap;
  }

  .editor-side {
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    gap: 16px;
    /* Shares its height with the text when stacked above it: a long list of found
       tasks scrolls here rather than pushing the note out of the window. */
    max-height: 45vh;
    overflow-y: auto;
    padding: 0 var(--pad) 12px;
  }

  .editor-meta {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
    gap: 12px;
  }

  .meta-label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .meta-reminder { display: flex; align-items: center; gap: 4px; }
  .meta-reminder input { flex: 1; min-width: 0; }

  .tags {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0 8px;
    min-height: 31px;
  }

  .note-tag {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    font-size: 13px;
    color: var(--text-primary);
    overflow-wrap: anywhere;
  }

  .tag-remove {
    display: inline-flex;
    border: none;
    background: transparent;
    padding: 2px;
    color: var(--text-secondary);
  }
  .tag-remove:hover { background: transparent; color: var(--danger); }

  .tag-input {
    width: 64px;
    border: none;
    background: transparent;
    padding: 2px 0;
  }
  .tag-input:focus,
  .tag-input:focus-visible { outline: none; }

  /* What the model proposes sits in a dashed frame: not part of the note yet. */
  .link-suggest,
  .extracted {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 12px;
    border: 1px dashed var(--border);
    border-radius: var(--radius);
  }

  .link-suggest > .btn-icon { margin-left: auto; }

  .link-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    text-align: left;
    overflow-wrap: anywhere;
  }

  .extracted-head,
  .extracted-foot {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    width: 100%;
  }

  .extracted-list {
    list-style: none;
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .extracted-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  /* Unticking dims the row, but the text stays readable and editable: the
     user may change their mind without retyping it. */
  .extracted-row.off .extracted-title { opacity: .5; }

  .extracted-title {
    flex: 1;
    min-width: 0;
    padding: 4px 6px;
    border-color: transparent;
    background: transparent;
  }
  .extracted-title:hover { border-color: var(--border); }
  .extracted-hint { font-size: 12px; }

  .format-toolbar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    flex-shrink: 0;
    gap: 4px;
    padding: 4px calc(var(--pad) - 6px);
  }

  .editor-body {
    position: relative;
    flex: 1;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    min-width: 0;
    min-height: 0;
  }

  .backlinks {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px 8px;
    max-height: 96px;
    overflow-y: auto;
    margin: 0 var(--pad);
    padding: 12px 0;
    border-top: 1px solid var(--border);
  }

  .backlinks-label { font-size: 12px; color: var(--text-secondary); }

  .backlink {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 8px;
    border: none;
    background: transparent;
    text-align: left;
  }

  /* Room for a column beside the text: the note's fields move there and the text
     gets the height back. Opened from the grid there is no list pane, so the same
     room appears in a smaller window. */
  @media (min-width: 1480px) {
    .editor-pane:not(.zen):has(> .editor-side) {
      display: grid;
      grid-template-columns: minmax(0, 1fr) 312px;
      grid-template-rows: auto auto auto minmax(0, 1fr) auto;
    }
    .editor-pane:not(.zen) > .editor-head { grid-column: 1 / -1; }
    .editor-pane:not(.zen) > :global(*) { grid-column: 1; }
    .editor-pane:not(.zen) > .editor-side {
      grid-column: 2;
      grid-row: 2 / -1;
      max-height: none;
      padding: 16px var(--pad) 16px 0;
    }
    .editor-pane:not(.zen) .editor-meta { grid-template-columns: minmax(0, 1fr); }
  }

  @media (min-width: 1040px) {
    .tile-note .editor-pane:not(.zen):has(> .editor-side) {
      display: grid;
      grid-template-columns: minmax(0, 1fr) 312px;
      grid-template-rows: auto auto auto minmax(0, 1fr) auto;
    }
    .tile-note .editor-pane:not(.zen) > :global(*) { grid-column: 1; }
    .tile-note .editor-pane:not(.zen) > .editor-head { grid-column: 1 / -1; }
    .tile-note .editor-pane:not(.zen) > .editor-side {
      grid-column: 2;
      grid-row: 2 / -1;
      max-height: none;
      padding: 16px var(--pad) 16px 0;
    }
    .tile-note .editor-pane:not(.zen) .editor-meta { grid-template-columns: minmax(0, 1fr); }
  }

  @media (max-width: 1000px) {
    .editor-pane { --pad: 20px; }
    .tiles-mode .filter-select,
    .wide-list .filter-select { width: 104px; }
  }

  /* Zen: the text and nothing else, in a column narrow enough to read. */
  .editor-pane.zen {
    --pad: max(24px, calc((100vw - 680px) / 2));
    --editor-size: 17px;
    position: fixed;
    inset: 0;
    z-index: 200;
    background: var(--bg-primary);
  }
  .zen .editor-head { padding: 0 20px; }
  .zen .title-input { margin-top: 24px; font-size: 30px; }

  .selection-menu {
    position: fixed;
    z-index: 50;
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
    max-width: 320px;
    padding: 4px;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--bg-card);
    box-shadow: 0 10px 32px rgba(0, 0, 0, 0.3);
    transform: translateY(8px);
  }

  /* Only the action list is a column. The other two states — "thinking" and a
     result with its two buttons — are a single row by nature. */
  .selection-menu--actions {
    flex-direction: column;
    align-items: stretch;
    flex-wrap: nowrap;
    width: 176px;
  }

  .selection-item {
    text-align: left;
    border: none;
    background: transparent;
    padding: 5px 10px;
  }

  .selection-preview {
    max-height: 160px;
    overflow-y: auto;
    padding: 4px 6px;
    font-size: 13px;
    white-space: pre-wrap;
  }

  /* ===== Dialogs ===== */
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgba(0,0,0,0.35);
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: 100;
    padding: 16px;
  }

  .dialog {
    width: 100%;
    max-height: 90vh;
    overflow-y: auto;
    padding: 24px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .revisions-dialog { max-width: 760px; }
  .summary-dialog { max-width: 520px; }

  .summary-text {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-size: 15px;
    line-height: 1.6;
    user-select: text;
  }

  .dialog-title {
    margin: 0;
    font-size: 18px;
    font-weight: 500;
  }

  .revisions-body {
    display: grid;
    grid-template-columns: 240px minmax(0, 1fr);
    gap: 16px;
    min-height: 280px;
  }

  .revisions-list {
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 340px;
    overflow-y: auto;
  }

  .revision-item {
    width: 100%;
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    text-align: left;
    padding: 8px;
    border: none;
    background: transparent;
  }
  .revision-item.active { background: var(--bg-hover); }

  .revision-size {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
    white-space: nowrap;
  }

  .revision-preview {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .revision-preview pre {
    flex: 1;
    padding: 16px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-primary);
    overflow: auto;
    max-height: 340px;
    font-family: inherit;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 16px;
    border-top: 1px solid var(--border);
  }
</style>
