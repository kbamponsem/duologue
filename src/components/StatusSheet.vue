<script setup lang="ts">
import { computed, ref, watch } from "vue";
import AppSheet from "./AppSheet.vue";
import Ring from "./Ring.vue";
import type { JobInfo } from "../types";

const props = defineProps<{
  open: boolean;
  job: JobInfo | null;
  translatorName: string;
  chapterTitle: string;
  canExport: boolean;
  exportPath: string | null;
  untranslated: number;
  pageUntranslated: number;
  pageScopeWord: string;
  canTranslatePage: boolean;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "pause"): void;
  (e: "resume"): void;
  (e: "stop"): void;
  (e: "translate-page"): void;
  (e: "translate-book"): void;
  (e: "retry"): void;
  (e: "open-settings"): void;
  (e: "export"): void;
  (e: "retry-all"): void;
}>();

const confirmStop = ref(false);
const confirmRestart = ref(false);

watch(
  () => [props.open, props.job?.status],
  () => {
    confirmStop.value = false;
    confirmRestart.value = false;
  },
);

function onRestartClick() {
  if (!confirmRestart.value) {
    confirmRestart.value = true;
    return;
  }
  confirmRestart.value = false;
  emit("retry-all");
}

const progress = computed(() => props.job?.progress ?? null);
const completed = computed(() => progress.value?.completed_units ?? 0);
const total = computed(() => progress.value?.total_units ?? 0);
const percent = computed(() => {
  if (props.job?.status === "complete") return 100;
  if (!total.value) return 0;
  return Math.min(100, Math.round((completed.value / total.value) * 100));
});

const etaLine = computed(() => {
  const job = props.job;
  if (!job) return "";
  if (job.status === "complete") return "Every paragraph in this book is translated.";
  if (job.status === "paused") return "Paused. Finished paragraphs are kept.";
  if (job.status === "failed") return "Translation stopped with an error.";
  const eta = job.progress?.eta_ms;
  if (eta === null || eta === undefined) return "Working out the time remaining…";
  if (eta < 45_000) return "Less than a minute remaining.";
  const minutes = Math.max(1, Math.round(eta / 60_000));
  return `About ${minutes} ${minutes === 1 ? "minute" : "minutes"} remaining.`;
});

const statusWord = computed(() => {
  switch (props.job?.status) {
    case "running":
      return "Translating";
    case "paused":
      return "Paused";
    case "complete":
      return "Complete";
    case "failed":
      return "Failed";
    default:
      return "Status";
  }
});

function onStopClick() {
  if (!confirmStop.value) {
    confirmStop.value = true;
    return;
  }
  confirmStop.value = false;
  emit("stop");
}
</script>

