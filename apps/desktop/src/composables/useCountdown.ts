// SPDX-License-Identifier: MIT OR Apache-2.0

import { useIntervalFn } from "@vueuse/core";
import { computed, ref, watch, type Ref } from "vue";

import { sessionRemainingMs } from "@/lib/session";
import type { SessionState } from "@/services/types";

/** What the service last said, and when the page heard it. */
interface Reading {
  /** Time left in the phase, in ms. */
  remainingMs: number;
  /** Active time left in the session, in ms, if it makes sense. */
  sessionMs: number | null;
  paused: boolean;
  /** When the reading arrived, in ms since the Unix epoch. */
  at: number;
}

/**
 * Counts a running session down between the service's readings, for
 * display only: once a second the phase's time drops by the time passed,
 * except while the session is paused, and never below zero. Every new
 * reading of the state (`updatedAt` changes, even with the same values)
 * replaces the local count with the service's value.
 *
 * `onZero` is called once when the local count reaches zero, so the page
 * can ask the service for the phase that follows.
 */
export function useCountdown(
  state: Ref<SessionState | undefined>,
  updatedAt: Ref<number>,
  onZero: () => void,
) {
  const now = ref(Date.now());
  const reading = ref<Reading | null>(null);
  let zeroReported = false;

  watch(
    [state, updatedAt],
    ([current, at]) => {
      zeroReported = false;
      now.value = Date.now();
      reading.value =
        current === undefined
          ? null
          : {
              remainingMs: current.remaining_ms,
              sessionMs: sessionRemainingMs(current),
              paused: current.paused,
              at: at > 0 ? at : now.value,
            };
    },
    { immediate: true },
  );

  useIntervalFn(() => {
    now.value = Date.now();
  }, 1000);

  /** Active time since the reading; none while paused. */
  const elapsed = computed(() => {
    const last = reading.value;
    if (last === null || last.paused) return 0;
    return Math.max(now.value - last.at, 0);
  });

  /** Time left in the phase, in ms, as of now. */
  const remainingMs = computed(() => {
    const last = reading.value;
    if (last === null) return 0;
    return Math.max(last.remainingMs - elapsed.value, 0);
  });

  /**
   * When the session should end if it isn't paused again: an estimate,
   * since pauses and sleep don't count (ADR-0010). `null` when the service
   * didn't give a usable session time.
   */
  const endsAt = computed<Date | null>(() => {
    const last = reading.value;
    if (last === null || last.sessionMs === null) return null;
    const left = Math.max(last.sessionMs - elapsed.value, 0);
    return new Date(now.value + left);
  });

  watch(remainingMs, (left) => {
    const last = reading.value;
    // Only a count that ran down here: a reading of zero is the service's
    // own, and asking again at once would loop.
    if (left === 0 && last !== null && last.remainingMs > 0 && !zeroReported) {
      zeroReported = true;
      onZero();
    }
  });

  return { remainingMs, endsAt };
}
