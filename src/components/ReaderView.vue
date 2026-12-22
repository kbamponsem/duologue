<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import Ring from "./Ring.vue";
import type { Book, JobInfo, Paragraph, TranslationRecord } from "../types";
import { fullTitle, langName } from "../types";
import {
  FONT_SCALES,
  loadPosition,
  loadViewMode,
  savePosition,
  saveViewMode,
  type ReadingPrefs,
  type ViewMode,
} from "../reading";

const props = defineProps<{
  book: Book | null;
  translations: Record<string, TranslationRecord>;
  targetLang: string;
  job: JobInfo | null;
  reading: ReadingPrefs;
  chromeHidden: boolean;
}>();

const emit = defineEmits<{
  (e: "open-library"): void;
  (e: "open-reading-settings"): void;
  (e: "open-contents"): void;
  (e: "open-status"): void;
  (e: "add-pages"): void;
  (e: "translate-page"): void;
  (e: "translate-book"): void;
  (e: "translate-paragraph", paragraphId: string): void;
  (e: "confirm-flag", paragraphId: string): void;
  (e: "notify", payload: { text: string; kind?: "info" | "error" }): void;
  (e: "chapter-change", index: number): void;
  (e: "toggle-chrome"): void;
}>();

const VIEW_OPTIONS: { id: ViewMode; label: string }[] = [
  { id: "both", label: "Both" },
  { id: "original", label: "Original" },
  { id: "translation", label: "Translation" },
];

const chapterIndex = ref(0);
const view = ref<ViewMode>("both");
const viewMenuOpen = ref(false);
const surface = ref<HTMLElement | null>(null);
const scrollTick = ref(0);
const fresh = ref<Set<string>>(new Set());
const revealed = ref<Record<string, boolean>>({});
const localFlags = ref<Record<string, string>>({});
const touchMenu = ref<{ paragraphId: string; x: number; y: number } | null>(null);

let restoringForChapter: number | null = null;
let saveTimer: number | undefined;
let longPressTimer: number | undefined;
let swipeStart: { x: number; y: number; id: number } | null = null;
let suppressClickUntil = 0;
const fadeTimers = new Set<number>();

/* ---------- chapter + text ---------- */

const chapter = computed(() => props.book?.chapters[chapterIndex.value] ?? null);

const chapterTitle = computed(() => {
  const c = chapter.value;
  if (!c) return "";
  const title = c.title?.trim();
  if (title) return title;
  const firstHeading = c.paragraphs.find((p) => isTitle(p));
  return firstHeading?.text.trim() || `Chapter ${chapterIndex.value + 1}`;
});

function isTitle(paragraph: Paragraph): boolean {
  return paragraph.heading || !!paragraph.title;
}

/** If the first paragraph repeats the chapter title, show the title once only. */
const visibleParagraphs = computed<Paragraph[]>(() => {
  const c = chapter.value;
  if (!c) return [];
  const norm = (s: string) => s.trim().replace(/\s+/g, " ").toLowerCase();
  const first = c.paragraphs[0];
  if (first && isTitle(first) && norm(first.text) === norm(chapterTitle.value)) {
    return c.paragraphs.slice(1);
  }
  return c.paragraphs;
});

const scale = computed(() => FONT_SCALES[props.reading.fontSize] ?? 1);

function recordFor(paragraphId: string): TranslationRecord | null {
  const record = props.translations[paragraphId];
  if (!record || record.target_lang !== props.targetLang) return null;
  return record;
}

const translatedInChapter = computed(
  () => visibleParagraphs.value.filter((p) => !isTitle(p) && recordFor(p.id) !== null).length,
);

/* ---------- flags ---------- */

function flagsKey(bookId: string): string {
  return `lector:flags:${bookId}`;
}

function loadFlags(bookId: string): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem(flagsKey(bookId)) ?? "{}") as Record<string, string>;
  } catch {
    return {};
  }
}

function isFlagged(paragraphId: string): boolean {
  return recordFor(paragraphId)?.status === "needs_review" || !!localFlags.value[paragraphId];
}

function flagReason(paragraphId: string): string {
  const parts: string[] = [];
  const record = recordFor(paragraphId);
  if (record && record.status === "needs_review" && record.warnings.length > 0) {
    parts.push(record.warnings.join(" "));
  }
  const local = localFlags.value[paragraphId];
  if (local) parts.push(local);
  return parts.join(" ") || "This paragraph was flagged for review.";
}

