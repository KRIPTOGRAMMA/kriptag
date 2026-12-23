<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { api } from "../api/tauri";
  import Icon from "./Icon.svelte";
  import type { ActiveSession } from "../types";

  import { t } from "../i18n.svelte";
  import { duration } from "../datetime";
  let session: ActiveSession | null = $state(null);
  let now = $state(new Date());

  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let tickTimer: ReturnType<typeof setInterval> | null = null;

  async function poll() {
    try {
      session = await api.getActiveSession();
    } catch {}
  }

  function stop() {
    api.stopTaskTracking().then(() => poll());
  }

  const elapsedLabel = $derived.by(() => {
    if (!session) return "";
    const started = new Date(session.started_at);
    const secs = Math.max(0, Math.round((now.getTime() - started.getTime()) / 1000));
    return duration(secs);
  });

  onMount(() => {
    poll();
    pollTimer = setInterval(poll, 3000);
    tickTimer = setInterval(() => { now = new Date(); }, 1000);
  });
  onDestroy(() => {
    if (pollTimer) clearInterval(pollTimer);
    if (tickTimer) clearInterval(tickTimer);
  });
</script>

{#if session}
  <div class="track card">
    <Icon name="play" size={16} />
    <div class="track-text">
      <div class="track-label" title={session.title}>{session.title}</div>
      <div class="track-time">{elapsedLabel}</div>
    </div>
    <button class="btn-icon track-stop" title={t("Остановить трекинг")} aria-label={t("Остановить трекинг")} onclick={stop}><Icon name="stop" /></button>
  </div>
{/if}

<style>
  .track {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
    margin-bottom: 6px;
    border-radius: var(--radius);
  }

  .track-text {
    flex: 1;
    min-width: 0;
  }

  .track-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .track-time {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--time);
  }

  .track-stop {
    width: 28px;
    height: 28px;
    padding: 0;
    flex-shrink: 0;
    background: var(--bg-hover);
  }
</style>
