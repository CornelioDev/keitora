<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The Timer page while a session runs (docs/ui-stack.md, "MVP screens", 3;
  mockup docs/assets/mockups/03-active-session.png): the time left in the
  phase, the phase and cycle, what comes next, the session's controls and,
  beside them, what it blocks (SessionBlocks.vue). A strict session adds
  the StrictLockBanner.

  Time. The service owns the clock: between its readings the page counts
  the phase down once a second (useCountdown), and every `state_changed`
  replaces the count with the service's value. Events can be lost while
  the client reconnects, so the page also reads the state and the blocked
  attempts again every 15 seconds, and when its count reaches 00:00.

  Controls. Whether a control can be used depends only on the session's
  lock, as the service reports it, never on the strict switch of the idle
  view. A strict session (`until_timer_ends`) shows Pause, Stop and Skip
  disabled, pointing at visible text that says why; a `random_text` lock
  disables only Stop, whose typed-text flow doesn't exist yet. These are a
  courtesy: the service refuses the requests anyway. A disabled control
  stays focusable (`aria-disabled` instead of `disabled`), so a keyboard
  user reaches it and hears why. Each press sends one request; nothing is
  sent while one is pending.

  Missing session fields (no preset, start or session time, or a session
  time shorter than the phase's) only hide what needs them: the total of
  cycles, the next phase and the estimated end. They never unlock anything.
-->
<script setup lang="ts">
import {
  LockIcon,
  PauseIcon,
  PlayIcon,
  SkipForwardIcon,
  SquareIcon,
} from "@lucide/vue";
import { useQueryClient } from "@tanstack/vue-query";
import { useIntervalFn } from "@vueuse/core";
import { computed, toRef, useId } from "vue";
import { useI18n } from "vue-i18n";

import StrictLockBanner from "@/components/StrictLockBanner.vue";
import TimerRing from "@/components/TimerRing.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { queryKeys } from "@/composables/queryKeys";
import { useCountdown } from "@/composables/useCountdown";
import { useSessionControls } from "@/composables/useSessionControls";
import { useTimeFormat } from "@/composables/useTimeFormat";
import { sessionMinutes } from "@/lib/presets";
import {
  isStrictSession,
  nextPhase,
  phaseMinutes,
  type RunningPhase,
} from "@/lib/session";
import type { SessionState } from "@/services/types";

import SessionBlocks from "./SessionBlocks.vue";

const props = defineProps<{
  /** The session's state, as the service last reported it. */
  state: SessionState;
  /** When that state was read (ms since the Unix epoch). */
  updatedAt: number;
}>();

/** How often the session is read again while it runs. */
const REFRESH_MS = 15_000;
/** The most cycle marks drawn (the service accepts up to 8 cycles). */
const MAX_CYCLE_MARKS = 12;

const { t } = useI18n();
const queryClient = useQueryClient();
const { formatDuration, formatTimeOfDay, shownHour } = useTimeFormat();
const { run, pending, error } = useSessionControls();

/** Reads the session, its blocklist and its blocked attempts again. */
function refresh(): void {
  for (const queryKey of [
    queryKeys.engineState,
    ["blocklist"],
    ["block-events"],
  ]) {
    void queryClient.invalidateQueries({ queryKey });
  }
}

useIntervalFn(refresh, REFRESH_MS);
const { remainingMs, endsAt } = useCountdown(
  toRef(props, "state"),
  toRef(props, "updatedAt"),
  refresh,
);

const ids = { lockedHint: useId(), stopHint: useId() };

const phase = computed<RunningPhase>(() =>
  props.state.phase === "idle" ? "focus" : props.state.phase,
);
const isBreak = computed(() => phase.value !== "focus");

const PHASE_NAMES: Record<RunningPhase, string> = {
  focus: "phases.focus",
  short_break: "phases.shortBreak",
  long_break: "phases.longBreak",
};

function phaseName(value: RunningPhase): string {
  return t(PHASE_NAMES[value]);
}

// `?? null` here and below: an older service may leave these fields out.
const preset = computed(() => props.state.preset ?? null);

// `session.phaseAndCycle` has a no-break space before its "·", so a label
// too long for the ring wraps after the dot, not before it.
const ringLabel = computed(() => {
  const total = preset.value?.cycles;
  const cycle =
    total === undefined
      ? t("session.cycle", { current: props.state.cycle })
      : t("session.cycleOf", { current: props.state.cycle, total });
  return t("session.phaseAndCycle", { phase: phaseName(phase.value), cycle });
});

/** The phase's whole length: the ring's full circle. */
const totalMs = computed(() =>
  preset.value === null
    ? props.state.remaining_ms
    : phaseMinutes(phase.value, preset.value) * 60_000,
);

/** One mark per cycle: done, current or still to come. */
const cycleMarks = computed(() => {
  const cycles = Math.min(preset.value?.cycles ?? 0, MAX_CYCLE_MARKS);
  return Array.from({ length: cycles }, (_, index) => {
    const number = index + 1;
    if (number < props.state.cycle) return "bg-break";
    if (number > props.state.cycle) return "bg-muted";
    return isBreak.value ? "bg-break" : "bg-primary";
  });
});

const nextText = computed<string | null>(() => {
  const next = nextPhase(props.state);
  if (next !== null) {
    return t("session.next", {
      phase: phaseName(next.phase),
      duration: formatDuration(next.minutes),
    });
  }
  return preset.value !== null && phase.value === "long_break"
    ? t("session.lastPhase")
    : null;
});

// The lock decides the controls. A running session always has one; if the
// service ever sent none, the page errs on the strict side.
const lockKind = computed(() => props.state.lock?.kind ?? "until_timer_ends");
const strict = computed(() => isStrictSession(props.state));
const stopNotYet = computed(() => lockKind.value === "random_text");

const pauseLocked = computed(() => strict.value);
const stopLocked = computed(() => strict.value || stopNotYet.value);
const skipLocked = computed(() => strict.value);
const busy = computed(() => pending.value !== null);

const bannerSummary = computed<string | null>(() => {
  const value = preset.value;
  if (value === null) return null;
  return t("session.summary", {
    cycles: t("presets.cycles", value.cycles),
    duration: formatDuration(sessionMinutes(value)),
  });
});

const lockedHint = computed(() => {
  const end = endsAt.value;
  if (end === null) return t("session.availableAtEnd");
  return t(
    "session.availableAt",
    { time: formatTimeOfDay(end) },
    shownHour(end),
  );
});

/** `aria-disabled` for a control: set only when it can't be used. */
function disabledAttr(locked: boolean): "true" | undefined {
  return locked || busy.value ? "true" : undefined;
}

const errorText = computed<string | null>(() => {
  switch (error.value) {
    case null:
      return null;
    case "service_unavailable":
      return t("session.errors.serviceUnavailable");
    case "strict_session_locked":
      return t("session.errors.locked");
    default:
      return t("session.errors.other");
  }
});

function onPause(): void {
  if (!pauseLocked.value) void run("pause");
}

function onResume(): void {
  void run("resume");
}

function onStop(): void {
  if (!stopLocked.value) void run("stop");
}

function onSkip(): void {
  if (!skipLocked.value) void run("skip");
}
</script>

<template>
  <div class="flex flex-col gap-6">
    <StrictLockBanner
      v-if="strict"
      :ends-at="endsAt"
      :summary="bannerSummary"
    />

    <!-- Two columns from 36rem of page width: the default window (960 px)
         keeps them even when the strict banner adds a scrollbar, and the
         narrowest one (780 px) stacks them. -->
    <div class="grid items-start gap-6 @xl:grid-cols-[1fr_minmax(0,20rem)]">
      <section class="flex flex-col items-center gap-5">
        <TimerRing
          :remaining-ms="remainingMs"
          :total-ms="totalMs"
          :phase="phase"
          :phase-label="ringLabel"
        />
        <div v-if="cycleMarks.length > 0" class="flex gap-2" aria-hidden="true">
          <span
            v-for="(mark, index) in cycleMarks"
            :key="index"
            class="h-1.5 w-7 rounded-full"
            :class="mark"
          />
        </div>
        <Badge v-if="state.paused" variant="secondary" class="h-7 px-3 text-sm">
          {{ t("session.paused") }}
        </Badge>
        <p v-if="nextText !== null" class="text-muted-foreground">
          {{ nextText }}
        </p>

        <div class="flex flex-wrap justify-center gap-3">
          <Button
            v-if="state.paused"
            variant="outline"
            size="lg"
            class="h-11 px-5 text-base aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
            :aria-disabled="disabledAttr(false)"
            @click="onResume"
          >
            <PlayIcon aria-hidden="true" />
            {{ t("session.resume") }}
          </Button>
          <Button
            v-else
            variant="outline"
            size="lg"
            class="h-11 px-5 text-base aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
            :aria-disabled="disabledAttr(pauseLocked)"
            :aria-describedby="pauseLocked ? ids.lockedHint : undefined"
            @click="onPause"
          >
            <LockIcon v-if="pauseLocked" aria-hidden="true" />
            <PauseIcon v-else aria-hidden="true" />
            {{ t("session.pause") }}
          </Button>
          <Button
            variant="outline"
            size="lg"
            class="h-11 px-5 text-base aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
            :aria-disabled="disabledAttr(stopLocked)"
            :aria-describedby="
              strict ? ids.lockedHint : stopNotYet ? ids.stopHint : undefined
            "
            @click="onStop"
          >
            <LockIcon v-if="stopLocked" aria-hidden="true" />
            <SquareIcon v-else aria-hidden="true" />
            {{ t("session.stop") }}
          </Button>
          <Button
            v-if="isBreak"
            variant="outline"
            size="lg"
            class="h-11 px-5 text-base aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
            :aria-disabled="disabledAttr(skipLocked)"
            :aria-describedby="skipLocked ? ids.lockedHint : undefined"
            @click="onSkip"
          >
            <LockIcon v-if="skipLocked" aria-hidden="true" />
            <SkipForwardIcon v-else aria-hidden="true" />
            {{ t("session.skipBreak") }}
          </Button>
        </div>

        <p
          v-if="strict"
          :id="ids.lockedHint"
          class="text-muted-foreground text-center"
        >
          {{ lockedHint }}
        </p>
        <p
          v-else-if="stopNotYet"
          :id="ids.stopHint"
          class="text-muted-foreground text-center"
        >
          {{ t("session.stopNotYet") }}
        </p>
        <p
          v-if="errorText !== null"
          role="alert"
          class="text-destructive text-center text-sm"
        >
          {{ errorText }}
        </p>
      </section>

      <SessionBlocks
        :blocklist-id="state.blocklist_id ?? null"
        :started-at="state.started_at_unix_ms ?? null"
      />
    </div>
  </div>
</template>