function toggleReveal(paragraphId: string) {
  revealed.value = { ...revealed.value, [paragraphId]: !revealed.value[paragraphId] };
}

function saveLocalFlags(bookId: string, flags: Record<string, string>) {
  try {
    localStorage.setItem(flagsKey(bookId), JSON.stringify(flags));
  } catch (err) {
    console.warn("Could not save review flags", err);
  }
}

function toggleLocalFlag(paragraphId: string) {
  const id = props.book?.id;
  if (!id) return;
  const next = { ...localFlags.value };
  if (next[paragraphId]) delete next[paragraphId];
  else next[paragraphId] = "You marked this paragraph for review.";
  localFlags.value = next;
  saveLocalFlags(id, next);
}

function clearLocalFlag(paragraphId: string) {
  const id = props.book?.id;
  if (!id || !localFlags.value[paragraphId]) return;
  const next = { ...localFlags.value };
  delete next[paragraphId];
  localFlags.value = next;
  saveLocalFlags(id, next);
}

function confirmFlag(paragraphId: string) {
  clearLocalFlag(paragraphId);
  if (recordFor(paragraphId)?.status === "needs_review") {
    emit("confirm-flag", paragraphId);
  }
}

/* ---------- job status in the reader header ---------- */

const jobForBook = computed(() => {
  const job = props.job;
  const book = props.book;
  if (!job || !book) return null;
  return job.bookId === book.id && job.targetLang === props.targetLang ? job : null;
});

const jobPercent = computed(() => {
  const job = jobForBook.value;
  if (!job) return 0;
  if (job.status === "complete") return 100;
  const p = job.progress;
  if (!p || p.total_units === 0) return 0;
  return Math.min(100, Math.round((p.completed_units / p.total_units) * 100));
});

const runningForBook = computed(() => jobForBook.value?.status === "running");

const statusShort = computed(() => {
  const job = jobForBook.value;
  if (!job) return "Translate";
  switch (job.status) {
    case "running":
      return "Translating";
    case "paused":
      return "Paused";
    case "complete":
      return "Translated";
    default:
      return "Failed";
  }
});

const statusAria = computed(() => {
  const job = jobForBook.value;
  if (!job) return "Translation status: not started";
  return `Translation status: ${statusShort.value.toLowerCase()}, ${jobPercent.value} percent`;
});

/* ---------- views ---------- */

const viewLabel = computed(() => VIEW_OPTIONS.find((o) => o.id === view.value)?.label ?? "Both");

function setViewMode(mode: ViewMode) {
  view.value = mode;
  viewMenuOpen.value = false;
  if (props.book) saveViewMode(props.book.id, mode);
}

/* ---------- position, progress line, chrome ---------- */

function saveCurrentPosition() {
  if (!props.book) return;
  savePosition(props.book.id, { chapterIndex: chapterIndex.value, scrollY: window.scrollY });
}

const chapterProgress = computed(() => {
  void scrollTick.value;
  const el = surface.value;
  if (!el || typeof window === "undefined") return 0;
  const rect = el.getBoundingClientRect();
  if (rect.height <= 0) return 0;
  const seen = Math.min(Math.max(window.innerHeight - rect.top, 0), rect.height);
  return Math.round((seen / rect.height) * 100);
});

/* ---------- page position (Google Play Books style) ---------- */

const WORDS_PER_PAGE = 300;

const totalWords = computed(() =>
  (props.book?.chapters ?? []).reduce(
    (total, c) => total + c.paragraphs.reduce((n, p) => n + p.text.split(/\s+/).filter(Boolean).length, 0),
    0,
  ),
);

const wordsBeforeChapter = computed(() =>
  (props.book?.chapters ?? []).slice(0, chapterIndex.value).reduce(
    (total, c) => total + c.paragraphs.reduce((n, p) => n + p.text.split(/\s+/).filter(Boolean).length, 0),
    0,
  ),
);

const chapterWords = computed(() =>
  (chapter.value?.paragraphs ?? []).reduce((n, p) => n + p.text.split(/\s+/).filter(Boolean).length, 0),
);

