<script setup lang="ts">
import { computed, ref, watch } from "vue";
import AppSheet from "./AppSheet.vue";
import {
  captureCover,
  captureDetails,
  captureFinish,
  capturePage,
  captureRemovePage,
  captureStart,
  getOcrEngines,
  ocrCover,
  ocrCoverGlm,
  ocrPage,
  ocrPageGlm,
  setBookLanguages,
  type PageOcrResult,
} from "../api";
import type { Book, Chapter, OcrEngineInfo } from "../types";
import { fullTitle } from "../types";
import { getPageOcrEngine, setPageOcrEngine, type PageOcrEngine } from "../ocrPreference";

const props = defineProps<{
  open: boolean;
  sourceLang: string;
  targetLang?: string;
  initialBook: Book | null;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "updated", book: Book): void;
  (e: "finished", book: Book): void;
  (e: "preview", book: Book): void;
}>();

interface PendingPage {
  key: number;
  status: "queued" | "reading" | "saving" | "error";
  error?: string;
}

interface PageJob {
  key: number;
  bookId: string;
  base64: string;
  mime: string;
}

const book = ref<Book | null>(null);
const busy = ref<"" | "cover" | "finish">("");
const error = ref("");
const note = ref("");

const confirmRemovePage = ref<string | null>(null);
const removingPage = ref<string | null>(null);
const titleDraft = ref("");
const subtitleDraft = ref("");
const detailsTouched = ref(false);

const coverReading = ref(false);
const pairSource = ref<"fr" | "en">("fr");
const pairTarget = ref<"fr" | "en">("en");
const coverPreview = ref<string | null>(null);
const ocrEngines = ref<OcrEngineInfo[]>([]);
const pageEngines = computed(() => ocrEngines.value.filter((engine) => engine.available && engine.installed));
const pageEngine = ref<PageOcrEngine>(getPageOcrEngine());
const pending = ref<PendingPage[]>([]);
const jobs: PageJob[] = [];
let draining = false;
let idleWaiters: (() => void)[] = [];
let nextKey = 1;
let startingBook: Promise<Book> | null = null;
let coverRun = 0;

const coverInput = ref<HTMLInputElement | null>(null);
const coverFileInput = ref<HTMLInputElement | null>(null);
const pageInput = ref<HTMLInputElement | null>(null);
const pageFileInput = ref<HTMLInputElement | null>(null);

function clearCoverPreview() {
  if (coverPreview.value) {
    URL.revokeObjectURL(coverPreview.value);
    coverPreview.value = null;
  }
}

function defaultTarget(source: string): "fr" | "en" {
  const configured = props.targetLang;
  if (configured && configured !== source && (configured === "fr" || configured === "en")) return configured;
  return source === "fr" ? "en" : "fr";
}

function resetFromProps() {
  clearCoverPreview();
  coverReading.value = false;
  book.value = props.initialBook ? { ...props.initialBook } : null;
  pairSource.value = (book.value?.source_lang ?? props.sourceLang) === "en" ? "en" : "fr";
  const storedTarget = book.value?.target_lang;
  pairTarget.value =
    storedTarget === "fr" || storedTarget === "en"
      ? storedTarget === pairSource.value
        ? defaultTarget(pairSource.value)
        : storedTarget
      : defaultTarget(pairSource.value);
  titleDraft.value = book.value?.title === "Captured book" ? "" : (book.value?.title ?? "");
  subtitleDraft.value = book.value?.subtitle ?? "";
  detailsTouched.value = false;
  confirmRemovePage.value = null;
  removingPage.value = null;
  error.value = "";
  note.value = "";
  busy.value = "";
}

async function savePair() {
  if (pairSource.value === pairTarget.value) {
    pairTarget.value = pairSource.value === "fr" ? "en" : "fr";
  }
  const target = book.value;
  if (!target) return;
  try {
    const updated = await setBookLanguages(target.id, pairSource.value, pairTarget.value);
    book.value = updated;
    emit("updated", updated);
  } catch (err) {
    error.value = err instanceof Error ? err.message : "The languages could not be saved.";
  }
}

