<script lang="ts">
  import { onMount } from "svelte";
  import { enable as enableAutostart, disable as disableAutostart, isEnabled as autostartEnabled } from "@tauri-apps/plugin-autostart";
  import { api } from "../lib/api/tauri";
  import type { AppSettings } from "../lib/types";
  import ModelDownloader from "../lib/components/ModelDownloader.svelte";
  import Switch from "../lib/components/Switch.svelte";

  import { t, i18n } from "../lib/i18n.svelte";
  import type { Lang } from "../lib/i18n";
  interface Props {
    settings: AppSettings;
    isWayland: boolean;
    onDone: () => void;
  }
  let { settings, isWayland, onDone }: Props = $props();

  // Step 0 (language) comes first for a reason: every screen after it is text, so
  // choosing the language later would mean reading the whole onboarding in the
  // wrong one. Step 3 (Wayland monitoring) and step 7 (compositor binds) are shown
  // on Wayland only. Step 6 (voice input) sits before the closing one and is
  // entirely optional: nothing here has to be downloaded for the app to work, the
  // step just makes the feature discoverable at all.
  const steps = isWayland ? [0, 1, 2, 3, 4, 7, 6, 5] : [0, 1, 2, 4, 6, 5];
  let stepIdx = $state(0);
  let step = $derived(steps[stepIdx]);

  // Seeded from the language already in effect (i18n.init detected it from the
  // system locale), so the step confirms a sensible default rather than starting
  // blank. Applied immediately on click — the point of choosing it first is that
  // the rest of the onboarding is already in that language.
  let lang = $state<Lang>(i18n.lang);
  function chooseLang(code: Lang) {
    lang = code;
    i18n.set(code);
  }

  // The compositor snippets. The four quick-capture actions and their default
  // combinations are the backend's (GLOBAL_ACTIONS in commands/hotkeys.rs), and
  // the CLI flags are the ones quick_mode_from_args parses — these two lists have
  // to agree with it, which is what the accompanying test checks.
  const QUICK_BINDS: { mods: string; key: string; flag: string }[] = [
    { mods: "CTRL SHIFT", key: "N", flag: "--quick-task" },
    { mods: "CTRL SHIFT", key: "M", flag: "--quick-note" },
    { mods: "CTRL SHIFT", key: "B", flag: "--quick-clip" },
    { mods: "CTRL SHIFT", key: "J", flag: "--quick-pinned" },
  ];

  // What the four combinations do, in the same order.
  const QUICK_LABELS = $derived([t("Задача"), t("Заметка"), t("Заметка из буфера"), t("Быстрый слот")]);

  const hyprConf = QUICK_BINDS
    .map(b => `bind = ${b.mods}, ${b.key}, exec, kriptag ${b.flag}`)
    .join("\n");

  // Sway spells the modifiers differently and takes the whole combination as one
  // token, so the same data cannot be printed with one template.
  const swayConf = QUICK_BINDS
    .map(b => `bindsym ${b.mods.split(" ").map(m => m === "CTRL" ? "Control" : "Shift").join("+")}+${b.key.toLowerCase()} exec kriptag ${b.flag}`)
    .join("\n");

  // hyprlang is not the only way to configure Hyprland: hyprland.lua (hyprls /
  // hypr-lua) is a separate format, not a variant of the .conf syntax, and a
  // `bind = ...` line pasted into it does nothing. The path is bound to a local
  // first, the way those configs are usually written, so changing it later means
  // editing one line rather than four.
  const luaConf = [
    'local kriptag = "kriptag"',
    "",
    ...QUICK_BINDS.map(b => `hl.bind("${b.mods.replace(" ", " + ")} + ${b.key}", hl.dsp.exec_cmd(kriptag .. " ${b.flag}"))`),
  ].join("\n");

  const CONFIGS = [
    { app: "Hyprland", file: "~/.config/hypr/hyprland.conf", text: hyprConf },
    { app: "Hyprland (Lua)", file: "~/.config/hypr/hyprland.lua", text: luaConf },
    { app: "Sway", file: "~/.config/sway/config", text: swayConf },
  ];

  let copied = $state<string | null>(null);
  async function copyConf(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      copied = text;
      setTimeout(() => { if (copied === text) copied = null; }, 2000);
    } catch {
      // Clipboard access can be refused; the text is on screen and selectable,
      // so there is nothing to report — failing silently beats an error the user
      // can do nothing about.
    }
  }

  let aiChoice = $state<"local" | "cloud" | "none">("none");
  let autostart = $state(false);

  // The setup can be run again from Settings, and then it has to start from what is
  // already in effect: with fixed defaults, clicking through it switched the AI and
  // autostart off without a word.
  onMount(async () => {
    autostart = await autostartEnabled().catch(() => false);
    if (settings.ai_provider === "openai" || settings.ai_provider === "anthropic") {
      aiChoice = "cloud";
    } else if (settings.ai_provider === "local") {
      // "local" is also what a fresh database says, so it counts as a choice only
      // once a model has been downloaded.
      const model = await api.modelStatus("llm").catch(() => null);
      if (model?.exists) aiChoice = "local";
    }
  });

  let error: string | null = $state(null);
  let finishing = $state(false);

  function next() {
    if (stepIdx < steps.length - 1) stepIdx += 1;
  }
  function back() {
    if (stepIdx > 0) stepIdx -= 1;
  }

  async function finish() {
    finishing = true;
    error = null;
    try {
      if (autostart) {
        await enableAutostart();
      } else {
        await disableAutostart().catch(() => {});
      }
      settings.language = lang;
      settings.ai_provider =
        aiChoice !== "cloud" ? aiChoice
        : settings.ai_provider === "anthropic" ? "anthropic" : "openai";
      settings.onboarding_complete = true;
      await api.saveSettings(settings);
      onDone();
    } catch (e) {
      error = String(e);
    } finally {
      finishing = false;
    }
  }
