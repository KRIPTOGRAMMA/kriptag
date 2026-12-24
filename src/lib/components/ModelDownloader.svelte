<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { api } from "../api/tauri";
  import type { ModelOption, ModelKind } from "../types";

  import { t, tErr, i18n } from "../i18n.svelte";
  import { localeTag } from "../datetime";

  // Which model this picker manages. Defaults to the chat model: the component
  // existed for it alone before voice input, and both call sites that predate the
  // prop mean exactly that.
  let { kind = "llm" as ModelKind }: { kind?: ModelKind } = $props();

  let options: ModelOption[] = $state([]);
  let selectedId: string = $state("");
  let customUrl = $state("");
  let usingCustomUrl = $state(false);
  let exists = $state(false);
  let installedUrl: string | null = $state(null);
  let sizeBytes = $state(0);
  let downloading = $state(false);
  let pct = $state(0);
  let error: string | null = $state(null);
  let unlisten: (() => void)[] = [];
  let destroyed = false;
  // Started from this very picker, so its end comes as the answer to the command.
  let own = false;

  // Decimal units, as in the names of the download pages; below a gigabyte the size
  // is in megabytes, or the smallest speech model would read as "0.1 GB".
  function size(b: number): string {
    if (b < 1e9) return t("{n} МБ", { n: Math.round(b / 1e6) });
    return t("{n} ГБ", { n: (b / 1e9).toLocaleString(localeTag(i18n.lang), { maximumFractionDigits: 1 }) });
  }

  const selectedUrl = $derived(
    usingCustomUrl ? customUrl : (options.find(o => o.id === selectedId)?.url ?? "")
  );

  async function refresh() {
    const s = await api.modelStatus(kind);
    exists = s.exists;
    sizeBytes = s.size_bytes;
    installedUrl = s.installed_url;
    // A download goes on in the backend after this picker has left the screen.
    if (s.downloading_pct != null) {
      downloading = true;
      pct = s.downloading_pct;
    }
  }

  /// Points the picker at the model that is actually installed.
  ///
  /// Without this the picker fell back to the recommended entry every time
  /// Settings was reopened, so it claimed an install the user never made — the
  /// file on disk has a fixed name and carries no identity, which is why the url
  /// is remembered in settings instead.
  ///
  /// A url outside the catalogue means the user pasted their own, so the custom
  /// field is reopened with it rather than silently losing it.
  function selectInstalled() {
    if (!installedUrl) return;
    const match = options.find(o => o.url === installedUrl);
    if (match) {
      selectedId = match.id;
      usingCustomUrl = false;
    } else {
      usingCustomUrl = true;
      customUrl = installedUrl;
    }
  }

  onMount(async () => {
    try {
      // Before the status is read, or a download ending in between would go unnoticed.
      // Both pickers hear the same events, so each ignores the other's progress —
      // otherwise downloading the chat model would animate the voice picker too.
      unlisten.push(await listen<{ pct: number; kind: ModelKind }>("model-download-progress", ({ payload }) => {
        if (payload.kind !== kind) return;
        pct = payload.pct;
      }));
      unlisten.push(await listen<{ kind: ModelKind; error: string | null }>("model-download-finished", ({ payload }) => {
        if (payload.kind !== kind || own) return;
        downloading = false;
        error = payload.error;
        refresh().then(selectInstalled).catch((e) => { error = String(e); });
      }));
      if (destroyed) { stopListening(); return; }
      options = await api.listModelOptions(kind);
      const recommended = options.find(o => o.recommended) ?? options[0];
      if (recommended) selectedId = recommended.id;
      await refresh();
      // After refresh, so the installed model wins over the recommended default.
      // The recommendation is only what to pick when nothing is installed yet.
      selectInstalled();
    } catch (e) {
      error = String(e);
    }
  });

  function stopListening() {
    for (const stop of unlisten) stop();
    unlisten = [];
  }

  onDestroy(() => { destroyed = true; stopListening(); });

  async function download() {
    if (!selectedUrl) return;
    own = true;
    error = null;
    downloading = true;
    pct = 0;
    try {
      await api.downloadModel(selectedUrl, kind);
      await refresh();
    } catch (e) {
      error = String(e);
    } finally {
      own = false;
      downloading = false;
    }
  }
