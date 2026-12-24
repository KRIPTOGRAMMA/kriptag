<script lang="ts">
  import { onMount, tick } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { emit, listen } from "@tauri-apps/api/event";
  import { api } from "../api/tauri";
  import { categoryStore } from "../stores/categories.svelte";
  import { parseClipboardNote } from "../clipboardNote";
  import { splitSubtaskLines, SUBTASK_PREFIX } from "../composer";
  import { parseChecklist, formatChecklist } from "../checklistText";
  import ChecklistEditor from "./ChecklistEditor.svelte";
  import Icon from "./Icon.svelte";
  import Select from "./Select.svelte";
  import VoiceButton from "./VoiceButton.svelte";
  import { voice } from "../voice.svelte";
  import { applyCachedTheme, applyTheme } from "../theme";
  import type { PinnedItem, Subtask } from "../types";
  import { t, i18n } from "../i18n.svelte";
  import "../../app.css";

  // "pinned" is a full third mode, unlike "clipboard": that one folded into "note"
  // because it also created a note. Here the window creates nothing and edits
  // something existing, so it has a form of its own.
  type Mode = "task" | "note" | "pinned";
  let mode = $state<Mode>("task");

  // The pinned item: null means the slot is empty (nothing was pinned, or the
  // object was deleted).
  let pinned = $state<PinnedItem | null>(null);
  let pinnedTitle = $state("");
  let pinnedText = $state("");
  // Refs for voice input (v0.9.65): dictated text is spliced in at the caret, and
  // a textarea gives its caret position only through the element itself.
  let pinnedTextEl: HTMLTextAreaElement | undefined = $state();
  let noteContentEl: HTMLTextAreaElement | undefined = $state();
  let descriptionEl: HTMLTextAreaElement | undefined = $state();
  let slotBodyEl: HTMLElement | undefined = $state();
  let saved = $state(false);
  // The pinned task's checklist. Unlike TaskModal, where edits accumulate and leave
  // as a diff on "Save", here every click goes to the DB at once: the slot is opened
  // to tick something off and close, and losing a tick on Escape would sting more
  // than in an editing form.
  //
  // Once the checklist became a text field (as in TaskModal), "at once" needs
  // qualifying: we do not write to the DB on every letter. An edit leaves after a
  // typing pause, and also when the window closes and on "Save". The immediacy
  // guards against losing a tick on Escape, not literally against every keypress.
  let subs = $state<Subtask[]>([]);
  let subsText = $state("");
  let subsTimer: ReturnType<typeof setTimeout> | null = null;
  const SUBS_DEBOUNCE_MS = 600;
  // The "text taken from the clipboard" hint, for clipboard mode only. It is removed
  // at the first edit so it does not hang over text that has been changed.
  // "clipboard" itself is not part of Mode: it is not a third tab but a pre-filled
  // note, so in the UI it folds into "note".
  let fromClipboard = $state(false);

  // Task
  let title = $state("");
  let description = $state("");
  let priority = $state("Medium");
  let category = $state("Other"); // the fallback category always exists

  // $derived rather than a plain const: t() reads the current language, and a
  // const would freeze the labels at whatever it was when the module ran. The same
  // shape TaskModal uses for this list — values are the backend's enum spelling.
  const priorities = $derived([
    { value: "Low", label: t("Низкий") },
    { value: "Medium", label: t("Средний") },
    { value: "High", label: t("Высокий") },
    { value: "Critical", label: t("Критический") },
  ]);

  // Note
  let noteTitle = $state("");
  let noteContent = $state("");

  let errorMsg: string | null = $state(null);
  let busy = $state(false);

  // Paint from the localStorage cache first so the window does not flash, then
  // reconcile against the DB in onMount. The cache alone is not enough here, and
  // this window is where that shows: it is written as a side effect of the main
  // window applying a theme, so a quick window opened by a hotkey without the
  // main window ever having run in this webview finds nothing and falls back to
  // applyTheme("system", {}) — which, with no prefers-color-scheme: dark coming
  // from the compositor, renders light while the user has dark set.
  applyCachedTheme();

  // Clipboard mode expands into a note pre-filled from the clipboard. An empty
  // clipboard (or one holding an image or a file) is not an error: an ordinary empty
  // note opens, as with Ctrl+Shift+M.
  async function applyMode(m: string) {
    // A hotkey pressed while the slot is open must not throw its edit away.
    if (!(await settleSlot())) return;
    if (m === "pinned") {
      mode = "pinned";
      fromClipboard = false;
      saved = false;
      // The slot is read on every open rather than cached: the pinned item may have
      // been edited in the main window or deleted.
      pinned = await api.getPinnedItem().catch(() => null);
      pinnedTitle = pinned?.title ?? "";
      pinnedText = pinned?.text ?? "";
      subs = pinned?.subtasks ?? [];
      subsText = formatChecklist(subs.map((s) => ({ title: s.title, done: s.done })));
      // The caret goes to the end of the text, and focusing drags the scroll along
      // with it. A long note has to open at its beginning.
      await tick();
      requestAnimationFrame(() => slotBodyEl?.scrollTo(0, 0));
      return;
    }
    if (m !== "clipboard") {
      mode = m === "note" ? "note" : "task";
      fromClipboard = false;
      return;
    }
    mode = "note";
    const text = await api.readClipboardText().catch(() => "");
    const parsed = parseClipboardNote(text);
    if (!parsed) {
      fromClipboard = false;
      return;
    }
    noteTitle = parsed.title;
    noteContent = parsed.content;
    fromClipboard = true;
  }

  const slotDirty = $derived(
    !!pinned && (pinnedTitle.trim() !== pinned.title.trim() || pinnedText !== pinned.text));

  // Called before the slot gives way to anything else. The edit is saved rather
  // than kept as a draft: creating a task from the next tab closes the window, and a
  // draft would vanish with it. False means it could not be saved and the slot has
  // to stay on screen, with the error in it.
  async function settleSlot(): Promise<boolean> {
    if (mode !== "pinned" || !pinned) return true;
    if (saveRun) await saveRun;
    if (!(await flushSubs())) return false;
    if (slotDirty) await savePinned();
    return !slotDirty;
  }

  const MODES: Mode[] = ["task", "note", "pinned"];
  async function switchTo(m: Mode) {
    if (m === mode) return;
    if (m === "pinned") { await applyMode(m); return; }
    if (!(await settleSlot())) return;
    errorMsg = null;
    mode = m;
  }

  // Which way the collapse arrow points: towards the edge the window folds to.
  let dockLeft = $state(false);

  // The authoritative theme and language. Read on every opening, not once: the
  // window is created hidden together with the app and lives as long as it does, so
  // what was read then goes stale with the first change in Settings. On failure the
  // cached paint stands — a stale theme beats a wrong one.
  async function loadSettings() {
    try {
      const s = await api.getSettings();
      i18n.init(s.language);
      applyTheme(s.theme_mode, s);
      dockLeft = s.quick_dock_edge === "left";
    } catch { /* see above */ }
  }

  onMount(() => {
    // The initial mode comes from managed state (covering the case where the window
    // was already mounted before the event was emitted).
    api.getQuickMode().then(applyMode).catch(() => {});
    void loadSettings();
    categoryStore.load();
    // A live mode change while the window is open.
    const un = listen<string>("quick-mode", (e) => {
      void loadSettings();
      void categoryStore.load();
      // The speech model may have been downloaded since the window was created.
      void voice.ensureChecked();
      void applyMode(e.payload);
    });
    // The backend changes the collapsed state on its own: showing the window
    // always expands it, so a window left as a tab opens full on the next
    // hotkey. Without this the icon would still say "expand" over a full window.
    // Closed by the window manager rather than by a key of ours.
    const unHidden = listen("quick-hidden", () => { void voice.cancel(); });
    const unTab = listen<boolean>("quick-tab", (e) => { collapsed = e.payload; });
    return () => { un.then((f) => f()); unTab.then((f) => f()); unHidden.then((f) => f()); };
  });

  function reset() {
    title = ""; description = ""; priority = "Medium"; category = "Other";
    noteTitle = ""; noteContent = "";
    errorMsg = null;
    fromClipboard = false;
    // The slot itself and its checklist are not reset: reset clears creation drafts,
    // and a pinned item is not a draft — it lives in the DB and survives the window
    // closing.
    saved = false;
  }

  // The window goes away with its fields, so a dictation into them ends here.
  async function hideWindow() {
    await voice.cancel();
    await getCurrentWindow().hide();
  }

  async function createTask() {
    if (!title.trim() || busy) return;
    busy = true;
    try {
      // The description doubles as the subtask list: Shift+Enter inserts a line
      // prefixed with "☐", and those lines are split off here. The same gesture as
      // the main window's composer, so what is learned in one place holds in the
      // other.
      //
      // splitSubtaskLines rather than parseComposer: the composer is a single
      // field where the first line is the task's title, so parseComposer drops it
      // from the description. Here the title has a field of its own and every line
      // of this one is description — running it through parseComposer silently ate
      // the first line.
      const { text, subtasks } = splitSubtaskLines(description);
      await api.createTask({
        title: title.trim(),
        description: text.trim() || null,
        status: "Todo",
        priority: priority as any,
        category: category as any,
        deadline: null,
        tags: [],
        recurrence: "None",
        subtasks: subtasks.map((title) => ({ title, done: false })),
      });
      await emit("task-created");
      await hideWindow();
      reset();
    } catch (e) {
      errorMsg = typeof e === "string" ? e : (e as Error)?.message ?? t("Не удалось создать задачу");
    } finally {
      busy = false;
    }
  }

  async function createNote() {
    if ((!noteTitle.trim() && !noteContent.trim()) || busy) return;
    busy = true;
    try {
      await api.createNote({
        title: noteTitle.trim() || t("Без названия"),
        content: noteContent,
      });
      await emit("note-created");
      await hideWindow();
      reset();
    } catch (e) {
      errorMsg = typeof e === "string" ? e : (e as Error)?.message ?? t("Не удалось создать заметку");
    } finally {
      busy = false;
    }
  }

  // Editing the pinned item. Unlike createTask/createNote the window is NOT hidden
  // after saving: the slot is something one returns to, and adding to it usually
  // takes several passes. Instead of closing, a "Saved" marker appears.
  //
  // One write at a time, and whoever needs the slot settled can wait for it.
  let saveRun: Promise<void> | null = null;
  function savePinned(): Promise<void> {
    saveRun ??= writePinned().finally(() => { saveRun = null; });
    return saveRun;
  }

  async function writePinned() {
    if (!pinned || busy) return;
    const title = pinnedTitle.trim();
    // Typing goes on while the request is in flight. What was sent is what counts as
    // saved, not what the field holds by the time the answer comes.
    const text = pinnedText;
    // An empty title is rejected: for a task the backend requires one, and for a note
    // it would become an unnamed row in the list.
    if (!title) {
      errorMsg = t("Заголовок не может быть пустым");
      return;
    }
    busy = true;
    errorMsg = null;
    try {
      if (pinned.kind === "task") {
        if (!(await flushSubs())) return;
        await api.updateTask(pinned.id, { title, description: text });
        await emit("task-updated");
      } else {
        await api.updateNote(pinned.id, { title, content: text });
        await emit("note-updated");
      }
      pinned = { ...pinned, title, text };
      saved = !slotDirty;
    } catch (e) {
      errorMsg = typeof e === "string" ? e : (e as Error)?.message ?? t("Не удалось сохранить");
    } finally {
      busy = false;
    }
  }

  // Checklist operations are saved immediately. The scheme is the same for all
  // three: the request first, then the local list is updated — so on an error the
  // screen keeps what is really in the DB rather than something drawn optimistically.
  // Re-reading the whole slot after each click is unnecessary: the title and the text
  // may be under edit right now, and re-reading would clobber that.
  //
  // Editing the checklist: the write is deferred while the user types. The timer
  // restarts on every change, so a finished string reaches the DB rather than one
  // letter per subtask.
  function scheduleSubsFlush() {
    closeRefused = false;
    if (subsTimer) clearTimeout(subsTimer);
    subsTimer = setTimeout(() => { subsTimer = null; flushSubs(); }, SUBS_DEBOUNCE_MS);
  }

  // The same positional diff as in TaskModal: line i edits subtask i. False means the
  // checklist did not reach the DB; the error is on screen and the next flush retries.
  let subsRun: Promise<boolean> | null = null;
  async function flushSubs(): Promise<boolean> {
    if (subsTimer) { clearTimeout(subsTimer); subsTimer = null; }
    while (subsRun) await subsRun;
    subsRun = writeSubs().finally(() => { subsRun = null; });
    return subsRun;
  }

  async function writeSubs(): Promise<boolean> {
    if (!pinned || pinned.kind !== "task") return true;
    const current = parseChecklist(subsText);
    const same =
      current.length === subs.length &&
      current.every((c, i) => c.title === subs[i].title && c.done === subs[i].done);
    if (same) return true;
    errorMsg = null;
    try {
      subs = await api.saveSubtasks(pinned.id, current);
      // Finishing a repeat clears the ticks for the next run. The field has to follow,
      // or the next edit would send the old ticks again and finish that run too. What
      // was typed or ticked while the request was on its way stays.
      if (subs.some((s, i) => s.done !== current[i]?.done)) {
        subsText = formatChecklist(parseChecklist(subsText).map((line, i) =>
          line.done === current[i]?.done ? { ...line, done: subs[i]?.done ?? line.done } : line));
      }
      await emit("task-updated");
      return true;
    } catch (e) {
      errorMsg = typeof e === "string" ? e : (e as Error)?.message ?? t("Не удалось сохранить подзадачи");
      return false;
    }
  }

  function submit() {
    if (mode === "pinned") savePinned();
    else if (mode === "task") createTask();
    else createNote();
  }

  // A checklist that could not be saved keeps the window open once, with the error in
  // it. Closing again right away gives it up: the task may be gone for good.
  let closeRefused = false;
  async function cancel() {
    // A deferred checklist edit is flushed BEFORE hiding the window: Escape is the
    // normal way to close the slot here, and what was typed must not be lost to it.
    if (saveRun) await saveRun;
    if (!(await flushSubs()) && !closeRefused) {
      closeRefused = true;
      return;
    }
    closeRefused = false;
    await hideWindow();
    // Escape discards an unsaved title or text. Put back here, or the next hotkey
    // would take the leftover for an edit to save.
    pinnedTitle = pinned?.title ?? "";
    pinnedText = pinned?.text ?? "";
    subsText = formatChecklist(subs.map((s) => ({ title: s.title, done: s.done })));
    reset();
  }

  // Dictation by Ctrl+Shift+D (v0.9.66). The text goes into whichever field holds
  // the caret: this window has three of them depending on the mode, and asking the
  // DOM is the only reliable way to tell which one the user is in.
  //
  // KeyD by e.code rather than e.key: on a Russian layout e.key is "в", and the
  // hotkey must not depend on the layout — the same reason the global hotkeys are
  // stored as "Ctrl+Shift+KeyN".
  async function dictate() {
    if (!(await voice.ensureChecked())) return;
    const el = document.activeElement;
    if (!(el instanceof HTMLTextAreaElement)) return;

    const text = await voice.toggle();
    if (!text) return;

    if (el === pinnedTextEl) {
      pinnedText = insertIntoTextarea(el, pinnedText, text);
      saved = false;
    } else if (el === noteContentEl) {
      noteContent = insertIntoTextarea(el, noteContent, text);
      fromClipboard = false;
    } else if (el === descriptionEl) {
      description = insertIntoTextarea(el, description, text);
    }
  }

  // Shift+Enter starts a subtask line in the description, the same gesture as the
  // main window's composer.
  //
  // From the title it also moves the caret: the title is an <input>, which cannot
  // hold a line break at all, so the combination would otherwise do nothing in the
  // very field that has the focus when the window opens. Jumping to the
  // description is what makes the gesture available from the first keystroke.
  function insertSubtaskLine() {
    const el = descriptionEl;
    if (!el) return;
    const fromTitle = document.activeElement !== el;
    // At the end of existing text a bare prefix is enough; mid-text it needs the
    // break first, or the subtask would be glued onto the line already there.
    const at = fromTitle ? description.length : (el.selectionStart ?? description.length);
    const to = fromTitle ? description.length : (el.selectionEnd ?? at);
    const before = description.slice(0, at);
    const needsBreak = before !== "" && !before.endsWith("\n");
    const insert = (needsBreak ? "\n" : "") + SUBTASK_PREFIX;
    description = before + insert + description.slice(to);
    const caret = at + insert.length;
    // After the DOM has the new value: setting it first would leave the caret at
    // the end of the field on the next keystroke.
    tick().then(() => {
      el.focus();
      el.setSelectionRange(caret, caret);
    });
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.ctrlKey && e.shiftKey && e.code === "KeyD") {
      e.preventDefault();
      void dictate();
      return;
    }
    // Ctrl+Tab goes round the three tabs, with Shift backwards.
    if (e.ctrlKey && e.key === "Tab") {
      e.preventDefault();
      void switchTo(MODES[(MODES.indexOf(mode) + (e.shiftKey ? 2 : 1)) % 3]);
      return;
    }
    if (e.key === "Escape") { cancel(); return; }
    // Enter on a button presses it, and a control that has already used the key (an
    // open list, the checklist) keeps it.
    if (e.key === "Enter" && (e.defaultPrevented || (e.target as HTMLElement).closest?.("button"))) return;
    // Shift+Enter starts a subtask line — creation of a task only. A note has no
    // subtasks, and in the pinned slot the checklist is a field of its own with its
    // own editor, so the combination belongs to that editor there.
    if (e.key === "Enter" && e.shiftKey && mode === "task") {
      e.preventDefault();
      insertSubtaskLine();
      return;
    }
    // Enter creates: for a task from any field, for a note only with Ctrl (a plain
    // Enter in a textarea inserts a line break). Editing a pinned item behaves like a
    // note: it is multi-line text as well.
    if (e.key === "Enter" && !e.shiftKey) {
      if (mode === "task") { e.preventDefault(); submit(); }
      else if (e.ctrlKey) { e.preventDefault(); submit(); }
    }
  }

  // Inserts dictated text into a textarea at the caret, replacing the selection —
  // the same thing typing would do (v0.9.65). Unlike the note editor there is no
  // CodeMirror here, so the value is spliced by hand and the caret is put after the
  // insertion; without that it would jump to the start on the next keystroke.
  //
  // Spaces are added on whichever side abuts a word character: whisper returns a
  // bare phrase, so dictating mid-sentence would otherwise glue it to the
  // neighbouring word on that side.
  function insertIntoTextarea(el: HTMLTextAreaElement, current: string, text: string): string {
    const from = el.selectionStart ?? current.length;
    const to = el.selectionEnd ?? from;
    const before = current.slice(0, from);
    const after = current.slice(to);
    const padLeft = before !== "" && !/\s$/.test(before);
    const padRight = after !== "" && !/^\s/.test(after);
    const insert = (padLeft ? " " : "") + text + (padRight ? " " : "");
    const next = before + insert + after;
    // The caret is restored after the DOM has the new value, otherwise the browser
    // resets it to the end of the field.
    queueMicrotask(() => {
      el.focus();
      el.setSelectionRange(from + insert.length, from + insert.length);
    });
    return next;
  }

  // The window is declared decorations: false, like the main one, so WebKitGTK
  // draws no title bar — and with it go the system close button and the ability
  // to drag the window. The main window restores both in WindowControls; this one
  // restored neither, leaving Escape as the only way out and no way at all to
  // move it. That is what is fixed here.
  //
  // startDragging on mousedown rather than data-tauri-drag-region, for the reason
  // WindowControls already records: the attribute fires for clicks on nested
  // elements too, so a click on a tab or a button would become a micro-drag.
  // Collapsed-to-a-tab state. Driven by what the backend REPORTS, never by what
  // we asked for: on Wayland the resize silently does not happen, and a UI that
  // assumed success would draw a tab over a full-size window.
  let collapsed = $state(false);
  // Whether collapsing is possible at all here. Unknown until the first attempt,
  // so the control is offered and hides itself if the attempt changes nothing —
  // better than hiding a working feature behind a guess about the platform.
  let tabPossible = $state(true);

  async function toggleTab() {
    const want = !collapsed;
    const got = await api.toggleQuickTab(want).catch(() => false);
    collapsed = got;
    // Asked to collapse and nothing happened: this platform cannot do it.
    if (want && !got) tabPossible = false;
  }

  async function startDrag(e: MouseEvent) {
    // Primary button only: a right click belongs to the window manager.
    if (e.button !== 0) return;
    // Only the chrome drags. Anything the user can type in, click or select keeps
    // its own behaviour — dragging from inside a textarea would make selecting
    // text impossible.
    const el = e.target as HTMLElement | null;
    if (el?.closest("input, textarea, button, select, a, [role=button], .subs")) return;
    // A press on a scrollbar arrives as a press on the element that scrolls.
    if (el && el === slotBodyEl && el.scrollHeight > el.clientHeight) return;
    try {
      await getCurrentWindow().startDragging();
    } catch {
      // Dragging is not worth breaking the window over.
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

{#snippet closeBtn(full: boolean)}
  <!-- The way out for the mouse: there is no title bar to close the window with. -->
  <button class="btn-ghost close-btn" onclick={cancel} title={t("Закрыть")} aria-label={t("Закрыть")}>
    <kbd>Esc</kbd>{#if full}<span>{t("закрыть")}</span>{/if}
  </button>
{/snippet}

{#if collapsed}
  <!-- Collapsed: the window is a 28px tab, far too narrow for the form or for
       the buttons above. The whole surface is the control — clicking anywhere on
       it expands the window back. -->
  <button class="quick-tab" class:left={dockLeft} title={t("Развернуть из язычка")} aria-label={t("Развернуть из язычка")} onclick={toggleTab}>
    <Icon name="undock" size={16} />
  </button>
{:else}
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="container" onmousedown={startDrag}>
  <!-- One header for all three modes. No ✕ in the corner: every mode has its own
       close button at the bottom and Escape always works, and a cross here used to
       land on the Ctrl Tab hint. -->
  <div class="head">
    <div class="seg" role="tablist">
      {#each [["task", t("Задача")], ["note", t("Заметка")], ["pinned", t("Слот")]] as [m, label] (m)}
        <button type="button" role="tab" aria-selected={mode === m} class:active={mode === m}
          onclick={() => switchTo(m as Mode)}>{label}</button>
      {/each}
    </div>
    <span class="spacer"></span>
    <kbd>Ctrl Tab</kbd>
    <!-- Collapses the window to a tab at its docked edge. Only shown while that
         looks possible: with no edge configured, or on a platform that ignores the
         resize, the first attempt reports failure and the control goes away rather
         than sitting there doing nothing. -->
    {#if tabPossible}
      <button class="quick-tab-btn btn-icon" class:left={dockLeft} title={t("Свернуть к краю")} aria-label={t("Свернуть к краю")} onclick={toggleTab}>
        <Icon name="dock" size={16} />
      </button>
    {/if}
  </div>

  {#if errorMsg}
    <p class="error" role="alert">{errorMsg}</p>
  {/if}

  {#if mode === "pinned"}
    {#if pinned}
      <input class="lead-input pin-title" bind:value={pinnedTitle} placeholder={t("Заголовок")}
        oninput={() => saved = false} />
      <!-- The text and the checklist scroll together: two separate scroll boxes in a
           window this low would leave each a couple of lines tall. -->
      <div class="slot-body" bind:this={slotBodyEl}>
        <div class="field-with-voice grow" class:fill={pinned.kind === "note"} data-value={pinnedText}>
          <!-- svelte-ignore a11y_autofocus -->
          <textarea class="desc-input pin-text" bind:this={pinnedTextEl} bind:value={pinnedText}
            placeholder={pinned.kind === "task" ? t("Описание") : t("Текст заметки")}
            rows="1" autofocus oninput={() => saved = false}></textarea>
          <VoiceButton onText={(text) => {
            if (!pinnedTextEl) return;
            pinnedText = insertIntoTextarea(pinnedTextEl, pinnedText, text);
            saved = false;
          }} />
        </div>

        <!-- The checklist belongs to a task only: notes have no subtasks. Edits here
             reach the DB by themselves (after a typing pause, and also on Escape and
             "Save"), so the "Save" button below is about the title and the text. -->
        {#if pinned.kind === "task"}
          <div class="subs">
            <ChecklistEditor
              bind:value={subsText}
              placeholder={t("Подзадача на строку (Enter — ещё строка)")}
              onchange={scheduleSubsFlush}
              onSubmit={submit}
            />
          </div>
        {/if}
      </div>

      <div class="footer">
        {@render closeBtn(true)}
        <span class="spacer"></span>
        {#if saved}<span class="pin-saved" role="status">{t("Сохранено")}</span>{/if}
        <!-- Names what is being edited: nothing else in the window says whether the
             slot holds a task or a note. -->
        <button class="btn-primary" onclick={savePinned} disabled={busy || !pinnedTitle.trim()}>
          {pinned.kind === "task" ? t("Сохранить задачу") : t("Сохранить заметку")}
        </button>
      </div>
    {:else}
      <!-- An empty slot is not an error: the user has pinned nothing yet, or what was
           pinned has been deleted. We explain how to pin instead of showing an
           empty window. -->
      <div class="pin-empty">
        <p class="pin-empty-title">{t("Слот пуст")}</p>
        <p class="pin-empty-hint">
          {t("Закрепите задачу или заметку кнопкой-молнией, и она будет открываться здесь сразу на правку")}
        </p>
      </div>
      <div class="footer">{@render closeBtn(true)}</div>
    {/if}
  {:else if mode === "task"}
    <!-- The title carries the window. It is borderless and larger than anything
         else here so the window reads as "type here" at a glance instead of as a
         form to be filled in top to bottom. -->
    <!-- svelte-ignore a11y_autofocus -->
    <input class="lead-input" bind:value={title} placeholder={t("Название задачи")} autofocus />

    <div class="field-with-voice desc-field">
      <!-- The placeholder is where this gesture is discoverable: nothing else on
           the screen hints that Shift+Enter does anything. -->
      <textarea class="desc-input" bind:this={descriptionEl} bind:value={description}
        placeholder={t("Описание, Shift Enter добавит подзадачу")}></textarea>
      <VoiceButton onText={(text) => {
        if (!descriptionEl) return;
        description = insertIntoTextarea(descriptionEl, description, text);
      }} />
    </div>

    <!-- The footer holds what qualifies the task rather than what the task is:
         parameters on the left, the commit on the right. Separating them by role
         is what lets the eye skip the row entirely when the defaults are fine. -->
    <div class="footer">
      <div class="params">
        <Select
          value={priority}
          options={priorities}
          onChange={(v) => priority = v}
          ariaLabel={t("Приоритет")}
        />
        <Select
          value={category}
          options={categoryStore.categories.map((c) => ({ value: c.id, label: categoryStore.name(c.id) }))}
          onChange={(v) => category = v}
          ariaLabel={t("Категория")}
        />
      </div>
      {@render closeBtn(false)}
      <button class="btn-primary" onclick={createTask} disabled={busy || !title.trim()}>{t("Создать")}</button>
    </div>
  {:else}
    {#if fromClipboard}
      <p class="clip-hint">{t("Текст из буфера обмена, его можно поправить")}</p>
    {/if}
    <!-- svelte-ignore a11y_autofocus -->
    <input class="lead-input" bind:value={noteTitle} placeholder={t("Заголовок заметки")} autofocus
      oninput={() => fromClipboard = false} />
    <div class="field-with-voice desc-field">
      <textarea class="desc-input" bind:this={noteContentEl} bind:value={noteContent}
        placeholder={t("Текст заметки, Ctrl Enter создаст её")}
        oninput={() => fromClipboard = false}></textarea>
      <VoiceButton onText={(text) => {
        if (!noteContentEl) return;
        noteContent = insertIntoTextarea(noteContentEl, noteContent, text);
        fromClipboard = false;
      }} />
    </div>

    <div class="footer">
      {@render closeBtn(true)}
      <span class="spacer"></span>
      <button class="btn-primary" onclick={createNote} disabled={busy || (!noteTitle.trim() && !noteContent.trim())}>{t("Создать")}</button>
    </div>
  {/if}
</div>
{/if}

<style>
  .container {
    display: flex;
    flex-direction: column;
    height: 100vh;
    padding: 16px 20px;
    background: var(--bg-primary);
  }

  .head {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: 8px;
    margin-bottom: 14px;
  }

  .spacer { flex: 1; }

  /* A normal item of the header row, so the row lays it out beside the Ctrl Tab
     hint instead of on top of it. */
  .quick-tab-btn {
    padding: 6px;
    margin-right: -6px;
    color: var(--text-secondary);
  }
  .quick-tab-btn:hover { color: var(--text-primary); }

  /* The arrow is drawn for the right edge. */
  .left :global(svg) { transform: scaleX(-1); }

  /* The collapsed tab: the entire window. No padding to fight over, and the
     icon centred, because at 28px wide there is room for nothing else. */
  .quick-tab {
    display: grid;
    place-items: center;
    width: 100vw;
    height: 100vh;
    padding: 0;
    border-radius: 0;
    background: var(--bg-card);
    color: var(--text-secondary);
  }
  .quick-tab:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .error,
  .clip-hint {
    margin: 0 0 8px;
    font-size: 12px;
    color: var(--text-secondary);
  }
  .error { color: var(--danger); }

  /* The one field the window is about. Borderless and larger than the body text:
     a boxed input the same size as everything else made the window read as a form,
     and the first thing to do here is type. The focus ring is dropped with it —
     the caret already sits in this field on open, and a ring around the only lead
     element is noise. */
  .lead-input {
    flex-shrink: 0;
    padding: 0;
    border: none;
    background: transparent;
    font-size: 19px;
    font-weight: 500;
    line-height: 1.3;
    text-overflow: ellipsis;
  }
  .lead-input:focus,
  .desc-input:focus { outline: none; }

  .lead-input::placeholder,
  .desc-input::placeholder { color: var(--text-secondary); }

  /* The secondary field fills whatever is left between the title and the footer,
     so the window has no dead space at the bottom regardless of its height. */
  .desc-field {
    flex: 1;
    min-height: 0;
    margin-top: 10px;
  }

  .desc-input {
    flex: 1;
    min-height: 0;
    padding: 0;
    border: none;
    border-radius: 0;
    background: transparent;
    resize: none;
    font-size: 14px;
    line-height: 1.55;
  }

  .field-with-voice {
    position: relative;
    display: flex;
    flex-direction: column;
  }

  /* In the corner of the field rather than beside it: a button in the row would
     squeeze the text. The text keeps clear of it instead of running underneath. */
  .field-with-voice :global(.voice-btn) {
    position: absolute;
    top: -3px;
    right: -5px;
  }
  .field-with-voice :global(.voice-btn:not(.recording)) {
    border-color: transparent;
    background: transparent;
  }
  .field-with-voice:has(:global(.voice-btn)) .desc-input,
  .grow:has(:global(.voice-btn))::after { padding-right: 32px; }

  /* ===== Slot ===== */
  .slot-body {
    flex: 1;
    min-height: 0;
    margin-top: 10px;
    overflow-y: auto;
    /* The scrollbar sits in the window's own margin. */
    margin-right: -12px;
    padding-right: 12px;
  }

  /* As tall as its text: a hidden copy of the text shares the grid cell with the
     textarea and sets the height. `field-sizing` would do it in one line, but the
     app's webview does not have it. */
  .grow { display: grid; }
  .grow::after {
    content: attr(data-value) " ";
    visibility: hidden;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-size: 14px;
    line-height: 1.55;
  }
  .grow > textarea,
  .grow::after { grid-area: 1 / 1; min-width: 0; }
  .grow > textarea { overflow: hidden; overflow-wrap: anywhere; }

  /* A note has nothing below its text, so the field takes the whole area. */
  .grow.fill { min-height: 100%; }

  .subs { margin-top: 10px; }
  .subs :global(.checklist-editor) {
    max-height: none;
    border: none;
    background: transparent;
  }
  .subs :global(.cm-content) { padding: 0; }
  /* A long subtask wraps under its own text, not under the box. */
  .subs :global(.cm-line) { padding: 3px 0 3px 20px; text-indent: -20px; }
  .subs :global(.cm-placeholder) { text-indent: 0; }

  .pin-empty {
    flex: 1;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 6px;
  }
  .pin-empty-title {
    margin: 0;
    font-size: 19px;
    font-weight: 500;
  }
  .pin-empty-hint {
    max-width: 380px;
    margin: 0;
    line-height: 1.5;
    color: var(--text-secondary);
  }

  /* ===== Footer ===== */
  .footer {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: 8px;
    margin-top: 12px;
    padding-top: 14px;
    border-top: 1px solid var(--border);
  }
  .footer .btn-primary { padding: 6px 14px; }

  .close-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text-secondary);
  }
  .close-btn:first-child { margin-left: -12px; }

  .params {
    display: flex;
    flex: 1;
    gap: 8px;
    min-width: 0;
  }
  /* The two share the room left of the buttons, so a long category name is cut
     instead of pushing them out of the window. */
  .params > :global(*) {
    flex: 0 1 auto;
    width: auto;
    min-width: 0;
  }

  .pin-saved {
    font-size: 12px;
    color: var(--text-secondary);
  }
</style>
