<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The History page's content for one range of days (mockup
  docs/assets/mockups/06-history.png): the totals, the pomodoros per day
  and the targets blocked most often.

  Targets come from the service but were typed by people or read from
  programs, so they are shown only as text (`{{ }}`), never as markup.
-->
<script setup lang="ts">
import { computed, useId } from "vue";
import { useI18n } from "vue-i18n";

import { Card, CardContent } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import {
  useHistoryAttempts,
  useHistorySessions,
} from "@/composables/useHistory";
import { useTimeFormat } from "@/composables/useTimeFormat";
import type { DaysRange } from "@/lib/history";

import PomodorosChart from "./PomodorosChart.vue";
import TotalCards, { type Total } from "./TotalCards.vue";

const props = defineProps<{
  /** The days shown: the last 7 or the last 30. */
  range: Exclude<DaysRange, "today">;
}>();

const { t } = useI18n();
const { formatDuration } = useTimeFormat();
const sessions = useHistorySessions(() => props.range);
const attempts = useHistoryAttempts(() => props.range);

const ids = { perDay: useId(), mostAttempted: useId() };

const totals = computed<Total[]>(() => {
  const sessionTotals = sessions.data.value;
  const attemptTotals = attempts.data.value;
  return [
    {
      label: t("history.pomodoros"),
      value: sessionTotals && String(sessionTotals.pomodoros),
      failed: sessions.isError.value,
    },
    {
      label: t("history.focusTime"),
      value: sessionTotals && formatDuration(sessionTotals.focusMs / 60_000),
      failed: sessions.isError.value,
    },
    {
      label: t("history.blockedAttempts"),
      value: attemptTotals && String(attemptTotals.total),
      failed: attempts.isError.value,
    },
  ];
});

const top = computed(() => attempts.data.value?.top ?? []);
/** The highest count, the full length of the bars. */
const topCount = computed(() => top.value[0]?.count ?? 1);

/** How long a target's bar is, as a share of the highest count. */
function barWidth(count: number): string {
  return `${Math.round((count / Math.max(topCount.value, 1)) * 100)}%`;
}
</script>

<template>
  <div class="flex flex-col gap-4">
    <TotalCards :totals="totals" />

    <div class="grid gap-4 @xl:grid-cols-[minmax(0,1fr)_15rem]">
      <Card class="min-w-0">
        <CardContent class="flex flex-col gap-4 px-5">
          <h2 :id="ids.perDay" class="font-heading text-base font-semibold">
            {{ t("history.perDay") }}
          </h2>
          <div v-if="sessions.isPending.value" aria-busy="true">
            <Skeleton class="h-56 w-full" />
            <span class="sr-only">{{ t("history.loading") }}</span>
          </div>
          <p
            v-else-if="sessions.isError.value"
            class="text-muted-foreground text-sm"
          >
            {{ t("history.sessionsUnavailable") }}
          </p>
          <p
            v-else-if="(sessions.data.value?.pomodoros ?? 0) === 0"
            class="text-muted-foreground text-sm"
          >
            {{ t("history.noPomodoros") }}
          </p>
          <PomodorosChart
            v-else-if="sessions.data.value"
            :days="sessions.data.value.days"
            :counts="sessions.data.value.perDay"
            :labelled-by="ids.perDay"
          />
        </CardContent>
      </Card>

      <Card class="min-w-0">
        <CardContent class="flex flex-col gap-4 px-5">
          <h2
            :id="ids.mostAttempted"
            class="font-heading text-base font-semibold"
          >
            {{ t("history.mostAttempted") }}
          </h2>
          <div
            v-if="attempts.isPending.value"
            aria-busy="true"
            class="flex flex-col gap-4"
          >
            <Skeleton v-for="line in 3" :key="line" class="h-8 w-full" />
            <span class="sr-only">{{ t("history.loading") }}</span>
          </div>
          <p
            v-else-if="attempts.isError.value"
            class="text-muted-foreground text-sm"
          >
            {{ t("history.attemptsUnavailable") }}
          </p>
          <p v-else-if="top.length === 0" class="text-muted-foreground text-sm">
            {{ t("history.noAttempts") }}
          </p>
          <ol
            v-else
            :aria-labelledby="ids.mostAttempted"
            class="flex flex-col gap-4"
          >
            <li
              v-for="attempt in top"
              :key="`${attempt.kind}:${attempt.target}`"
              class="flex flex-col gap-1.5"
            >
              <div class="flex items-baseline justify-between gap-3">
                <span
                  class="truncate"
                  :class="attempt.kind === 'site' && 'font-mono'"
                  :title="attempt.target"
                >
                  {{ attempt.target }}
                </span>
                <span class="text-muted-foreground shrink-0 tabular-nums">
                  {{ attempt.count }}
                </span>
              </div>
              <div class="bg-muted h-1.5 rounded-full" aria-hidden="true">
                <div
                  class="bg-strict h-full rounded-full"
                  :style="{ width: barWidth(attempt.count) }"
                />
              </div>
            </li>
          </ol>
        </CardContent>
      </Card>
    </div>
  </div>
</template>
