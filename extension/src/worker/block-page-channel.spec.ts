// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import { toBlockState } from "./block-page-channel";
import type { ServiceState } from "./protocol";

const FOCUS: ServiceState = {
  phase: "focus",
  cycle: 2,
  remainingMs: 872_000,
  paused: false,
  lockKind: "until_timer_ends",
  blocklistId: "work",
  cycles: 4,
  sessionRemainingMs: 3_000_000,
};

describe("toBlockState", () => {
  it("maps a strict session, its lock ending with the session", () => {
    expect(toBlockState(FOCUS, 1_000, true)).toEqual({
      phase: "focus",
      cycle: 2,
      cycles: 4,
      remainingMs: 872_000,
      asOf: 1_000,
      strict: true,
      strictEndsAt: 3_001_000,
      paused: false,
    });
  });

  it("carries whether the session is paused", () => {
    expect(toBlockState({ ...FOCUS, paused: true }, 1_000, true)).toMatchObject(
      { paused: true },
    );
  });

  it("reports a strict session with no session time as strict, end unknown", () => {
    expect(
      toBlockState({ ...FOCUS, sessionRemainingMs: null }, 1_000, true),
    ).toMatchObject({ strict: true, strictEndsAt: null });
  });

  it.each([
    ["a state that does not block", FOCUS, false],
    ["idle", { ...FOCUS, phase: "idle" as const }, true],
    ["no preset", { ...FOCUS, cycles: null }, true],
    ["a cycle beyond the session's", { ...FOCUS, cycle: 5 }, true],
  ])("is null for %s", (_label, state, blocking) => {
    expect(toBlockState(state, 1_000, blocking)).toBe(null);
  });
});
