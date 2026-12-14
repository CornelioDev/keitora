<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The timer's ring (docs/ui-stack.md, "Custom components"): a circle whose
  stroke shows the time left in the phase, drawn with SVG
  `stroke-dasharray`, around the time as `mm:ss` and the phase's name.

  The time and the phase are HTML text over the drawing, so a screen reader
  reads them; the SVG is decoration and hidden from it. The time uses Geist
  Mono with tabular figures, so its width does not jump as it counts down.

  At rest (`idle`), no time has passed: the whole ring is drawn, dimmed, as
  in the MVP mockup (docs/assets/mockups/01-timer-idle.png). The component
  has a single root element, so a page can size or place it with a class.
-->
<script setup lang="ts">
import { computed } from "vue";

import { formatClock } from "@/lib/time";

const props = withDefaults(
  defineProps<{
    /** Time left in the phase, in milliseconds. Shown as `mm:ss`. */
    remainingMs: number;
    /** The phase's whole length, in milliseconds: the full circle. */
    totalMs: number;
    /** The phase's name, already translated. */
    phaseLabel: string;
    /** The phase, which picks the color: focus or a break. */
    phase?: "focus" | "short_break" | "long_break";
    /** Whether the session has not started: the ring is drawn dimmed. */
    idle?: boolean;
  }>(),
  { phase: "focus", idle: false },
);

/** The circle's radius, in the units of the SVG's 100 × 100 view box. */
const RADIUS = 46;
const CIRCUMFERENCE = 2 * Math.PI * RADIUS;

/** The share of the phase still to go, from 0 to 1. */
const fraction = computed(() => {
  if (props.idle) return 1;
  if (!(props.totalMs > 0)) return 0;
  return Math.min(Math.max(props.remainingMs / props.totalMs, 0), 1);
});

/** How much of the stroke is left out, so the arc shows `fraction`. */
const dashOffset = computed(() => CIRCUMFERENCE * (1 - fraction.value));

const clock = computed(() => formatClock(props.remainingMs));

const isBreak = computed(() => props.phase !== "focus");
</script>

<template>
  <div class="relative grid size-60 place-items-center">
    <svg
      viewBox="0 0 100 100"
      class="absolute inset-0 size-full -rotate-90"
      aria-hidden="true"
    >
      <circle
        cx="50"
        cy="50"
        :r="RADIUS"
        fill="none"
        stroke-width="3"
        class="stroke-muted"
      />
      <circle
        cx="50"
        cy="50"
        :r="RADIUS"
        fill="none"
        stroke-width="3"
        stroke-linecap="round"
        :stroke-dasharray="CIRCUMFERENCE"
        :stroke-dashoffset="dashOffset"
        class="transition-[stroke-dashoffset] duration-1000 ease-linear"
        :class="[
          isBreak ? 'stroke-break' : 'stroke-primary',
          idle && 'opacity-40',
        ]"
      />
    </svg>
    <div class="relative flex flex-col items-center gap-1">
      <span class="font-mono text-5xl font-medium tracking-tight tabular-nums">
        {{ clock }}
      </span>
      <!-- The phase's text color, not its fill, which is too light as text
           on the light background (src/styles/tokens.css, "Text
           contrast"). The width keeps the label inside the circle: a
           short one ("Enfoque · ciclo 2 de 4") stays on one line, and a
           longer one ("Descanso corto · ciclo 1 de 2") wraps to two
           lines of even length. -->
      <span
        class="max-w-42 text-center text-base leading-snug font-medium text-balance"
        :class="isBreak ? 'text-break-text' : 'text-primary-text'"
      >
        {{ phaseLabel }}
      </span>
    </div>
  </div>
</template>
