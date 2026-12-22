<script setup lang="ts">
import AppSheet from "./AppSheet.vue";
import { langName } from "../types";
import { formatBytes } from "../types";

defineProps<{
  open: boolean;
  fileName: string;
  sizeBytes: number;
  sourceLang: string;
  busy: boolean;
  status?: string;
  error: string;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "confirm", startTranslating: boolean): void;
}>();
</script>

<template>
  <AppSheet :open="open" title="Add a book" @close="emit('close')">
    <div class="sheet-section">
      <p class="sheet-lead">{{ fileName }}</p>
      <p class="meta-line">{{ formatBytes(sizeBytes) }}, detected language: {{ langName(sourceLang) }}</p>
      <p class="field-help">
        The book is split into paragraphs and saved in your library. You can start translating
        right away or keep it as it is and translate later.
      </p>
      <p v-if="status" class="field-help" role="status">{{ status }}</p>
    </div>
    <p v-if="error" class="notice is-error" role="alert">{{ error }}</p>
    <div class="sheet-actions">
      <button class="btn btn-primary" type="button" :disabled="busy" @click="emit('confirm', true)">
        {{ busy ? "Adding…" : "Start translating" }}
      </button>
      <button class="btn btn-quiet" type="button" :disabled="busy" @click="emit('confirm', false)">
        Save without translating
      </button>
    </div>
  </AppSheet>
</template>
