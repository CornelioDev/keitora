// SPDX-License-Identifier: MIT OR Apache-2.0

// The extension's service worker: it follows the service's session through
// the native messaging host and keeps the browser's blocking rules, and the
// navigation listener that backs them, equal to what the session blocks.
//
// - Which phases block: a focus, and a break whose blocklist blocks during
//   breaks. A paused session blocks like a running one. Idle blocks nothing.
// - The active blocklist is the one the state names. It is read with
//   `get_blocklist` when the id changes, when the service says it changed,
//   and after every reconnection, since changes may have been missed.
// - It fails closed: until a valid state and, where needed, a valid
//   blocklist say what to block, the rules in place stay, including those a
//   previous run left. An error, an invalid answer, the host leaving or no
//   answer in 20 s changes nothing.
// - Each time it starts enforcing a list (a session or a blocking break
//   starts, the list changes or is read again, the worker starts again in a
//   session), the navigation listener also sends the open tabs that list
//   blocks to the block page.

import type { WorkerApi } from "./api";
import { BlockPageChannel, toBlockState } from "./block-page-channel";
import { HostConnection } from "./connection";
import { NavigationGuard } from "./navigation";
import {
  type Blocklist,
  type Payload,
  type ServiceState,
  isId,
  parseBlocklist,
  parseServiceState,
} from "./protocol";
import {
  BLOCK_PAGE_PATH,
  type RegexCheck,
  RuleSync,
  blockingRules,
  regexChecker,
} from "./rules";

export type { WorkerApi } from "./api";

/** The wait before reading a blocklist again after a failed read. */
export const FIRST_LIST_RETRY_MS = 1_000;

/** The longest wait between two reads of a blocklist that keep failing. */
export const MAX_LIST_RETRY_MS = 60_000;

type Timer = ReturnType<typeof setTimeout>;

/** What the browser should block now. */
type Decision =
  /** Not known yet: keep whatever rules are in place. */
  | { kind: "unknown" }
  /** Nothing: remove every rule. */
  | { kind: "nothing" }
  /** The sites of this blocklist. */
  | { kind: "block"; list: Blocklist };

/** The blocklist a state enforces, or `null` when it enforces none. */
function activeListId(state: ServiceState | null): string | null {
  if (state === null || state.phase === "idle") {
    return null;
  }
  return state.blocklistId;
}

/** Follows the session and enforces it. */
class Enforcer {
  private readonly connection: HostConnection;
  private readonly rules: RuleSync;
  private readonly page: BlockPageChannel;
  private readonly blockPageUrl: string;
  private readonly isRegexSupported: RegexCheck;
  private readonly navigation: NavigationGuard;

  /** The last valid state, `null` until one arrives. */
  private state: ServiceState | null = null;
  /** `Date.now()` when {@link state} was read. */
  private stateReadAt = 0;
  /** The last valid read of the blocklist {@link state} names, or another. */
  private list: Blocklist | null = null;
  /** Counts blocklist reads; only the latest one may be applied. */
  private listRead = 0;
  private listRetry: Timer | null = null;
  private listRetryMs = FIRST_LIST_RETRY_MS;

  constructor(api: WorkerApi) {
    this.blockPageUrl = api.runtime.getURL(BLOCK_PAGE_PATH);
    this.rules = new RuleSync(api.declarativeNetRequest);
    this.isRegexSupported = regexChecker(api.declarativeNetRequest);
    this.navigation = new NavigationGuard(api, this.blockPageUrl);
    this.page = new BlockPageChannel(api.runtime);
    this.connection = new HostConnection(api.runtime, {
      connected: () => {
        this.connected();
      },
      event: (payload) => {
        this.event(payload);
      },
    });
    // The worker starts on these events too; listening to them, registered
    // at once, is what makes Chrome start it when the browser opens.
    api.runtime.onStartup.addListener(() => {
      this.connection.ensureConnected();
    });
    api.runtime.onInstalled.addListener(() => {
      this.connection.ensureConnected();
    });
    this.connection.ensureConnected();
  }

  private connected(): void {
    void this.connection.request({ type: "subscribe" });
    void this.readState();
  }

