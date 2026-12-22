import { ref, type Ref } from "vue";
import type ReaderView from "../components/ReaderView.vue";
import {
  loadReadingPrefs,
  saveReadingPrefs,
  type ReadingPrefs,
} from "../reading";
import type { Dest } from "./types";

export interface ReaderOptions {
  dest: Ref<Dest>;
  setupOpen: Ref<boolean>;
  contentsOpen: Ref<boolean>;
  chromeHidden: Ref<boolean>;
}

export function useReader({ dest, setupOpen, contentsOpen, chromeHidden }: ReaderOptions) {
  const reading = ref<ReadingPrefs>(loadReadingPrefs());
  const readerRef = ref<InstanceType<typeof ReaderView> | null>(null);
  let lastScrollY = 0;

  function reloadReading() {
    reading.value = loadReadingPrefs();
  }

  function onReadingUpdate(prefs: ReadingPrefs) {
    reading.value = prefs;
    saveReadingPrefs(prefs);
  }

  function onChapterSelect(index: number) {
    contentsOpen.value = false;
    readerRef.value?.goToChapter(index);
  }

  function toggleChrome() {
    chromeHidden.value = !chromeHidden.value;
  }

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

  return {
    reading,
    readerRef,
    reloadReading,
    onReadingUpdate,
    onChapterSelect,
    toggleChrome,
    onChromeScroll,
  };
}

export type ReaderController = ReturnType<typeof useReader>;
