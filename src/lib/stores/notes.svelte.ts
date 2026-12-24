import { api } from "../api/tauri";
import { runGuarded } from "../guard";
import type { Note, CreateNotePayload, UpdateNotePayload } from "../types";

let notes: Note[] = $state([]);
let deletedNotes: Note[] = $state([]);
let error: string | null = $state(null);
// The "open this note" signal, set from global search; Notes.svelte reacts through
// an $effect and selects the note in the editor.
let focusNoteId: string | null = $state(null);
// Raised once, cleared by the Notes screen as it acts on it.
let dailyRequested = $state(false);
let createRequested = $state(false);
// The text of a note that could not be saved when its screen was left.
let draft: { id: string; title: string; content: string } | null = null;
let loadSeq = 0;

// See tasks.svelte.ts for why this wrapper stays local instead of moving into
// guard.ts: it closes over the store's own `error` rune.
async function guard<T>(op: () => Promise<T>, fallback: T): Promise<T> {
  const r = await runGuarded(op);
  if (r.ok) {
    error = null;
    return r.value;
  }
  error = r.error;
  return fallback;
}

export const noteStore = {
  get notes() { return notes; },
  get deletedNotes() { return deletedNotes; },
  get error() { return error; },
  clearError() { error = null; },
  get focusNoteId() { return focusNoteId; },
  requestFocus(id: string) { focusNoteId = id; },
  clearFocus() { focusNoteId = null; },
  get dailyRequested() { return dailyRequested; },
  requestDaily() { dailyRequested = true; },
  clearDaily() { dailyRequested = false; },
  get createRequested() { return createRequested; },
  requestCreate() { createRequested = true; },
  clearCreate() { createRequested = false; },

  // Like taskStore.guarded: a failure goes to the banner.
  async guarded(op: () => Promise<void>): Promise<void> {
    await guard(op, undefined);
  },

  keepDraft(d: { id: string; title: string; content: string }) { draft = d; },
  takeDraft(id: string) {
    if (draft?.id !== id) return null;
    const d = draft;
    draft = null;
    return d;
  },

  // Only the newest answer counts: the editor follows this list, and an older one arriving
  // late would put the previous text back.
  async load() {
    const seq = ++loadSeq;
    const fresh = await guard(() => api.getNotes(), null);
    if (fresh && seq === loadSeq) notes = fresh;
  },

  async create(payload: CreateNotePayload): Promise<Note | null> {
    const note = await guard(() => api.createNote(payload), null);
    if (note) await noteStore.load();
    return note;
  },

  // Not routed through guard(): the sentinel below must be told apart from a real
  // failure before the error reaches the banner.
  // False means the change was not saved.
  async update(id: string, patch: UpdateNotePayload): Promise<boolean> {
    const r = await runGuarded(() => api.updateNote(id, patch));
    if (!r.ok) {
      // Autosave racing deletion: the note was deleted while this save was still in
      // flight (an 800ms debounce). The backend sends a sentinel — we ignore it
      // quietly, the list is already up to date thanks to a parallel load().
      if (r.error.includes("__NOTE_DELETED__")) return true;
      error = r.error;
      return false;
    }
    error = null;
    await noteStore.load();
    return true;
  },

  async remove(id: string): Promise<boolean> {
    const ok = await guard(async () => { await api.deleteNote(id); return true; }, false);
    if (ok) await noteStore.load();
    return ok;
  },

  async loadDeleted() {
    deletedNotes = await guard(() => api.getDeletedNotes(), deletedNotes);
  },

  async restore(id: string) {
    if (await guard(async () => { await api.restoreNote(id); return true; }, false)) {
      await noteStore.loadDeleted();
      await noteStore.load();
    }
  },

  async purge(id: string) {
    if (await guard(async () => { await api.purgeDeletedNote(id); return true; }, false)) {
      await noteStore.loadDeleted();
    }
  },
};
