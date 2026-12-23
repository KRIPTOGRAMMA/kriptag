<script lang="ts">
  import type { Task } from "../types";
  import { categoryStore } from "../stores/categories.svelte";
  import { projectStore } from "../stores/projects.svelte";

  import { t, i18n } from "../i18n.svelte";
  import { localeTag } from "../datetime";
  type Props = {
    task: Task;
    onClose: () => void;
  };

  let { task, onClose }: Props = $props();

  const projectName = $derived(
    task.project_id ? (projectStore.projects.find(p => p.id === task.project_id)?.name ?? null) : null
  );

  function formatDate(iso: string | null): string {
    if (!iso) return "—";
    return new Date(iso).toLocaleString(localeTag(i18n.lang), { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" });
  }

  function handleBackdropClick(e: MouseEvent) {
    if (e.target === e.currentTarget) onClose();
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") onClose();
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<div role="dialog" aria-modal="true" class="overlay backdrop" onclick={handleBackdropClick}>
  <div class="modal dialog">
    <h2 class="dialog-title">{task.title}</h2>

    {#if task.description}
      <div class="desc-text">{task.description}</div>
    {/if}

    {#if task.subtasks.length > 0}
      <div class="checklist">
        {#each task.subtasks as sub (sub.id)}
          <div class="check-row">
            <input type="checkbox" checked={sub.done} disabled />
            <span class:sub-done={sub.done}>{sub.title}</span>
          </div>
        {/each}
      </div>
    {/if}

    <dl class="facts">
      <dt>{t("Категория")}</dt>
      <dd><span class="cat-label" style="--cat: {categoryStore.color(task.category)}">{categoryStore.name(task.category)}</span></dd>
      {#if projectName}
        <dt>{t("Проект")}</dt>
        <dd>{projectName}</dd>
      {/if}
      {#if task.tags.length > 0}
        <dt>{t("Теги")}</dt>
        <dd>{task.tags.map(tag => `#${tag}`).join(" ")}</dd>
      {/if}
      <dt>{t("Создана")}</dt>
      <dd class="mono">{formatDate(task.created_at)}</dd>
      <dt>{t("Завершена")}</dt>
      <dd class="mono">{formatDate(task.completed_at)}</dd>
    </dl>

    <div class="actions">
      <button class="btn-primary" onclick={onClose}>{t("Закрыть")}</button>
    </div>
  </div>
</div>

<style>
  .backdrop {
    align-items: center;
    padding: 16px;
  }

  .dialog {
    width: 100%;
    max-width: 520px;
    max-height: 90vh;
    overflow-y: auto;
    padding: 24px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .dialog-title {
    margin: 0;
    font-size: 18px;
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .desc-text {
    color: var(--text-secondary);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .checklist {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .check-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .sub-done {
    text-decoration: line-through;
    color: var(--text-secondary);
  }

  .facts {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 8px 32px;
  }

  .facts dt { color: var(--text-secondary); }
  .facts dd { overflow-wrap: anywhere; }
  .facts .cat-label { font-size: 13px; color: var(--text-primary); }
  .mono { font-family: var(--font-mono); font-size: 12px; }

  .actions {
    display: flex;
    justify-content: flex-end;
    padding-top: 16px;
    border-top: 1px solid var(--border);
  }
</style>