const totalPages = computed(() =>
  Math.max(1, props.book?.chapters.length ?? 1, Math.ceil(totalWords.value / WORDS_PER_PAGE)),
);

const bookPercent = computed(() => {
  if (totalWords.value <= 0) return 0;
  const scrolled = chapterProgress.value / 100;
  const words = wordsBeforeChapter.value + chapterWords.value * scrolled;
  return Math.min(100, Math.max(0, Math.round((words / totalWords.value) * 100)));
});

const currentPage = computed(() => {
  if (totalWords.value <= 0) return 1;
  const scrolled = chapterProgress.value / 100;
  const words = wordsBeforeChapter.value + Math.max(1, chapterWords.value) * scrolled;
  return Math.min(totalPages.value, Math.max(1, Math.ceil((words / totalWords.value) * totalPages.value)));
});

const pageLabel = computed(() => `Page ${currentPage.value} of ${totalPages.value}`);

/** Play Books style tap zones / edge buttons: turn one screen at a time. */
function turnPage(direction: -1 | 1) {
  const el = surface.value;
  const count = props.book?.chapters.length ?? 0;
  if (direction > 0) {
    const doc = document.documentElement;
    const atBottom = window.innerHeight + window.scrollY >= doc.scrollHeight - 90;
    if (el) {
      const rect = el.getBoundingClientRect();
      const surfaceBottom = rect.bottom + window.scrollY;
      if (window.innerHeight + window.scrollY >= surfaceBottom - 90 && chapterIndex.value < count - 1) {
        goChapter(1);
        return;
      }
    }
    if (!atBottom) {
      window.scrollBy({ top: Math.round(window.innerHeight * 0.82), behavior: "smooth" });
    } else if (chapterIndex.value < count - 1) {
      goChapter(1);
    }
  } else {
    if (window.scrollY > 90) {
      window.scrollBy({ top: -Math.round(window.innerHeight * 0.82), behavior: "smooth" });
    } else if (chapterIndex.value > 0) {
      goChapter(-1);
    }
  }
}

function onScrub(event: Event) {
  const value = Number((event.target as HTMLInputElement).value);
  if (Number.isFinite(value)) goToChapter(value);
}

function onScroll() {
  scrollTick.value += 1;
  if (saveTimer !== undefined) return;
  saveTimer = window.setTimeout(() => {
    saveTimer = undefined;
    saveCurrentPosition();
  }, 250);
}

function goToChapter(index: number) {
  const count = props.book?.chapters.length ?? 0;
  if (!count) return;
  chapterIndex.value = Math.min(count - 1, Math.max(0, index));
}

function goChapter(delta: number) {
  const current = chapterIndex.value;
  const next = Math.min((props.book?.chapters.length ?? 1) - 1, Math.max(0, current + delta));
  if (next !== current) {
    chapterIndex.value = next;
    window.scrollTo(0, 0);
  }
}

defineExpose({ goToChapter });

watch(
  () => props.book?.id,
  (id) => {
    viewMenuOpen.value = false;
    touchMenu.value = null;
    revealed.value = {};
    fresh.value = new Set();
    if (!id) {
      chapterIndex.value = 0;
      return;
    }
    const count = props.book?.chapters.length ?? 0;
    const position = loadPosition(id);
    const restoredChapter = count > 0 ? Math.min(position.chapterIndex, count - 1) : 0;
    restoringForChapter = restoredChapter;
    chapterIndex.value = restoredChapter;
    view.value = loadViewMode(id);
    localFlags.value = loadFlags(id);
    emit("chapter-change", restoredChapter);
    void nextTick(() => {
      window.scrollTo(0, position.scrollY);
      restoringForChapter = null;
    });
  },
  { immediate: true },
);

watch(chapterIndex, (next, previous) => {
  if (next === previous) return;
  emit("chapter-change", next);
  if (restoringForChapter === next) return;
  saveCurrentPosition();
});

watch(
  () => props.translations,
  (next, prev) => {
    const added = Object.keys(next).filter((key) => !(prev && key in prev));
    if (added.length === 0) return;
    const set = new Set(fresh.value);
    for (const key of added) set.add(key);
    fresh.value = set;
    const timer = window.setTimeout(() => {
      fadeTimers.delete(timer);
      const copy = new Set(fresh.value);
      for (const key of added) copy.delete(key);
      fresh.value = copy;
    }, 800);
    fadeTimers.add(timer);
  },
);

