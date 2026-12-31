<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  "Would end at …" under Start on the idle Timer (TimerPage.vue): when a
  session with the chosen preset would end if started now, and how long it
  is. It reads the wall clock, for that estimate only.

  It is a component of its own so that the passing of time redraws this line
  and not the whole page.
-->
<script setup lang="ts">
import { useIntervalFn, useNow } from "@vueuse/core";
import { computed } from "vue";
import { useI18n } from "vue-i18n";

import { useTimeFormat } from "@/composables/useTimeFormat";
import { estimatedEnd, sessionMinutes } from "@/lib/presets";
import type { PomodoroPreset } from "@/services/types";

const props = defineProps<{
  /** The preset the session would use. */
  preset: PomodoroPreset;
}>();

const { t } = useI18n();
const { formatDuration, formatTimeOfDay, shownHour } = useTimeFormat();

// Read once a second (rather than on every animation frame, useNow's
// default): fine enough for a time shown to the minute.
const now = useNow({ scheduler: (tick) => useIntervalFn(tick, 1000) });
// Kept as the shown minute, so that the line is formatted again only when it
// changes.
const endsAtMinute = computed(() =>
  Math.floor(estimatedEnd(now.value, props.preset).getTime() / 60_000),
);

const text = computed(() => {
  const endsAt = new Date(endsAtMinute.value * 60_000);
  return t(
    "timer.estimatedEnd",
    {
      time: formatTimeOfDay(endsAt),
      duration: formatDuration(sessionMinutes(props.preset)),
    },
    // The hour is the plural count, for Spanish "a la 1:05" but "a las 14:10".
    shownHour(endsAt),
  );
});
</script>

<template>
  <p class="text-muted-foreground text-center text-sm">{{ text }}</p>
</template>
