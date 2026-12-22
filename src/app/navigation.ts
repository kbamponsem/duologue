import { ref, type Ref } from "vue";
import type { SetupSection } from "../components/SetupSheet.vue";
import type { Book, BookSummary } from "../types";
import { SETUP_SECTIONS, type Dest, type ShowToast } from "./types";

export interface NavigationOptions {
  library: Ref<BookSummary[]>;
  selectedBook: Ref<Book | null>;
  selectBook: (bookId: string, recordOpened?: boolean) => Promise<void>;
  refreshLibrary: () => Promise<void>;
  chromeHidden: Ref<boolean>;
  showToast: ShowToast;
  onLeaveScreen?: () => void;
}

function setHash(hash: string) {
  try {
    history.replaceState(null, "", hash);
  } catch (err) {
    console.warn("Could not update the URL hash", err);
  }
}

export function useNavigation({
  library,
  selectedBook,
  selectBook,
  refreshLibrary,
  chromeHidden,
  showToast,
  onLeaveScreen,
}: NavigationOptions) {
  const dest = ref<Dest>("library");
  const setupOpen = ref(false);
  const setupSection = ref<SetupSection>("languages");
  const readingSettingsOpen = ref(false);
  const contentsOpen = ref(false);
  const statusOpen = ref(false);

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

  function goDest(next: Dest) {
    if (next === "read" && !selectedBook.value) {
      showToast("Open a book from the library first.");
      return;
    }
    setupOpen.value = false;
    statusOpen.value = false;
    contentsOpen.value = false;
    readingSettingsOpen.value = false;
    onLeaveScreen?.();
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

  async function openBook(bookId: string, recordOpened = true) {
    await selectBook(bookId, recordOpened);
    dest.value = "read";
    chromeHidden.value = false;
    setHash(`#read/${bookId}`);
    window.scrollTo(0, 0);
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
    await openBook(bookId);
  }

  return {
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
    applyHash,
    onHashChange,
    parseHash,
    onSelectFromLibrary,
  };
}

export type NavigationController = ReturnType<typeof useNavigation>;
