// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import {
  BUILT_IN_PRESETS,
  estimatedEnd,
  samePreset,
  sessionMinutes,
} from "./presets";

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
