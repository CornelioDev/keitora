<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The banner of a strict session (docs/ui-stack.md, "Custom components":
  `Card` + lock icon; mockup docs/assets/mockups/03-active-session.png):
  strict mode is on, and the session can't be stopped until it ends, at
  about the estimated end. The end is an estimate (#198): pauses and sleep
  don't count toward the session's time (ADR-0010).

  It only tells; it decides nothing. Whether the session can be stopped is
  the service's lock, which the page reads.

  The tinted background is for the dark theme only: on the light one, the
  muted summary would fall below 4.5:1 on the tint.
-->
<script setup lang="ts">
import { LockIcon } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";

import { Card } from "@/components/ui/card";
import { useTimeFormat } from "@/composables/useTimeFormat";

const props = defineProps<{
  /** The estimated end of the session, or `null` when it isn't known. */
  endsAt: Date | null;
  /** The session's cycles and length (`4 cycles · 2 h 10 min`), if known. */
  summary?: string | null;
}>();

const { t } = useI18n();
const { formatTimeOfDay, shownHour } = useTimeFormat();

const message = computed(() => {
  const end = props.endsAt;
  if (end === null) return t("session.strictUntilUnknown");
  return t(
    "session.strictUntil",
    { time: formatTimeOfDay(end) },
    shownHour(end),
  );
});
</script>

<template>
  <Card
    class="ring-strict/50 dark:bg-strict/10 flex-row items-center gap-3 px-4"
  >
    <LockIcon class="text-strict size-5 shrink-0" aria-hidden="true" />
    <p class="min-w-0 flex-1 text-base">
      <span class="text-strict-text font-semibold">
        {{ t("session.strictTitle") }}
      </span>
      {{ message }}
    </p>
    <p v-if="summary" class="text-muted-foreground shrink-0">
      {{ summary }}
    </p>
  </Card>
</template>