<template>
  <AppSheet :open="open" title="Translation status" @close="emit('close')">
    <template v-if="job">
      <div class="sheet-section">
        <div class="status-head">
          <Ring :value="percent / 100" :size="28" />
          <div>
            <p class="sheet-lead">{{ job.bookTitle }}</p>
            <p class="meta-line">{{ statusWord }}<template v-if="chapterTitle">, {{ chapterTitle }}</template></p>
          </div>
        </div>
      </div>

      <div class="sheet-section">
        <div class="progress is-thick" aria-hidden="true">
          <span :style="{ width: percent + '%' }"></span>
        </div>
        <p class="status-line">{{ completed }} of {{ total }} paragraphs, {{ percent }} percent</p>
        <p class="meta-line">{{ etaLine }}</p>
      </div>

      <div class="sheet-section">
        <dl class="about-list">
          <div class="about-row">
            <dt>Reused from memory</dt>
            <dd>{{ progress?.cached_paragraphs ?? 0 }} paragraphs</dd>
          </div>
          <div class="about-row">
            <dt>Flagged for review</dt>
            <dd>{{ progress?.flagged_paragraphs ?? 0 }} paragraphs</dd>
          </div>
          <div class="about-row">
            <dt>Translator</dt>
            <dd><span class="chip">{{ translatorName }}</span></dd>
          </div>
        </dl>
      </div>

      <p v-if="job.error" class="notice is-error" role="alert">{{ job.error }}</p>

      <template v-if="job.status === 'running'">
        <div class="sheet-actions">
          <button class="btn" type="button" @click="emit('pause')">Pause</button>
          <button class="btn btn-danger" type="button" @click="onStopClick">
            {{ confirmStop ? "Tap again to stop" : "Stop translating" }}
          </button>
        </div>
        <p v-if="confirmStop" class="field-help">
          Tap again to stop for good. Finished paragraphs stay in the book.
        </p>
      </template>

      <template v-else-if="job.status === 'paused'">
        <p class="field-help">Paused. Finished paragraphs are kept, and new pages can still be captured.</p>
        <div class="sheet-actions">
          <button class="btn btn-primary" type="button" @click="emit('resume')">Resume</button>
          <button class="btn btn-danger" type="button" @click="onStopClick">
            {{ confirmStop ? "Tap again to stop" : "Stop translating" }}
          </button>
        </div>
        <p v-if="confirmStop" class="field-help">
          Tap again to throw away the paused job. Finished paragraphs stay in the book.
        </p>
      </template>

      <template v-else-if="job.status === 'failed'">
        <div class="sheet-actions">
          <button class="btn btn-primary" type="button" @click="emit('retry')">Try again</button>
          <button class="btn btn-quiet" type="button" @click="emit('open-settings')">Open setup</button>
        </div>
      </template>

      <template v-else-if="untranslated > 0">
        <p class="field-help">
          {{ untranslated }} {{ untranslated === 1 ? "paragraph has" : "paragraphs have" }} not been
          translated yet. Translate the {{ pageScopeWord }} you are reading, or translate the whole book.
        </p>
        <div class="sheet-actions">
          <button
            v-if="canTranslatePage && pageUntranslated > 0"
            class="btn btn-primary"
            type="button"
            @click="emit('translate-page')"
          >
            Translate this {{ pageScopeWord }}
          </button>
          <button
            class="btn"
            :class="{ 'btn-primary': !(canTranslatePage && pageUntranslated > 0) }"
            type="button"
            @click="emit('translate-book')"
          >
            Translate whole book
          </button>
          <button class="btn btn-quiet" type="button" @click="emit('close')">Done</button>
        </div>
      </template>

      <div v-else class="sheet-actions">
        <button class="btn btn-primary" type="button" @click="emit('close')">Done</button>
      </div>

      <div class="sheet-actions">
        <button class="btn btn-quiet" type="button" @click="onRestartClick">
          {{ confirmRestart ? "Tap again to restart translation" : "Restart translation" }}
        </button>
      </div>
      <p v-if="confirmRestart" class="field-help">
        Saved translations for this book are replaced with fresh ones using the current prompt and model.
        Translation starts again from the first paragraph.
      </p>
    </template>

    <template v-else>
      <div class="sheet-section">
        <p class="sheet-lead">Translate</p>
        <p class="field-help">
          Translate the {{ pageScopeWord }} you are reading, or translate the whole book. Every
          paragraph appears under its original as soon as it is ready, and progress is kept if you pause.
        </p>
      </div>
      <div class="sheet-actions">
        <button
          v-if="canTranslatePage && pageUntranslated > 0"
          class="btn btn-primary"
          type="button"
          @click="emit('translate-page')"
        >
          Translate this {{ pageScopeWord }}
        </button>
        <button
          class="btn"
          :class="{ 'btn-primary': !(canTranslatePage && pageUntranslated > 0) }"
          type="button"
          @click="emit('translate-book')"
        >
          Translate whole book
        </button>
      </div>
      <template v-if="canExport">
        <div class="sheet-actions">
          <button class="btn btn-quiet" type="button" @click="onRestartClick">
            {{ confirmRestart ? "Tap again to restart translation" : "Restart translation" }}
          </button>
        </div>
        <p v-if="confirmRestart" class="field-help">
          Saved translations for this book are replaced with fresh ones using the current prompt and model.
          Translation starts again from the first paragraph.
        </p>
      </template>
    </template>

    <div class="sheet-section">
      <h3 class="section-title">Bilingual book</h3>
      <p class="field-help">
        Each original paragraph is followed by its translation. Save the book as an EPUB file and
        open it in Google Play Books or any other EPUB reader.
      </p>
      <div class="sheet-actions">
        <button
          class="btn"
          :class="{ 'btn-primary': job?.status === 'complete' || !job }"
          type="button"
          :disabled="!canExport"
          @click="emit('export')"
        >
          Save bilingual book
        </button>
      </div>
      <p v-if="!canExport" class="field-help">Translate at least one paragraph to save the book.</p>
      <template v-if="exportPath">
        <p class="notice is-success" role="status">Saved. Open the file in your books app.</p>
        <p class="meta-line about-path">{{ exportPath }}</p>
      </template>
    </div>
  </AppSheet>
</template>
