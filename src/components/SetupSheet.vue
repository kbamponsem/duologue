<script setup lang="ts">
import { nextTick, onBeforeUnmount, reactive, ref, watch } from "vue";
import AppSheet from "./AppSheet.vue";
import SetupModels from "./SetupModels.vue";
import { saveSettings, setBookLanguages } from "../api";
import type { BackendKind, Book, RuntimeInfo, TranslatorSettings } from "../types";
import { langName } from "../types";

export type SetupSection = "languages" | "translator" | "model" | "generation" | "about";

const props = defineProps<{
  open: boolean;
  section: SetupSection;
  settings: TranslatorSettings;
  runtime: RuntimeInfo | null;
  book: Book | null;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "saved", settings: TranslatorSettings): void;
  (e: "book-saved", book: Book): void;
  (e: "notify", payload: { text: string; kind?: "info" | "error" }): void;
}>();

const TRANSLATORS: { id: BackendKind; label: string }[] = [
  { id: "embedded_llama", label: "Built in" },
  { id: "llama_server", label: "Local server" },
  { id: "mock", label: "Mock for testing" },
];

const local = reactive<TranslatorSettings>({ ...props.settings });
const bookSource = ref<"fr" | "en">("fr");
const bookTarget = ref<"fr" | "en">("en");
const savedFlash = ref(false);
const saveError = ref("");
let savedTimer: number | undefined;

watch(
  () => props.settings,
  (next) => {
    Object.assign(local, next);
  },
  { deep: true },
);

watch(
  () => [props.book?.id, props.book?.source_lang, props.book?.target_lang],
  () => {
    const book = props.book;
    if (!book) return;
    bookSource.value = book.source_lang === "en" ? "en" : "fr";
    const stored = book.target_lang;
    const fallback: "fr" | "en" = bookSource.value === "fr" ? "en" : "fr";
    bookTarget.value =
      stored === "fr" || stored === "en"
        ? stored === bookSource.value
          ? fallback
          : stored
        : fallback;
  },
  { immediate: true },
);

function saveBookPair() {
  const book = props.book;
  if (!book) return;
  if (bookSource.value === bookTarget.value) {
    bookTarget.value = bookSource.value === "fr" ? "en" : "fr";
  }
  void (async () => {
    saveError.value = "";
    try {
      const saved = await setBookLanguages(book.id, bookSource.value, bookTarget.value);
      emit("book-saved", saved);
      flashSaved();
    } catch (err) {
      saveError.value = err instanceof Error ? err.message : "The book languages could not be saved.";
    }
  })();
}

function onBookSourceChange() {
  if (bookSource.value === bookTarget.value) {
    bookTarget.value = bookSource.value === "fr" ? "en" : "fr";
  }
  saveBookPair();
}

function swapBookLanguages() {
  const next = bookSource.value;
  bookSource.value = bookTarget.value;
  bookTarget.value = next;
  saveBookPair();
}

watch(
  [() => props.open, () => props.section],
  async ([open, section]) => {
    if (!open) return;
    await nextTick();
    window.setTimeout(() => {
      document.getElementById(`setup-${section}`)?.scrollIntoView({ block: "start" });
    }, 80);
  },
);

function flashSaved() {
  savedFlash.value = true;
  window.clearTimeout(savedTimer);
  savedTimer = window.setTimeout(() => {
    savedFlash.value = false;
  }, 2000);
}

async function commit(patch: Partial<TranslatorSettings>) {
  saveError.value = "";
  try {
    const saved = await saveSettings({ ...props.settings, ...patch });
    emit("saved", saved);
    flashSaved();
  } catch (err) {
    saveError.value = err instanceof Error ? err.message : "The change could not be saved.";
  }
}

function onModelsSaved(saved: TranslatorSettings) {
  emit("saved", saved);
  flashSaved();
}

function swapLanguages() {
  const nextSource = local.source_lang === "fr" ? "en" : "fr";
  local.source_lang = nextSource;
  local.target_lang = nextSource === "fr" ? "en" : "fr";
  void commit({ source_lang: local.source_lang, target_lang: local.target_lang });
}

