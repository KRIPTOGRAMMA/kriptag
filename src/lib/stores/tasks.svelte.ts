import { api } from "../api/tauri";
import { runGuarded } from "../guard";
import type { Task, CreateTaskPayload, UpdateTaskPayload } from "../types";

let tasks: Task[] = $state([]);
let deletedTasks: Task[] = $state([]);
let error: string | null = $state(null);
// The "open this task" signal, set from global search; Tasks.svelte reacts through
// an $effect and opens TaskModal.
let focusTaskId: string | null = $state(null);
// Requests from the palette: each is raised once and cleared by the screen that acts
// on it. They used to be counters nobody reset, so a screen repeated the action every
// time it was opened.
let createRequested = $state(false); // open the creation modal
let planDayRequested = $state(false); // switching to the Calendar week and running the day plan

// A wrapper instead of a try/catch in every method. The key part is clearing error
// on success: it used to be only set, so the very first failure left the banner
// hanging forever, even once everything worked again. Success and failure are told
// apart by the ok flag rather than by the result's truthiness — otherwise methods
// that legitimately return null, 0 or false would count as failed. On an error the
// fallback is returned to the caller (null or [], per the signature).
async function guard<T>(op: () => Promise<T>, fallback: T): Promise<T> {
  const r = await runGuarded(op);
  if (r.ok) {
    error = null;
    return r.value;
  }
  error = r.error;
  return fallback;
}

export const taskStore = {
  get tasks() { return tasks; },
  get activeTasks() { return tasks.filter(t => !t.hidden); },
  get historyTasks() { return tasks.filter(t => t.hidden); },
  get deletedTasks() { return deletedTasks; },
  get error() { return error; },
  clearError() { error = null; },
  // An arbitrary operation under the same error banner as the rest of the store: the
  // checklist in a row's panel sends its diff through several api calls and does not
  // fit the ready-made methods, yet it must surface an error in the same place the
  // user expects one. False means it failed.
  async guarded(op: () => Promise<void>): Promise<boolean> {
    return guard(async () => { await op(); return true; }, false);
  },
  get focusTaskId() { return focusTaskId; },
  requestFocus(id: string) { focusTaskId = id; },
  clearFocus() { focusTaskId = null; },
  get createRequested() { return createRequested; },
  requestCreate() { createRequested = true; },
  clearCreate() { createRequested = false; },
  get planDayRequested() { return planDayRequested; },
  requestPlanDay() { planDayRequested = true; },
  clearPlanDay() { planDayRequested = false; },

  async load() {
    tasks = await guard(() => api.getTasks(), tasks);
  },

  // Returns the created task, or null when it failed: the modal then stays open.
  async create(payload: CreateTaskPayload): Promise<Task | null> {
    const task = await guard(() => api.createTask(payload), null);
    if (task) await taskStore.load();
    return task;
  },

  async update(id: string, patch: UpdateTaskPayload): Promise<boolean> {
    const ok = await guard(async () => { await api.updateTask(id, patch); return true; }, false);
    if (ok) await taskStore.load();
    return ok;
  },

  async complete(id: string): Promise<boolean> {
    const ok = await guard(async () => { await api.completeTask(id); return true; }, false);
    if (ok) await taskStore.load();
    return ok;
  },

  // Dependencies. Both operations change a task's blocked_by, so the list is
  // reloaded afterwards: the dimming and the completion ban are computed by the
  // backend and cannot be reproduced locally.
  async addDependency(taskId: string, blockerId: string) {
    if (await guard(async () => { await api.addTaskDependency(taskId, blockerId); return true; }, false)) {
      await taskStore.load();
    }
  },

  async removeDependency(taskId: string, blockerId: string) {
    if (await guard(async () => { await api.removeTaskDependency(taskId, blockerId); return true; }, false)) {
      await taskStore.load();
    }
  },

  async remove(id: string) {
    if (await guard(async () => { await api.deleteTask(id); return true; }, false)) {
      await taskStore.load();
      // The Trash is refreshed too: if that panel is open right now the task must
      // appear in it at once rather than only on the next manual switch.
      await taskStore.loadDeleted();
    }
  },

  async loadDeleted() {
    deletedTasks = await guard(() => api.getDeletedTasks(), deletedTasks);
  },

  async restore(id: string) {
    if (await guard(async () => { await api.restoreTask(id); return true; }, false)) {
      await taskStore.loadDeleted();
      await taskStore.load();
    }
  },

  async purge(id: string) {
    if (await guard(async () => { await api.purgeDeletedTask(id); return true; }, false)) {
      await taskStore.loadDeleted();
    }
  },

  async reorder(ids: string[]) {
    if (await guard(async () => { await api.reorderTasks(ids); return true; }, false)) {
      await taskStore.load();
    }
  },

  async search(query: string): Promise<Task[]> {
    if (!query.trim()) return [];
    return await guard(() => api.searchTasks(query), []);
  },
};
