<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import BrandMark from "./components/BrandMark.vue";
import CaptureSheet from "./components/CaptureSheet.vue";
import { getPageOcrEngine } from "./ocrPreference";
import ChaptersSheet from "./components/ChaptersSheet.vue";
import ImportSheet from "./components/ImportSheet.vue";
import LibraryView from "./components/LibraryView.vue";
import ReaderView from "./components/ReaderView.vue";
import ReadingSettingsSheet from "./components/ReadingSettingsSheet.vue";
import Ring from "./components/Ring.vue";
import SetupSheet, { type SetupSection } from "./components/SetupSheet.vue";
import StatusSheet from "./components/StatusSheet.vue";
import {
  browserPreview,
  cancelTranslation,
  deleteBook,
  exportBilingualEpub,
  getBook,
  getOcrEngines,
  getRuntimeInfo,
  ocrPage,
  ocrPageGlm,
  getSettings,
  getTranslations,
  importBook,
  listLibrary,
  onEvent,
  setBookLanguages,
  startTranslation,
  translateParagraph,
} from "./api";
import {
  loadPosition,
  loadReadingPrefs,
  saveReadingPrefs,
  type ReadingPrefs,
} from "./reading";
import type {
  Book,
  BookSummary,
  ChapterEntry,
  ErrorEvent,
  JobInfo,
  ParagraphEvent,
  PipelineSummary,
  Progress,
  RuntimeInfo,
  TranslationRecord,
  TranslatorSettings,
} from "./types";
import { fullTitle, langName, otherLang } from "./types";

type Dest = "library" | "read";

const SETUP_SECTIONS: SetupSection[] = ["languages", "translator", "model", "generation", "about"];

const runtime = ref<RuntimeInfo | null>(null);
const settings = ref<TranslatorSettings | null>(null);
const library = ref<BookSummary[]>([]);
const selectedBook = ref<Book | null>(null);
const translations = ref<Record<string, TranslationRecord>>({});
const reading = ref<ReadingPrefs>(loadReadingPrefs());
const readerRef = ref<InstanceType<typeof ReaderView> | null>(null);
const currentChapterIndex = ref(0);

const dest = ref<Dest>("library");
const chromeHidden = ref(false);

const setupOpen = ref(false);
const setupSection = ref<SetupSection>("languages");
const readingSettingsOpen = ref(false);
const contentsOpen = ref(false);
const statusOpen = ref(false);

const captureOpen = ref(false);
const captureBook = ref<Book | null>(null);

const importOpen = ref(false);
const importBusy = ref(false);
const importError = ref("");
const importStatus = ref("");
const pendingImport = ref<{ fileName: string; base64: string; sizeBytes: number; mime: string } | null>(null);

const job = ref<JobInfo | null>(null);
let stopRequested = false;
let restartAfterCancel = false;
const exportPath = ref<string | null>(null);

const toast = ref<{ text: string; kind: "info" | "error" } | null>(null);
let toastTimer: number | undefined;
const unsubscribers: Array<() => void> = [];

/* ---------- derived state ---------- */

function targetFor(book: Book | null): string {
  const configured = settings.value?.target_lang ?? "en";
  if (!book) return configured;
  const stored = book.target_lang;
  if (stored && stored !== book.source_lang && (stored === "fr" || stored === "en")) return stored;
  return book.source_lang === configured ? otherLang(book.source_lang) : configured;
}

const effectiveTarget = computed(() => targetFor(selectedBook.value));

const chapterEntries = computed<ChapterEntry[]>(() => {
  const book = selectedBook.value;
  if (!book) return [];
  const target = effectiveTarget.value;
  return book.chapters.map((chapter, index) => {
    const total = chapter.paragraphs.length;
    const done = chapter.paragraphs.filter((p) => {
      const record = translations.value[p.id];
      return record && record.target_lang === target && record.status === "ok";
    }).length;
    const state: ChapterEntry["state"] = total > 0 && done >= total ? "full" : done > 0 ? "half" : "empty";
    const heading = chapter.paragraphs.find((p) => p.heading)?.text.trim();
    return { index, title: chapter.title?.trim() || heading || `Chapter ${index + 1}`, state };
  });
});

