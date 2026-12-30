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
// - The heartbeat (T-4.6): it tells the service whether it has site access
//   on every http and https site (`report_extension`), when it connects,
//   when the user changes its site access, and every `HEARTBEAT_MS`. A
//   browser whose extension doesn't report, or reports no access, is
//   treated by the service as a blocked app during a session that blocks a
//   website (#241). A check of the access that fails never reports access.
// - It reads the state again every `HEARTBEAT_MS` too, so a state that
//   could not be read is read again (#243), and it ignores the answer to a
//   read when a `state_changed` came after the read was sent: that answer
//   is older.
// - It tells the block page why it shows no session, when it can (#252):
//   the service says none is running, its break does not block, or the worker
//   has no state from it. The page opens the site again on the first two
//   (T-6.13), so the worker says them only once the browser has removed the
//   rules: a rule still there would send the tab straight back.
// - It shows the minutes left on the extension's icon and tells the popup the
//   session (T-6.16). Both say what the worker hears now, not what the rules
//   do: once the host is lost they show no session, while the rules stay.
// - For the popup alone, it reads the user's blocklists and adds one site to
//   one of them (T-6.17, add-site-channel.ts). The service decides, and refuses
//   it during a strict session.

import { BLOCK_PAGE_PATH, type NoStateReason } from "../block-page/block-state";
import type { SessionStatus } from "../popup/session-state";

import { answerAddSite } from "./add-site-channel";
import type { PermissionQuery, WorkerApi } from "./api";
import { SessionBadge } from "./badge";
import { BlockPageChannel, toBlockState } from "./block-page-channel";
import { HostConnection } from "./connection";
import { NavigationGuard } from "./navigation";
import {
  type Blocklist,
  type Payload,
  STRICT_LOCK,
  type ServiceState,
  isId,
  parseBlocklist,
  parseServiceState,
} from "./protocol";
import {
  type RegexCheck,
  RuleSync,
  blockingRules,
  regexChecker,
} from "./rules";
import { answerSessionReads, toSessionStatus } from "./session-channel";

export type { WorkerApi } from "./api";

/** The wait before reading a blocklist again after a failed read. */
export const FIRST_LIST_RETRY_MS = 1_000;

/** The longest wait between two reads of a blocklist that keep failing. */
export const MAX_LIST_RETRY_MS = 60_000;

/**
 * How often the worker reports its site access to the service and reads
 * the state again. The service lets a report expire after three of these.
 */
export const HEARTBEAT_MS = 30_000;

/**
 * The site access the heartbeat reports: the manifest's host access, every
 * http and https site, which the blocking rules need.
 */
const SITE_ACCESS: PermissionQuery = {
  origins: ["http://*/*", "https://*/*"],
};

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

/**
 * Why a state that blocks nothing does not block; `null` for a focus with no
 * blocklist, which the block page has no text for.
 */
function unblockedReason(state: ServiceState): NoStateReason | null {
  if (state.phase === "idle") {
    return "idle";
  }
  return state.phase === "focus" ? null : "break";
}

/** Follows the session and enforces it. */
class Enforcer {
  private readonly connection: HostConnection;
  private readonly rules: RuleSync;
  private readonly page: BlockPageChannel;
  private readonly blockPageUrl: string;
  private readonly isRegexSupported: RegexCheck;
  private readonly navigation: NavigationGuard;
  private readonly permissions: WorkerApi["permissions"];
  private readonly badge: SessionBadge;

  /** What the icon and the popup show. */
  private shown: SessionStatus = { status: "connecting" };