</script>

<div class="wrap">
  <div class="setup">
    <header>
      <div class="head-row">
        <span class="brand">KRIPTAG</span>
        <span class="count">{t("{i} из {n}", { i: stepIdx + 1, n: steps.length })}</span>
      </div>
      <div class="track" aria-hidden="true">
        {#each steps as _, i}
          <span class="seg-bar" class:done={i <= stepIdx}></span>
        {/each}
      </div>
    </header>

    <!-- Keyed, so that every step starts scrolled to its own top. -->
    {#key step}
      <main class="body">
        {#if error}
          <div class="alert">{error}</div>
        {/if}

        {#if step === 0}
          <h1>{t("Выберите язык интерфейса")}</h1>
          <!-- Both names are written in their own language and never translated: at
               this point the user may not read the interface language at all, so
               "Русский"/"English" are the only labels that work either way. -->
          <div class="list">
            <label class="item">
              <input type="radio" name="lang" value="ru" checked={lang === "ru"} onchange={() => chooseLang("ru")} />
              <!-- i18n-ok-line: a language names itself and is never translated -->
              <span>Русский</span>
            </label>
            <label class="item">
              <input type="radio" name="lang" value="en" checked={lang === "en"} onchange={() => chooseLang("en")} />
              <span>English</span>
            </label>
          </div>
          <p class="note">{t("Язык можно сменить позже в настройках")}</p>
        {:else if step === 1}
          <h1>{t("Задачи, заметки и время в одном месте")}</h1>
          <p>{t("Kriptag хранит всё на этом компьютере. ИИ можно подключить или обойтись без него.")}</p>
          <p class="note">{t("Настройка займёт пару минут")}</p>
        {:else if step === 2}
          <h1>{t("ИИ-помощник")}</h1>
          <p class="note">{t("Переписывает задачи понятнее, предлагает подзадачи и категории")}</p>
          <div class="list">
            {#each [
              ["local", t("Локальная модель"), t("Работает без интернета, запросы не покидают компьютер")],
              ["cloud", t("Облачный API"), t("OpenAI или Anthropic, ключ вводится в настройках")],
              ["none", t("Без ИИ"), t("Можно включить позже")],
            ] as [value, title, desc] (value)}
              <label class="item">
                <input type="radio" name="ai" {value} bind:group={aiChoice} />
                <span>{title}<small>{desc}</small></span>
              </label>
            {/each}
          </div>
          {#if aiChoice === "local"}
            <h2>{t("Модель")}</h2>
            <ModelDownloader />
          {/if}
        {:else if step === 3}
          <!-- Neither the platform nor the protocol is named here: there are three
               system sources (see get_tracking_source) and this screen has no way to
               know which one answered. The exact source is shown in Settings, where
               the backend reports it. -->
          <h1>{t("Мониторинг активности")}</h1>
          <p>{t("Система сама сообщает о простое и возврате. Настраивать ничего не нужно, а то, что вы печатаете, приложению не видно.")}</p>
          <p class="note">{t("Если системный источник недоступен, время считается только при окне в фокусе. Текущий режим виден в настройках.")}</p>
        {:else if step === 4}
          <h1>{t("Автозагрузка и хоткеи")}</h1>
          <div class="list">
            <label class="item between">
              <span>{t("Запускать Kriptag при входе в систему")}</span>
              <Switch bind:checked={autostart} ariaLabel={t("Запускать Kriptag при входе в систему")} />
            </label>
          </div>
          <h2>{t("Быстрый ввод из любого места")}</h2>
          <div class="list">
            {#each QUICK_BINDS as b, i (b.flag)}
              <div class="item between">
                <span>{QUICK_LABELS[i]}</span>
                <kbd>Ctrl Shift {b.key}</kbd>
              </div>
            {/each}
          </div>
          <!-- On Wayland the compositor owns these combinations, and saying so here
               would only half-explain it — the next step is the config itself. -->
          <p class="note">
            {isWayland
              ? t("На Wayland их регистрирует композитор: как это прописать, на следующем шаге")
              : t("Комбинации можно изменить в настройках")}
          </p>
        {:else if step === 7}
          <h1>{t("Хоткеи на Wayland")}</h1>
          <p class="note">{t("Здесь их регистрирует композитор. Скопируйте строки в свой конфиг")}</p>
          {#each CONFIGS as c (c.app)}
            <div class="conf-block">
              <div class="conf-head">
                <span><b>{c.app}</b> <code>{c.file}</code></span>
                <button class="btn-ghost btn-sm" onclick={() => copyConf(c.text)}>{copied === c.text ? t("Скопировано") : t("Копировать")}</button>
              </div>
              <pre>{c.text}</pre>
            </div>
          {/each}
          <p class="note">{t("Команда это имя программы. Если Kriptag не установлен в систему, укажите полный путь до него.")}</p>
        {:else if step === 6}
          <h1>{t("Голосовой ввод")}</h1>
          <p class="note">{t("Заметки можно надиктовывать, речь распознаётся на этом компьютере. Для этого нужна отдельная модель. Шаг можно пропустить.")}</p>
          <ModelDownloader kind="whisper" />
        {:else}
          <h1>{t("Всё готово")}</h1>
          <div class="list">
            <div class="item place"><span>{t("Сегодня")}</span><small>{t("что делать сейчас")}</small><kbd>Ctrl `</kbd></div>
            <div class="item place"><span>{t("Задачи")}</span><small>{t("список и доска")}</small><kbd>Ctrl Tab</kbd></div>
            <div class="item place"><span>{t("Заметки")}</span><small>{t("Markdown, вики-ссылки и граф")}</small></div>
            <div class="item place"><span>{t("Трей")}</span><small>{t("режимы Focus (без уведомлений) и Study (помодоро)")}</small></div>
          </div>
          <!-- The onboarding deliberately stays short: the full tour of the features
               lives in one place, Settings -> Help. Duplicating it here would mean
               two texts that diverge at the first edit. -->
          <p class="note">{t("Остальное собрано в справке, в настройках")}</p>
        {/if}
      </main>
    {/key}

    <footer>
      {#if stepIdx > 0}
        <button class="btn-ghost" onclick={back}>{t("Назад")}</button>
      {/if}
      {#if stepIdx < steps.length - 1}
        <button class="btn-primary" onclick={next}>{step === 1 ? t("Начать настройку") : t("Далее")}</button>
      {:else}
        <button class="btn-primary" onclick={finish} disabled={finishing}>{finishing ? t("Сохранение...") : t("Начать")}</button>
      {/if}
    </footer>
  </div>
</div>

<style>
  .wrap {
    height: 100vh;
    display: grid;
    /* Not an auto row: that one grows with a long step and pushes the buttons past
       the bottom of the window. */
    grid-template-rows: minmax(0, 1fr);
    place-items: center;
    padding: 32px 24px 16px;
  }

  /* A fixed height, not the height of the step: the buttons stay in one place from
     the first step to the last. The step itself scrolls between them. */
  .setup {
    display: flex;
    flex-direction: column;
    width: 100%;
    max-width: 592px;
    height: 100%;
    max-height: 720px;
  }

  header, footer { flex-shrink: 0; margin: 0 8px; }

  .head-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    margin-bottom: 16px;
  }

  .brand {
    font-family: "Kriptag Wordmark", system-ui, sans-serif;
    font-size: 15px;
    font-weight: 700;
    letter-spacing: .04em;
  }

  .count {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
  }

  .track { display: flex; gap: 4px; }

  .seg-bar {
    flex: 1;
    height: 3px;
    border-radius: 2px;
    background: var(--bg-hover);
  }

  .seg-bar.done { background: var(--accent); }

  .body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    /* The side padding keeps focus rings from being cut by the scroll box. */
    padding: 32px 8px 16px;
  }

  h1 {
    margin: 0 0 12px;
    font-size: 24px;
    font-weight: 500;
    line-height: 1.3;
  }

  h2 {
    margin: 28px 0 12px;
    font-size: 14px;
    font-weight: 500;
  }

  p {
    margin: 0 0 16px;
    font-size: 14px;
    line-height: 1.6;
  }

  .note { color: var(--text-secondary); font-size: 13px; }
  .list + .note { margin-top: 16px; }

  .list { border-bottom: 1px solid var(--border); }

  .item {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 12px 0;
    border-top: 1px solid var(--border);
    font-size: 14px;
  }

  label.item { cursor: pointer; }

  .item small {
    display: block;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .between { align-items: center; justify-content: space-between; }

  .place { align-items: baseline; }
  .place span { flex: 0 0 96px; }
  .place small { flex: 1; font-size: 13px; }

  .conf-block {
    margin: 0 0 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
  }

  .conf-head {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 6px 6px 12px;
    border-bottom: 1px solid var(--border);
    font-size: 12px;
  }

  .conf-head span { flex: 1; min-width: 0; }
  .conf-head b { font-weight: 500; }
  .conf-head code { margin-left: 4px; font-family: var(--font-mono); color: var(--text-secondary); }

  pre {
    margin: 0;
    padding: 8px 12px;
    background: var(--bg-secondary);
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.6;
    /* The lines are long and must not wrap: a wrapped bind reads as two binds,
       and copying it by hand would produce a broken config. */
    overflow-x: auto;
    white-space: pre;
  }

  footer {
    display: flex;
    justify-content: space-between;
    padding-top: 16px;
    padding-bottom: 8px;
    border-top: 1px solid var(--border);
  }

  footer button { padding: 7px 16px; }
  footer .btn-primary { margin-left: auto; }
</style>
