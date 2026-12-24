<script lang="ts">
  import { routineStore } from "../stores/routines.svelte";
  import { onMount } from "svelte";
  import { backdropClose } from "../backdrop";
  import Icon from "./Icon.svelte";
  import Switch from "./Switch.svelte";

  // `t` is taken here by a local variable, so the translation helper is imported as `tr`.
  import { t as tr, tErr as trErr } from "../i18n.svelte";
  import { hhmmFromMins } from "../datetime";
  let { onClose }: { onClose: () => void } = $props();

  const DAYS = $derived([tr("Пн"), tr("Вт"), tr("Ср"), tr("Чт"), tr("Пт"), tr("Сб"), tr("Вс")]);

  let editingId = $state<string | null | undefined>(undefined);
  let editTitle = $state("");
  let editDays = $state<boolean[]>([false, false, false, false, false, false, false]);
  let editStart = $state("08:00");
  let editDuration = $state("60");
  let editActive = $state(true);

  function openNew() {
    editingId = null;
    editTitle = "";
    editDays = [false, false, false, false, false, false, false];
    editStart = "08:00";
    editDuration = "60";
    editActive = true;
  }

  function openEdit(r: { id: string; title: string; days_mask: number; start_mins: number; duration_mins: number; active: boolean }) {
    editingId = r.id;
    editTitle = r.title;
    editDays = DAYS.map((_, i) => (r.days_mask & (1 << i)) !== 0);
    editStart = hhmmFromMins(r.start_mins);
    editDuration = String(r.duration_mins);
    editActive = r.active;
  }

  function toMask(days: boolean[]): number {
    return days.reduce((acc, d, i) => acc | (d ? 1 << i : 0), 0);
  }

  function toMins(t: string): number {
    const [h, m] = t.split(":").map(Number);
    return h * 60 + (m || 0);
  }

  const canSave = $derived(editTitle.trim() !== "" && editDays.some(Boolean));

  // A switch flips on click, before the save. When the save fails the row has not
  // changed, so nothing would flip it back: remounting reads the real value again.
  let failedToggles = $state(0);
  async function toggle(id: string, active: boolean) {
    await routineStore.update(id, { active });
    if (routineStore.error) failedToggles++;
  }

  function daysLabel(mask: number): string {
    if (mask === 127) return tr("Каждый день").toLowerCase();
    return DAYS.filter((_, i) => mask & (1 << i)).join(" ").toLowerCase();
  }

  async function save() {
    if (!canSave) return;
    const mask = toMask(editDays);
    const start = toMins(editStart);
    const dur = Math.max(15, parseInt(editDuration) || 60);
    if (editingId) {
      await routineStore.update(editingId, {
        title: editTitle.trim(),
        days_mask: mask,
        start_mins: start,
        duration_mins: dur,
      });
    } else {
      await routineStore.create(editTitle.trim(), mask, start, dur);
    }
    editingId = undefined;
  }

  onMount(() => {
    routineStore.load();
  });
</script>

<svelte:window onkeydown={(e) => { if (e.key === "Escape") onClose(); }} />

