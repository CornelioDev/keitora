// SPDX-License-Identifier: MIT OR Apache-2.0

// The worker's side of the popup's `keitora:session` contract (T-6.16,
// src/popup/session-state.ts). It answers only the extension's own pages, and
// only that read; it never sends the host anything a page sends.

import { isRecord } from "../block-page/block-state";
import {
  SESSION,
  type SessionMessage,
  type SessionStatus,
} from "../popup/session-state";

import type { WorkerApi } from "./api";
import { isOwnPage } from "./own-page";
import type { ServiceState } from "./protocol";

/**
 * What the icon and the popup show for a service state.
 *
 * @param readAt `Date.now()` when the worker read the state.
 */
export function toSessionStatus(
  state: ServiceState,
  readAt: number,
): SessionStatus {
  const { phase, cycle, cycles, remainingMs, paused } = state;
  if (phase === "idle") {
    return { status: "idle" };
  }
  return {
    status: "session",
    session: { phase, cycle, cycles, remainingMs, asOf: readAt, paused },
  };
}

/** Answers every read of the extension's own pages with what `read` returns. */
export function answerSessionReads(
  runtime: WorkerApi["runtime"],
  read: () => SessionStatus,
): void {
  runtime.onMessage.addListener((message, sender, sendResponse) => {
    if (
      isRecord(message) &&
      message.type === SESSION &&
      isOwnPage(sender, runtime)
    ) {
      const answer: SessionMessage = { type: SESSION, ...read() };
      sendResponse(answer);
    }
    return undefined;
  });
}
