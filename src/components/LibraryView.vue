<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import type { BookSummary } from "../types";
import { langToWords } from "../types";
import { loadPosition } from "../reading";

const props = defineProps<{ books: BookSummary[]; activeId: string | null; sourceLang: string }>();
const emit = defineEmits<{
  (e: "select", bookId: string): void;
  (e: "file", payload: { fileName: string; base64: string; sizeBytes: number; mime: string }): void;
  (e: "capture"): void;
  (e: "continue-capture", book: BookSummary): void;
  (e: "remove", book: BookSummary): void;
}>();

const ACCEPT = ".epub,.pdf,.txt,.md,.png,.jpg,.jpeg,.webp,.tif,.tiff,.bmp";

const fileInput = ref<HTMLInputElement | null>(null);
const query = ref("");
const reading = ref(false);
const dragging = ref(false);
const error = ref("");
const opened = ref<Record<string, number>>({});
const menuFor = ref<string | null>(null);
const confirmRemove = ref<string | null>(null);

function readOpened(): Record<string, number> {
  try {
    return JSON.parse(localStorage.getItem("lector:opened") ?? "{}") as Record<string, number>;
  } catch {
    return {};
  }
}

function normalize(value: string): string {
  return value.normalize("NFD").replace(/\p{Diacritic}/gu, "").toLowerCase();
}

/** In-progress book to feature as "Continue reading": the most recently opened one. */
const continueBook = computed<BookSummary | null>(() => {
  const inProgress = props.books.filter(
    (b) => b.translated_count > 0 && b.translated_count < b.paragraph_count,
  );
  if (inProgress.length === 0) return null;
  return [...inProgress].sort((a, b) => (opened.value[b.id] ?? b.created_at) - (opened.value[a.id] ?? a.created_at))[0];
});

const continueId = computed(() => continueBook.value?.id ?? null);

/** Physical-copy captures that can still receive more pages, newest first. */
const unfinishedCaptures = computed<BookSummary[]>(() =>
  props.books
    .filter((b) => b.source_format === "image" && !b.capture_complete)
    .sort((a, b) => b.created_at - a.created_at),
);

/** Continue book first, then the rest in last-opened order. */
const orderedBooks = computed<BookSummary[]>(() => {
  const cont = continueBook.value;
  const rest = props.books
    .filter((b) => b.id !== cont?.id)
    .sort((a, b) => (opened.value[b.id] ?? b.created_at) - (opened.value[a.id] ?? a.created_at));
  return cont ? [cont, ...rest] : rest;
});

const visibleBooks = computed<BookSummary[]>(() => {
  const q = normalize(query.value.trim());
  if (!q) return orderedBooks.value;
  return orderedBooks.value.filter(
    (b) =>
      normalize(b.title).includes(q) ||
      normalize(b.subtitle ?? "").includes(q) ||
      (b.author && normalize(b.author).includes(q)),
  );
});

function percent(book: BookSummary): number {
  if (book.paragraph_count === 0) return 0;
  return Math.min(100, Math.round((book.translated_count / book.paragraph_count) * 100));
}

function continueLine(book: BookSummary): string {
  const position = loadPosition(book.id);
  const chapter = Math.min(book.chapter_count, Math.max(1, position.chapterIndex + 1));
  return `Chapter ${chapter} of ${book.chapter_count}, ${percent(book)} percent translated`;
}

function progressText(book: BookSummary): string {
  if (book.id === continueId.value) return continueLine(book);
  return `${book.translated_count} of ${book.paragraph_count} paragraphs`;
}

function openPicker() {
  if (reading.value) return;
  fileInput.value?.click();
}

function readBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = String(reader.result ?? "");
      const comma = result.indexOf(",");
      resolve(comma >= 0 ? result.slice(comma + 1) : result);
    };
    reader.onerror = () => reject(reader.error ?? new Error("The file could not be read."));
    reader.readAsDataURL(file);
  });
}

async function handleFile(file: File | null | undefined) {
  if (!file || reading.value) return;
  error.value = "";
  reading.value = true;
  try {
    const base64 = await readBase64(file);
    if (!base64) {
      error.value = "That file is empty. Choose another file.";
      return;
    }
    emit("file", { fileName: file.name, base64, sizeBytes: file.size, mime: file.type });
  } catch (err) {
    error.value = err instanceof Error ? err.message : "The file could not be read.";
  } finally {
    reading.value = false;
    if (fileInput.value) fileInput.value.value = "";
  }
}

function toggleMenu(book: BookSummary) {
  menuFor.value = menuFor.value === book.id ? null : book.id;
  confirmRemove.value = null;
}

function closeMenu() {
  menuFor.value = null;
  confirmRemove.value = null;
}

function onPagesClick(book: BookSummary) {
  closeMenu();
  emit("continue-capture", book);
}

function onRemoveClick(book: BookSummary) {
  if (confirmRemove.value !== book.id) {
    confirmRemove.value = book.id;
    return;
  }
  closeMenu();
  emit("remove", book);
}

function onPick(event: Event) {
  const target = event.target as HTMLInputElement;
  void handleFile(target.files?.[0]);
}

function onDragOver(event: DragEvent) {
  if (!event.dataTransfer) return;
  event.preventDefault();
  dragging.value = true;
}

function onDragLeave(event: DragEvent) {
  if (event.relatedTarget === null) dragging.value = false;
}

function onDrop(event: DragEvent) {
  event.preventDefault();
  dragging.value = false;
  void handleFile(event.dataTransfer?.files?.[0]);
}

