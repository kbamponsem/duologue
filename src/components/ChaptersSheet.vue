<script setup lang="ts">
import AppSheet from "./AppSheet.vue";
import type { ChapterEntry } from "../types";

defineProps<{ open: boolean; chapters: ChapterEntry[]; currentIndex: number; canAddPages?: boolean }>();
const emit = defineEmits<{
  (e: "close"): void;
  (e: "select", index: number): void;
  (e: "add-pages"): void;
}>();

const STATE_WORD: Record<ChapterEntry["state"], string> = {
  full: "Complete",
  half: "Partly translated",
  empty: "Not started",
};
</script>

<template>
  <AppSheet :open="open" title="Contents" @close="emit('close')">
    <ol class="chapter-list">
      <li v-for="chapter in chapters" :key="chapter.index">
        <button
          class="chapter-row"
          :class="{ 'is-current': chapter.index === currentIndex }"
          type="button"
          :aria-current="chapter.index === currentIndex ? 'true' : undefined"
          @click="emit('select', chapter.index)"
        >
          <span class="dot" :class="`is-${chapter.state}`" aria-hidden="true"></span>
          <span class="chapter-row-title">{{ chapter.title }}</span>
          <span class="sr-only">{{ STATE_WORD[chapter.state] }}</span>
        </button>
      </li>
    </ol>
    <div v-if="canAddPages" class="sheet-actions">
      <button class="btn" type="button" @click="emit('add-pages')">Add pages</button>
    </div>
  </AppSheet>
</template>
