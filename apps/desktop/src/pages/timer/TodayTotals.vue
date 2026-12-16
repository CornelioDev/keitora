<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  Today's totals under the idle Timer (mockup
  docs/assets/mockups/01-timer-idle.png): pomodoros, focus time and blocked
  attempts since local midnight, read like the History page's.
-->
<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";

import {
  useHistoryAttempts,
  useHistorySessions,
} from "@/composables/useHistory";
import { useTimeFormat } from "@/composables/useTimeFormat";

import TotalCards, { type Total } from "../history/TotalCards.vue";

const { t } = useI18n();
const { formatDuration } = useTimeFormat();
const sessions = useHistorySessions("today");
const attempts = useHistoryAttempts("today");

const totals = computed<Total[]>(() => {
  const sessionTotals = sessions.data.value;
  const attemptTotals = attempts.data.value;
  return [
    {
      label: t("timer.today.pomodoros"),
      value: sessionTotals && String(sessionTotals.pomodoros),
      failed: sessions.isError.value,
    },
    {
      label: t("timer.today.focusTime"),
      value: sessionTotals && formatDuration(sessionTotals.focusMs / 60_000),
      failed: sessions.isError.value,
    },
    {
      label: t("timer.today.blockedAttempts"),
      value: attemptTotals && String(attemptTotals.total),
      failed: attempts.isError.value,
    },
  ];
});
</script>

<template>
  <section :aria-label="t('timer.today.title')">
    <TotalCards :totals="totals" />
  </section>
</template>
