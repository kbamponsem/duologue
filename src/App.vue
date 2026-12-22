<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, type ComponentPublicInstance } from "vue";
import BrandMark from "./components/BrandMark.vue";
import CaptureSheet from "./components/CaptureSheet.vue";
import ChaptersSheet from "./components/ChaptersSheet.vue";
import ImportSheet from "./components/ImportSheet.vue";
import LibraryView from "./components/LibraryView.vue";
import ReaderView from "./components/ReaderView.vue";
import ReadingSettingsSheet from "./components/ReadingSettingsSheet.vue";
import Ring from "./components/Ring.vue";
import SetupSheet from "./components/SetupSheet.vue";
import StatusSheet from "./components/StatusSheet.vue";
import { browserPreview, getRuntimeInfo, getSettings, onEvent } from "./api";
import { useToast } from "./app/useToast";
import { useLibrary } from "./app/library";
import { useTranslationJob } from "./app/translation";
import { useNavigation } from "./app/navigation";
import { useImportFlow } from "./app/importFlow";
import { useCaptureFlow } from "./app/captureFlow";
import { useReader } from "./app/reader";
import type { RuntimeInfo, TranslatorSettings } from "./types";

const runtime = ref<RuntimeInfo | null>(null);
const settings = ref<TranslatorSettings | null>(null);
const chromeHidden = ref(false);
const currentChapterIndex = ref(0);
const unsubscribers: Array<() => void> = [];

const { toast, showToast, clearToast } = useToast();

let jobController: ReturnType<typeof useTranslationJob> | undefined;
const library = useLibrary({
  settings,
  currentChapterIndex,
  showToast,
  onBookWillOpen: (bookId) => jobController?.handleBookChange(bookId),
  hasActiveJob: (bookId) => jobController?.hasActiveJob(bookId) ?? false,
});

const {
  library: books,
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
  selectBook,
  removeBook,
  exportBook,
  confirmParagraph,
  onBookLanguagesSaved,
  onSettingsSaved,
} = library;

const jobControllerApi = useTranslationJob({
  selectedBook,
  settings,
  translations,
  effectiveTarget,
  refreshLibrary,
  showToast,
});
jobController = jobControllerApi;
const {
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
} = jobControllerApi;

let importController: ReturnType<typeof useImportFlow> | undefined;
const navigation = useNavigation({
  library: books,
  selectedBook,
  selectBook,
  refreshLibrary,
  chromeHidden,
  showToast,
  onLeaveScreen: () => importController?.dismissImport(),
});
const {
  dest,
  setupOpen,
  setupSection,
  readingSettingsOpen,
  contentsOpen,
  statusOpen,
  goDest,
  openSetup,
  closeSetup,
  openBook,
  onHashChange,
  parseHash,
  onSelectFromLibrary,
} = navigation;

const reader = useReader({ dest, setupOpen, contentsOpen, chromeHidden });
function setReaderRef(el: Element | ComponentPublicInstance | null) {
  reader.readerRef.value = (el as InstanceType<typeof ReaderView> | null) ?? null;
}

const {
  reading,
  reloadReading,
  onReadingUpdate,
  onChapterSelect,
  toggleChrome,
  onChromeScroll,
} = reader;

const importFlow = useImportFlow({
  settings,
  refreshLibrary,
  openBook,
  onStart,
  showToast,
});
importController = importFlow;
const {
  importOpen,
  importBusy,
  importError,
  importStatus,
  pendingImport,
  onFileChosen,
  closeImport,
  onImportConfirm,
} = importFlow;

const captureFlow = useCaptureFlow({
  selectedBook,
  refreshLibrary,
  openBook,
  closeContents: () => {
    contentsOpen.value = false;
  },
  showToast,
});
const {
  captureOpen,
  captureBook,
  openCapture,
  onCaptureUpdated,
  onCaptureFinished,
  onAddPagesFromReader,
  onCapturePreview,
} = captureFlow;

function onNotify(payload: { text: string; kind?: "info" | "error" }) {
  showToast(payload.text, payload.kind ?? "info");
}

/* ---------- lifecycle ---------- */

onMounted(async () => {
  window.addEventListener("hashchange", onHashChange);
  window.addEventListener("scroll", onChromeScroll, { passive: true });
  try {
    reloadReading();
    runtime.value = await getRuntimeInfo();
    settings.value = await getSettings();
    await refreshLibrary();
    const parsed = parseHash();
    const wanted = parsed.dest === "read" ? parsed.bookId : undefined;
    const initial = books.value.find((b) => b.id === wanted) ?? books.value[0];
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
  clearToast();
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
          :books="books"
          :active-id="selectedBook?.id ?? null"
          :source-lang="settings?.source_lang ?? 'fr'"
          @select="onSelectFromLibrary"
          @file="onFileChosen"
          @capture="openCapture()"
          @continue-capture="openCapture($event)"
          @remove="removeBook"
        />
      </section>

      <section v-show="dest === 'read'" class="screen">
        <ReaderView
          :ref="setReaderRef"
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
          @translate-page="onStart(false, currentChapterIndex)"
          @translate-book="onStart(false)"
          @translate-paragraph="onTranslateParagraph"
          @confirm-flag="confirmParagraph"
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
      :page-untranslated="pageUntranslated"
      :page-scope-word="pageScopeWord"
      :can-translate-page="!!selectedBook?.chapters[currentChapterIndex]"
      @close="statusOpen = false"
      @pause="onPause"
      @resume="onResume"
      @stop="onStop"
      @translate-page="onStart(false, currentChapterIndex)"
      @translate-book="onStart(false)"
      @retry="onStart(false, job?.chapterIndex ?? null)"
      @open-settings="statusOpen = false; openSetup('translator')"
      @export="exportBook"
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
