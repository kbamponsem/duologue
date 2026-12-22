<script setup lang="ts">
import { ref, watch } from "vue";
import AppSheet from "./AppSheet.vue";
import { formatBytes } from "../types";

const props = defineProps<{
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
  (e: "confirm", startTranslating: boolean, sourceLang: string, targetLang: string): void;
}>();

const pairSource = ref<"fr" | "en">("fr");
const pairTarget = ref<"fr" | "en">("en");

function other(lang: "fr" | "en"): "fr" | "en" {
  return lang === "fr" ? "en" : "fr";
}

watch(
  () => [props.open, props.fileName],
  ([open]) => {
    if (!open) return;
    pairSource.value = props.sourceLang === "en" ? "en" : "fr";
    pairTarget.value = other(pairSource.value);
  },
  { immediate: true },
);

function onSourceChange() {
  if (pairSource.value === pairTarget.value) pairTarget.value = other(pairSource.value);
}

function swapPair() {
  const next = pairSource.value;
  pairSource.value = pairTarget.value;
  pairTarget.value = next;
}
</script>

<template>
  <AppSheet :open="open" title="Add a book" @close="emit('close')">
    <div class="sheet-section">
      <p class="sheet-lead">{{ fileName }}</p>
      <p class="meta-line">{{ formatBytes(sizeBytes) }}</p>
      <div class="pair-row">
        <label class="field">
          <span>Book language</span>
          <select v-model="pairSource" :disabled="busy" @change="onSourceChange">
            <option value="fr">French</option>
            <option value="en">English</option>
          </select>
        </label>
        <button class="btn btn-quiet swap-btn" type="button" aria-label="Swap book language and target language" :disabled="busy" @click="swapPair">
          Swap
        </button>
        <label class="field">
          <span>Translate into</span>
          <select v-model="pairTarget" :disabled="busy">
            <option value="fr">French</option>
            <option value="en">English</option>
          </select>
        </label>
      </div>
      <p class="field-help">
        This language pair is saved with this book only. The book is split into paragraphs and
        saved in your library; you can start translating right away or later.
      </p>
      <p v-if="status" class="field-help" role="status">{{ status }}</p>
    </div>
    <p v-if="error" class="notice is-error" role="alert">{{ error }}</p>
    <div class="sheet-actions">
      <button
        class="btn btn-primary"
        type="button"
        :disabled="busy"
        @click="emit('confirm', true, pairSource, pairTarget)"
      >
        {{ busy ? "Adding…" : "Start translating" }}
      </button>
      <button
        class="btn btn-quiet"
        type="button"
        :disabled="busy"
        @click="emit('confirm', false, pairSource, pairTarget)"
      >
        Save without translating
      </button>
    </div>
  </AppSheet>
</template>
