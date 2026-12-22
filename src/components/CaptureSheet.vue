<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import AppSheet from "./AppSheet.vue";
import {
  captureCover,
  captureDetails,
  captureFinish,
  capturePage,
  captureRemovePage,
  captureReorderPages,
  captureStart,
  splitCapturePages,
  getOcrEngines,
  ocrCover,
  ocrCoverGlm,
  ocrPage,
  ocrPageGlm,
  setBookLanguages,
  type PageOcrResult,
} from "../api";
import type { Book, Chapter, OcrEngineInfo } from "../types";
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
  pageNumber?: number | null;
}

interface PageJob {
  key: number;
  bookId: string;
  base64: string;
  mime: string;
  pageNumber: number | null;
}

const book = ref<Book | null>(null);
const busy = ref<"" | "cover" | "finish">("");
const error = ref("");
const note = ref("");

const confirmRemovePage = ref<string | null>(null);
const removingPage = ref<string | null>(null);
const reorderingPages = ref(false);
const draggingPageId = ref<string | null>(null);
const dragOverPageId = ref<string | null>(null);
let pointerDrag: { pointerId: number; fromIndex: number } | null = null;
const titleDraft = ref("");
const subtitleDraft = ref("");
const detailsTouched = ref(false);
const editingDetails = ref(false);
const titleInput = ref<HTMLInputElement | null>(null);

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
  editingDetails.value = false;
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
const pageReorderLocked = computed(
  () => reorderingPages.value || !!removingPage.value || busy.value === "finish" || pendingReading.value,
);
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
          job.pageNumber ?? recognized?.page_number ?? null,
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
    const imageUrl = `data:${mime};base64,${base64}`;
    let pages: import("../api").CapturePageImage[];
    try {
      pages = await splitCapturePages(imageUrl);
      if (pages.length === 0) pages = [{ data_url: imageUrl, page_number: null }];
    } catch (err) {
      console.warn("Spread detection failed; treating the photo as one page", err);
      pages = [{ data_url: imageUrl, page_number: null }];
    }
    pages.forEach((page, index) => {
      const comma = page.data_url.indexOf(",");
      const header = comma >= 0 ? page.data_url.slice(0, comma) : "";
      const pageBase64 = comma >= 0 ? page.data_url.slice(comma + 1) : page.data_url;
      const headerMime = /^data:([^;]+)/.exec(header)?.[1];
      let pageKey = key;
      if (index === 0) {
        const row = pending.value.find((item) => item.key === key);
        if (row) row.pageNumber = page.page_number ?? null;
      } else {
        pageKey = nextKey++;
        pending.value.push({ key: pageKey, status: "queued", pageNumber: page.page_number ?? null });
      }
      jobs.push({
        key: pageKey,
        bookId: target.id,
        base64: pageBase64,
        mime: headerMime ?? mime,
        pageNumber: page.page_number ?? null,
      });
    });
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

async function reorderPages(fromIndex: number, toIndex: number) {
  const target = book.value;
  if (!target || fromIndex === toIndex || pageReorderLocked.value) return;
  const ids = target.chapters.map((chapter) => chapter.id);
  if (fromIndex < 0 || fromIndex >= ids.length || toIndex < 0 || toIndex >= ids.length) return;
  const [moved] = ids.splice(fromIndex, 1);
  ids.splice(toIndex, 0, moved);
  reorderingPages.value = true;
  error.value = "";
  note.value = "";
  confirmRemovePage.value = null;
  try {
    const updated = await captureReorderPages(target.id, ids);
    book.value = updated;
    emit("updated", updated);
  } catch (err) {
    error.value = err instanceof Error ? err.message : "The page order could not be saved.";
  } finally {
    reorderingPages.value = false;
    draggingPageId.value = null;
    dragOverPageId.value = null;
  }
}

function onPageDragStart(event: DragEvent, chapter: Chapter) {
  if (pageReorderLocked.value) {
    event.preventDefault();
    return;
  }
  draggingPageId.value = chapter.id;
  dragOverPageId.value = chapter.id;
  event.dataTransfer?.setData("text/plain", chapter.id);
  if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
}

function onPageDragOver(event: DragEvent, chapter: Chapter) {
  if (!draggingPageId.value || pageReorderLocked.value || draggingPageId.value === chapter.id) return;
  event.preventDefault();
  if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
  dragOverPageId.value = chapter.id;
}