function onPairSourceChange() {
  if (pairSource.value === pairTarget.value) {
    pairTarget.value = pairSource.value === "fr" ? "en" : "fr";
  }
  void savePair();
}

function swapPair() {
  const next = pairSource.value;
  pairSource.value = pairTarget.value;
  pairTarget.value = next;
  void savePair();
}

async function refreshOcrEngine() {
  try {
    ocrEngines.value = await getOcrEngines();
  } catch {
    ocrEngines.value = [];
  }
  const installed = ocrEngines.value.filter((engine) => engine.available && engine.installed);
  const preferred = getPageOcrEngine();
  if (!installed.some((engine) => engine.id === pageEngine.value)) {
    pageEngine.value =
      installed.find((engine) => engine.id === preferred)?.id ??
      installed.find((engine) => engine.default)?.id ??
      installed[0]?.id ??
      preferred;
  }
}

function onPageEngineChange() {
  setPageOcrEngine(pageEngine.value);
  const engine = pageEngines.value.find((item) => item.id === pageEngine.value);
  note.value = engine ? `Pages will be read with ${engine.name}.` : "";
}

watch(
  () => props.open,
  (open) => {
    if (open) {
      resetFromProps();
      void refreshOcrEngine();
    }
  },
  { immediate: true },
);

watch(
  () => props.initialBook?.id,
  (id, previous) => {
    if (!props.open || id === previous || id === book.value?.id) return;
    resetFromProps();
  },
);

const pageCount = computed(() => book.value?.chapters.length ?? 0);
const hasCover = computed(() => !!book.value?.cover_data_url);
const activePending = computed(() => pending.value.filter((row) => row.status !== "error"));
const pendingReading = computed(() => activePending.value.length > 0);
const canPreview = computed(() => !!book.value && pageCount.value > 0);
/** OR gate: a cover on its own, or at least one page (even one still being read), is enough. */
const canFinish = computed(() => !!book.value && (hasCover.value || pageCount.value > 0 || pending.value.length > 0));
const coverLocked = computed(() => busy.value !== "" || coverReading.value);
const pageLocked = computed(() => busy.value === "finish");

const statusLine = computed(() => {
  if (coverReading.value) return "Reading the cover… your title and subtitle appear when it is done.";
  if (busy.value === "cover") return "Saving the cover…";
  if (busy.value === "finish") return pendingReading.value ? "Finishing the remaining pages…" : "Saving…";
  if (pendingReading.value) return "Reading pages on this device. You can keep photographing the next one.";
  return "";
});

function pickCover() {
  if (coverLocked.value) return;
  coverInput.value?.click();
}

function pickCoverFile() {
  if (coverLocked.value) return;
  coverFileInput.value?.click();
}

function pickPage() {
  if (pageLocked.value) return;
  pageInput.value?.click();
}

function pickPageFile() {
  if (pageLocked.value) return;
  pageFileInput.value?.click();
}

function readBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = String(reader.result ?? "");
      const comma = result.indexOf(",");
      resolve(comma >= 0 ? result.slice(comma + 1) : result);
    };
    reader.onerror = () => reject(reader.error ?? new Error("The photo could not be read."));
    reader.readAsDataURL(file);
  });
}

function mimeFor(file: File): string {
  if (file.type.startsWith("image/")) return file.type;
  const lower = file.name.toLowerCase();
  if (lower.endsWith(".png")) return "image/png";
  if (lower.endsWith(".webp")) return "image/webp";
  return "image/jpeg";
}

async function ensureBook(): Promise<Book> {
  if (book.value) return book.value;
  if (!startingBook) {
    startingBook = captureStart(pairSource.value, pairTarget.value).then((created) => {
      book.value = created;
      emit("updated", created);
      return created;
    });
  }
  try {
    return await startingBook;
  } finally {
    startingBook = null;
  }
}

function resolveIdle() {
  const waiters = idleWaiters;
  idleWaiters = [];
  for (const resolve of waiters) resolve();
}

/** Resolves when every queued/reading page has been saved or has failed. */
function waitForPages(): Promise<void> {
  if (!draining && jobs.length === 0 && !pendingReading.value) return Promise.resolve();
  return new Promise((resolve) => idleWaiters.push(resolve));
}