function onSourceChange() {
  local.target_lang = local.source_lang === "fr" ? "en" : "fr";
  void commit({ source_lang: local.source_lang, target_lang: local.target_lang });
}

function selectBackend(id: BackendKind) {
  if (id === local.backend) return;
  local.backend = id;
  const patch: Partial<TranslatorSettings> = { backend: id };
  if (id === "mock") {
    patch.model_id = "mock-dev";
    local.model_id = "mock-dev";
  } else if (id === "llama_server") {
    const slug = (local.server_model || "local").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
    const id2 = `server-${slug || "local"}`;
    patch.model_id = id2;
    local.model_id = id2;
  }
  void commit(patch);
}

function onServerField(field: "server_url" | "server_model") {
  if (field === "server_url") local.server_url = local.server_url.trim().replace(/\/+$/, "");
  const patch: Partial<TranslatorSettings> = { [field]: local[field] };
  if (field === "server_model") {
    const slug = (local.server_model || "local").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
    local.model_id = `server-${slug || "local"}`;
    patch.model_id = local.model_id;
  }
  void commit(patch);
}

type NumberField = "gpu_layers" | "temperature" | "max_tokens" | "context_tokens" | "request_timeout_secs";

function onNumberField(field: NumberField, min: number, max: number) {
  const fallback = props.settings[field];
  const raw = Number(local[field]);
  const value = Number.isFinite(raw) ? Math.min(max, Math.max(min, raw)) : fallback;
  local[field] = value;
  const patch: Partial<TranslatorSettings> = {};
  patch[field] = value;
  void commit(patch);
}

function onThinkingChange() {
  void commit({ enable_thinking: local.enable_thinking });
}

const activeModelLabel = () => {
  if (!local.model_path) return "No model selected";
  return local.model_id || "Selected model";
};

onBeforeUnmount(() => {
  window.clearTimeout(savedTimer);
});
</script>