function onPageDrop(event: DragEvent, chapter: Chapter, index: number) {
  event.preventDefault();
  const chapters = book.value?.chapters ?? [];
  const fromIndex = chapters.findIndex((item) => item.id === draggingPageId.value);
  draggingPageId.value = null;
  dragOverPageId.value = null;
  if (fromIndex >= 0 && fromIndex !== index && chapters[index]?.id === chapter.id) {
    void reorderPages(fromIndex, index);
  }
}

function onPageDragEnd() {
  draggingPageId.value = null;
  dragOverPageId.value = null;
}

function detachPointerDrag() {
  window.removeEventListener("pointermove", onPagePointerMove);
  window.removeEventListener("pointerup", onPagePointerUp);
  window.removeEventListener("pointercancel", onPagePointerCancel);
}

function pageIndexAtPoint(x: number, y: number): number {
  const element = document.elementFromPoint(x, y) as HTMLElement | null;
  const tile = element?.closest<HTMLElement>(".capture-page-tile[data-page-id]");
  const id = tile?.dataset.pageId;
  if (!id) return -1;
  return (book.value?.chapters ?? []).findIndex((chapter) => chapter.id === id);
}

function startPagePointerDrag(event: PointerEvent, index: number) {
  if (event.pointerType === "mouse" || pageReorderLocked.value) return;
  const chapter = book.value?.chapters[index];
  if (!chapter?.id) return;
  event.preventDefault();
  detachPointerDrag();
  pointerDrag = { pointerId: event.pointerId, fromIndex: index };
  draggingPageId.value = chapter.id;
  dragOverPageId.value = chapter.id;
  window.addEventListener("pointermove", onPagePointerMove, { passive: false });
  window.addEventListener("pointerup", onPagePointerUp);
  window.addEventListener("pointercancel", onPagePointerCancel);
}

function onPagePointerMove(event: PointerEvent) {
  if (!pointerDrag || event.pointerId !== pointerDrag.pointerId) return;
  event.preventDefault();
  const targetIndex = pageIndexAtPoint(event.clientX, event.clientY);
  const targetId = targetIndex >= 0 ? book.value?.chapters[targetIndex]?.id ?? null : null;
  if (targetId) dragOverPageId.value = targetId;
}

function onPagePointerUp(event: PointerEvent) {
  if (!pointerDrag || event.pointerId !== pointerDrag.pointerId) return;
  const fromIndex = pointerDrag.fromIndex;
  const targetIndex = pageIndexAtPoint(event.clientX, event.clientY);
  pointerDrag = null;
  detachPointerDrag();
  draggingPageId.value = null;
  dragOverPageId.value = null;
  if (targetIndex >= 0 && targetIndex !== fromIndex) {
    void reorderPages(fromIndex, targetIndex);
  }
}

