<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  What a running session blocks (mockup docs/assets/mockups/03-active-session.png,
  right column), part of the Timer page:

  - "Blocking now": the targets of the session's blocklist (`get_blocklist`),
    the first few, then how many more;
  - "This session": what was blocked since the session started
    (`get_block_events`, from `started_at_unix_ms` on), newest first, with
    new attempts added as the service reports them (`target_blocked`).

  Targets and attempts come from the service but were typed by people or
  read from programs, so they are shown only as text (`{{ }}`), never as
  markup.
-->
<script setup lang="ts">
import { AppWindowIcon, GlobeIcon } from "@lucide/vue";
import { computed, toRef, useId } from "vue";
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import { Card, CardContent } from "@/components/ui/card";
import { Separator } from "@/components/ui/separator";
import {
  useSessionAttempts,
  useSessionBlocklist,
} from "@/composables/useSessionBlocks";
import { useTimeFormat } from "@/composables/useTimeFormat";
import type { Target } from "@/services/types";

const props = defineProps<{
  /** The session's blocklist, or `null` if the service didn't say. */
  blocklistId: string | null;
  /** When the session started (ms since the Unix epoch), if known. */
  startedAt: number | null;
}>();

/** How many targets are listed before "+K more". */
const SHOWN_TARGETS = 8;
/** How many attempts are listed; the count still covers them all. */
const SHOWN_ATTEMPTS = 50;

const { t } = useI18n();
const { formatTimeOfDay } = useTimeFormat();
const blocklist = useSessionBlocklist(toRef(props, "blocklistId"));
const attempts = useSessionAttempts(toRef(props, "startedAt"));

const ids = { blocking: useId(), attempts: useId() };

/** A target as people know it: a site's pattern or an app's name. */
function labelOf(target: Target): string {
  return (target.kind === "app" ? target.name : target.pattern) ?? "";
}

const targets = computed(() =>
  (blocklist.data.value?.targets ?? [])
    .map((target) => ({
      isSite: target.kind === "site",
      label: labelOf(target),
    }))
    .filter((target) => target.label !== ""),
);
const shownTargets = computed(() => targets.value.slice(0, SHOWN_TARGETS));
const moreTargets = computed(() =>
  Math.max(targets.value.length - SHOWN_TARGETS, 0),
);

const attemptList = computed(() => attempts.data.value ?? []);
const shownAttempts = computed(() =>
  attemptList.value.slice(0, SHOWN_ATTEMPTS),
);

/** The color of the blocklist's swatch, if it is a `#rrggbb` color. */
function swatchStyle(color: string): Record<string, string> {
  return /^#[0-9a-f]{6}$/i.test(color) ? { backgroundColor: color } : {};
}
</script>

<template>
  <Card>
    <CardContent class="flex flex-col gap-5">
      <section
        v-if="blocklistId !== null"
        :aria-labelledby="ids.blocking"
        class="flex flex-col gap-3"
      >
        <div class="flex items-center justify-between gap-3">
          <h2 :id="ids.blocking" class="font-heading text-base font-semibold">
            {{ t("session.blockingNow") }}
          </h2>
          <span
            v-if="blocklist.data.value"
            class="text-muted-foreground flex min-w-0 items-center gap-2"
          >
            <span
              class="bg-muted size-3 shrink-0 rounded-sm"
              :style="swatchStyle(blocklist.data.value.color)"
              aria-hidden="true"
            />
            <span class="truncate">{{ blocklist.data.value.name }}</span>
          </span>
        </div>
        <p
          v-if="blocklist.isPending.value"
          class="text-muted-foreground text-sm"
        >
          {{ t("session.loadingTargets") }}
        </p>
        <p
          v-else-if="blocklist.isError.value"
          class="text-muted-foreground text-sm"
        >
          {{ t("session.targetsUnavailable") }}
        </p>
        <p
          v-else-if="targets.length === 0"
          class="text-muted-foreground text-sm"
        >
          {{ t("session.noTargets") }}
        </p>
        <ul v-else class="flex flex-wrap items-center gap-2">
          <li
            v-for="(target, index) in shownTargets"
            :key="index"
            class="max-w-full"
          >
            <Badge
              variant="outline"
              class="h-7 max-w-full px-2.5 text-sm"
              :class="target.isSite && 'font-mono'"
            >
              <span class="truncate">{{ target.label }}</span>
            </Badge>
          </li>
          <li v-if="moreTargets > 0" class="text-muted-foreground text-sm">
            {{ t("session.moreTargets", { n: moreTargets }) }}
          </li>
        </ul>
      </section>

      <Separator v-if="blocklistId !== null && startedAt !== null" />

      <section
        v-if="startedAt !== null"
        :aria-labelledby="ids.attempts"
        class="flex flex-col gap-3"
      >
        <!-- The count moves under the heading when both don't fit. -->
        <div
          class="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1"
        >
          <h2 :id="ids.attempts" class="font-heading text-base font-semibold">
            {{ t("session.thisSession") }}
          </h2>
          <span
            v-if="attempts.isSuccess.value"
            class="text-muted-foreground text-sm"
          >
            {{ t("session.attempts", attemptList.length) }}
          </span>
        </div>
        <p
          v-if="attempts.isError.value && attemptList.length === 0"
          class="text-muted-foreground text-sm"
        >
          {{ t("session.attemptsUnavailable") }}
        </p>
        <p
          v-else-if="attempts.isSuccess.value && attemptList.length === 0"
          class="text-muted-foreground text-sm"
        >
          {{ t("session.noAttempts") }}
        </p>
        <ul v-else class="flex flex-col gap-4">
          <li
            v-for="(attempt, index) in shownAttempts"
            :key="`${attempt.at_unix_ms}-${index}`"
            class="flex items-center gap-3"
          >
            <GlobeIcon
              v-if="attempt.kind === 'site'"
              class="text-muted-foreground size-5 shrink-0"
              aria-hidden="true"
            />
            <AppWindowIcon
              v-else
              class="text-muted-foreground size-5 shrink-0"
              aria-hidden="true"
            />
            <div class="flex min-w-0 flex-1 flex-col">
              <span class="truncate font-medium">{{ attempt.target }}</span>
              <span class="text-muted-foreground text-sm">
                {{
                  attempt.kind === "site"
                    ? t("session.siteBlocked")
                    : t("session.appClosed")
                }}
              </span>
            </div>
            <span class="text-muted-foreground shrink-0 font-mono tabular-nums">
              {{ formatTimeOfDay(new Date(attempt.at_unix_ms)) }}
            </span>
          </li>
        </ul>
      </section>
    </CardContent>
  </Card>
</template>
