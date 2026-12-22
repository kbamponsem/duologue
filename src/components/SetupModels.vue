<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import AppSheet from "./AppSheet.vue";
import {
  browserPreview,
  cancelModelDownload,
  deleteModel,
  deleteOcrModel,
  downloadModel,
  downloadOcrModel,
  getModelCatalog,
  getOcrStatus,
  onEvent,
  saveSettings,
} from "../api";
import type {
  CatalogModel,
  ModelEntry,
  ModelProgress,
  OcrEngineStatus,
  RuntimeInfo,
  TranslatorSettings,
} from "../types";
import { formatBytes, speedEstimate } from "../types";

const props = defineProps<{ settings: TranslatorSettings; runtime: RuntimeInfo | null }>();
const emit = defineEmits<{
  (e: "saved", settings: TranslatorSettings): void;
  (e: "notify", payload: { text: string; kind?: "info" | "error" }): void;
}>();

const CATALOG_URL_KEY = "lector:catalogUrl";

const entries = ref<ModelEntry[]>([]);
const warnings = ref<string[]>([]);
const downloading = ref<Record<string, ModelProgress>>({});
const paused = ref<Record<string, ModelProgress>>({});
const loading = ref(false);
const loadError = ref("");
const catalogUrl = ref("");
const moreOpen = ref(false);
const customName = ref("");
const customUrl = ref("");
const customError = ref("");
const ocrStatus = ref<OcrEngineStatus | null>(null);

let unsubscribe: (() => void) | null = null;
const userPaused = new Set<string>();

const installedCount = computed(() => entries.value.filter((e) => e.installed).length);

function isSelected(entry: ModelEntry): boolean {
  return !!entry.path && props.settings.model_path === entry.path;
}

function percent(progress: ModelProgress): number {
  if (!progress.total_bytes || progress.total_bytes <= 0) return 0;
  return Math.min(100, Math.round((progress.downloaded_bytes / progress.total_bytes) * 100));
}

async function refresh() {
  loading.value = true;
  loadError.value = "";
  try {
    const url = catalogUrl.value.trim();
    try {
      if (url) localStorage.setItem(CATALOG_URL_KEY, url);
      else localStorage.removeItem(CATALOG_URL_KEY);
    } catch {
      /* storage unavailable */
    }
    const response = await getModelCatalog(url || undefined);
    entries.value = response.models;
    warnings.value = response.warnings;
    ocrStatus.value = await getOcrStatus();
  } catch (err) {
    loadError.value = err instanceof Error ? err.message : "The model list could not be loaded.";
  } finally {
    loading.value = false;
  }
}

function onModelProgress(progress: ModelProgress) {
  if (progress.id === "glm-ocr") {
    if (progress.status === "downloading") {
      downloading.value = { ...downloading.value, [progress.id]: progress };
      return;
    }
    const next = { ...downloading.value };
    delete next[progress.id];
    downloading.value = next;
    if (progress.status === "done") {
      emit("notify", { text: "GLM-OCR downloaded. Photographed pages and covers are now read with it." });
      void refresh();
    } else if (progress.status === "error") {
      emit("notify", {
        text: progress.message ?? "The GLM-OCR download failed. Check the connection and try again.",
        kind: "error",
      });
    } else {
      void deleteOcrModel().catch(() => undefined);
      void refresh();
    }
    return;
  }
  if (progress.status === "downloading") {
    downloading.value = { ...downloading.value, [progress.id]: progress };
    return;
  }
  const last = downloading.value[progress.id];
  const next = { ...downloading.value };
  delete next[progress.id];
  downloading.value = next;

  if (progress.status === "cancelled") {
    if (userPaused.has(progress.id)) {
      userPaused.delete(progress.id);
      paused.value = {
        ...paused.value,
        [progress.id]: { ...(last ?? progress), status: "cancelled" },
      };
    } else {
      // Cancelled by the person: drop the partial file.
      void deleteModel(progress.id).catch(() => undefined);
    }
  } else if (progress.status === "done") {
    emit("notify", { text: "Model downloaded. Select it to use it for translation." });
    void refresh();
  } else if (progress.status === "error") {
    emit("notify", {
      text: progress.message ?? "The download failed. Check the connection and try again.",
      kind: "error",
    });
  }
}