async function drainPages() {
  if (draining) return;
  draining = true;
  try {
    while (jobs.length > 0) {
      const job = jobs.shift()!;
      const row = pending.value.find((item) => item.key === job.key);
      if (!row) continue;
      row.status = "reading";
      let recognized: PageOcrResult | null = null;
      const imageUrl = `data:${job.mime};base64,${job.base64}`;
      const selectedEngine = pageEngines.value.find((engine) => engine.id === pageEngine.value);
      if (selectedEngine?.backend === "glm") {
        try {
          recognized = await ocrPageGlm(imageUrl, pairSource.value);
        } catch (err) {
          // GLM-OCR failed (for example out of memory): fall back to PP-OCRv5.
          console.warn("GLM-OCR failed, falling back to PP-OCRv5", err);
        }
      }
      if (recognized === null) {
        try {
          recognized = await ocrPage(imageUrl, pairSource.value);
        } catch (err) {
          // The OCR runtime could not run; let the backend's built-in engine try.
          console.warn("device OCR failed, falling back to built-in OCR", err);
          recognized = null;
        }
      }
      row.status = "saving";
      try {
        const updated = await capturePage(
          job.bookId,
          job.base64,
          recognized?.text ?? null,
          recognized?.blocks ?? null,
        );
        book.value = updated;
        emit("updated", updated);
        pending.value = pending.value.filter((item) => item.key !== job.key);
      } catch (err) {
        row.status = "error";
        row.error = err instanceof Error ? err.message : "The page could not be read. Try taking the photo again.";
      }
    }
  } finally {
    draining = false;
    if (jobs.length > 0) {
      void drainPages();
    } else {
      resolveIdle();
    }
  }
}

async function onCoverPicked(file: File | undefined | null) {
  if (!file || coverLocked.value) return;
  error.value = "";
  note.value = "";
  const run = ++coverRun;
  // Eager feedback: show the chosen photo blurred with the loading animation
  // before any backend work (creating the book, reading base64, saving) starts.
  clearCoverPreview();
  const previewUrl = URL.createObjectURL(file);
  coverPreview.value = previewUrl;
  coverReading.value = true;
  busy.value = "cover";
  let base64 = "";
  let mime = "image/jpeg";
  let target: Book | null = null;
  try {
    target = await ensureBook();
    mime = mimeFor(file);
    base64 = await readBase64(file);
    const updated = await captureCover(target.id, base64, mime);
    book.value = updated;
    emit("updated", updated);
  } catch (err) {
    error.value = err instanceof Error ? err.message : "The cover photo could not be saved.";
    if (run === coverRun) {
      coverReading.value = false;
      clearCoverPreview();
    }
  } finally {
    busy.value = "";
    if (coverInput.value) coverInput.value.value = "";
    if (coverFileInput.value) coverFileInput.value.value = "";
  }
  if (!target || !base64) {
    if (run === coverRun) {
      coverReading.value = false;
      clearCoverPreview();
    }
    return;
  }
  detailsTouched.value = false;
  coverReading.value = true;
  try {
    let title = "";
    let subtitle = "";
    const imageUrl = `data:${mime};base64,${base64}`;
    const coverEngine = pageEngines.value.find((engine) => engine.id === pageEngine.value);
    if (coverEngine?.backend === "glm") {
      try {
        const result = await ocrCoverGlm(imageUrl, pairSource.value);
        if (run !== coverRun) return;
        title = result.title;
        subtitle = result.subtitle;
      } catch (err) {
        console.warn("GLM-OCR cover read failed, falling back to PP-OCRv5", err);
      }
    }
    if (!title && run === coverRun) {
      try {
        const result = await ocrCover(imageUrl, pairSource.value);
        title = result.title;
        subtitle = result.subtitle;
      } catch (err) {
        console.warn("cover OCR failed", err);
      }
    }
    if (run !== coverRun) return;
    if (!title) {
      note.value = "No title could be read on the cover. Type it below.";
      return;
    }
    if (detailsTouched.value) return;
    const updated = await captureDetails(target.id, title, subtitle || null);
    if (run !== coverRun) return;
    book.value = updated;
    titleDraft.value = updated.title;
    subtitleDraft.value = updated.subtitle ?? "";
    emit("updated", updated);
  } catch (err) {
    if (run === coverRun) {
      console.warn("cover OCR failed", err);
      note.value = "The cover title could not be read on this device. Type it below.";
    }
  } finally {
    if (run === coverRun) {
      coverReading.value = false;
      clearCoverPreview();
    }
  }
}