/* ---------- actions ---------- */

function translateSingle(paragraphId: string) {
  touchMenu.value = null;
  emit("translate-paragraph", paragraphId);
}

async function copySource(paragraph: Paragraph) {
  touchMenu.value = null;
  try {
    await navigator.clipboard.writeText(paragraph.text);
    emit("notify", { text: "Copied to clipboard." });
  } catch {
    emit("notify", { text: "The text could not be copied on this device.", kind: "error" });
  }
}

function paragraphById(paragraphId: string): Paragraph | undefined {
  return visibleParagraphs.value.find((p) => p.id === paragraphId);
}

function menuTranslate() {
  const id = touchMenu.value?.paragraphId;
  if (id) translateSingle(id);
}

function menuFlag() {
  const id = touchMenu.value?.paragraphId;
  if (id) toggleLocalFlag(id);
  touchMenu.value = null;
}

function menuCopy() {
  const id = touchMenu.value?.paragraphId;
  const paragraph = id ? paragraphById(id) : undefined;
  if (paragraph) void copySource(paragraph);
  else touchMenu.value = null;
}

/* ---------- pointer events ---------- */

function onPairPointerDown(event: PointerEvent, paragraph: Paragraph) {
  if (event.pointerType !== "touch") return;
  const { clientX, clientY } = event;
  window.clearTimeout(longPressTimer);
  longPressTimer = window.setTimeout(() => {
    touchMenu.value = {
      paragraphId: paragraph.id,
      x: Math.min(clientX, Math.max(8, window.innerWidth - 176)),
      y: Math.min(clientY, Math.max(8, window.innerHeight - 168)),
    };
  }, 520);
}

function cancelLongPress() {
  window.clearTimeout(longPressTimer);
}

function onOriginalClick(paragraphId: string) {
  if (isFlagged(paragraphId)) toggleReveal(paragraphId);
}

function onSurfaceClick(event: MouseEvent) {
  if (performance.now() < suppressClickUntil) return;
  if (viewMenuOpen.value) {
    viewMenuOpen.value = false;
    return;
  }
  const target = event.target as HTMLElement | null;
  if (target?.closest("button, a, input, select, .menu, .review-note")) return;
  // Play Books style tap zones on touch screens: left and right edges turn a
  // page, the middle toggles the reading bars.
  if (window.matchMedia("(pointer: coarse)").matches || window.innerWidth <= 760) {
    const width = window.innerWidth;
    if (event.clientX <= width * 0.18) {
      turnPage(-1);
      return;
    }
    if (event.clientX >= width * 0.82) {
      turnPage(1);
      return;
    }
  }
  emit("toggle-chrome");
}

function onSurfacePointerDown(event: PointerEvent) {
  if (event.pointerType !== "touch" || !event.isPrimary) return;
  swipeStart = { x: event.clientX, y: event.clientY, id: event.pointerId };
}

function onSurfacePointerUp(event: PointerEvent) {
  if (!swipeStart || swipeStart.id !== event.pointerId) return;
  const dx = event.clientX - swipeStart.x;
  const dy = event.clientY - swipeStart.y;
  swipeStart = null;
  if (Math.abs(dx) < 56 || Math.abs(dx) <= Math.abs(dy) * 1.4) return;
  suppressClickUntil = performance.now() + 350;
  cancelLongPress();
  touchMenu.value = null;
  goChapter(dx < 0 ? 1 : -1);
}

function onSurfacePointerCancel() {
  swipeStart = null;
}

function onDocumentPointerDown() {
  if (viewMenuOpen.value) viewMenuOpen.value = false;
  if (touchMenu.value) touchMenu.value = null;
}

onMounted(() => {
  window.addEventListener("scroll", onScroll, { passive: true });
  window.addEventListener("pointerdown", onDocumentPointerDown);
});

onBeforeUnmount(() => {
  window.removeEventListener("scroll", onScroll);
  window.removeEventListener("pointerdown", onDocumentPointerDown);
  window.clearTimeout(saveTimer);
  window.clearTimeout(longPressTimer);
  for (const timer of fadeTimers) window.clearTimeout(timer);
});
</script>