function onPagePointerCancel() {
  pointerDrag = null;
  detachPointerDrag();
  draggingPageId.value = null;
  dragOverPageId.value = null;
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

async function toggleDetailsEdit() {
  if (editingDetails.value) {
    editingDetails.value = false;
    await saveDetails();
    return;
  }
  editingDetails.value = true;
  await nextTick();
  titleInput.value?.focus();
  titleInput.value?.select();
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
    <div class="sheet-section capture-languages-section">
      <div class="capture-languages-row">
        <h3 class="section-title">Languages</h3>
        <select
          v-model="pairSource"
          class="capture-lang-select"
          aria-label="Book language"
          :disabled="!!busy || coverReading || pendingReading"
          @change="onPairSourceChange"
        >
          <option value="fr">FR</option>
          <option value="en">EN</option>
        </select>
        <button
          class="capture-lang-swap"
          type="button"
          aria-label="Swap book language and target language"
          :disabled="!!busy || coverReading || pendingReading"
          @click="swapPair"
        >
          <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M4 8h15m0 0l-4-4m4 4l-4 4M20 16H5m0 0l4-4m-4 4l4 4" />
          </svg>
        </button>
        <select
          v-model="pairTarget"
          class="capture-lang-select"
          aria-label="Translate into"
          :disabled="!!busy || coverReading || pendingReading"
          @change="savePair"
        >
          <option value="fr">FR</option>
          <option value="en">EN</option>
        </select>
      </div>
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
            <div v-if="book" class="capture-cover-meta">
              <div class="capture-cover-text">
                <p class="sheet-lead">{{ book.title }}</p>
                <p v-if="book.subtitle" class="meta-line">{{ book.subtitle }}</p>
              </div>
              <button
                class="capture-cover-edit"
                type="button"
                :aria-label="editingDetails ? 'Done editing title and subtitle' : 'Edit title and subtitle'"
                :aria-expanded="editingDetails"
                :disabled="busy === 'finish'"
                @click="toggleDetailsEdit"
              >
                <svg v-if="editingDetails" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <path d="M5 12l5 5L20 7" />
                </svg>
                <svg v-else viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <path d="M4 20h4l10.5-10.5a2.1 2.1 0 0 0-3-3L5 17v3Z" />
                  <path d="M13.5 6.5l3 3" />
                </svg>
              </button>
            </div>
            <div v-if="book && editingDetails" class="capture-cover-edit-fields">
              <label class="field">
                <span>Title</span>
                <input
                  ref="titleInput"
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
            </div>
          </template>
          <button class="btn btn-quiet" type="button" :disabled="coverLocked" @click="pickCover">Retake the cover</button>
        </div>
      </div>
      <template v-else>
        <p class="field-help">
          Photograph the cover first. It becomes the book cover in the library and in the saved EPUB,
          and the title and subtitle on it are read on this device.
        </p>
        <div class="capture-actions">
          <button class="btn btn-primary" type="button" :disabled="coverLocked" @click="pickCover">Photograph the cover</button>
          <button class="btn btn-quiet" type="button" :disabled="coverLocked" @click="pickCoverFile">Choose an image</button>
        </div>
      </template>
      <input ref="coverInput" class="sr-only" type="file" accept="image/*" capture="environment" @change="onCoverChange" />
      <input ref="coverFileInput" class="sr-only" type="file" accept="image/*" @change="onCoverChange" />

      <p v-if="note" class="field-help capture-status" role="status">{{ note }}</p>
    </div>

    <div class="sheet-section">
      <h3 class="section-title">Pages</h3>
      <p class="field-help">
        Photograph the pages one at a time, in reading order. Each photo appears as a page rectangle
        and is read on this device while you keep going. Drag a page to reorder it, tap its × to
        remove it, or use the Add page rectangle to photograph the next one. You can start
        translating, or read along, at any point while capturing.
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
        <li
          v-for="(chapter, index) in book?.chapters ?? []"
          :key="chapter.id ?? index"
          class="capture-page-tile"
          :class="{
            'is-dragging': draggingPageId === chapter.id,
            'is-drag-over': dragOverPageId === chapter.id && draggingPageId !== chapter.id,
            'is-locked': pageReorderLocked,
          }"
          :data-page-id="chapter.id"
          :draggable="!pageReorderLocked"
          @dragstart="onPageDragStart($event, chapter)"
          @dragover="onPageDragOver($event, chapter)"
          @drop="onPageDrop($event, chapter, index)"
          @dragend="onPageDragEnd"
        >
          <div class="capture-page-rect">
            <span
              v-if="chapter.page_number != null"
              class="capture-page-number"
              :aria-label="`Printed page ${chapter.page_number}`"
            >[{{ chapter.page_number }}]</span>
            <img v-if="chapter.thumbnail_data_url" :src="chapter.thumbnail_data_url" alt="" />
            <span v-else class="capture-page-fallback" :title="pageSnippet(chapter)">
              <span class="capture-page-fallback-number">Page {{ index + 1 }}</span>
              <span class="capture-page-fallback-text">{{ pageSnippet(chapter) }}</span>
            </span>
            <button
              class="capture-page-remove"
              type="button"
              :disabled="!!removingPage || busy === 'finish' || pendingReading || reorderingPages"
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
          <span class="capture-page-caption">
            <span
              class="capture-page-grip"
              title="Drag to reorder"
              aria-hidden="true"
              @pointerdown="startPagePointerDrag($event, index)"
            >
              <svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor" aria-hidden="true">
                <circle cx="9" cy="7" r="1.5" />
                <circle cx="15" cy="7" r="1.5" />
                <circle cx="9" cy="12" r="1.5" />
                <circle cx="15" cy="12" r="1.5" />
                <circle cx="9" cy="17" r="1.5" />
                <circle cx="15" cy="17" r="1.5" />
              </svg>
            </span>
            Page {{ index + 1 }}
          </span>
        </li>
        <li
          v-for="(row, index) in pending"
          :key="'pending-' + row.key"
          class="capture-page-tile"
          :class="{ 'is-error': row.status === 'error' }"
        >
          <div class="capture-page-rect is-pending" :aria-busy="row.status !== 'error' || undefined">
            <span
              v-if="row.pageNumber != null"
              class="capture-page-number"
              :aria-label="`Printed page ${row.pageNumber}`"
            >[{{ row.pageNumber }}]</span>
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
