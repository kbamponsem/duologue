import { computed, ref, type ComputedRef, type Ref } from "vue";
import { cancelTranslation, startTranslation, translateParagraph } from "../api";
import type {
  Book,
  ErrorEvent,
  JobInfo,
  ParagraphEvent,
  PipelineSummary,
  Progress,
  TranslationRecord,
  TranslatorSettings,
} from "../types";
import type { ShowToast } from "./types";

export interface TranslationOptions {
  selectedBook: Ref<Book | null>;
  settings: Ref<TranslatorSettings | null>;
  translations: Ref<Record<string, TranslationRecord>>;
  effectiveTarget: ComputedRef<string>;
  refreshLibrary: () => Promise<void>;
  showToast: ShowToast;
}

export function useTranslationJob({
  selectedBook,
  settings,
  translations,
  effectiveTarget,
  refreshLibrary,
  showToast,
}: TranslationOptions) {
  const job = ref<JobInfo | null>(null);
  let stopRequested = false;
  let restartAfterCancel = false;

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

  const jobChapterTitle = computed(() => {
    const current = job.value;
    const book = selectedBook.value;
    if (!current || !book || book.id !== current.bookId) return "";
    const index = current.progress?.chapter_index ?? 0;
    const chapter = book.chapters[index];
    if (!chapter) return "";
    return chapter.title?.trim() || chapter.paragraphs.find((p) => p.heading || p.title)?.text.trim() || `Chapter ${index + 1}`;
  });

  function onStart(force: boolean, chapterIndex: number | null = null) {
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
      chapterIndex,
    };
    void startTranslation(book.id, target, force, chapterIndex).catch((err: unknown) => {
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
    void startTranslation(current.bookId, current.targetLang, false, current.chapterIndex ?? null).catch((err: unknown) => {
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

  /** Cancel a running job when the reader switches to another book. */
  function handleBookChange(bookId: string) {
    const current = job.value;
    if (!current || current.bookId === bookId) return;
    void cancelTranslation(current.bookId).catch(() => undefined);
    job.value = null;
    stopRequested = false;
    restartAfterCancel = false;
  }

  function hasActiveJob(bookId: string): boolean {
    return job.value?.bookId === bookId;
  }

  return {
    job,
    statusPercent,
    statusLong,
    statusAria,
    translatorName,
    jobChapterTitle,
    onStart,
    onRestartTranslation,
    onPause,
    onResume,
    onStop,
    onProgress,
    onParagraph,
    onDone,
    onError,
    onTranslateParagraph,
    handleBookChange,
    hasActiveJob,
  };
}

export type TranslationController = ReturnType<typeof useTranslationJob>;
