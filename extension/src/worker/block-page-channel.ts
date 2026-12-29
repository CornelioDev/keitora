// SPDX-License-Identifier: MIT OR Apache-2.0

// The worker's side of the block page's `keitora:block-state` contract
// (T-4.4, src/block-page/block-state.ts). The page asks with
// `{ type: "keitora:block-state" }` and the worker answers
// `{ type, state }`; the worker also pushes `{ type, state }` to the open
// pages whenever the session changes. `state` is always present: the session
// that is blocking, or `null` when nothing is blocking or the worker does not
// know. With `null`, `reason` says why when the worker can tell (T-4.6,
// #252): `"idle"` when the service says no session is running, `"break"` when
// one is, but its break does not block (T-6.13), and `"unreachable"` when the
// worker has no state from the service.
//
// The page opens the site again on `"idle"` and `"break"`, so the worker
// publishes either only once the browser has no blocking rule left. Until
// then the pages keep the last message, and a new page gets that one too.
//
// The answer, never a push, may also carry `returnTo`: the address that was
// blocked in the tab that asks, for the page to open then. Only a tab's top
// frame gets it, and only if the address is of the site its block page names.
//
// The worker answers only the extension's own pages, only that read, and
// only with a state the page's own `parseState` accepts. Nothing a page sends
// reaches the host.

import {
  BLOCK_STATE,
  type BlockState,
  type NoStateReason,
  blockedHost,
  parseState,
  returnAddress,
} from "../block-page/block-state";

import type { MessageSender, WorkerApi } from "./api";
import type { ServiceState } from "./protocol";

/** The message of the contract, as the worker answers and pushes it. */
export interface BlockStateMessage {
  /** Always {@link BLOCK_STATE}. */
  type: typeof BLOCK_STATE;
  /** The session that is blocking, or `null`. */
  state: BlockState | null;
  /** Why `state` is `null`, when the worker can tell; absent otherwise. */
  reason?: NoStateReason;
  /** In an answer: the address to go back to, when the worker knows it. */
  returnTo?: string;
}

/** The lock kind of a strict session (keitora-core's `UntilTimerEnds`). */
const STRICT_LOCK = "until_timer_ends";

/**
 * What the block page shows for a service state, or `null` if it is not
 * blocking or would not pass the page's checks (a cycle beyond the session's
 * cycles, more than a day left, no preset).
 *
 * @param readAt `Date.now()` when the worker read the state.
 * @param blocking whether the state blocks sites now.
 */
export function toBlockState(
  state: ServiceState,
  readAt: number,
  blocking: boolean,
): BlockState | null {
  if (!blocking || state.phase === "idle" || state.cycles === null) {
    return null;
  }
  const strict = state.lockKind === STRICT_LOCK;
  return parseState({
    phase: state.phase,
    cycle: state.cycle,
    cycles: state.cycles,
    remainingMs: state.remainingMs,
    asOf: readAt,
    strict,
    // The strict lock lasts as long as the session's active time left.
    strictEndsAt:
      strict && state.sessionRemainingMs !== null
        ? readAt + state.sessionRemainingMs
        : null,
    paused: state.paused,
  });
}

/** Whether a message is the page's read, and nothing else. */
function isRead(message: unknown): boolean {
  return (
    typeof message === "object" &&
    message !== null &&
    (message as { type?: unknown }).type === BLOCK_STATE &&
    !Object.hasOwn(message, "state")
  );
}

/** Answers the block page's reads and pushes it every change. */
export class BlockPageChannel {
  private current: BlockState | null = null;
  /** Until the service answers, the worker has no state from it. */
  private reason: NoStateReason | null = "unreachable";

  /**
   * Starts answering the pages of the extension.
   *
   * @param blockedAddress the last address blocked in a tab, by its id.
   */
  constructor(
    private readonly runtime: WorkerApi["runtime"],
    private readonly blockedAddress: (tabId: number) => string | undefined,
  ) {
    runtime.onMessage.addListener((message, sender, sendResponse) => {
      if (isRead(message) && this.isOwnPage(sender)) {
        const returnTo = this.returnToFor(sender);
        sendResponse(
          returnTo === null ? this.message() : { ...this.message(), returnTo },
        );
      }
      return undefined;
    });
  }

  /**
   * Records the state to show, or `null` with why when the worker can tell,
   * and pushes it to the open pages.
   */
  publish(state: BlockState | null, reason: NoStateReason | null = null): void {
    this.current = state;
    this.reason = state === null ? reason : null;
    try {
      // With no page open, Chrome rejects: there is no one to tell.
      this.runtime.sendMessage(this.message()).catch(() => undefined);
    } catch {
      // A worker whose extension was just reloaded may throw instead.
    }
  }

  private message(): BlockStateMessage {
    return this.reason === null
      ? { type: BLOCK_STATE, state: this.current }
      : { type: BLOCK_STATE, state: this.current, reason: this.reason };
  }

  /** The address one of the extension's own pages may go back to, if any. */
  private returnToFor(sender: MessageSender): string | null {
    const tabId = sender.tab?.id;
    if (tabId === undefined || sender.frameId !== 0) {
      return null;
    }
    // The address starts with the extension's own origin, so it parses.
    const { search } = new URL(sender.url ?? this.runtime.getURL(""));
    return returnAddress(this.blockedAddress(tabId), blockedHost(search));
  }

  /**
   * Whether a sender is a page of this extension: its id, and an address in
   * the extension's own origin, which a content script would not have.
   */
  private isOwnPage(sender: MessageSender): boolean {
    return (
      sender.id === this.runtime.id &&
      typeof sender.url === "string" &&
      sender.url.startsWith(this.runtime.getURL(""))
    );
  }
}
