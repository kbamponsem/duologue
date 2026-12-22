import { ref, type Ref } from "vue";
import { getBook } from "../api";
import type { Book } from "../types";
import { fullTitle } from "../types";
import type { ShowToast } from "./types";

export interface CaptureOptions {
  selectedBook: Ref<Book | null>;
  refreshLibrary: () => Promise<void>;
  openBook: (bookId: string) => Promise<void>;
  closeContents: () => void;
  showToast: ShowToast;
}

export function useCaptureFlow({ selectedBook, refreshLibrary, openBook, closeContents, showToast }: CaptureOptions) {
  const captureOpen = ref(false);
  const captureBook = ref<Book | null>(null);

  async function openCapture(book?: { id: string }) {
    try {
      captureBook.value = book ? await getBook(book.id) : null;
      captureOpen.value = true;
    } catch (err) {
      showToast(err instanceof Error ? err.message : "The capture could not be opened.", "error");
    }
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
    await openBook(book.id);
    showToast(
      `Captured “${fullTitle(book)}” with ${book.chapters.length} ${book.chapters.length === 1 ? "page" : "pages"}. Add more pages later from Contents.`,
    );
  }

  function onAddPagesFromReader() {
    const current = selectedBook.value;
    if (!current) return;
    closeContents();
    captureBook.value = current;
    captureOpen.value = true;
  }

  async function onCapturePreview(book: Book) {
    captureOpen.value = false;
    captureBook.value = null;
    await refreshLibrary();
    await openBook(book.id);
    showToast("Capture saved. You can keep photographing pages later from the library.");
  }

  return {
    captureOpen,
    captureBook,
    openCapture,
    onCaptureUpdated,
    onCaptureFinished,
    onAddPagesFromReader,
    onCapturePreview,
  };
}

export type CaptureController = ReturnType<typeof useCaptureFlow>;