async function startDownload(model: CatalogModel) {
  if (browserPreview) {
    emit("notify", { text: "Model downloads happen in the installed app, not in this preview." });
    return false;
  }
  try {
    await downloadModel(model);
    downloading.value = {
      ...downloading.value,
      [model.id]: {
        id: model.id,
        downloaded_bytes: 0,
        total_bytes: model.size_bytes > 0 ? model.size_bytes : null,
        status: "downloading",
        message: null,
        path: null,
      },
    };
    return true;
  } catch (err) {
    emit("notify", {
      text: err instanceof Error ? err.message : "The download could not start. Try again.",
      kind: "error",
    });
    return false;
  }
}

function pauseDownload(entry: ModelEntry) {
  userPaused.add(entry.id);
  void cancelModelDownload(entry.id);
}

async function resumeDownload(entry: ModelEntry) {
  const previous = paused.value[entry.id];
  const nextPaused = { ...paused.value };
  delete nextPaused[entry.id];
  paused.value = nextPaused;
  try {
    await downloadModel(entry);
    downloading.value = {
      ...downloading.value,
      [entry.id]: {
        id: entry.id,
        downloaded_bytes: previous?.downloaded_bytes ?? 0,
        total_bytes: entry.size_bytes > 0 ? entry.size_bytes : (previous?.total_bytes ?? null),
        status: "downloading",
        message: null,
        path: null,
      },
    };
  } catch (err) {
    paused.value = previous ? { ...paused.value, [entry.id]: previous } : paused.value;
    emit("notify", {
      text: err instanceof Error ? err.message : "The download could not resume. Try again.",
      kind: "error",
    });
  }
}

async function cancelDownload(entry: ModelEntry) {
  userPaused.delete(entry.id);
  if (paused.value[entry.id]) {
    const nextPaused = { ...paused.value };
    delete nextPaused[entry.id];
    paused.value = nextPaused;
  }
  try {
    if (downloading.value[entry.id]) {
      await cancelModelDownload(entry.id);
    } else {
      await deleteModel(entry.id);
    }
  } catch (err) {
    emit("notify", {
      text: err instanceof Error ? err.message : "The download could not be cancelled.",
      kind: "error",
    });
  }
}

async function selectModel(entry: ModelEntry) {
  if (!entry.installed || !entry.path) return;
  try {
    const saved = await saveSettings({ ...props.settings, model_path: entry.path, model_id: entry.id });
    emit("saved", saved);
    emit("notify", { text: `Selected model: ${entry.name}` });
  } catch (err) {
    emit("notify", {
      text: err instanceof Error ? err.message : "The model could not be selected.",
      kind: "error",
    });
  }
}

async function downloadCustom() {
  customError.value = "";
  const rawUrl = customUrl.value.trim();
  if (!rawUrl) return;
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    customError.value = "Enter a valid link that points directly at a model file.";
    return;
  }
  if (!(parsed.protocol === "https:" || parsed.protocol === "http:")) {
    customError.value = "Only web links starting with https are supported.";
    return;
  }
  const fileName = decodeURIComponent(parsed.pathname.split("/").pop() ?? "");
  if (!fileName.toLowerCase().endsWith(".gguf")) {
    customError.value = "The link must point directly at a .gguf model file.";
    return;
  }
  const slug = fileName
    .replace(/\.gguf$/i, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 60);
  const model: CatalogModel = {
    id: `custom-${slug || Date.now()}`,
    name: customName.value.trim() || fileName.replace(/\.gguf$/i, ""),
    family: "Custom",
    description: "A model added by its direct download link. Whether it runs depends on the model architecture.",
    url: rawUrl,
    file_name: fileName,
    size_bytes: 0,
    quant: "GGUF",
    languages: ["fr", "en"],
    license: "Check the model repository",
    min_ram_gb: 0,
    tier: "phone",
    recommended: false,
  };
  const started = await startDownload(model);
  if (started) {
    customName.value = "";
    customUrl.value = "";
    moreOpen.value = false;
  }
}

