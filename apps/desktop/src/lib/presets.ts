// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * Pomodoro presets as the Timer page offers them: the built-in ones, and the
 * arithmetic of a session's length. The user's own default preset comes from
 * the service's settings (`useSettings`); the built-in ones live here, in the
 * frontend, because they are only suggestions: the service validates every
 * preset it is sent (`PomodoroPreset::new` in keitora-core).
 */

import type { PomodoroPreset } from "@/services/types";

/** The names of the built-in presets, which are also their message keys. */
export type BuiltInPresetId = "classic" | "short" | "extended";

/** A preset that ships with the app. Its label is `presets.<id>`. */
export interface BuiltInPreset {
  id: BuiltInPresetId;
  preset: PomodoroPreset;
}

/**
 * The built-in presets, in the order the preset select lists them. Every
 * value is within the ranges the service accepts: focus 1–120 min, short
 * break 1–30, long break 1–60, cycles 1–8.
 */
export const BUILT_IN_PRESETS: readonly BuiltInPreset[] = [
  {
    id: "classic",
    preset: {
      focus_min: 25,
      short_break_min: 5,
      long_break_min: 15,
      cycles: 4,
    },
  },
  {
    id: "short",
    preset: {
      focus_min: 15,
      short_break_min: 3,
      long_break_min: 10,
      cycles: 4,
    },
  },
  {
    id: "extended",
    preset: {
      focus_min: 50,
      short_break_min: 10,
      long_break_min: 30,
      cycles: 3,
    },
  },
];

/** Whether two presets have the same durations and cycles. */
export function samePreset(a: PomodoroPreset, b: PomodoroPreset): boolean {
  return (
    a.focus_min === b.focus_min &&
    a.short_break_min === b.short_break_min &&
    a.long_break_min === b.long_break_min &&
    a.cycles === b.cycles
  );
}

/**
 * How long a whole session lasts, in minutes: every focus, a short break
 * between two focuses, and the long break after the last focus, which the
 * service runs before it ends the session.
 *
 * Classic (25 / 5 / 15, 4 cycles): 4 × 25 + 3 × 5 + 15 = 130 minutes.
 */
export function sessionMinutes(preset: PomodoroPreset): number {
  const shortBreaks = Math.max(preset.cycles - 1, 0);
  return (
    preset.cycles * preset.focus_min +
    shortBreaks * preset.short_break_min +
    preset.long_break_min
  );
}

/**
 * When a session started at `now` with `preset` would end. For display
 * only: the service owns the clock, and nothing sent to it carries a time.
 */
export function estimatedEnd(now: Date, preset: PomodoroPreset): Date {
  return new Date(now.getTime() + sessionMinutes(preset) * 60_000);
}

/** One of the four numbers of a preset. */
export type PresetField = keyof PomodoroPreset;

/** The smallest and largest value a preset field accepts. */
export interface PresetLimit {
  min: number;
  max: number;
}

/**
 * The range of each field, as keitora-core's `PomodoroPreset::new` checks
 * it (`MIN_DURATION_MIN`, `MAX_FOCUS_MIN`, `MAX_SHORT_BREAK_MIN`,
 * `MAX_LONG_BREAK_MIN`, `MIN_CYCLES`, `MAX_CYCLES` in engine.rs). The
 * Settings page checks them for quick feedback; the service stays the
 * authority.
 */
export const PRESET_LIMITS: Readonly<Record<PresetField, PresetLimit>> = {
  focus_min: { min: 1, max: 120 },
  short_break_min: { min: 1, max: 30 },
  long_break_min: { min: 1, max: 60 },
  cycles: { min: 1, max: 8 },
};

/**
 * The whole number a form field holds, or null when it holds anything
 * else: a number, or a string of decimal digits (an `<input>`'s value),
 * with no sign, fraction or exponent.
 */
export function wholeNumber(value: unknown): number | null {
  if (typeof value === "number") {
    return Number.isSafeInteger(value) ? value : null;
  }
  if (typeof value === "string" && /^\s*\d{1,15}\s*$/.test(value)) {
    return Number(value);
  }
  return null;
}

/** Whether `value` is a whole number within `field`'s range. */
export function isWithinLimits(field: PresetField, value: unknown): boolean {
  const number = wholeNumber(value);
  const { min, max } = PRESET_LIMITS[field];
  return number !== null && number >= min && number <= max;
}
