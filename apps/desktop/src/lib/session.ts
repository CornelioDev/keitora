// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * The arithmetic of a running session as the active Timer page shows it:
 * how long a phase lasts, which phase comes next, and whether the session's
 * own numbers can be trusted for an estimated end. For display only: the
 * service owns the clock and the session, and nothing here is sent to it.
 */

import type { PomodoroPreset, SessionState } from "@/services/types";

/**
 * Whether `state` is a running strict session (`until_timer_ends`), which
 * nothing can stop and whose blocklists the service won't let anyone edit.
 * A running session without a lock counts as strict: the page errs on the
 * strict side, as the active session page does.
 */
export function isStrictSession(state: SessionState): boolean {
  if (state.phase === "idle") return false;
  // `?? null`: an older service may leave the field out altogether.
  const lock = state.lock ?? null;
  return lock === null || lock.kind === "until_timer_ends";
}

/** A phase of a running session (every phase but `idle`). */
export type RunningPhase = "focus" | "short_break" | "long_break";

/** How long a phase of `preset` lasts, in minutes. */
export function phaseMinutes(
  phase: RunningPhase,
  preset: PomodoroPreset,
): number {
  switch (phase) {
    case "focus":
      return preset.focus_min;
    case "short_break":
      return preset.short_break_min;
    case "long_break":
      return preset.long_break_min;
  }
}

/** The phase after the current one, with its length in minutes. */
export interface NextPhase {
  phase: RunningPhase;
  minutes: number;
}

/**
 * The phase that follows `state`'s, on the service's schedule: a short
 * break after every focus but the last, the long break after the last, and
 * a focus after a short break. `null` when there is none (the long break
 * ends the session) or when it can't be known (no preset, or no session).
 */
export function nextPhase(state: SessionState): NextPhase | null {
  // `?? null`: an older service may leave the field out altogether.
  const preset = state.preset ?? null;
  if (preset === null) return null;
  let phase: RunningPhase;
  switch (state.phase) {
    case "focus":
      phase = state.cycle < preset.cycles ? "short_break" : "long_break";
      break;
    case "short_break":
      phase = "focus";
      break;
    default:
      return null;
  }
  return { phase, minutes: phaseMinutes(phase, preset) };
}

/**
 * The active time left in the whole session, in milliseconds, when the
 * service's value makes sense: a finite number no smaller than what is left
 * of the current phase, which it includes. Otherwise `null`, and no end
 * time is shown (the protocol doesn't check the two against each other).
 */
export function sessionRemainingMs(state: SessionState): number | null {
  const value = state.session_remaining_ms;
  if (typeof value !== "number" || !Number.isFinite(value)) return null;
  return value >= state.remaining_ms ? value : null;
}