const statusPercent = computed(() => {
  const current = job.value;
  if (!current) return 0;
  if (current.status === "complete") return 100;
  const p = current.progress;
  if (!p || !p.total_units) return 0;
  return Math.min(100, Math.round((p.completed_units / p.total_units) * 100));
});

const statusLong = computed(() => {
  const current = job.value;
  if (!current) return "";
  switch (current.status) {
    case "running":
      return `Translating, ${statusPercent.value} percent`;
    case "paused":
      return `Paused, ${statusPercent.value} percent`;
    case "complete":
      return "Translated";
    default:
      return "Translation failed";
  }
});

const statusAria = computed(() => `Open translation status. ${statusLong.value}.`);

const translatorName = computed(() => {
  const s = settings.value;
  if (!s) return "Unknown translator";
  if (s.backend === "embedded_llama") return s.model_id || "Built-in model";
  if (s.backend === "llama_server") return s.server_model || "Local server";
  return "Mock translator";
});

const exportedParagraphs = computed(() => {
  const book = selectedBook.value;
  if (!book) return 0;
  const target = effectiveTarget.value;
  return book.chapters
    .flatMap((c) => c.paragraphs)
    .filter((p) => {
      const record = translations.value[p.id];
      return record && record.target_lang === target && record.status === "ok";
    }).length;
});

const untranslatedParagraphs = computed(() => {
  const book = selectedBook.value;
  if (!book) return 0;
  const target = effectiveTarget.value;
  const paragraphs = book.chapters.flatMap((c) => c.paragraphs);
  const done = paragraphs.filter((p) => {
    const record = translations.value[p.id];
    return record && record.target_lang === target && record.status === "ok";
  }).length;
  return Math.max(0, paragraphs.length - done);
});

const jobChapterTitle = computed(() => {
  const current = job.value;
  const book = selectedBook.value;
  if (!current || !book || book.id !== current.bookId) return "";
  const index = current.progress?.chapter_index ?? 0;
  const chapter = book.chapters[index];
  if (!chapter) return "";
  return chapter.title?.trim() || chapter.paragraphs.find((p) => p.heading)?.text.trim() || `Chapter ${index + 1}`;
});

/* ---------- helpers ---------- */

function showToast(text: string, kind: "info" | "error" = "info", ms = 6000) {
  toast.value = { text, kind };
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    toast.value = null;
  }, ms);
}

function setHash(hash: string) {
  try {
    history.replaceState(null, "", hash);
  } catch {
    /* history unavailable */
  }
}

function hashFor(next: Dest): string {
  if (next === "read" && selectedBook.value) return `#read/${selectedBook.value.id}`;
  return "#library";
}