  /** Counts `state_changed` events, to tell a read's answer is older. */
  private stateEvents = 0;
  /** Counts checks of the site access; only the latest one is reported. */
  private accessCheck = 0;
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
    this.rules = new RuleSync(api.declarativeNetRequest, () => {
      this.rulesGone();
    });
    this.isRegexSupported = regexChecker(api.declarativeNetRequest);
    this.navigation = new NavigationGuard(api, this.blockPageUrl);
    this.page = new BlockPageChannel(api.runtime, (tabId) =>
      this.navigation.blockedAddress(tabId),
    );
    this.permissions = api.permissions;
    this.badge = new SessionBadge(api.action);
    answerSessionReads(api.runtime, () => {
      const status = this.shown;
      // Someone is looking, so a retry that is scheduled runs now. The
      // popup's next question gets what comes of it.
      this.connection.connectNow();
      return status;
    });
    answerAddSite(api.runtime, {
      request: (payload) => this.connection.request(payload),
      isStrict: () =>
        this.state !== null &&
        this.state.phase !== "idle" &&
        this.state.lockKind === STRICT_LOCK,
    });
    this.connection = new HostConnection(api.runtime, {
      connected: () => {
        this.connected();
      },
      lost: () => {
        this.show({ status: "unreachable" });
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
    // The user changed the extension's site access (Details, Site access).
    api.permissions.onAdded.addListener(() => {
      void this.report();
    });
    api.permissions.onRemoved.addListener(() => {
      void this.report();
    });
    // A plain timer, with no `alarms` permission: the open native port
    // keeps the worker alive, and without one there is no one to tell.
    setInterval(() => {
      this.heartbeat();
    }, HEARTBEAT_MS);
    this.connection.ensureConnected();
  }

  private connected(): void {
    void this.connection.request({ type: "subscribe" });
    // Blocklist changes may have been missed while disconnected.
    void this.readState(true);
    void this.report();
  }

  /** Every {@link HEARTBEAT_MS}: reports, and reads the state again. */
  private heartbeat(): void {
    if (this.connection.connected) {
      void this.report();
      void this.readState(false);
    }
  }

  /**
   * Tells the service whether the user grants the extension its site
   * access now. A check that fails, or that a later check overtakes, is
   * reported as no access or not at all: never as access.
   */
  private async report(): Promise<void> {
    if (!this.connection.connected) {
      return;
    }
    this.accessCheck += 1;
    const check = this.accessCheck;
    const siteAccess = await this.hasSiteAccess();
    if (check !== this.accessCheck) {
      return;
    }
    void this.connection.request({
      type: "report_extension",
      site_access: siteAccess,
    });
  }

  /** Whether the user grants every http and https site; `false` on failure. */
  private async hasSiteAccess(): Promise<boolean> {
    try {
      return (await this.permissions.contains(SITE_ACCESS)) === true;
    } catch {
      return false;
    }
  }

  /**
   * Reads the state and adopts it, unless a `state_changed` arrived while
   * the read was on its way. With `rereadList`, the blocklist is read again
   * too.
   */
  private async readState(rereadList: boolean): Promise<void> {
    const events = this.stateEvents;
    const answer = await this.connection.request({ type: "get_state" });
    if (events !== this.stateEvents) {
      // The answer is older than the state the event brought.
      return;
    }
    const state =
      answer?.type === "state" ? parseServiceState(answer.state) : null;
    if (state !== null) {
      this.takeState(state, rereadList);
    } else if (this.shown.status === "connecting") {
      // The host is there, but not the service behind it. Once a state has
      // come, a read that fails changes nothing.
      this.show({ status: "unreachable" });
    }
  }

  /** Shows a status on the icon now, and in the popup when it asks. */
  private show(status: SessionStatus): void {
    this.shown = status;
    this.badge.show(status);
  }

  private event(payload: Payload): void {
    if (payload.type === "state_changed") {
      this.stateEvents += 1;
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
    this.show(toSessionStatus(state, this.stateReadAt));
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
   * page. When nothing blocks, the page is told later, by {@link rulesGone}.
   */
  private enforce(): void {
    const decision = this.decide();
    if (decision.kind === "nothing") {
      this.navigation.enforce(null);
      this.rules.apply([]);
      return;
    }
    if (decision.kind === "block") {
      this.rules.apply(
        blockingRules(decision.list, this.blockPageUrl, this.isRegexSupported),
      );
      this.navigation.enforce(decision.list);
    }
    const state = this.state;
    if (state !== null) {
      const blocking = decision.kind === "block" || state.phase === "focus";
      this.page.publish(toBlockState(state, this.stateReadAt, blocking));
    }
  }

  /**
   * The browser has no blocking rule left: tells the block page that nothing
   * blocks, unless the state that came meanwhile may block again.
   */
  private rulesGone(): void {
    if (this.state !== null && this.decide().kind === "nothing") {
      this.page.publish(null, unblockedReason(this.state));
    }
  }
}

/**
 * Starts everything the service worker does against `api`, the real `chrome`
 * in the extension: connects to the native messaging host, follows the
 * session, keeps the blocking rules and the icon's badge up to date, and
 * answers the block page and the popup. It returns at once, and nothing it
 * does later throws out of it.
 */
export function startWorker(api: WorkerApi): void {
  new Enforcer(api);
}
