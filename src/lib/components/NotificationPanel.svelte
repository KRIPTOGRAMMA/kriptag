<script lang="ts">
  import { onMount } from "svelte";
  import { api } from "../api/tauri";
  import Icon from "./Icon.svelte";
  import type { NotificationEntry } from "../types";

  import { t, i18n } from "../i18n.svelte";
  import { hhmm, localeTag } from "../datetime";
  let { onClose, onOpenNote }: { onClose: () => void; onOpenNote?: (id: string) => void } = $props();

  let entries: NotificationEntry[] = $state([]);
  let loading = $state(true);

  const KIND_ICONS: Record<string, string> = {
    deadline: "flag",
    block: "calendar",
    digest: "sun",
    goal: "target",
    app_limit: "clock",
    pomodoro: "timer",
    overdue: "alert",
    missed_days: "alert",
    nudge: "coffee",
    activity_return: "bell",
    note_reminder: "bell",
  };

  function openEntry(e: NotificationEntry) {
    if (e.entity_type === "note" && e.entity_id && onOpenNote) {
      onOpenNote(e.entity_id);
    }
  }

  // The day in words where one word is enough; the time goes to the tooltip then.
  function formatWhen(iso: string): string {
    const d = new Date(iso);
    const now = new Date();
    if (d.toDateString() === now.toDateString()) return hhmm(d);
    const yesterday = new Date(now);
    yesterday.setDate(now.getDate() - 1);
    if (d.toDateString() === yesterday.toDateString()) return t("вчера");
    return d.toLocaleDateString(localeTag(i18n.lang), { day: "numeric", month: "short" });
  }

  function fullWhen(iso: string): string {
    return new Date(iso).toLocaleString(localeTag(i18n.lang), { dateStyle: "long", timeStyle: "short" });
  }

  onMount(async () => {
    try {
      entries = await api.getNotificationLog();
    } finally {
      loading = false;
    }
    // Opening the panel counts as reading the whole current feed.
    await api.markNotificationsRead().catch(() => {});
  });

  async function clearAll() {
    await api.clearNotificationLog().catch(() => {});
    entries = [];
  }
</script>

<svelte:window onkeydown={(e) => { if (e.key === "Escape") onClose(); }} />

<div
  class="overlay notif-overlay"
  role="presentation"
  onclick={(e) => { if (e.target === e.currentTarget) onClose(); }}
>
  <div class="modal notif-panel" role="dialog" aria-modal="true" aria-label={t("Уведомления")}>
    <div class="notif-head">
      <h2>{t("Уведомления")}</h2>
      {#if entries.length > 0}
        <button class="btn-sm" onclick={clearAll}>{t("Очистить")}</button>
      {/if}
      <button class="btn-icon" title={t("Закрыть")} aria-label={t("Закрыть")} onclick={onClose}><Icon name="x" size={16} /></button>
    </div>

    {#if loading}
      <p class="empty">{t("Загрузка…")}</p>
    {:else if entries.length === 0}
      <p class="empty">{t("Уведомлений пока не было")}</p>
    {:else}
      <ul class="notif-list">
        {#each entries as e (e.id)}
          {@const clickable = e.entity_type === "note" && !!e.entity_id}
          <!-- Unread as of the moment the panel opened: opening it marks everything. -->
          <li class="notif-row" class:unread={!e.read_at}>
            <span class="notif-icon"><Icon name={KIND_ICONS[e.kind] ?? "bell"} size={16} /></span>
            {#if clickable}
              <button class="notif-body notif-body-btn" onclick={() => openEntry(e)}>
                <span class="notif-row-title">{e.title}</span>
                {#if e.body}<span class="notif-row-text">{e.body}</span>{/if}
                <span class="notif-row-text open">{t("Открыть заметку")}</span>
              </button>
            {:else}
              <div class="notif-body">
                <span class="notif-row-title">{e.title}</span>
                {#if e.body}<span class="notif-row-text">{e.body}</span>{/if}
              </div>
            {/if}
            <time class="notif-when" datetime={e.created_at} title={fullWhen(e.created_at)}>{formatWhen(e.created_at)}</time>
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</div>

<style>
  /* Beside the sidebar button that opened it: 208px is the sidebar's width. */
  .notif-overlay {
    align-items: flex-end;
    justify-content: flex-start;
    padding: 16px 16px 16px 220px;
  }

  .notif-panel {
    display: flex;
    flex-direction: column;
    width: 400px;
    max-width: 100%;
    max-height: min(560px, 100%);
    overflow: hidden;
  }

  .notif-head {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: 8px;
    padding: 16px 14px 12px 20px;
  }

  .notif-head h2 {
    flex: 1;
    margin: 0;
    font-size: 15px;
    font-weight: 500;
  }

  .notif-head .btn-icon { padding: 6px; }

  .notif-panel .empty { padding: 8px 20px 24px; }

  .notif-list {
    margin: 0;
    padding: 0 20px 8px;
    list-style: none;
    overflow-y: auto;
  }

  .notif-row {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 12px 0;
    border-top: 1px solid var(--border);
  }

  .notif-icon {
    display: inline-flex;
    flex-shrink: 0;
    margin-top: 2px;
    color: var(--text-secondary);
  }

  .notif-body {
    flex: 1;
    min-width: 0;
  }

  .notif-body-btn {
    padding: 0;
    border: none;
    background: transparent;
    text-align: left;
  }

  .notif-row-title,
  .notif-row-text {
    display: block;
    overflow-wrap: anywhere;
  }

  .notif-row-title { color: var(--text-secondary); }

  .unread .notif-row-title {
    color: var(--text-primary);
    font-weight: 500;
  }

  .unread .notif-icon { color: var(--text-primary); }

  .notif-row-text {
    font-size: 12px;
    color: var(--text-secondary);
    white-space: pre-wrap;
  }

  .open { text-decoration: underline; text-underline-offset: 2px; }
  .notif-body-btn:hover .open { color: var(--text-primary); }

  .notif-when {
    flex-shrink: 0;
    margin-top: 1px;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
  }
</style>