function parseHash(): { dest: "library" | "read" | "setup"; bookId?: string; section?: SetupSection } {
  const raw = window.location.hash.replace(/^#\/?/, "");
  const [head, tail] = raw.split("/");
  if (head === "read") return { dest: "read", bookId: tail || undefined };
  if (head === "setup") {
    return {
      dest: "setup",
      section: (SETUP_SECTIONS as string[]).includes(tail) ? (tail as SetupSection) : "languages",
    };
  }
  return { dest: "library" };
}

function markOpened(bookId: string) {
  try {
    const raw = localStorage.getItem("lector:opened");
    const map = raw ? (JSON.parse(raw) as Record<string, number>) : {};
    map[bookId] = Date.now();
    localStorage.setItem("lector:opened", JSON.stringify(map));
  } catch {
    /* storage unavailable */
  }
  window.dispatchEvent(new Event("lector:opened"));
}

/* ---------- data loading ---------- */

async function refreshLibrary() {
  library.value = await listLibrary();
}

async function loadTranslations(bookId: string, target: string) {
  const store = await getTranslations(bookId, target);
  translations.value = { ...store.entries };
}

async function selectBook(bookId: string, recordOpened = true) {
  if (!settings.value) return;
  try {
    const book = await getBook(bookId);
    // A job belongs to the book it was started for; never show it for another book.
    if (job.value && job.value.bookId !== book.id) {
      void cancelTranslation(job.value.bookId).catch(() => undefined);
      job.value = null;
      stopRequested = false;
      restartAfterCancel = false;
    }
    selectedBook.value = book;
    exportPath.value = null;
    currentChapterIndex.value = loadPosition(book.id).chapterIndex;
    await loadTranslations(bookId, targetFor(book));
    if (recordOpened) markOpened(bookId);
  } catch (err) {
    showToast(err instanceof Error ? err.message : "The book could not be opened.", "error");
  }
}

/* ---------- navigation ---------- */

function goDest(next: Dest) {
  if (next === "read" && !selectedBook.value) {
    showToast("Open a book from the library first.");
    return;
  }
  setupOpen.value = false;
  statusOpen.value = false;
  contentsOpen.value = false;
  readingSettingsOpen.value = false;
  importOpen.value = false;
  pendingImport.value = null;
  dest.value = next;
  chromeHidden.value = false;
  setHash(hashFor(next));
  window.scrollTo(0, 0);
  if (next === "library") void refreshLibrary();
}

function openSetup(section: SetupSection) {
  setupSection.value = section;
  setupOpen.value = true;
  chromeHidden.value = false;
  setHash(`#setup/${section}`);
}

function closeSetup() {
  setupOpen.value = false;
  setHash(hashFor(dest.value));
  if (dest.value === "library") void refreshLibrary();
}

async function applyHash() {
  const parsed = parseHash();
  if (parsed.dest === "setup") {
    setupSection.value = parsed.section ?? "languages";
    setupOpen.value = true;
    return;
  }
  setupOpen.value = false;
  if (parsed.dest === "read") {
    let bookId = parsed.bookId;
    if (bookId && !library.value.some((b) => b.id === bookId)) {
      dest.value = "library";
      setHash("#library");
      return;
    }
    bookId = bookId ?? selectedBook.value?.id;
    if (!bookId) {
      dest.value = "library";
      return;
    }
    if (bookId !== selectedBook.value?.id) await selectBook(bookId);
    dest.value = "read";
    chromeHidden.value = false;
  } else {
    dest.value = "library";
    chromeHidden.value = false;
  }
}

function onHashChange() {
  void applyHash();
}

async function onSelectFromLibrary(bookId: string) {
  await selectBook(bookId);
  dest.value = "read";
  chromeHidden.value = false;
  setHash(`#read/${bookId}`);
  window.scrollTo(0, 0);
}

/* ---------- import ---------- */

function onFileChosen(payload: { fileName: string; base64: string; sizeBytes: number; mime: string }) {
  pendingImport.value = payload;
  importError.value = "";
  importStatus.value = "";
  importOpen.value = true;
}

function closeImport() {
  if (importBusy.value) return;
  importOpen.value = false;
  pendingImport.value = null;
  importError.value = "";
  importStatus.value = "";
}

async function onImportConfirm(startTranslating: boolean, sourceLang = "fr", targetLang = "en") {
  const pending = pendingImport.value;
  if (!pending || !settings.value || importBusy.value) return;
  const chosenSource = sourceLang === "en" ? "en" : "fr";
  const chosenTarget = targetLang === chosenSource ? otherLang(chosenSource) : targetLang === "fr" ? "fr" : "en";
  importBusy.value = true;
  importError.value = "";
  importStatus.value = "";
  try {
    let ocrText: string | null = null;
    let ocrBlocks: import("./api").OcrBlock[] | null = null;
    const isImage =
      pending.mime.startsWith("image/") || /\.(png|jpe?g|webp|tiff?|bmp|heic)$/i.test(pending.fileName);
    if (isImage) {
      importStatus.value = "Reading the image on this device…";
      const mime = pending.mime.startsWith("image/") ? pending.mime : "image/jpeg";
      const imageUrl = `data:${mime};base64,${pending.base64}`;
      let useGlm = false;
      try {
        const engines = await getOcrEngines();
        const installed = engines.filter((engine) => engine.available && engine.installed);
        const preferred = getPageOcrEngine();
        const selected =
          installed.find((engine) => engine.id === preferred) ??
          installed.find((engine) => engine.default) ??
          installed[0];
        useGlm = selected?.backend === "glm";
      } catch {
        useGlm = false;
      }
      if (useGlm) {
        try {
          const result = await ocrPageGlm(imageUrl, chosenSource);
          ocrText = result.text;
          ocrBlocks = result.blocks;
        } catch (err) {
          console.warn("GLM-OCR failed, falling back to PP-OCRv5", err);
          ocrText = null;
          ocrBlocks = null;
        }
      }
      if (ocrText === null) {
        try {
          const result = await ocrPage(imageUrl, chosenSource);
          ocrText = result.text;
          ocrBlocks = result.blocks;
        } catch (err) {
          // OCR runtime unavailable: let the backend's built-in engine try.
          console.warn("device OCR failed, falling back to built-in OCR", err);
          ocrText = null;
          ocrBlocks = null;
        }
      }
      if (ocrText !== null && !ocrText.trim()) {
        throw new Error("No text was recognised in this image. Try a clearer, well-lit photo.");
      }
    }
    importStatus.value = isImage ? "Adding the book to your library…" : "";
    let book = await importBook(pending.fileName, pending.base64, chosenSource, { ocrText, ocrBlocks });
    book = await setBookLanguages(book.id, chosenSource, chosenTarget);
    importOpen.value = false;
    pendingImport.value = null;
    await refreshLibrary();
    await selectBook(book.id);
    dest.value = "read";
    chromeHidden.value = false;
    setHash(`#read/${book.id}`);
    window.scrollTo(0, 0);
    const count = book.chapters.reduce((n, c) => n + c.paragraphs.length, 0);
    showToast(`Added “${fullTitle(book)}” with ${count} paragraphs.`);
    if (startTranslating) await onStart(false);
  } catch (err) {
    importError.value = err instanceof Error ? err.message : "The file could not be added to the library.";
  } finally {
    importBusy.value = false;
    importStatus.value = "";
  }
}

/* ---------- physical-copy capture ---------- */

async function openCapture(book?: { id: string }) {
  try {
    captureBook.value = book ? await getBook(book.id) : null;
    captureOpen.value = true;
  } catch (err) {
    showToast(err instanceof Error ? err.message : "The capture could not be opened.", "error");
  }
}

async function onRemoveBook(book: BookSummary) {
  if (job.value && job.value.bookId === book.id) {
    showToast("Stop translating this book before removing it from the library.", "error");
    return;
  }
  try {
    await deleteBook(book.id);
    if (selectedBook.value?.id === book.id) {
      selectedBook.value = null;
      translations.value = {};
      chapterIndexReset();
    }
    await refreshLibrary();
    showToast(`Removed “${fullTitle(book)}” from your library.`);
  } catch (err) {
    showToast(err instanceof Error ? err.message : "The book could not be removed.", "error");
  }
}

function chapterIndexReset() {
  currentChapterIndex.value = 0;
}

function onCaptureUpdated(book: Book) {
  captureBook.value = book;
  if (selectedBook.value?.id === book.id) selectedBook.value = book;
  void refreshLibrary();
}

async function onCaptureFinished(book: Book) {
  captureOpen.value = false;
  captureBook.value = null;
  await refreshLibrary();
  await selectBook(book.id);
  dest.value = "read";
  chromeHidden.value = false;
  setHash(`#read/${book.id}`);
  window.scrollTo(0, 0);
  showToast(
    `Captured “${fullTitle(book)}” with ${book.chapters.length} ${book.chapters.length === 1 ? "page" : "pages"}. Add more pages later from Contents.`,
  );
}

async function onAddPagesFromReader() {
  const current = selectedBook.value;
  if (!current) return;
  contentsOpen.value = false;
  captureBook.value = current;
  captureOpen.value = true;
}

async function onCapturePreview(book: Book) {
  captureOpen.value = false;
  captureBook.value = null;
  await refreshLibrary();
  await selectBook(book.id);
  dest.value = "read";
  chromeHidden.value = false;
  setHash(`#read/${book.id}`);
  window.scrollTo(0, 0);
  showToast("Capture saved. You can keep photographing pages later from the library.");
}

/* ---------- translation job ---------- */

function onStart(force: boolean) {
  const book = selectedBook.value;
  if (!book || !settings.value) return;
  const target = effectiveTarget.value;
  if (force) translations.value = {};
  stopRequested = false;
  job.value = {
    bookId: book.id,
    bookTitle: book.title,
    targetLang: target,
    status: "running",
    progress: null,
    error: null,
  };
  void startTranslation(book.id, target, force).catch((err: unknown) => {
    if (job.value && job.value.bookId === book.id) {
      job.value = {
        ...job.value,
        status: "failed",
        error: err instanceof Error ? err.message : String(err),
      };
    }
  });
}

/** Restarts the whole translation from scratch using the current model and prompt. */
function onRestartTranslation() {
  const book = selectedBook.value;
  if (!book || !settings.value) return;
  const current = job.value;
  if (current && current.bookId === book.id && current.status === "running") {
    // Let the running job unwind and save its checkpoint before the fresh job
    // starts; starting both at once would race on the translation store.
    restartAfterCancel = true;
    stopRequested = false;
    void cancelTranslation(current.bookId).catch(() => undefined);
    return;
  }
  restartAfterCancel = false;
  stopRequested = false;
  job.value = null;
  onStart(true);
}

function onPause() {
  const current = job.value;
  if (!current || current.status !== "running") return;
  job.value = { ...current, status: "paused" };
  void cancelTranslation(current.bookId).catch(() => undefined);
}

function onResume() {
  const current = job.value;
  if (!current || current.status !== "paused") return;
  job.value = { ...current, status: "running", error: null };
  void startTranslation(current.bookId, current.targetLang, false).catch((err: unknown) => {
    if (job.value && job.value.bookId === current.bookId) {
      job.value = {
        ...job.value,
        status: "failed",
        error: err instanceof Error ? err.message : String(err),
      };
    }
  });
}

function onStop() {
  const current = job.value;
  if (!current) return;
  stopRequested = true;
  void cancelTranslation(current.bookId).catch(() => undefined);
}

function onProgress(update: Progress) {
  const current = job.value;
  if (!current || update.book_id !== current.bookId || update.target_lang !== current.targetLang) return;
  job.value = { ...current, progress: update };
}

function onParagraph(event: ParagraphEvent) {
  const book = selectedBook.value;
  if (!book || event.book_id !== book.id) return;
  if (event.record.target_lang !== effectiveTarget.value) return;
  translations.value = { ...translations.value, [event.record.paragraph_id]: event.record };
}

function progressFromSummary(summary: PipelineSummary): Progress {
  const current = job.value;
  return {
    book_id: summary.book_id,
    target_lang: summary.target_lang,
    total_units: summary.total_units,
    completed_units: summary.total_units,
    translated_paragraphs: summary.translated_paragraphs,
    cached_paragraphs: summary.cached_paragraphs,
    flagged_paragraphs: summary.flagged_paragraphs,
    chapter_index: current?.progress?.chapter_index ?? 0,
    chapter_count: current?.progress?.chapter_count ?? selectedBook.value?.chapters.length ?? 1,
    current_paragraph_id: null,
    status: "done",
    message: null,
    elapsed_ms: Math.round(summary.elapsed_secs * 1000),
    eta_ms: null,
  };
}

function onDone(summary: PipelineSummary) {
  const current = job.value;
  if (!current || summary.book_id !== current.bookId || summary.target_lang !== current.targetLang) return;
  if (summary.cancelled) {
    if (restartAfterCancel) {
      restartAfterCancel = false;
      job.value = null;
      showToast("Restarting the translation from the first paragraph.");
      onStart(true);
    } else if (stopRequested) {
      stopRequested = false;
      job.value = null;
      showToast("Translation stopped. Finished paragraphs are saved.");
    } else {
      job.value = { ...current, status: "paused" };
    }
  } else {
    job.value = { ...current, status: "complete", error: null, progress: progressFromSummary(summary) };
    const flagged = summary.flagged_paragraphs
      ? `, ${summary.flagged_paragraphs} flagged for review`
      : "";
    showToast(
      `Translation complete: ${summary.translated_paragraphs} new, ${summary.cached_paragraphs} reused from memory${flagged}.`,
    );
  }
  void refreshLibrary();
}

function onError(event: ErrorEvent) {
  const current = job.value;
  if (!current || event.book_id !== current.bookId) return;
  job.value = { ...current, status: "failed", error: event.message };
}

async function onTranslateParagraph(paragraphId: string) {
  const book = selectedBook.value;
  if (!book) return;
  try {
    const record = await translateParagraph(book.id, paragraphId, effectiveTarget.value, false);
    translations.value = { ...translations.value, [record.paragraph_id]: record };
  } catch (err) {
    showToast(err instanceof Error ? err.message : "That paragraph could not be translated.", "error");
  }
}

/* ---------- reading settings, chapters, export ---------- */

function onReadingUpdate(prefs: ReadingPrefs) {
  reading.value = prefs;
  saveReadingPrefs(prefs);
}

function onChapterSelect(index: number) {
  contentsOpen.value = false;
  readerRef.value?.goToChapter(index);
}

async function onExport() {
  const book = selectedBook.value;
  if (!book) return;
  try {
    const path = await exportBilingualEpub(book.id, effectiveTarget.value);
    exportPath.value = path;
    showToast(`Bilingual EPUB saved. Open it in Google Play Books or any EPUB reader.\n${path}`, "info", 9000);
  } catch (err) {
    showToast(err instanceof Error ? err.message : "The EPUB could not be saved.", "error");
  }
}

async function onBookLanguagesSaved(book: Book) {
  if (selectedBook.value?.id === book.id) {
    selectedBook.value = book;
    await loadTranslations(book.id, targetFor(book));
  }
  await refreshLibrary();
  showToast(`Book languages: ${langName(book.source_lang)} to ${langName(targetFor(book))}.`);
}

async function onSettingsSaved(saved: TranslatorSettings) {
  settings.value = saved;
  await refreshLibrary();
  if (selectedBook.value) {
    await loadTranslations(selectedBook.value.id, effectiveTarget.value);
  }
}

function onNotify(payload: { text: string; kind?: "info" | "error" }) {
  showToast(payload.text, payload.kind ?? "info");
}

/* ---------- phone chrome (bars hide while reading) ---------- */

let lastScrollY = 0;

function onChromeScroll() {
  if (dest.value !== "read" || setupOpen.value || window.innerWidth > 760) {
    chromeHidden.value = false;
    lastScrollY = window.scrollY;
    return;
  }
  const y = window.scrollY;
  // Hysteresis: hide after a clear downward scroll, show again as soon as the
  // reader scrolls up a little, so small finger jitters do not flicker the bars.
  if (y > lastScrollY + 4 && y > 160) chromeHidden.value = true;
  else if (y < lastScrollY - 24) chromeHidden.value = false;
  lastScrollY = y;
}

function toggleChrome() {
  chromeHidden.value = !chromeHidden.value;
}

/* ---------- lifecycle ---------- */

onMounted(async () => {
  window.addEventListener("hashchange", onHashChange);
  window.addEventListener("scroll", onChromeScroll, { passive: true });
  try {
    reading.value = loadReadingPrefs();
    runtime.value = await getRuntimeInfo();
    settings.value = await getSettings();
    await refreshLibrary();
    const parsed = parseHash();
    const wanted = parsed.dest === "read" ? parsed.bookId : undefined;
    const initial = library.value.find((b) => b.id === wanted) ?? library.value[0];
    if (initial) await selectBook(initial.id, false);
    if (parsed.dest === "setup") {
      setupSection.value = parsed.section ?? "languages";
      setupOpen.value = true;
      dest.value = "library";
    } else if (parsed.dest === "read" && selectedBook.value) {
      dest.value = "read";
    } else {
      dest.value = "library";
    }

    unsubscribers.push(
      await onEvent("progress", onProgress),
      await onEvent("paragraph", onParagraph),
      await onEvent("done", onDone),
      await onEvent("error", onError),
    );
  } catch (err) {
    showToast(err instanceof Error ? err.message : "The app could not start.", "error", 9000);
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("hashchange", onHashChange);
  window.removeEventListener("scroll", onChromeScroll);
  for (const unsubscribe of unsubscribers) unsubscribe();
  window.clearTimeout(toastTimer);
});
</script>

<template>
  <div
    class="app-shell"
    :class="{
      'is-reading-chrome-hidden': chromeHidden,
      'is-reading-view': dest === 'read' && !!selectedBook && !setupOpen,
    }"
  >
    <header class="topbar">
      <button class="wordmark" type="button" aria-label="Duologue, go to Library" @click="goDest('library')">
        <BrandMark :size="22" />
        <span>Duologue</span>
      </button>

      <div class="topbar-center">
        <nav class="top-dests" aria-label="Destinations">
          <button
            class="dest"
            type="button"
            :aria-current="dest === 'library' && !setupOpen ? 'page' : undefined"
            @click="goDest('library')"
          >
            Library
          </button>
          <button
            class="dest"
            type="button"
            :disabled="!selectedBook"
            :aria-current="dest === 'read' && !setupOpen ? 'page' : undefined"
            @click="goDest('read')"
          >
            Reading
          </button>
        </nav>
        <span v-if="browserPreview" class="preview-note">Preview with sample books. Nothing is saved on this device.</span>
      </div>

      <div class="topbar-right">
        <button v-if="job" class="status-btn top-status" type="button" :aria-label="statusAria" @click="statusOpen = true">
          <Ring :value="statusPercent / 100" />
          <span class="status-text">{{ statusLong }}</span>
        </button>
        <button class="setup-btn" type="button" aria-label="Open setup" @click="openSetup('languages')">
          <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <circle cx="12" cy="12" r="3" />
            <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z" />
          </svg>
          <span>Setup</span>
        </button>
      </div>
    </header>

    <main class="content">
      <section v-show="dest === 'library'" class="screen">
        <LibraryView
          :books="library"
          :active-id="selectedBook?.id ?? null"
          :source-lang="settings?.source_lang ?? 'fr'"
          @select="onSelectFromLibrary"
          @file="onFileChosen"
          @capture="openCapture()"
          @continue-capture="openCapture($event)"
          @remove="onRemoveBook"
        />
      </section>

      <section v-show="dest === 'read'" class="screen">
        <ReaderView
          ref="readerRef"
          :book="selectedBook"
          :translations="translations"
          :target-lang="effectiveTarget"
          :job="job"
          :reading="reading"
          :chrome-hidden="chromeHidden"
          @open-library="goDest('library')"
          @open-reading-settings="readingSettingsOpen = true"
          @open-contents="contentsOpen = true"
          @open-status="statusOpen = true"
          @add-pages="onAddPagesFromReader"
          @start="onStart(false)"
          @translate-paragraph="onTranslateParagraph"
          @notify="onNotify"
          @chapter-change="(index: number) => (currentChapterIndex = index)"
          @toggle-chrome="toggleChrome"
        />
      </section>
    </main>

    <nav class="bottombar" aria-label="Destinations">
      <button
        class="dest"
        type="button"
        :aria-current="dest === 'library' && !setupOpen ? 'page' : undefined"
        @click="goDest('library')"
      >
        <svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M4 19.5V5a2 2 0 0 1 2-2h13v16H6a2 2 0 0 0-2 2Z" />
          <path d="M4 19.5A2 2 0 0 0 6 21.5h13" />
        </svg>
        <span>Library</span>
      </button>
      <button
        class="dest"
        type="button"
        :disabled="!selectedBook"
        :aria-current="dest === 'read' && !setupOpen ? 'page' : undefined"
        @click="goDest('read')"
      >
        <svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M12 6.5C10.5 5.2 8.5 4.5 6 4.5H3v14h3c2.5 0 4.5.7 6 2 1.5-1.3 3.5-2 6-2h3v-14h-3c-2.5 0-4.5.7-6 2Z" />
          <path d="M12 6.5v14" />
        </svg>
        <span>Reading</span>
      </button>
    </nav>

    <ImportSheet
      :open="importOpen"
      :file-name="pendingImport?.fileName ?? ''"
      :size-bytes="pendingImport?.sizeBytes ?? 0"
      :source-lang="settings?.source_lang ?? 'fr'"
      :busy="importBusy"
      :status="importStatus"
      :error="importError"
      @close="closeImport"
      @confirm="onImportConfirm"
    />

    <CaptureSheet
      :open="captureOpen"
      :source-lang="settings?.source_lang ?? 'fr'"
      :target-lang="settings?.target_lang ?? 'en'"
      :initial-book="captureBook"
      @close="captureOpen = false"
      @updated="onCaptureUpdated"
      @finished="onCaptureFinished"
      @preview="onCapturePreview"
    />

    <ReadingSettingsSheet
      :open="readingSettingsOpen"
      :prefs="reading"
      @close="readingSettingsOpen = false"
      @update="onReadingUpdate"
    />

    <ChaptersSheet
      :open="contentsOpen"
      :chapters="chapterEntries"
      :current-index="currentChapterIndex"
      :can-add-pages="selectedBook?.source_format === 'image'"
      @close="contentsOpen = false"
      @select="onChapterSelect"
      @add-pages="onAddPagesFromReader"
    />

    <StatusSheet
      :open="statusOpen"
      :job="job"
      :translator-name="translatorName"
      :chapter-title="jobChapterTitle"
      :can-export="exportedParagraphs > 0"
      :export-path="exportPath"
      :untranslated="untranslatedParagraphs"
      @close="statusOpen = false"
      @pause="onPause"
      @resume="onResume"
      @stop="onStop"
      @start="onStart(false)"
      @retry="onStart(false)"
      @open-settings="statusOpen = false; openSetup('translator')"
      @export="onExport"
      @retry-all="onRestartTranslation"
    />

    <SetupSheet
      v-if="settings"
      :open="setupOpen"
      :section="setupSection"
      :settings="settings"
      :runtime="runtime"
      :book="selectedBook"
      @close="closeSetup"
      @saved="onSettingsSaved"
      @book-saved="onBookLanguagesSaved"
      @notify="onNotify"
    />

    <div v-if="toast" class="toast" :class="{ 'is-error': toast.kind === 'error' }" role="status">{{ toast.text }}</div>
  </div>
</template>
