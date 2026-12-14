// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * A duration as a countdown clock, `mm:ss`. Minutes are not folded into
 * hours, so a 120-minute focus reads `120:00`. A partial second counts as a
 * whole one, as a countdown shows it; negative or non-finite input reads
 * `00:00`.
 */
export function formatClock(ms: number): string {
  const totalSeconds = Number.isFinite(ms) && ms > 0 ? Math.ceil(ms / 1000) : 0;
  const minutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  return `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
}

/** Whole minutes split into hours and the minutes left: 130 → 2 h 10 min. */
export function splitMinutes(total: number): {
  hours: number;
  minutes: number;
} {
  const whole = Number.isFinite(total) && total > 0 ? Math.floor(total) : 0;
  return { hours: Math.floor(whole / 60), minutes: whole % 60 };
}