<div class="overlay backdrop" role="presentation" use:backdropClose={onClose}>
  <div class="modal dialog" role="dialog" aria-modal="true" aria-labelledby="routines-title" tabindex="-1">
    <div class="head">
      <h3 class="dialog-title" id="routines-title">{tr("Рутины")}</h3>
      <button class="btn-icon" title={tr("Закрыть")} aria-label={tr("Закрыть")} onclick={onClose}><Icon name="x" size={16} /></button>
    </div>

    <!-- Routines are only created and edited here, so this is the one place their
         failures can reach the user. -->
    {#if routineStore.error}
      <div class="alert routine-error">
        <span>{trErr(routineStore.error)}</span>
        <button class="btn-icon" title={tr("Скрыть")} aria-label={tr("Скрыть")} onclick={() => routineStore.clearError()}><Icon name="x" size={14} /></button>
      </div>
    {/if}

    {#if routineStore.routines.length > 0}
      <div class="list">
        {#each routineStore.routines as r (r.id)}
          <div class="row">
            <div class="row-info">
              <span class="row-title" class:inactive={!r.active} title={r.title}>{r.title}</span>
              <span class="row-meta"><span class="num">{hhmmFromMins(r.start_mins)}–{hhmmFromMins(r.start_mins + r.duration_mins)}</span>, {daysLabel(r.days_mask)}</span>
            </div>
            <button class="btn-icon" onclick={() => openEdit(r)} title={tr("Редактировать")} aria-label={tr("Редактировать")}><Icon name="pencil" /></button>
            <button class="btn-icon" onclick={() => routineStore.remove(r.id)} title={tr("Удалить")} aria-label={tr("Удалить")}><Icon name="trash" /></button>
            {#key failedToggles}
              <span title={r.active ? tr("Выключить") : tr("Включить")}>
                <Switch checked={r.active} onchange={(v) => toggle(r.id, v)} ariaLabel={r.title} />
              </span>
            {/key}
          </div>
        {/each}
      </div>
    {:else if editingId === undefined}
      <p class="none">{tr("Рутина занимает одно и то же время в выбранные дни недели")}</p>
    {/if}

    {#if editingId !== undefined}
      <div class="edit-form">
        <h4 class="section-title">{editingId ? tr("Изменить рутину") : tr("Новая рутина")}</h4>
        <input bind:value={editTitle} placeholder={tr("Название рутины")} />
        <div class="day-picker">
          {#each DAYS as d, i}
            <label class="day-chip">
              <input type="checkbox" bind:checked={editDays[i]} />
              <span>{d}</span>
            </label>
          {/each}
        </div>
        <div class="time-row">
          <label>{tr("Начало")} <input type="time" bind:value={editStart} /></label>
          <label>{tr("Длительность, мин")} <input type="number" bind:value={editDuration} min="15" /></label>
        </div>
      </div>
      <div class="actions">
        <button class="btn-ghost" onclick={() => editingId = undefined}>{tr("Отмена")}</button>
        <button class="btn-primary" onclick={save} disabled={!canSave}>{editingId ? tr("Сохранить") : tr("Добавить")}</button>
      </div>
    {:else}
      <div class="actions">
        <button class="btn-primary" onclick={openNew}>{tr("Новая рутина")}</button>
      </div>
    {/if}
  </div>
</div>

<style>
  .backdrop { padding: 16px; }

  .dialog {
    width: 100%;
    max-width: 520px;
    padding: 24px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .dialog-title {
    margin: 0;
    font-size: 18px;
    font-weight: 500;
  }

  /* .alert is a plain block globally; the dismiss button needs it to be a row. */
  .routine-error {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin: 0;
  }

  /* No scroller of its own: the dialog already scrolls when it gets too tall. */
  .list { border-top: 1px solid var(--border); }

  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 0;
    border-bottom: 1px solid var(--border);
  }

  .row:last-child { border-bottom: none; }

  .row > .btn-icon { padding: 6px; }

  .row-info {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .row-title {
    font-size: 14px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .row-title.inactive { color: var(--text-secondary); }

  .row-meta {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .num { font-family: var(--font-mono); }

  .none {
    margin: 0;
    font-size: 13px;
    color: var(--text-secondary);
  }

  .edit-form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .edit-form .section-title { margin: 0; }

  .day-picker {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .day-chip {
    position: relative;
    padding: 5px 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    font-size: 13px;
    color: var(--text-secondary);
  }

  .day-chip:has(input:checked) {
    background: var(--bg-hover);
    border-color: var(--text-secondary);
    color: var(--text-primary);
  }

  .day-chip:has(input:focus-visible) {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  /* Invisible over its chip, as in the task dialog: still a real checkbox. */
  .day-chip input {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    margin: 0;
    opacity: 0;
    cursor: pointer;
  }

  .time-row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 16px;
  }

  .time-row label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .time-row input { font-family: var(--font-mono); }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 16px;
    border-top: 1px solid var(--border);
  }
</style>
