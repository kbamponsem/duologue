<script setup lang="ts">
import { computed } from "vue";

const props = defineProps<{ value: number; size?: number; label?: string }>();

const RADIUS = 6;
const CIRCUMFERENCE = 2 * Math.PI * RADIUS;

const clamped = computed(() => Math.max(0, Math.min(1, Number.isFinite(props.value) ? props.value : 0)));
const dash = computed(() => `${(clamped.value * CIRCUMFERENCE).toFixed(2)} ${CIRCUMFERENCE.toFixed(2)}`);
</script>

<template>
  <svg
    class="ring"
    :width="size ?? 16"
    :height="size ?? 16"
    viewBox="0 0 16 16"
    fill="none"
    role="img"
    :aria-label="label ?? `${Math.round(clamped * 100)} percent translated`"
  >
    <circle cx="8" cy="8" :r="RADIUS" stroke="currentColor" stroke-opacity="0.22" stroke-width="2" />
    <circle
      cx="8"
      cy="8"
      :r="RADIUS"
      stroke="currentColor"
      stroke-width="2"
      stroke-linecap="round"
      :stroke-dasharray="dash"
      transform="rotate(-90 8 8)"
    />
  </svg>
</template>
