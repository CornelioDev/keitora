// SPDX-License-Identifier: MIT OR Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import { effectScope, nextTick, ref } from "vue";

import type { SessionState } from "@/services/types";

import { useCountdown } from "./useCountdown";

const START = new Date(2026, 11, 14, 12, 0, 0).getTime();

const FOCUS: SessionState = {
  phase: "focus",
  cycle: 1,
  remaining_ms: 2_000,
  paused: false,
  lock: { kind: "none" },
  blocklist_id: "work",
  preset: null,
  started_at_unix_ms: START,
  session_remaining_ms: 60_000,
};

function start(state: SessionState) {
  const scope = effectScope();
  const onZero = vi.fn();
  const current = ref<SessionState | undefined>(state);
  const updatedAt = ref(Date.now());
  const countdown = scope.run(() => useCountdown(current, updatedAt, onZero));
  if (countdown === undefined) throw new Error("no countdown");
  return { scope, onZero, current, updatedAt, ...countdown };
}

afterEach(() => {
  vi.useRealTimers();
});

describe("useCountdown", () => {
  it("reports zero once, when its own count runs out", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(START);
    const { scope, onZero, remainingMs, endsAt } = start(FOCUS);
    expect(endsAt.value?.getTime()).toBe(START + 60_000);

    await vi.advanceTimersByTimeAsync(5_000);
    await nextTick();

    expect(remainingMs.value).toBe(0);
    expect(onZero).toHaveBeenCalledTimes(1);
    // Not paused: the estimated end doesn't move as time passes.
    expect(endsAt.value?.getTime()).toBe(START + 60_000);
    scope.stop();
  });

  it("doesn't report a zero the service itself sent", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(START);
    const { scope, onZero, remainingMs } = start({
      ...FOCUS,
      remaining_ms: 0,
    });

    await vi.advanceTimersByTimeAsync(3_000);
    await nextTick();

    expect(remainingMs.value).toBe(0);
    expect(onZero).not.toHaveBeenCalled();
    scope.stop();
  });
});
