<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, watch } from "vue";

/**
 * Modal sheet: bottom sheet on phones, right-hand panel on desktop (CSS).
 * Traps focus while open, closes on Escape or scrim click, and returns focus
 * to the control that opened it.
 */
const props = defineProps<{ open: boolean; title: string }>();
const emit = defineEmits<{ (e: "close"): void }>();

const panel = ref<HTMLElement | null>(null);
let previousFocus: HTMLElement | null = null;

/** Locks background scrolling while at least one sheet is open (nested sheets possible). */
let openSheets = 0;
function setBodyLocked(locked: boolean) {
  openSheets = Math.max(0, openSheets + (locked ? 1 : -1));
  document.body.classList.toggle("sheet-open", openSheets > 0);
}

const FOCUSABLE =
  'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function focusables(): HTMLElement[] {
  if (!panel.value) return [];
  return Array.from(panel.value.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
    (el) => el.offsetParent !== null || el === document.activeElement,
  );
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") {
    event.stopPropagation();
    emit("close");
    return;
  }
  if (event.key !== "Tab") return;
  const items = focusables();
  if (items.length === 0) {
    event.preventDefault();
    panel.value?.focus();
    return;
  }
  const first = items[0];
  const last = items[items.length - 1];
  const active = document.activeElement;
  if (event.shiftKey && (active === first || active === panel.value)) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && active === last) {
    event.preventDefault();
    first.focus();
  }
}

watch(
  () => props.open,
  async (isOpen) => {
    if (isOpen) {
      previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      document.addEventListener("keydown", onKeydown, true);
      setBodyLocked(true);
      await nextTick();
      panel.value?.focus();
    } else {
      document.removeEventListener("keydown", onKeydown, true);
      setBodyLocked(false);
      previousFocus?.focus?.();
      previousFocus = null;
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  document.removeEventListener("keydown", onKeydown, true);
  if (props.open) setBodyLocked(false);
});
</script>

<template>
  <Teleport to="body">
    <div v-if="open" class="sheet-layer">
      <div class="sheet-scrim" @click="emit('close')"></div>
      <aside
        ref="panel"
        class="sheet"
        role="dialog"
        aria-modal="true"
        :aria-label="title"
        tabindex="-1"
      >
        <header class="sheet-head">
          <h2>{{ title }}</h2>
          <button class="icon-btn" type="button" aria-label="Close" @click="emit('close')">
            <svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true">
              <path d="M6 6l12 12M18 6L6 18" />
            </svg>
          </button>
        </header>
        <div class="sheet-body">
          <slot />
        </div>
      </aside>
    </div>
  </Teleport>
</template>
