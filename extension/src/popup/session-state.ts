// SPDX-License-Identifier: MIT OR Apache-2.0

// The `keitora:session` contract between the popup and the service worker
// (T-6.16). The popup asks with `{ type: "keitora:session" }` and the worker
// answers `{ type, status, session? }`; the worker never pushes it. The popup
// asks for nothing else, so nothing here can change a session.
//
// The popup treats the answer as untrusted, like the block page its state
// (src/block-page/block-state.ts): it reads it field by field.

import {
  MAX_REMAINING_MS,
  type Phase,
  isCount,
  isFiniteNumber,
  isPhase,
  isRecord,
} from "../block-page/block-state";

/** Message type of the contract, for the question and for the answer. */
export const SESSION = "keitora:session";

/** The running session, as the popup shows it. */
export interface SessionView {
  /** The phase the session is in. */
  phase: Phase;
  /** 1-based number of the current cycle. */
  cycle: number;
  /** Total cycles of the session, `null` when it does not say. */
  cycles: number | null;
  /** Milliseconds left in the phase at `asOf`. */
  remainingMs: number;
  /** `Date.now()` on the service worker when it read the state. */
  asOf: number;
  /** Whether the session is paused: the time left then stands still. */
  paused: boolean;
}

/** What the worker knows of the session now. */
export type SessionStatus =
  /** It just started and has not heard from the service yet. */
  | { status: "connecting" }
  /** It cannot reach the service. */
  | { status: "unreachable" }
  /** The service says no session is running. */
  | { status: "idle" }
  /** The service says this one is. */
  | { status: "session"; session: SessionView };

/** The worker's answer to the popup. */
export type SessionMessage = { type: typeof SESSION } & SessionStatus;

/** Reads the session of an answer, or `null` if any field is unexpected. */
function parseSession(value: unknown): SessionView | null {
  if (!isRecord(value)) {
    return null;
  }
  const { phase, cycle, cycles, remainingMs, asOf, paused } = value;
  if (!isPhase(phase) || !isCount(cycle) || typeof paused !== "boolean") {
    return null;
  }
  if (cycles !== null && !(isCount(cycles) && cycle <= cycles)) {
    return null;
  }
  if (!isFiniteNumber(remainingMs) || !isFiniteNumber(asOf)) {
    return null;
  }
  if (remainingMs > MAX_REMAINING_MS) {
    return null;
  }
  return { phase, cycle, cycles, remainingMs, asOf, paused };
}

/** Reads the worker's answer, or `null` if it does not follow the contract. */
export function parseSessionMessage(value: unknown): SessionStatus | null {
  if (!isRecord(value) || value.type !== SESSION) {
    return null;
  }
  const { status } = value;
  if (
    status === "connecting" ||
    status === "unreachable" ||
    status === "idle"
  ) {
    return { status };
  }
  const session = status === "session" ? parseSession(value.session) : null;
  return session === null ? null : { status: "session", session };
}
