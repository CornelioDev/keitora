<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The History screen (docs/ui-stack.md, "MVP screens", 6; mockup
  docs/assets/mockups/06-history.png): the totals, pomodoros per day and
  most-attempted targets of the last 7 days, or of the last 30
  (history/HistoryRange.vue).

  The two ranges are toggle buttons in a group, the chosen one pressed
  (`aria-pressed`). Not tabs: a tab panel is named after its tab, so the
  page would have two things called "7 days".
-->
<script setup lang="ts">
import { ref } from "vue";
import { useI18n } from "vue-i18n";

import { Button } from "@/components/ui/button";

import HistoryRange from "./history/HistoryRange.vue";

type Range = "week" | "month";

const RANGES: { value: Range; label: string }[] = [
  { value: "week", label: "history.week" },
  { value: "month", label: "history.month" },
];

const { t } = useI18n();
const range = ref<Range>("week");
</script>

<template>
  <div class="flex flex-col gap-6 @container">
    <header class="flex items-center justify-between gap-4">
      <h1 class="font-heading text-2xl font-semibold">
        {{ t("screens.history") }}
      </h1>
      <div
        role="group"
        :aria-label="t('history.ranges')"
        class="bg-muted flex gap-1 rounded-lg p-1"
      >
        <Button
          v-for="option in RANGES"
          :key="option.value"
          variant="ghost"
          size="sm"
          :aria-pressed="range === option.value"
          class="text-muted-foreground aria-pressed:bg-background aria-pressed:text-foreground hover:bg-background/60 px-3 aria-pressed:shadow-sm"
          @click="range = option.value"
        >
          {{ t(option.label) }}
        </Button>
      </div>
    </header>
    <HistoryRange :range="range" />
  </div>
</template>