async function onPagePicked(file: File | undefined | null) {
  if (!file || pageLocked.value) return;
  error.value = "";
  note.value = "";
  // Eager feedback: the pending page row appears before creating/saving work.
  const key = nextKey++;
  pending.value.push({ key, status: "queued" });
  let target: Book;
  try {
    target = await ensureBook();
  } catch (err) {
    const row = pending.value.find((item) => item.key === key);
    if (row) {
      row.status = "error";
      row.error = err instanceof Error ? err.message : "The capture could not be started.";
    }
    if (pageInput.value) pageInput.value.value = "";
    if (pageFileInput.value) pageFileInput.value.value = "";
    return;
  }
  const mime = mimeFor(file);
  try {
    const base64 = await readBase64(file);
    jobs.push({ key, bookId: target.id, base64, mime });
    void drainPages();
  } catch (err) {
    const row = pending.value.find((item) => item.key === key);
    if (row) {
      row.status = "error";
      row.error = err instanceof Error ? err.message : "The photo could not be read. Try taking it again.";
    }
  } finally {
    if (pageInput.value) pageInput.value.value = "";
    if (pageFileInput.value) pageFileInput.value.value = "";
  }
}

async function removePage(chapter: Chapter) {
  const target = book.value;
  if (!target || !chapter.id || removingPage.value || busy.value === "finish") return;
  if (confirmRemovePage.value !== chapter.id) {
    confirmRemovePage.value = chapter.id;
    return;
  }
  confirmRemovePage.value = null;
  removingPage.value = chapter.id;
  error.value = "";
  try {
    const updated = await captureRemovePage(target.id, chapter.id);
    book.value = updated;
    emit("updated", updated);
  } catch (err) {
    error.value = err instanceof Error ? err.message : "The page could not be removed.";
  } finally {
    removingPage.value = null;
  }
}

function dismissPending(key: number) {
  pending.value = pending.value.filter((item) => item.key !== key);
  if (!draining && jobs.length === 0) resolveIdle();
}

function onCoverChange(event: Event) {
  const target = event.target as HTMLInputElement;
  void onCoverPicked(target.files?.[0]);
}

function onPageChange(event: Event) {
  const target = event.target as HTMLInputElement;
  void onPagePicked(target.files?.[0]);
}

function onDetailsInput() {
  detailsTouched.value = true;
  note.value = "";
}

async function saveDetails() {
  const target = book.value;
  if (!target || busy.value === "finish") return;
  const title = titleDraft.value.trim() || "Captured book";
  const subtitle = subtitleDraft.value.trim();
  if (title === target.title && (subtitle || null) === (target.subtitle ?? null)) return;
  try {
    const updated = await captureDetails(target.id, title, subtitle || null);
    book.value = updated;
    titleDraft.value = updated.title === "Captured book" ? "" : updated.title;
    subtitleDraft.value = updated.subtitle ?? "";
    emit("updated", updated);
  } catch (err) {
    error.value = err instanceof Error ? err.message : "The title could not be saved.";
  }
}

async function finish() {
  if (!canFinish.value || busy.value) return;
  error.value = "";
  note.value = "";
  busy.value = "finish";
  try {
    await waitForPages();
    if (!book.value || !canFinish.value) return;
    const updated = await captureFinish(book.value.id);
    emit("finished", updated);
  } catch (err) {
    error.value = err instanceof Error ? err.message : "The book could not be finished.";
  } finally {
    busy.value = "";
  }
}

function preview() {
  if (!book.value || !canPreview.value || busy.value) return;
  emit("preview", book.value);
}