function onOpenedChanged() {
  opened.value = readOpened();
}

onMounted(() => {
  opened.value = readOpened();
  window.addEventListener("dragover", onDragOver);
  window.addEventListener("dragleave", onDragLeave);
  window.addEventListener("drop", onDrop);
  window.addEventListener("lector:opened", onOpenedChanged);
  window.addEventListener("pointerdown", closeMenu);
});

onBeforeUnmount(() => {
  window.removeEventListener("dragover", onDragOver);
  window.removeEventListener("dragleave", onDragLeave);
  window.removeEventListener("drop", onDrop);
  window.removeEventListener("lector:opened", onOpenedChanged);
  window.removeEventListener("pointerdown", closeMenu);
});
</script>

<template>
  <section class="library" :class="{ 'is-dragging': dragging }">
    <header class="library-head">
      <h1 class="screen-title">
        Library
        <span class="title-count">{{ books.length }} {{ books.length === 1 ? "book" : "books" }}</span>
      </h1>
    </header>

    <div class="library-tools">
      <div class="add-book">
        <span class="add-book-label">Add a book</span>
        <input ref="fileInput" class="sr-only" type="file" :accept="ACCEPT" :disabled="reading" @change="onPick" />
        <button class="btn btn-quiet" type="button" :disabled="reading" @click="openPicker">
          {{ reading ? "Reading…" : "Choose file" }}
        </button>
        <button class="btn btn-quiet" type="button" :disabled="reading" @click="emit('capture')">
          Capture a physical book
        </button>
      </div>
      <label v-if="books.length > 6" class="search-field">
        <span class="sr-only">Search books</span>
        <input v-model="query" type="search" placeholder="Search by title or author" />
      </label>
    </div>

    <p v-if="error" class="notice is-error" role="alert">{{ error }}</p>

    <div v-if="unfinishedCaptures.length" class="capture-continue">
      <span>
        Capturing “{{ unfinishedCaptures[0].title }}”, {{ unfinishedCaptures[0].chapter_count }}
        {{ unfinishedCaptures[0].chapter_count === 1 ? "page" : "pages" }} so far.
      </span>
      <button class="btn btn-quiet" type="button" @click="emit('continue-capture', unfinishedCaptures[0])">
        Continue capturing
      </button>
    </div>

    <div v-if="!books.length" class="library-empty">
      <p>No books yet. Add an EPUB, TXT or DOCX file to start.</p>
      <div class="library-empty-actions">
        <button class="btn btn-primary" type="button" @click="openPicker">Add a book</button>
        <button class="btn btn-quiet" type="button" @click="emit('capture')">Capture a physical book</button>
      </div>
    </div>

    <p v-else-if="visibleBooks.length === 0" class="library-no-results">
      No books match “{{ query }}”.
    </p>

    <ul v-else class="shelf">
      <li v-for="book in visibleBooks" :key="book.id" class="shelf-item" :class="{ 'has-menu-open': menuFor === book.id }">
        <button
          class="book-row"
          :class="{ 'is-continue': book.id === continueId, 'is-active': book.id === activeId }"
          type="button"
          @click="emit('select', book.id)"
        >
          <span class="cover" :class="{ 'cover-typeset': !book.cover_data_url }">
            <img v-if="book.cover_data_url" :src="book.cover_data_url" alt="" />
            <span v-else class="cover-title">{{ book.title }}</span>
          </span>
          <span class="book-text">
            <span class="book-title">{{ book.title }}</span>
            <span v-if="book.subtitle" class="book-subtitle">{{ book.subtitle }}</span>
            <span v-if="book.author" class="book-author">{{ book.author }}</span>
            <span class="book-meta">{{ langToWords(book.source_lang, book.target_lang) }}, {{ book.chapter_count }} chapters</span>
            <span v-if="book.paragraph_count > 0 && book.translated_count >= book.paragraph_count" class="book-done">
              Translated
            </span>
            <span v-else class="book-progress">
              <span class="progress" aria-hidden="true">
                <span :style="{ width: percent(book) + '%' }"></span>
              </span>
              <span class="book-progress-text">{{ progressText(book) }}</span>
            </span>
          </span>
        </button>
        <div class="book-menu-anchor" @pointerdown.stop>
          <button
            class="book-more"
            type="button"
            :aria-label="`Options for ${book.title}`"
            :aria-expanded="menuFor === book.id"
            aria-haspopup="menu"
            @click="toggleMenu(book)"
          >
            <svg viewBox="0 0 24 24" width="20" height="20" fill="currentColor" aria-hidden="true">
              <circle cx="12" cy="5" r="1.8" />
              <circle cx="12" cy="12" r="1.8" />
              <circle cx="12" cy="19" r="1.8" />
            </svg>
          </button>
          <div v-if="menuFor === book.id" class="menu book-menu" role="menu">
            <button
              v-if="book.source_format === 'image'"
              class="menu-item"
              type="button"
              role="menuitem"
              @click="onPagesClick(book)"
            >
              Pages
            </button>
            <button class="menu-item" type="button" role="menuitem" @click="onRemoveClick(book)">
              {{ confirmRemove === book.id ? "Tap again to remove" : "Remove from library" }}
            </button>
            <button v-if="confirmRemove === book.id" class="menu-item" type="button" role="menuitem" @click="closeMenu">
              Cancel
            </button>
          </div>
        </div>
      </li>
    </ul>

    <p v-if="dragging" class="drop-hint" aria-hidden="true">Drop to add this file to the library.</p>
  </section>
</template>