  private async readState(): Promise<void> {
    const answer = await this.connection.request({ type: "get_state" });
    const state =
      answer?.type === "state" ? parseServiceState(answer.state) : null;
    if (state !== null) {
      // Blocklist changes may have been missed while disconnected.
      this.takeState(state, true);
    }
  }

  private event(payload: Payload): void {
    if (payload.type === "state_changed") {
      const state = parseServiceState(payload.state);
      if (state !== null) {
        this.takeState(state, false);
      }
    } else if (payload.type === "blocklist_changed") {
      if (isId(payload.id) && payload.id === activeListId(this.state)) {
        this.readList(payload.id);
      }
    }
  }

  /**
   * Adopts a valid state, reads its blocklist when it is not the one known
   * (or always, with `rereadList`), and enforces what is known.
   */
  private takeState(state: ServiceState, rereadList: boolean): void {
    const id = activeListId(state);
    if (id !== activeListId(this.state)) {
      // A newly named list starts with the shortest wait between reads.
      this.listRetryMs = FIRST_LIST_RETRY_MS;
    }
    this.state = state;
    this.stateReadAt = Date.now();
    if (id === null) {
      this.stopListRetry();
    } else if (rereadList || this.list?.id !== id) {
      this.readList(id);
    }
    this.enforce();
  }

  private readList(id: string): void {
    this.stopListRetry();
    void this.loadList(id);
  }

  private async loadList(id: string): Promise<void> {
    this.listRead += 1;
    const read = this.listRead;
    const answer = await this.connection.request({ type: "get_blocklist", id });
    if (read !== this.listRead || activeListId(this.state) !== id) {
      // A newer read, or a state that no longer uses this list.
      return;
    }
    const list =
      answer?.type === "blocklist"
        ? parseBlocklist(answer.blocklist, id)
        : null;
    if (list === null) {
      this.retryList(id);
      return;
    }
    this.listRetryMs = FIRST_LIST_RETRY_MS;
    this.list = list;
    this.enforce();
  }

  /**
   * Reads the list again later, with a growing wait, while the state still
   * uses it and the host is there; a reconnection reads it anyway. The rules
   * in place stay meanwhile.
   */
  private retryList(id: string): void {
    const wait = this.listRetryMs;
    this.listRetryMs = Math.min(this.listRetryMs * 2, MAX_LIST_RETRY_MS);
    this.listRetry = setTimeout(() => {
      this.listRetry = null;
      if (this.connection.connected && activeListId(this.state) === id) {
        void this.loadList(id);
      }
    }, wait);
  }

  private stopListRetry(): void {
    if (this.listRetry !== null) {
      clearTimeout(this.listRetry);
      this.listRetry = null;
    }
  }

  private decide(): Decision {
    const { state, list } = this;
    if (state === null) {
      return { kind: "unknown" };
    }
    const id = activeListId(state);
    if (id === null) {
      return { kind: "nothing" };
    }
    if (list?.id !== id) {
      return { kind: "unknown" };
    }
    if (state.phase === "focus" || list.blockDuringBreaks) {
      return { kind: "block", list };
    }
    return { kind: "nothing" };
  }

  /**
   * Applies what is known to the rules, the navigation listener and the block
   * page.
   */
  private enforce(): void {
    const decision = this.decide();
    if (decision.kind === "block") {
      this.rules.apply(
        blockingRules(decision.list, this.blockPageUrl, this.isRegexSupported),
      );
      this.navigation.enforce(decision.list);
    } else if (decision.kind === "nothing") {
      this.rules.apply([]);
      this.navigation.enforce(null);
    }
    const state = this.state;
    if (state !== null) {
      const blocking =
        decision.kind === "block" ||
        (decision.kind === "unknown" && state.phase === "focus");
      this.page.publish(toBlockState(state, this.stateReadAt, blocking));
    }
  }
}

/**
 * Starts everything the service worker does against `api`, the real `chrome`
 * in the extension: connects to the native messaging host, follows the
 * session, keeps the blocking rules up to date and answers the block page. It
 * returns at once, and nothing it does later throws out of it.
 */
export function startWorker(api: WorkerApi): void {
  new Enforcer(api);
}