<template>
  <AppSheet :open="open" title="Setup" @close="emit('close')">
    <div id="setup-languages" class="sheet-section">
      <h3 class="section-title">Languages</h3>
      <template v-if="book">
        <p class="sheet-lead">{{ book.title }}</p>
        <div class="pair-row">
          <label class="field">
            <span>Book language</span>
            <select v-model="bookSource" @change="onBookSourceChange">
              <option value="fr">French</option>
              <option value="en">English</option>
            </select>
          </label>
          <button class="btn btn-quiet swap-btn" type="button" aria-label="Swap book language and target language" @click="swapBookLanguages">
            Swap
          </button>
          <label class="field">
            <span>Translate into</span>
            <select v-model="bookTarget" @change="saveBookPair">
              <option value="fr">French</option>
              <option value="en">English</option>
            </select>
          </label>
        </div>
        <p class="field-help">These languages are saved with this book only. Stop a running translation before changing them.</p>
      </template>
      <template v-else>
        <div class="pair-row">
          <label class="field">
            <span>Book language</span>
            <select v-model="local.source_lang" @change="onSourceChange">
              <option value="fr">French</option>
              <option value="en">English</option>
            </select>
          </label>
          <button class="btn btn-quiet swap-btn" type="button" aria-label="Swap book language and target language" @click="swapLanguages">
            Swap
          </button>
          <label class="field">
            <span>Translate into</span>
            <select :value="local.source_lang === 'fr' ? 'en' : 'fr'" aria-readonly="true" @change="() => undefined">
              <option :value="local.source_lang === 'fr' ? 'en' : 'fr'">
                {{ langName(local.source_lang === "fr" ? "en" : "fr") }}
              </option>
            </select>
          </label>
        </div>
        <p class="field-help">Default languages for new books. Each book keeps its own pair, which you can change after adding it.</p>
      </template>
      <p v-if="saveError" class="notice is-error" role="alert">{{ saveError }}</p>
    </div>

    <div id="setup-translator" class="sheet-section">
      <h3 class="section-title">Translator</h3>
      <div class="seg" role="group" aria-label="Translator">
        <button
          v-for="option in TRANSLATORS"
          :key="option.id"
          type="button"
          :aria-pressed="local.backend === option.id"
          @click="selectBackend(option.id)"
        >
          {{ option.label }}
        </button>
      </div>

      <template v-if="local.backend === 'embedded_llama'">
        <p v-if="runtime && !runtime.embedded_llm" class="notice is-error">
          This build does not include the built-in engine. Install a build compiled with the
          embedded engine to run models on this device.
        </p>
        <p v-else class="sheet-lead">Active model: {{ activeModelLabel() }}</p>
        <label class="field">
          <span>GPU layers</span>
          <input
            v-model.number="local.gpu_layers"
            type="number"
            min="0"
            max="999"
            inputmode="numeric"
            @change="onNumberField('gpu_layers', 0, 999)"
          />
          <span class="field-help">999 sends every layer to the graphics processor. 0 uses the processor only.</span>
        </label>
      </template>

      <template v-else-if="local.backend === 'llama_server'">
        <label class="field">
          <span>Server URL</span>
          <input v-model="local.server_url" type="url" placeholder="http://127.0.0.1:8080" spellcheck="false" @change="onServerField('server_url')" />
        </label>
        <label class="field">
          <span>Model name</span>
          <input v-model="local.server_model" type="text" spellcheck="false" @change="onServerField('server_model')" />
          <span class="field-help">The name sent to the local server. For desktop development, start a server such as llama-server on this port.</span>
        </label>
      </template>

      <p v-else class="field-help">Returns sample text. Use it to check the layout.</p>
    </div>

    <div id="setup-model" class="sheet-section">
      <h3 class="section-title">Model</h3>
      <SetupModels :settings="settings" :runtime="runtime" @saved="onModelsSaved" @notify="emit('notify', $event)" />
    </div>

    <div id="setup-generation" class="sheet-section">
      <h3 class="section-title">Generation</h3>
      <div class="field-grid">
        <label class="field">
          <span>Temperature</span>
          <input
            v-model.number="local.temperature"
            type="number"
            min="0"
            max="1.5"
            step="0.1"
            inputmode="decimal"
            @change="onNumberField('temperature', 0, 1.5)"
          />
        </label>
        <label class="field">
          <span>Maximum output length</span>
          <input
            v-model.number="local.max_tokens"
            type="number"
            min="64"
            max="8192"
            step="64"
            inputmode="numeric"
            @change="onNumberField('max_tokens', 64, 8192)"
          />
        </label>
        <label class="field">
          <span>Context length</span>
          <input
            v-model.number="local.context_tokens"
            type="number"
            min="512"
            max="32768"
            step="512"
            inputmode="numeric"
            @change="onNumberField('context_tokens', 512, 32768)"
          />
        </label>
        <label class="field">
          <span>Timeout in seconds</span>
          <input
            v-model.number="local.request_timeout_secs"
            type="number"
            min="10"
            max="3600"
            step="10"
            inputmode="numeric"
            @change="onNumberField('request_timeout_secs', 10, 3600)"
          />
        </label>
      </div>
      <label class="checkbox-row">
        <input v-model="local.enable_thinking" type="checkbox" @change="onThinkingChange" />
        <span>Thinking mode. Lets the model reason before translating; off is recommended.</span>
      </label>
    </div>

    <div id="setup-about" class="sheet-section">
      <h3 class="section-title">About</h3>
      <dl class="about-list">
        <div class="about-row">
          <dt>App version</dt>
          <dd>{{ runtime?.version ?? "Unknown" }}</dd>
        </div>
        <div class="about-row">
          <dt>Translation engine</dt>
          <dd>{{ runtime?.embedded_llm ? "Compiled into this build" : "Not in this build" }}</dd>
        </div>
        <div class="about-row">
          <dt>Text recognition</dt>
          <dd>{{ runtime?.ocr ? "Available for image capture" : "Not available on this device" }}</dd>
        </div>
        <div class="about-row">
          <dt>Data folder</dt>
          <dd class="about-path">{{ runtime?.data_dir ?? "Unknown" }}</dd>
        </div>
      </dl>
    </div>

    <p v-if="saveError" class="notice is-error" role="alert">{{ saveError }}</p>
    <p v-if="savedFlash" class="saved-flash" role="status">Saved</p>
  </AppSheet>
</template>
