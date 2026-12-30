// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import { SESSION, parseSessionMessage } from "./session-state";

const VIEW = {
  phase: "focus",
  cycle: 2,
  cycles: 4,
  remainingMs: 872_000,
  asOf: 1_000,
  paused: false,
};

function message(session: unknown): unknown {
  return { type: SESSION, status: "session", session };
}

describe("parseSessionMessage", () => {
  it("reads a session, leaving out fields it does not know", () => {
    expect(parseSessionMessage(message({ ...VIEW, extra: "<b>" }))).toEqual({
      status: "session",
      session: VIEW,
    });
  });

  it("reads a session with no number of cycles", () => {
    expect(parseSessionMessage(message({ ...VIEW, cycles: null }))).toEqual({
      status: "session",
      session: { ...VIEW, cycles: null },
    });
  });

  it.each(["connecting", "unreachable", "idle"])("reads %s", (status) => {
    expect(parseSessionMessage({ type: SESSION, status, session: 1 })).toEqual({
      status,
    });
  });

  it.each([
    ["nothing", undefined],
    ["another type", { type: "keitora:block-state", status: "idle" }],
    ["an unknown status", { type: SESSION, status: "toString" }],
    ["no session", message(undefined)],
    ["an idle phase", message({ ...VIEW, phase: "idle" })],
    ["cycle 0", message({ ...VIEW, cycle: 0 })],
    ["a cycle beyond the last", message({ ...VIEW, cycle: 5 })],
    ["cycles as text", message({ ...VIEW, cycles: "4" })],
    ["no cycles field", message({ ...VIEW, cycles: undefined })],
    ["more than a day left", message({ ...VIEW, remainingMs: 86_400_001 })],
    ["a time that is not a number", message({ ...VIEW, remainingMs: NaN })],
    ["no time of reading", message({ ...VIEW, asOf: null })],
    ["paused as text", message({ ...VIEW, paused: "no" })],
  ])("refuses %s", (_label, value) => {
    expect(parseSessionMessage(value)).toBe(null);
  });
});
