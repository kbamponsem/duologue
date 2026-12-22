<script setup lang="ts">
import AppSheet from "./AppSheet.vue";
import { FONT_SCALES, READER_THEMES, SPACINGS, type ReadingPrefs } from "../reading";

const props = defineProps<{ open: boolean; prefs: ReadingPrefs }>();
const emit = defineEmits<{ (e: "close"): void; (e: "update", prefs: ReadingPrefs): void }>();

function patch(change: Partial<ReadingPrefs>) {
  emit("update", { ...props.prefs, ...change });
}

function stepFont(delta: number) {
  const next = Math.min(FONT_SCALES.length - 1, Math.max(0, props.prefs.fontSize + delta));
  if (next !== props.prefs.fontSize) patch({ fontSize: next });
}

function onFontSlider(event: Event) {
  const raw = Number((event.target as HTMLInputElement).value);
  if (!Number.isFinite(raw)) return;
  const next = Math.min(FONT_SCALES.length - 1, Math.max(0, Math.round(raw)));
  if (next !== props.prefs.fontSize) patch({ fontSize: next });
}

function toggleJustify() {
  patch({ justify: !props.prefs.justify });
}

function swatchStyle(theme: (typeof READER_THEMES)[number]) {
  return { background: theme.paper, color: theme.ink, borderColor: theme.ink + "40" };
}
</script>

<template>
  <AppSheet :open="open" title="Reading settings" @close="emit('close')">
    <div class="sheet-section">
      <h3 class="section-title">Text size</h3>
      <div class="stepper">
        <button
          class="stepper-btn stepper-small"
          type="button"
          aria-label="Smaller text"
          :disabled="prefs.fontSize <= 0"
          @click="stepFont(-1)"
        >
          A
        </button>
        <input
          class="reader-setting-range"
          type="range"
          min="0"
          :max="FONT_SCALES.length - 1"
          step="1"
          :value="prefs.fontSize"
          aria-label="Text size"
          @input="onFontSlider"
        />
        <button
          class="stepper-btn stepper-large"
          type="button"
          aria-label="Larger text"
          :disabled="prefs.fontSize >= FONT_SCALES.length - 1"
          @click="stepFont(1)"
        >
          A
        </button>
      </div>
    </div>

    <div class="sheet-section">
      <h3 class="section-title">Line spacing</h3>
      <div class="seg" role="group" aria-label="Line spacing">
        <button
          v-for="option in SPACINGS"
          :key="option.id"
          type="button"
          :aria-pressed="prefs.spacing === option.id"
          @click="patch({ spacing: option.id })"
        >
          {{ option.label }}
        </button>
      </div>
    </div>

    <div class="sheet-section">
      <h3 class="section-title">Typeface</h3>
      <div class="seg" role="group" aria-label="Typeface">
        <button type="button" :aria-pressed="prefs.typeface === 'serif'" @click="patch({ typeface: 'serif' })">
          Newsreader
        </button>
        <button type="button" :aria-pressed="prefs.typeface === 'sans'" @click="patch({ typeface: 'sans' })">
          Hanken Grotesk
        </button>
      </div>
    </div>

    <div class="sheet-section">
      <h3 class="section-title">Theme</h3>
      <div class="theme-grid" role="group" aria-label="Reader theme">
        <button
          v-for="theme in READER_THEMES"
          :key="theme.id"
          class="theme-option"
          type="button"
          :aria-pressed="prefs.theme === theme.id"
          @click="patch({ theme: theme.id })"
        >
          <span class="theme-swatch" :style="swatchStyle(theme)">
            <span class="theme-aa">Aa</span>
            <span class="theme-sample" :style="{ color: theme.translation }">Aa</span>
          </span>
          <span class="theme-name">{{ theme.label }}</span>
        </button>
      </div>
    </div>

    <div class="sheet-section">
      <label class="switch-row">
        <span>Justify text</span>
        <button
          class="switch"
          type="button"
          role="switch"
          :aria-checked="prefs.justify"
          aria-label="Justify text"
          @click="toggleJustify"
        >
          <span class="switch-knob"></span>
        </button>
      </label>
    </div>
  </AppSheet>
</template>
