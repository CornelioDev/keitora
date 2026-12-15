// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import type { SessionState } from "@/services/types";

import { isStrictSession, nextPhase, sessionRemainingMs } from "./session";

const CLASSIC = {
  focus_min: 25,
  short_break_min: 5,
  long_break_min: 15,
  cycles: 4,
};

const FOCUS: SessionState = {
  phase: "focus",
  cycle: 2,
  remaining_ms: 600_000,
  paused: false,
  lock: { kind: "none" },
  blocklist_id: "work",
  preset: CLASSIC,
  started_at_unix_ms: 0,
  session_remaining_ms: 3_000_000,
};

describe("nextPhase", () => {
  it("follows the service's schedule", () => {
    expect(nextPhase(FOCUS)).toEqual({ phase: "short_break", minutes: 5 });
    expect(nextPhase({ ...FOCUS, cycle: 4 })).toEqual({
      phase: "long_break",
      minutes: 15,
    });
    expect(nextPhase({ ...FOCUS, phase: "short_break" })).toEqual({
      phase: "focus",
      minutes: 25,
    });
  });

  it("knows none after the long break or without a preset", () => {
    expect(nextPhase({ ...FOCUS, phase: "long_break" })).toBeNull();
    expect(nextPhase({ ...FOCUS, preset: null })).toBeNull();
  });
});

describe("sessionRemainingMs", () => {
  it("takes the service's value when it includes the phase's", () => {
    expect(sessionRemainingMs(FOCUS)).toBe(3_000_000);
    expect(
      sessionRemainingMs({ ...FOCUS, session_remaining_ms: 600_000 }),
    ).toBe(600_000);
  });

  it("drops a missing or impossible value", () => {
    expect(sessionRemainingMs({ ...FOCUS, session_remaining_ms: null })).toBe(
      null,
    );
    expect(
      sessionRemainingMs({ ...FOCUS, session_remaining_ms: 599_999 }),
    ).toBeNull();
  });
});

describe("isStrictSession", () => {
  it("is a running session locked until the timer ends", () => {
    expect(
      isStrictSession({ ...FOCUS, lock: { kind: "until_timer_ends" } }),
    ).toBe(true);
    expect(isStrictSession(FOCUS)).toBe(false);
    expect(
      isStrictSession({ ...FOCUS, lock: { kind: "random_text", len: 20 } }),
    ).toBe(false);
  });

  it("counts a running session without a lock, in any phase, as strict", () => {
    expect(isStrictSession({ ...FOCUS, lock: null })).toBe(true);
    expect(
      isStrictSession({ ...FOCUS, phase: "short_break", lock: null }),
    ).toBe(true);
  });

  it("is never an idle state", () => {
    expect(isStrictSession({ ...FOCUS, phase: "idle", lock: null })).toBe(
      false,
    );
  });
});
