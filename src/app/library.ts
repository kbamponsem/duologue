import { computed, ref, type Ref } from "vue";
import {
  confirmTranslation,
  deleteBook,
  exportBilingualEpub,
  getBook,
  getTranslations,
  listLibrary,
} from "../api";
import { loadPosition } from "../reading";
import type {
  Book,
  BookSummary,
  ChapterEntry,
  TranslationRecord,
  TranslatorSettings,
} from "../types";
import { fullTitle, langName, otherLang } from "../types";
import type { ShowToast } from "./types";

export interface LibraryOptions {
  settings: Ref<TranslatorSettings | null>;
  currentChapterIndex: Ref<number>;
  showToast: ShowToast;
  onBookWillOpen?: (bookId: string) => void;
  hasActiveJob?: (bookId: string) => boolean;
}

function markOpened(bookId: string) {
  try {
    const raw = localStorage.getItem("lector:opened");
    const map = raw ? (JSON.parse(raw) as Record<string, number>) : {};
    map[bookId] = Date.now();
    localStorage.setItem("lector:opened", JSON.stringify(map));
  } catch (err) {
    console.warn("Could not record the opened book", err);
  }
  window.dispatchEvent(new Event("lector:opened"));
}

export function isTitleParagraph(paragraph: { heading?: boolean; title?: boolean }): boolean {
  return !!paragraph.heading || !!paragraph.title;
}

export function useLibrary({ settings, currentChapterIndex, showToast, onBookWillOpen, hasActiveJob }: LibraryOptions) {
  const library = ref<BookSummary[]>([]);
  const selectedBook = ref<Book | null>(null);
  const translations = ref<Record<string, TranslationRecord>>({});
  const exportPath = ref<string | null>(null);

  function targetFor(book: Book | null): string {
    const configured = settings.value?.target_lang ?? "en";
    if (!book) return configured;
    const stored = book.target_lang;
    if (stored && stored !== book.source_lang && (stored === "fr" || stored === "en")) return stored;
    return book.source_lang === configured ? otherLang(book.source_lang) : configured;
  }

  const effectiveTarget = computed(() => targetFor(selectedBook.value));

  function isTranslated(paragraphId: string, target: string): boolean {
    const record = translations.value[paragraphId];
    return !!record && record.target_lang === target && record.status === "ok";
  }

  const chapterEntries = computed<ChapterEntry[]>(() => {
    const book = selectedBook.value;
    if (!book) return [];
    const target = effectiveTarget.value;
    return book.chapters.map((chapter, index) => {
      const paragraphs = chapter.paragraphs.filter((p) => !isTitleParagraph(p));
      const total = paragraphs.length;
      const done = paragraphs.filter((p) => isTranslated(p.id, target)).length;
      const state: ChapterEntry["state"] = total > 0 && done >= total ? "full" : done > 0 ? "half" : "empty";
      const heading = chapter.paragraphs.find((p) => isTitleParagraph(p))?.text.trim();
      return { index, title: chapter.title?.trim() || heading || `Chapter ${index + 1}`, state };
    });
  });

  const exportedParagraphs = computed(() => {
    const book = selectedBook.value;
    if (!book) return 0;
    const target = effectiveTarget.value;
    return book.chapters
      .flatMap((c) => c.paragraphs)
      .filter((p) => isTranslated(p.id, target)).length;
  });

  const untranslatedParagraphs = computed(() => {
    const book = selectedBook.value;
    if (!book) return 0;
    const target = effectiveTarget.value;
    return book.chapters
      .flatMap((c) => c.paragraphs)
      .filter((p) => !isTitleParagraph(p) && !isTranslated(p.id, target)).length;
  });

  const pageUntranslated = computed(() => {
    const book = selectedBook.value;
    if (!book) return 0;
    const chapter = book.chapters[currentChapterIndex.value];
    if (!chapter) return 0;
    const target = effectiveTarget.value;
    return chapter.paragraphs.filter((p) => !isTitleParagraph(p) && !isTranslated(p.id, target)).length;
  });

  const pageScopeWord = computed(() => (selectedBook.value?.source_format === "image" ? "page" : "chapter"));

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
      onBookWillOpen?.(book.id);
      selectedBook.value = book;
      exportPath.value = null;
      currentChapterIndex.value = loadPosition(book.id).chapterIndex;
      await loadTranslations(bookId, targetFor(book));
      if (recordOpened) markOpened(bookId);
    } catch (err) {
      showToast(err instanceof Error ? err.message : "The book could not be opened.", "error");
    }
  }

  async function removeBook(book: BookSummary) {
    if (hasActiveJob?.(book.id)) {
      showToast("Stop translating this book before removing it from the library.", "error");
      return;
    }
    try {
      await deleteBook(book.id);
      if (selectedBook.value?.id === book.id) {
        selectedBook.value = null;
        translations.value = {};
        currentChapterIndex.value = 0;
      }
      await refreshLibrary();
      showToast(`Removed “${fullTitle(book)}” from your library.`);
    } catch (err) {
      showToast(err instanceof Error ? err.message : "The book could not be removed.", "error");
    }
  }

  async function exportBook() {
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

  async function confirmParagraph(paragraphId: string) {
    const book = selectedBook.value;
    if (!book) return;
    try {
      const record = await confirmTranslation(book.id, paragraphId, effectiveTarget.value);
      translations.value = { ...translations.value, [record.paragraph_id]: record };
    } catch (err) {
      showToast(err instanceof Error ? err.message : "The flag could not be cleared.", "error");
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

  return {
    library,
    selectedBook,
    translations,
    exportPath,
    effectiveTarget,
    chapterEntries,
    exportedParagraphs,
    untranslatedParagraphs,
    pageUntranslated,
    pageScopeWord,
    refreshLibrary,
    loadTranslations,
    selectBook,
    removeBook,
    exportBook,
    confirmParagraph,
    onBookLanguagesSaved,
    onSettingsSaved,
  };
}

export type LibraryController = ReturnType<typeof useLibrary>;
