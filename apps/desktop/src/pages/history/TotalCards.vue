<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  A row of totals, one card each, label above value (mockups
  docs/assets/mockups/06-history.png and, for today's totals,
  01-timer-idle.png). Used by the History page and the idle Timer page.

  Labels and values wrap rather than being cut, and get smaller in a
  narrow window, so a value is always read whole. A total still loading shows a placeholder, and one that couldn't be read
  says so, so that neither reads as a misleading 0.
-->
<script setup lang="ts">
import { useI18n } from "vue-i18n";

import { Card, CardContent } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";

/** One total. */
export interface Total {
  /** What it counts, already translated. */
  label: string;
  /** Its value, already formatted; `undefined` while it loads. */
  value: string | undefined;
  /** Whether it couldn't be read. */
  failed: boolean;
}

defineProps<{
  /** The totals, in the order shown. */
  totals: Total[];
}>();

const { t } = useI18n();
</script>

<template>
  <div class="grid grid-cols-3 gap-4">
    <Card
      v-for="total in totals"
      :key="total.label"
      class="min-w-0 gap-1 py-4"
      :aria-busy="
        total.value === undefined && !total.failed ? 'true' : undefined
      "
    >
      <CardContent class="flex flex-col gap-1 px-4 @xl:px-5">
        <p class="text-muted-foreground text-sm break-words">
          {{ total.label }}
        </p>
        <p
          v-if="total.failed"
          class="text-muted-foreground font-heading text-xl font-semibold @xl:text-2xl"
        >
          <span aria-hidden="true">—</span>
          <span class="sr-only">{{ t("history.unavailable") }}</span>
        </p>
        <div
          v-else-if="total.value === undefined"
          class="flex h-8 items-center"
        >
          <Skeleton class="h-6 w-16" />
          <span class="sr-only">{{ t("history.loading") }}</span>
        </div>
        <p
          v-else
          class="font-heading text-xl font-semibold break-words tabular-nums @xl:text-2xl"
        >
          {{ total.value }}
        </p>
      </CardContent>
    </Card>
  </div>
</template>