async function startOcrDownload() {
  if (browserPreview) {
    emit("notify", { text: "Model downloads happen in the installed app, not in this preview." });
    return;
  }
  try {
    await downloadOcrModel();
    downloading.value = {
      ...downloading.value,
      "glm-ocr": {
        id: "glm-ocr",
        downloaded_bytes: 0,
        total_bytes: ocrStatus.value?.total_bytes ?? null,
        status: "downloading",
        message: null,
        path: null,
      },
    };
  } catch (err) {
    emit("notify", {
      text: err instanceof Error ? err.message : "The GLM-OCR download could not start. Try again.",
      kind: "error",
    });
  }
}

async function removeOcr() {
  try {
    await deleteOcrModel();
    await refresh();
    emit("notify", { text: "GLM-OCR removed. Photographed pages are read with the built-in OCR again." });
  } catch (err) {
    emit("notify", {
      text: err instanceof Error ? err.message : "GLM-OCR could not be removed.",
      kind: "error",
    });
  }
}

onMounted(async () => {
  try {
    catalogUrl.value = localStorage.getItem(CATALOG_URL_KEY) ?? "";
  } catch {
    /* storage unavailable */
  }
  unsubscribe = await onEvent("modelsProgress", onModelProgress);
  await refresh();
});

onBeforeUnmount(() => {
  unsubscribe?.();
});
</script>