<template>
  <div v-if="!book" class="reader-stage is-empty">
    <div class="reading-empty">
      <p>No book open. Choose one from the library.</p>
      <button class="btn btn-quiet" type="button" @click="emit('open-library')">Go to Library</button>
    </div>
  </div>

  <div
    v-else
    class="reader-stage"
    :class="{ 'is-chrome-hidden': chromeHidden }"
    :data-reader-theme="reading.theme"
  >
    <div class="reader-progress" aria-hidden="true">
      <span :style="{ width: bookPercent + '%' }"></span>
    </div>

    <header class="reader-topbar">
      <button class="reader-icon-btn" type="button" aria-label="Back to Library" @click="emit('open-library')">
        <svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M15 5l-7 7 7 7" />
        </svg>
      </button>
      <div class="reader-topbar-title">
        <span class="reader-book-title">{{ fullTitle(book) }}</span>
        <span class="reader-chapter-name">{{ chapterTitle }}</span>
      </div>
      <div class="reader-topbar-actions">
        <button
          v-if="book.source_format === 'image'"
          class="text-control"
          type="button"
          aria-label="Captured pages"
          @click="emit('add-pages')"
        >
          Pages
        </button>
        <div class="menu-anchor">
          <button
            class="text-control"
            type="button"
            :aria-expanded="viewMenuOpen"
            aria-haspopup="menu"
            :aria-label="`View: ${viewLabel}. Change view`"
            @click.stop="viewMenuOpen = !viewMenuOpen"
          >
            {{ viewLabel }}
            <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M6 9l6 6 6-6" />
            </svg>
          </button>
          <div v-if="viewMenuOpen" class="menu" role="menu" @pointerdown.stop>
            <button
              v-for="option in VIEW_OPTIONS"
              :key="option.id"
              class="menu-item"
              type="button"
              role="menuitemradio"
              :aria-checked="view === option.id"
              :class="{ 'is-active': view === option.id }"
              @click="setViewMode(option.id)"
            >
              {{ option.label }}
            </button>
          </div>
        </div>
        <button class="status-btn" type="button" :aria-label="statusAria" @click="emit('open-status')">
          <Ring v-if="jobForBook" :value="jobPercent / 100" />
          <span class="status-btn-text">{{ statusShort }}</span>
        </button>
      </div>
    </header>

    <button class="reader-edge reader-edge-prev" type="button" aria-label="Previous page" @click="turnPage(-1)">
      <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <path d="M15 5l-7 7 7 7" />
      </svg>
    </button>
    <button class="reader-edge reader-edge-next" type="button" aria-label="Next page" @click="turnPage(1)">
      <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <path d="M9 5l7 7-7 7" />
      </svg>
    </button>

    <article
      ref="surface"
      class="reader-surface"
      :data-reader-theme="reading.theme"
      :data-typeface="reading.typeface"
      :data-spacing="reading.spacing"
      :class="{ 'is-justified': reading.justify }"
      :style="{ '--reader-scale': scale }"
      @click="onSurfaceClick"
      @pointerdown="onSurfacePointerDown"
      @pointerup="onSurfacePointerUp"
      @pointercancel="onSurfacePointerCancel"
      @contextmenu.prevent
    >
      <div class="reader-column">
        <template v-if="chapter">
          <header class="chapter-open">
            <p class="running-head">{{ langName(book.source_lang) }}, translated into {{ langName(targetLang) }}</p>
            <h1 class="chapter-title">{{ chapterTitle }}</h1>
            <div class="chapter-rule" aria-hidden="true"></div>
          </header>

          <div v-if="view === 'translation' && translatedInChapter === 0" class="chapter-empty">
            <p>No paragraphs translated yet on this {{ book.source_format === "image" ? "page" : "chapter" }}.</p>
            <div class="chapter-empty-actions">
              <button class="btn btn-primary" type="button" @click="emit('translate-page')">
                Translate this {{ book.source_format === "image" ? "page" : "chapter" }}
              </button>
              <button
                v-if="book.chapters.length > 1"
                class="btn btn-quiet"
                type="button"
                @click="emit('translate-book')"
              >
                Translate whole book
              </button>
            </div>
          </div>

          <template v-else>
            <div
              v-for="paragraph in visibleParagraphs"
              :key="paragraph.id"
              class="pair"
              @pointerdown="onPairPointerDown($event, paragraph)"
              @pointerup="cancelLongPress"
              @pointermove="cancelLongPress"
              @pointercancel="cancelLongPress"
              @pointerleave="cancelLongPress"
            >
              <component
                :is="isTitle(paragraph) ? 'h3' : 'p'"
                class="pair-original"
                :class="{
                  'is-heading': isTitle(paragraph),
                  'is-centered': paragraph.align === 'center',
                  'is-right': paragraph.align === 'right',
                  'is-bold': !!paragraph.bold,
                  'is-flagged': !isTitle(paragraph) && isFlagged(paragraph.id),
                }"
                :lang="book.source_lang"
                @click="onOriginalClick(paragraph.id)"
              >{{ paragraph.text }}</component>

              <div v-if="isFlagged(paragraph.id)" class="review-box">
                <button
                  class="review-note"
                  type="button"
                  :aria-expanded="!!revealed[paragraph.id]"
                  @click.stop="toggleReveal(paragraph.id)"
                >{{ revealed[paragraph.id] ? flagReason(paragraph.id) : "Flagged for review. Tap to see why." }}</button>
                <button
                  v-if="revealed[paragraph.id]"
                  class="review-confirm"
                  type="button"
                  @click.stop="confirmFlag(paragraph.id)"
                >Confirm and clear flag</button>
              </div>

              <component
                :is="isTitle(paragraph) ? 'h3' : 'p'"
                v-if="view !== 'original' && !isTitle(paragraph) && recordFor(paragraph.id)"
                class="pair-translation"
                :class="{
                  'is-heading': isTitle(paragraph),
                  'is-new': fresh.has(paragraph.id),
                }"
                :lang="targetLang"
              >{{ recordFor(paragraph.id)!.text }}</component>

              <button
                v-if="view !== 'translation' && !isTitle(paragraph) && !recordFor(paragraph.id) && !runningForBook"
                class="pair-translate"
                type="button"
                title="Translate this paragraph only"
                @click.stop="translateSingle(paragraph.id)"
              >
                Translate
              </button>
            </div>
          </template>

        </template>
        <div v-else class="chapter-empty">
          <p v-if="book.source_format === 'image'">No pages captured yet. Add the pages whenever you are ready.</p>
          <p v-else>This book has no paragraphs yet.</p>
          <button
            v-if="book.source_format === 'image'"
            class="btn btn-quiet"
            type="button"
            @click="emit('add-pages')"
          >
            Add pages
          </button>
        </div>
      </div>
    </article>

    <footer class="reader-bottombar">
      <button class="reader-bar-btn" type="button" @click="emit('open-contents')">
        <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M4 6h16M4 12h16M4 18h10" />
        </svg>
        <span>Contents</span>
      </button>
      <div class="reader-position">
        <input
          class="reader-scrubber"
          type="range"
          min="0"
          :max="Math.max(0, book.chapters.length - 1)"
          step="1"
          :value="chapterIndex"
          aria-label="Chapter progress"
          :disabled="book.chapters.length <= 1"
          @input="onScrub"
        />
        <div class="reader-position-line">
          <span>{{ pageLabel }}</span>
          <span v-if="book.chapters.length > 1">Chapter {{ chapterIndex + 1 }} of {{ book.chapters.length }}</span>
          <span v-else>{{ bookPercent }} percent read</span>
        </div>
      </div>
      <button class="reader-bar-btn reader-aa-btn" type="button" aria-label="Reading settings" @click="emit('open-reading-settings')">
        <span class="reader-aa">Aa</span>
      </button>
    </footer>

    <Teleport to="body">
      <template v-if="touchMenu">
        <div class="menu-scrim" @pointerdown="touchMenu = null" @contextmenu.prevent></div>
        <div
          class="menu para-menu"
          role="menu"
          :style="{ left: touchMenu.x + 'px', top: touchMenu.y + 'px' }"
          @pointerdown.stop
        >
          <button class="menu-item" type="button" role="menuitem" @click="menuTranslate">Translate</button>
          <button class="menu-item" type="button" role="menuitem" @click="menuFlag">Flag</button>
          <button class="menu-item" type="button" role="menuitem" @click="menuCopy">Copy</button>
        </div>
      </template>
    </Teleport>
  </div>
</template>
