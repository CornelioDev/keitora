// SPDX-License-Identifier: MIT OR Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import {
  BUILT_IN_PRESETS,
  estimatedEnd,
  isWithinLimits,
  PRESET_LIMITS,
  samePreset,
  sessionMinutes,
  wholeNumber,
} from "./presets";

/** keitora-core's engine, which defines the ranges the service accepts. */
const ENGINE_RS = readFileSync(
  join(
    dirname(fileURLToPath(import.meta.url)),
    "../../../../crates/keitora-core/src/engine.rs",
  ),
  "utf8",
);

/** The value of `pub const <name>: u32 = <value>;` in engine.rs. */
function engineConstant(name: string): number {
  const match = new RegExp(`pub const ${name}: u32 = (\\d+);`).exec(ENGINE_RS);
  expect(match, name).not.toBeNull();
  return Number(match?.[1]);
}

const CLASSIC = {
  focus_min: 25,
  short_break_min: 5,
  long_break_min: 15,
  cycles: 4,
};

describe("BUILT_IN_PRESETS", () => {
  it("are all within the ranges the service accepts", () => {
    for (const { id, preset } of BUILT_IN_PRESETS) {
      expect(preset.focus_min, id).toBeGreaterThanOrEqual(1);
      expect(preset.focus_min, id).toBeLessThanOrEqual(120);
      expect(preset.short_break_min, id).toBeGreaterThanOrEqual(1);
      expect(preset.short_break_min, id).toBeLessThanOrEqual(30);
      expect(preset.long_break_min, id).toBeGreaterThanOrEqual(1);
      expect(preset.long_break_min, id).toBeLessThanOrEqual(60);
      expect(preset.cycles, id).toBeGreaterThanOrEqual(1);
      expect(preset.cycles, id).toBeLessThanOrEqual(8);
      expect(Number.isInteger(preset.cycles), id).toBe(true);
    }
  });

  it("start with the classic pomodoro and have distinct ids and values", () => {
    expect(BUILT_IN_PRESETS[0]).toEqual({ id: "classic", preset: CLASSIC });
    const ids = new Set(BUILT_IN_PRESETS.map((entry) => entry.id));
    expect(ids.size).toBe(BUILT_IN_PRESETS.length);
    for (const [index, entry] of BUILT_IN_PRESETS.entries()) {
      for (const other of BUILT_IN_PRESETS.slice(index + 1)) {
        expect(samePreset(entry.preset, other.preset)).toBe(false);
      }
    }
  });
});

describe("samePreset", () => {
  it("compares every field", () => {
    expect(samePreset(CLASSIC, { ...CLASSIC })).toBe(true);
    for (const field of Object.keys(CLASSIC) as (keyof typeof CLASSIC)[]) {
      expect(samePreset(CLASSIC, { ...CLASSIC, [field]: 2 }), field).toBe(
        false,
      );
    }
  });
});

describe("sessionMinutes", () => {
  it("counts every focus, the short breaks between them and the long break", () => {
    expect(sessionMinutes(CLASSIC)).toBe(130);
    expect(
      sessionMinutes({
        focus_min: 120,
        short_break_min: 30,
        long_break_min: 60,
        cycles: 8,
      }),
    ).toBe(1230);
  });

  it("has no short break with a single cycle", () => {
    expect(sessionMinutes({ ...CLASSIC, cycles: 1 })).toBe(40);
  });
});

describe("estimatedEnd", () => {
  it("adds the session's length to now", () => {
    const now = new Date(2026, 11, 11, 12, 0, 0);

    expect(estimatedEnd(now, CLASSIC)).toEqual(
      new Date(2026, 11, 11, 14, 10, 0),
    );
  });

  it("does not change the date it is given", () => {
    const now = new Date(2026, 11, 11, 12, 0, 0);

    estimatedEnd(now, CLASSIC);

    expect(now).toEqual(new Date(2026, 11, 11, 12, 0, 0));
  });
});

describe("PRESET_LIMITS", () => {
  it("are the ranges keitora-core checks", () => {
    const minDuration = engineConstant("MIN_DURATION_MIN");
    expect(PRESET_LIMITS).toEqual({
      focus_min: { min: minDuration, max: engineConstant("MAX_FOCUS_MIN") },
      short_break_min: {
        min: minDuration,
        max: engineConstant("MAX_SHORT_BREAK_MIN"),
      },
      long_break_min: {
        min: minDuration,
        max: engineConstant("MAX_LONG_BREAK_MIN"),
      },
      cycles: {
        min: engineConstant("MIN_CYCLES"),
        max: engineConstant("MAX_CYCLES"),
      },
    });
  });
});

describe("wholeNumber", () => {
  it.each([
    [25, 25],
    [0, 0],
    ["25", 25],
    [" 7 ", 7],
    ["007", 7],
  ])("reads %j as %j", (value, expected) => {
    expect(wholeNumber(value)).toBe(expected);
  });

  it.each([
    2.5,
    Number.NaN,
    Infinity,
    "",
    "2.5",
    "-1",
    "+1",
    "1e2",
    "abc",
    null,
    undefined,
    {},
  ])("refuses %j", (value) => {
    expect(wholeNumber(value)).toBeNull();
  });
});

describe("isWithinLimits", () => {
  it("accepts the ends of each range and refuses what lies outside", () => {
    for (const [field, { min, max }] of Object.entries(PRESET_LIMITS)) {
      const name = field as keyof typeof PRESET_LIMITS;
      expect(isWithinLimits(name, min), field).toBe(true);
      expect(isWithinLimits(name, String(max)), field).toBe(true);
      expect(isWithinLimits(name, min - 1), field).toBe(false);
      expect(isWithinLimits(name, max + 1), field).toBe(false);
    }
  });

  it("refuses what isn't a whole number", () => {
    expect(isWithinLimits("focus_min", "")).toBe(false);
    expect(isWithinLimits("focus_min", 25.5)).toBe(false);
    expect(isWithinLimits("cycles", undefined)).toBe(false);
  });
});