<template>
  <div class="setup-models">
    <p v-if="!browserPreview && runtime && !runtime.embedded_llm" class="notice is-error">
      This build does not include the built-in translation engine, so models cannot run here yet.
      Install a build made with the embedded engine to translate on this device.
    </p>
    <p v-if="browserPreview" class="notice">
      This is a preview. Downloading and running models happens in the installed app.
    </p>
    <p v-for="(warning, index) in warnings" :key="index" class="notice is-error">{{ warning }}</p>
    <p v-if="loadError" class="notice is-error" role="alert">{{ loadError }}</p>

    <div class="model-list" role="radiogroup" aria-label="Models">
      <div
        v-for="entry in entries"
        :key="entry.id"
        class="model-row"
        :class="{ 'is-selected': isSelected(entry), 'is-busy': !!downloading[entry.id] || !!paused[entry.id] }"
      >
        <button
          v-if="entry.installed"
          class="radio"
          type="button"
          role="radio"
          :aria-checked="isSelected(entry)"
          :aria-label="`Use ${entry.name}`"
          @click="selectModel(entry)"
        >
          <span class="radio-dot" aria-hidden="true"></span>
        </button>
        <span v-else class="radio is-placeholder" aria-hidden="true"></span>

        <div class="model-main">
          <p class="model-name">{{ entry.name }}</p>
          <p class="model-meta">
            {{ formatBytes(entry.size_bytes) }}, {{ entry.quant || "quantised" }}. {{ speedEstimate(entry.size_bytes) }}
          </p>
          <p class="model-desc">{{ entry.description }}</p>
          <p class="model-license">{{ entry.license }}</p>

          <div v-if="downloading[entry.id]" class="model-download">
            <div class="progress" aria-hidden="true">
              <span :style="{ width: percent(downloading[entry.id]) + '%' }"></span>
            </div>
            <p class="model-download-line">
              Downloading {{ formatBytes(downloading[entry.id].downloaded_bytes) }} of
              {{ downloading[entry.id].total_bytes ? formatBytes(downloading[entry.id].total_bytes!) : "unknown size" }},
              {{ percent(downloading[entry.id]) }} percent
            </p>
            <div class="model-download-actions">
              <button class="btn btn-quiet" type="button" @click="pauseDownload(entry)">Pause</button>
              <button class="btn btn-quiet" type="button" @click="cancelDownload(entry)">Cancel</button>
            </div>
          </div>

          <div v-else-if="paused[entry.id]" class="model-download">
            <div class="progress" aria-hidden="true">
              <span :style="{ width: percent(paused[entry.id]) + '%' }"></span>
            </div>
            <p class="model-download-line">Paused at {{ percent(paused[entry.id]) }} percent</p>
            <div class="model-download-actions">
              <button class="btn btn-quiet" type="button" @click="resumeDownload(entry)">Resume</button>
              <button class="btn btn-quiet" type="button" @click="cancelDownload(entry)">Cancel</button>
            </div>
          </div>

          <p v-else-if="isSelected(entry)" class="model-selected">Selected for translation</p>
        </div>

        <div v-if="!entry.installed && !downloading[entry.id] && !paused[entry.id]" class="model-action">
          <button class="btn btn-quiet" type="button" :disabled="browserPreview" @click="startDownload(entry)">
            Download
          </button>
        </div>
      </div>
    </div>

    <button class="btn btn-quiet get-more" type="button" @click="moreOpen = true">Get more models</button>

    <div v-if="ocrStatus" class="ocr-model">
      <h4 class="section-title">Page reading</h4>
      <div class="model-row" :class="{ 'is-busy': !!downloading['glm-ocr'] }">
        <span class="radio is-placeholder" aria-hidden="true"></span>
        <div class="model-main">
          <p class="model-name">{{ ocrStatus.name }}</p>
          <p class="model-meta">{{ formatBytes(ocrStatus.total_bytes) }}, {{ ocrStatus.quant }}. Reads photographed book covers and pages on this device, including layout, accents and paragraphs.</p>
          <p class="model-desc">{{ ocrStatus.description }}</p>
          <p class="model-license">{{ ocrStatus.license }}</p>

          <div v-if="downloading['glm-ocr']" class="model-download">
            <div class="progress" aria-hidden="true">
              <span :style="{ width: percent(downloading['glm-ocr']) + '%' }"></span>
            </div>
            <p class="model-download-line">
              Downloading {{ formatBytes(downloading['glm-ocr'].downloaded_bytes) }} of
              {{ formatBytes(downloading['glm-ocr'].total_bytes ?? ocrStatus.total_bytes) }},
              {{ percent(downloading['glm-ocr']) }} percent
            </p>
            <div class="model-download-actions">
              <button class="btn btn-quiet" type="button" @click="cancelModelDownload('glm-ocr')">Cancel</button>
            </div>
          </div>
          <p v-else-if="!ocrStatus.available" class="model-meta">
            This build does not include the built-in llama.cpp engine, so GLM-OCR cannot run here.
          </p>
          <p v-else-if="ocrStatus.installed" class="model-selected">Installed. Used for covers; choose it for pages in the capture sheet.</p>
        </div>
        <div v-if="ocrStatus.available && !ocrStatus.installed && !downloading['glm-ocr']" class="model-action">
          <button class="btn btn-quiet" type="button" :disabled="browserPreview" @click="startOcrDownload">
            Download
          </button>
        </div>
        <div v-else-if="ocrStatus.installed && !downloading['glm-ocr']" class="model-action">
          <button class="btn btn-quiet" type="button" @click="removeOcr">Remove</button>
        </div>
      </div>
    </div>

    <AppSheet :open="moreOpen" title="Get more models" @close="moreOpen = false">
      <div class="sheet-section">
        <h3 class="section-title">Custom catalogue</h3>
        <label class="field">
          <span>Catalogue URL</span>
          <input v-model="catalogUrl" type="url" placeholder="https://example.com/catalog.json" spellcheck="false" @change="refresh" />
        </label>
        <p class="field-help">
          A JSON file that lists models with an id, a name and a download URL. Its models appear in
          the list above.
        </p>
        <div class="sheet-actions">
          <button class="btn btn-quiet" type="button" :disabled="loading" @click="refresh">
            {{ loading ? "Loading…" : "Load catalogue" }}
          </button>
        </div>
      </div>

      <div class="sheet-section">
        <h3 class="section-title">Direct model file</h3>
        <label class="field">
          <span>Display name</span>
          <input v-model="customName" type="text" placeholder="For example, My translator 3B" />
        </label>
        <p class="field-help">Optional. Shown in the model list.</p>
        <label class="field">
          <span>Model file URL</span>
          <input
            v-model="customUrl"
            type="url"
            placeholder="https://huggingface.co/…/resolve/main/model.gguf"
            spellcheck="false"
          />
        </label>
        <p class="field-help">
          A direct link to a GGUF file that the built-in engine can load. Only download models you trust.
        </p>
        <div class="sheet-actions">
          <button
            class="btn btn-primary"
            type="button"
            :disabled="!customUrl.trim() || browserPreview"
            @click="downloadCustom"
          >
            Download model
          </button>
        </div>
        <p v-if="customError" class="notice is-error" role="alert">{{ customError }}</p>
      </div>
    </AppSheet>

    <p v-if="installedCount === 0 && !loading && entries.length > 0" class="field-help">
      No model is installed yet. Download one above to use the built-in translator.
    </p>
  </div>
</template>
