<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { api } from "../api/tauri";
  import Icon from "./Icon.svelte";

  import { t } from "../i18n.svelte";
  import { duration } from "../datetime";
  // `prominent` is the version on "Today": there starting a pomodoro is the main
  // action of the screen, in the sidebar it is one row among others.
  let { prominent = false }: { prominent?: boolean } = $props();
  let workMins: number | null = $state(null);

  // Polled once a second: the state lives in the DB (settings) and is written by a
  // loop on the backend at every phase change; here we merely reflect it.
  let phase = $state<"work" | "break" | "paused" | "off">("off");
  let until: Date | null = $state(null);
  let now = $state(new Date());

  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let tickTimer: ReturnType<typeof setInterval> | null = null;

  async function poll() {
    try {
      const s = await api.getPomodoroState();
      phase = (s.phase as typeof phase) ?? "off";
      until = s.until ? new Date(s.until) : null;
    } catch {
      // The AI provider has nothing to do with it, but the tracker may have failed to
      // start — we quietly keep the previous state
    }
  }

  onMount(() => {
    poll();
    api.getSettings().then(s => workMins = s.pomodoro_work_mins).catch(() => {});
    pollTimer = setInterval(poll, 3000);
    tickTimer = setInterval(() => { now = new Date(); }, 1000);
  });
  onDestroy(() => {
    if (pollTimer) clearInterval(pollTimer);
    if (tickTimer) clearInterval(tickTimer);
  });

  const remainingLabel = $derived.by(() => {
    if (!until) return "";
    const secs = Math.max(0, Math.round((until.getTime() - now.getTime()) / 1000));
    return duration(secs, true);
  });

  // The phase icon is an SVG: timer for work and pauses, coffee for a break
  const phaseLabel = $derived(
    phase === "work" ? t("Фокус") : phase === "break" ? t("Перерыв") : phase === "paused" ? t("Пауза") : ""
  );
  const phaseIcon = $derived(phase === "break" ? "coffee" : "timer");

  async function togglePause() {
    await api.pomodoroTogglePause();
    await poll();
  }
  async function skip() {
    await api.pomodoroSkip();
    await poll();
  }
  async function start() {
    await api.pomodoroStart();
    await poll();
  }
  async function stop() {
    await api.pomodoroStop();
    await poll();
  }
</script>

{#if phase === "off"}
  <!-- Idle: the button IS the widget. Wrapping it in a .card put a bordered,
       filled rectangle around a transparent .btn-icon, so the card read as the
       button and the real control was the small invisible thing inside it —
       clicking the obvious target did nothing. -->
  <button class="pomo-start" class:btn-primary={prominent} class:prominent title={t("Начать помидор")} onclick={start}>
    <Icon name={prominent ? "play" : "timer"} size={16} />
    <span>{prominent ? t("Начать помидор") : t("Помидор")}</span>
    {#if workMins}<span class="pomo-mins">{duration(workMins * 60, true)}</span>{/if}
  </button>
{:else}
  <div class="pomo card">
    <span class="pomo-label"><Icon name={phaseIcon} size={16} /> {phaseLabel}</span>
    {#if phase !== "paused"}
      <span class="pomo-time">{remainingLabel}</span>
    {/if}
    <div class="pomo-actions">
      <button class="btn-icon" title={phase === "paused" ? t("Продолжить") : t("Пауза")} onclick={togglePause}>
        {#if phase === "paused"}<Icon name="play" />{:else}<Icon name="pause" />{/if}
      </button>
      <button class="btn-icon" title={t("Пропустить фазу")} onclick={skip}><Icon name="skip" /></button>
      <button class="btn-icon" title={t("Остановить")} onclick={stop}><Icon name="stop" /></button>
    </div>
  </div>
{/if}

<style>
  .pomo {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    margin-bottom: 6px;
    border-radius: var(--radius);
  }

  .pomo-label {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .pomo-time {
    font-family: var(--font-mono);
    font-weight: 500;
    color: var(--time);
  }

  .pomo-actions {
    flex-basis: 100%;
    display: flex;
    gap: 4px;
  }

  .pomo-actions button {
    flex: 1;
    height: 28px;
    background: var(--bg-hover);
  }

  /* The same row as the navigation above it. */
  .pomo-start {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    height: 32px;
    padding: 0 10px;
    text-align: left;
  }

  .pomo-start:not(.prominent) {
    border-color: transparent;
    background: transparent;
    color: var(--text-secondary);
  }

  .pomo-start:not(.prominent):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .pomo-start.prominent {
    height: 40px;
    padding: 0 16px;
  }

  .pomo-mins {
    margin-left: auto;
    font-family: var(--font-mono);
    font-size: 12px;
  }
</style>
