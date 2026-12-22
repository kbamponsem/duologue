<script setup lang="ts">
/**
 * Duologue mark — "two pages, one translated": an open book of two mirrored
 * pages, the right-hand page (the translation) one stem lower and in the
 * translation ink. Coordinates are the 56-unit brand grid (see brand/README.md).
 */
withDefaults(defineProps<{ size?: number }>(), { size: 22 });
</script>

<template>
  <svg
    class="brand-mark-glyph"
    :width="size"
    :height="size"
    viewBox="0 0 56 56"
    fill="none"
    aria-hidden="true"
    focusable="false"
  >
    <path d="M27 13.5C21 9 14.5 7.8 7.5 8.6V37.5C14.5 36.7 21 37.7 27 42.5Z" fill="currentColor" />
    <path d="M29 19.5C35 15 41.5 13.8 48.5 14.6V43.5C41.5 42.7 35 43.7 29 48.5Z" fill="var(--brand-leaf)" />
  </svg>
</template>