function requestClose() {
  if (busy.value || coverReading.value || pendingReading.value) {
    note.value = "Wait for the pages being read before closing.";
    return;
  }
  emit("close");
}

function pageSnippet(chapter: Chapter): string {
  const text = chapter.paragraphs.map((p) => p.text).join(" ");
  return text.length > 140 ? text.slice(0, 140).trimEnd() + "…" : text;
}
</script>

<template>
  <AppSheet :open="open" title="Capture a book" @close="requestClose">
    <div class="sheet-section">
      <h3 class="section-title">Languages</h3>
      <div class="pair-row">
        <label class="field">
          <span>Book language</span>
          <select
            v-model="pairSource"
            :disabled="!!busy || coverReading || pendingReading"
            @change="onPairSourceChange"
          >
            <option value="fr">French</option>
            <option value="en">English</option>
          </select>
        </label>
        <button
          class="btn btn-quiet swap-btn"
          type="button"
          aria-label="Swap book language and target language"
          :disabled="!!busy || coverReading || pendingReading"
          @click="swapPair"
        >
          Swap
        </button>
        <label class="field">
          <span>Translate into</span>
          <select
            v-model="pairTarget"
            :disabled="!!busy || coverReading || pendingReading"
            @change="savePair"
          >
            <option value="fr">French</option>
            <option value="en">English</option>
          </select>
        </label>
      </div>
      <p class="field-help">Saved with this book only.</p>
    </div>

    <div class="sheet-section">
      <h3 class="section-title">Cover</h3>
      <div v-if="coverPreview || book?.cover_data_url" class="capture-cover">
        <img :src="coverPreview ?? book?.cover_data_url ?? undefined" alt="Captured book cover" :class="{ 'is-reading': coverReading }" />
        <div class="capture-cover-info" :aria-busy="coverReading || undefined">
          <template v-if="coverReading">
            <span class="sr-only">Reading the cover…</span>
            <span class="soft-rect cover-title-loading" aria-hidden="true"></span>
            <span class="soft-rect cover-line-loading" aria-hidden="true"></span>
          </template>
          <template v-else>
            <p v-if="book" class="sheet-lead">{{ fullTitle(book) }}</p>
          </template>
          <button class="btn btn-quiet" type="button" :disabled="coverLocked" @click="pickCover">Retake the cover</button>
        </div>
      </div>
      <template v-else>
        <p class="field-help">
          Photograph the cover first. It becomes the book cover in the library and in the saved EPUB,
          and the title and subtitle on it are read on this device to fill the fields below.
        </p>
        <div class="capture-actions">
          <button class="btn btn-primary" type="button" :disabled="coverLocked" @click="pickCover">Photograph the cover</button>
          <button class="btn btn-quiet" type="button" :disabled="coverLocked" @click="pickCoverFile">Choose an image</button>
        </div>
      </template>
      <input ref="coverInput" class="sr-only" type="file" accept="image/*" capture="environment" @change="onCoverChange" />
      <input ref="coverFileInput" class="sr-only" type="file" accept="image/*" @change="onCoverChange" />

      <div v-if="book" class="capture-details">
        <label class="field">
          <span>Title</span>
          <input
            v-model="titleDraft"
            type="text"
            autocomplete="off"
            placeholder="Book title"
            :disabled="busy === 'finish'"
            @input="onDetailsInput"
            @change="saveDetails"
          />
        </label>
        <label class="field">
          <span>Subtitle</span>
          <input
            v-model="subtitleDraft"
            type="text"
            autocomplete="off"
            placeholder="Optional"
            :disabled="busy === 'finish'"
            @input="onDetailsInput"
            @change="saveDetails"
          />
        </label>
        <p class="field-help">Most covers put the subtitle under the title. Both fields are filled from the cover when it can be read; edit them any time.</p>
      </div>
      <p v-if="note" class="field-help capture-status" role="status">{{ note }}</p>
    </div>

    <div class="sheet-section">
      <h3 class="section-title">Pages</h3>
      <p class="field-help">
        Photograph the pages one at a time, in reading order. Each photo appears as a page rectangle
        and is read on this device while you keep going. Tap a page's × to remove it, or the Add page
        rectangle to photograph the next one. You can start translating, or read along, at any point
        while capturing.
      </p>
      <p v-if="pageCount || pendingReading" class="meta-line">
        {{ pageCount }} {{ pageCount === 1 ? "page" : "pages" }} captured<template v-if="pendingReading">, {{ activePending.length }} being read</template>
      </p>
      <label v-if="pageEngines.length > 1" class="field capture-engine">
        <span>Page reading</span>
        <select v-model="pageEngine" @change="onPageEngineChange">
          <option v-for="engine in pageEngines" :key="engine.id" :value="engine.id">{{ engine.name }}</option>
        </select>
      </label>
      <ul class="capture-page-grid">
        <li v-for="(chapter, index) in book?.chapters ?? []" :key="chapter.id ?? index" class="capture-page-tile">
          <div class="capture-page-rect">
            <img v-if="chapter.thumbnail_data_url" :src="chapter.thumbnail_data_url" alt="" />
            <span v-else class="capture-page-fallback" :title="pageSnippet(chapter)">
              <span class="capture-page-fallback-number">Page {{ index + 1 }}</span>
              <span class="capture-page-fallback-text">{{ pageSnippet(chapter) }}</span>
            </span>
            <button
              class="capture-page-remove"
              type="button"
              :disabled="!!removingPage || busy === 'finish' || pendingReading"
              :aria-label="confirmRemovePage === chapter.id ? `Confirm remove page ${index + 1}` : `Remove page ${index + 1}`"
              @click="removePage(chapter)"
            >
              {{
                removingPage === chapter.id
                  ? "…"
                  : confirmRemovePage === chapter.id
                    ? "Remove?"
                    : "×"
              }}
            </button>
          </div>
          <span class="capture-page-caption">Page {{ index + 1 }}</span>
        </li>
        <li
          v-for="(row, index) in pending"
          :key="'pending-' + row.key"
          class="capture-page-tile"
          :class="{ 'is-error': row.status === 'error' }"
        >
          <div class="capture-page-rect is-pending" :aria-busy="row.status !== 'error' || undefined">
            <template v-if="row.status === 'error'">
              <span class="capture-page-error">{{ row.error }}</span>
              <button class="capture-page-remove" type="button" aria-label="Remove failed page" @click="dismissPending(row.key)">
                ×
              </button>
            </template>
            <template v-else>
              <span class="capture-page-placeholder soft-rect" aria-hidden="true"></span>
              <span class="sr-only">Reading page {{ pageCount + index + 1 }}…</span>
            </template>
          </div>
          <span class="capture-page-caption">Page {{ pageCount + index + 1 }}</span>
        </li>
        <li class="capture-page-tile">
          <button class="capture-page-add" type="button" :disabled="pageLocked" aria-label="Add page" @click="pickPage">
            <svg viewBox="0 0 24 24" width="26" height="26" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M12 5v14M5 12h14" />
            </svg>
            <span>Add page</span>
          </button>
          <span class="capture-page-caption">Next page</span>
        </li>
      </ul>
      <div class="capture-actions">
        <button class="btn btn-quiet" type="button" :disabled="pageLocked" @click="pickPageFile">Choose an image</button>
      </div>
      <input ref="pageInput" class="sr-only" type="file" accept="image/*" capture="environment" @change="onPageChange" />
      <input ref="pageFileInput" class="sr-only" type="file" accept="image/*" @change="onPageChange" />

      <p v-if="statusLine" class="field-help capture-status" role="status">{{ statusLine }}</p>
      <p v-if="error" class="notice is-error" role="alert">{{ error }}</p>
    </div>

    <div class="sheet-actions">
      <button class="btn btn-primary" type="button" :disabled="!canFinish || !!busy || coverReading" @click="finish">
        {{ busy === "finish" ? "Finishing…" : "Finish" }}
      </button>
      <button class="btn btn-quiet" type="button" :disabled="!canPreview || !!busy || pendingReading" @click="preview">
        Read along for now
      </button>
    </div>
    <p v-if="!canFinish" class="field-help">Capture a cover or at least one page to finish, or add pages later.</p>
  </AppSheet>
</template>