</script>

<div class="model-picker">
  <div class="option-list">
    {#each options as opt (opt.id)}
      <label class="option">
        <input
          type="radio"
          name="model-option-{kind}"
          checked={!usingCustomUrl && selectedId === opt.id}
          disabled={downloading}
          onchange={() => { usingCustomUrl = false; selectedId = opt.id; }}
        />
        <div class="option-body">
          <div class="option-title">
            {opt.name}
            {#if opt.recommended}<span class="recommended">{t("рекомендуется")}</span>{/if}
          </div>
          <!--
            The description arrives from Rust (commands/model.rs) as a fixed
            string rather than from the DB, so it is translated at render time,
            like the help and the hotkey names. Coverage is verified by the
            "model descriptions (model.rs) are in the EN dictionary" test.
          -->
          <div class="option-desc">{t(opt.description)}</div>
        </div>
        <div class="option-meta">{t("{size}, ОЗУ от {ram} ГБ", { size: size(opt.size_bytes), ram: opt.ram_gb })}</div>
      </label>
    {/each}

    <label class="option">
      <input
        type="radio"
        name="model-option-{kind}"
        checked={usingCustomUrl}
        disabled={downloading}
        onchange={() => { usingCustomUrl = true; }}
      />
      <div class="option-body">
        <div class="option-title">{kind === "whisper" ? t("Свой URL (ggml)") : t("Свой URL (GGUF)")}</div>
        <input
          type="text"
          bind:value={customUrl}
          disabled={downloading}
          placeholder={kind === "whisper" ? "https://.../ggml-base.bin" : "https://.../model.gguf"}
          class="custom-url-input"
          onfocus={() => { usingCustomUrl = true; }}
        />
      </div>
    </label>
  </div>

  {#if downloading}
    <div class="progress">
      <div class="progress-track">
        <div class="progress-fill" style="transform:scaleX({pct / 100});"></div>
      </div>
      <span class="progress-label">{t("Загрузка… {pct}%", { pct })}</span>
    </div>
  {:else}
    <div class="foot">
      <button onclick={download} disabled={!selectedUrl}>
        {exists ? t("Перекачать") : t("Скачать модель")}
      </button>
      <span class="status">{exists ? t("Модель загружена, {size}", { size: size(sizeBytes) }) : t("Модель не найдена")}</span>
    </div>
  {/if}

  {#if error}
    <div class="error">{tErr(error)}</div>
  {/if}
</div>

<style>
  .model-picker {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .option-list { border-bottom: 1px solid var(--border); }

  .option {
    display: flex;
    gap: 12px;
    align-items: flex-start;
    padding: 10px 0;
    border-top: 1px solid var(--border);
    cursor: pointer;
  }

  .option-body {
    flex: 1;
    min-width: 0;
  }

  .option-title { font-size: 13px; }

  .recommended,
  .option-desc,
  .option-meta,
  .status,
  .progress-label {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .recommended { margin-left: 4px; }

  .option-meta,
  .progress-label {
    flex-shrink: 0;
    font-family: var(--font-mono);
  }

  .option-meta { margin-top: 1px; }

  .custom-url-input {
    display: block;
    width: 100%;
    margin-top: 6px;
    font-family: var(--font-mono);
    font-size: 12px;
  }

  .foot,
  .progress {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 32px;
  }

  .progress-track {
    flex: 1;
    height: 4px;
    border-radius: 2px;
    background: var(--bg-hover);
    overflow: hidden;
  }

  .progress-fill {
    height: 100%;
    background: var(--accent);
    transform-origin: left;
    transition: transform 0.2s;
  }

  .error {
    font-size: 12px;
    color: var(--danger);
  }
</style>
