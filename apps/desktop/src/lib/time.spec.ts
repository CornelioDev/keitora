// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import { formatClock, splitMinutes } from "./time";

describe("formatClock", () => {
  it("shows minutes and seconds with two digits each", () => {
    expect(formatClock(25 * 60_000)).toBe("25:00");
    expect(formatClock(65_000)).toBe("01:05");
    expect(formatClock(0)).toBe("00:00");
  });

  it("does not fold minutes into hours", () => {
    expect(formatClock(120 * 60_000)).toBe("120:00");
  });

  it("counts a partial second as a whole one", () => {
    expect(formatClock(59_001)).toBe("01:00");
    expect(formatClock(1)).toBe("00:01");
  });

  it("reads 00:00 for negative or non-finite input", () => {
    expect(formatClock(-5_000)).toBe("00:00");
    expect(formatClock(Number.NaN)).toBe("00:00");
    expect(formatClock(Number.POSITIVE_INFINITY)).toBe("00:00");
  });
});

describe("splitMinutes", () => {
  it("splits minutes into hours and minutes", () => {
    expect(splitMinutes(130)).toEqual({ hours: 2, minutes: 10 });
    expect(splitMinutes(1230)).toEqual({ hours: 20, minutes: 30 });
    expect(splitMinutes(45)).toEqual({ hours: 0, minutes: 45 });
    expect(splitMinutes(120)).toEqual({ hours: 2, minutes: 0 });
  });

  it("reads zero for negative or non-finite input", () => {
    expect(splitMinutes(-1)).toEqual({ hours: 0, minutes: 0 });
    expect(splitMinutes(Number.NaN)).toEqual({ hours: 0, minutes: 0 });
  });
});
