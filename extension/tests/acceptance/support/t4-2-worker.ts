// SPDX-License-Identifier: MIT OR Apache-2.0

// Support for the T-4.2 acceptance tests: a stand-in for the `chrome` APIs
// the extension's service worker uses, a native messaging host that plays the
// service's side of the protocol, and a loader that starts the real worker
// against them.
//
// The worker's public API, which these tests define:
//
//   // extension/src/worker/worker.ts
//   export function startWorker(api: WorkerApi): unknown;
//
// `startWorker` starts everything the worker does, against the `chrome`-like
// object it is given (the way the block page takes `api`), and returns at
// once; extension/src/service-worker.ts only calls it with the real `chrome`.
// `api` offers what `ChromeWorkerFake.api` below offers, with Chrome's
// semantics:
//
//   runtime.id, runtime.getURL(path), runtime.lastError,
//   runtime.connectNative(name) -> Port { name, postMessage, disconnect,
//     onMessage, onDisconnect }, runtime.sendMessage(message[, callback]),
//   runtime.onMessage, runtime.onMessageExternal, runtime.onConnect,
//   runtime.onConnectExternal, runtime.onStartup, runtime.onInstalled,
//   declarativeNetRequest.getDynamicRules, .updateDynamicRules (dynamic
//   rules only; see t4-2-dnr.ts for the rule fields the tests evaluate),
//   .isRegexSupported, .MAX_NUMBER_OF_REGEX_RULES,
//   .MAX_NUMBER_OF_DYNAMIC_RULES.
//
// Added for T-4.3's navigation listener (ADR-0027), with the `webNavigation`
// permission and no `tabs` permission:
//
//   webNavigation.onBeforeNavigate, .onCommitted, .onHistoryStateUpdated,
//     .onReferenceFragmentUpdated: events whose listeners get
//     `NavigationDetails` (below); `addListener(listener, filter?)` honors a
//     filter of `{ url: [{ schemes: [...] }] }` only, and throws on any other
//     filter, so that one it cannot judge fails a test loudly.
//   tabs.update(tabId, { url }[, callback]) -> Promise<{ id, url }>.
//
// Added for T-4.5's sweep of open tabs, still with no `tabs` permission:
//
//   tabs.query({}[, callback]) -> Promise<QueriedTab[]>: every tab open in
//     every window, as `openTab` opened them. As in Chrome without the `tabs`
//     permission, a tab's `url` is only given where the extension has host
//     access: http(s) pages (and a `blob:` address of one), plus the
//     extension's own pages; it is absent for every other tab. Only the
//     empty query `{}` is evaluated; any other throws, so that a filter the
//     fake cannot judge fails a test loudly. `tabQueryFailure` makes it
//     reject (or set `lastError`) or throw.
//   tabs.update on a tab that has been closed (`closeTab`, or listed in
//     `closeAfterQuery`, which closes as a query answers) rejects with
//     Chrome's "No tab with id: N." (or sets `lastError`), and is not
//     recorded in `tabUpdates`. A tab `openTab` opened shows the new address
//     once the navigation `tabs.update` starts commits.
//
// Added for T-4.5's repeated sweeps (security review, H1, M1 and L1):
//
//   `refuseToLeave(tabId, times)`: the tab's next `times` updates resolve,
//     and are recorded in `tabUpdates`, but the tab stays where it is and no
//     navigation event fires, as when the page's `beforeunload` prompt makes
//     the user stay (confirmed in Edge).
//   `rejectUpdates(tabId, times)`: the tab's next `times` updates reject
//     with Chrome's "Tabs cannot be edited right now (user may be dragging a
//     tab)." (or set `lastError`), and are not recorded in `tabUpdates`.
//
// Added for T-4.6's heartbeat, with no new permission (`permissions` needs
// none):
//
//   permissions.contains({ origins?, permissions? }[, callback]) ->
//     Promise<boolean>: true only if every origin asked for is one the user
//     grants now (exact match against the fake's `granted`, by
//     default the manifest's `http://*/*` and `https://*/*`), and every API
//     permission asked for is one of the manifest's. Every query is recorded
//     in `permissionQueries`. `permissionFailure` makes it reject (or set
//     `lastError`) or throw.
//   permissions.onAdded, permissions.onRemoved: events whose listeners get
//     `{ origins, permissions }`. `withholdSiteAccess(origins?)` and
//     `grantSiteAccess(origins?)` change what is granted and fire them, as
//     Chrome does when the user changes the extension's site access
//     (Details -> Site access, "On click" or "On specific sites").
//
// The host answers `report_extension` with `ok`, as the service does for a
// host the browser started.
//
// Added for T-6.17's popup requests: `host.answers`, by request type, answers
// a request the host does not answer on its own (`list_blocklists`,
// `add_site`), or in place of its usual answer; and `ask` takes how long the
// page waits for a worker that answers late.
//
// Tests drive navigations with `navigate` (below): a committed navigation
// fires onBeforeNavigate, then onCommitted unless the worker already sent the
// tab elsewhere; it involves no `declarativeNetRequest` request, as when a
// site's own service worker serves the page, or the page changes its address
// with `history.pushState` or a fragment. A tab the worker sends elsewhere
// with `tabs.update` then navigates there, and the events fire for that
// address too.
//
// The worker answers the block page through `runtime.onMessage` with
// `sendResponse`, synchronously or after returning `true` (the contract in
// t4-4-block-page.ts), and pushes with `runtime.sendMessage`, which rejects
// (or sets `lastError`) when no page is open, as Chrome does.
//
// The host speaks the keitora-ipc envelope of docs/architecture.md:
// `{ v: 1, id, kind: "request" | "response" | "event", payload: { type, … } }`.

import { expect, vi } from "vitest";

import { blockedHost } from "../../../src/block-page/block-state";
import {
  DnrFake,
  type DnrRule,
  type ResourceType,
  type Verdict,
} from "./t4-2-dnr";

/** The extension's id in these tests. */
export const EXTENSION_ID = "keitoraworkertestsxxxxxxxxxxxxxx";

/** The native messaging host's name (T-4.1). */
export const HOST_NAME = "io.github.corneliodev.keitora";

/** A fixed "now" for the tests. */
export const NOW = Date.UTC(2026, 11, 18, 9, 0, 0);

/** What Chrome says when the host is not installed. */
export const HOST_NOT_FOUND = "Specified native messaging host not found.";

/** What Chrome says when `sendMessage` finds no page to receive it. */
export const NO_RECEIVER =
  "Could not establish connection. Receiving end does not exist.";

/** The block page, as the redirect must reach it. */
export const BLOCK_PAGE_PATH = "/block-page/index.html";

// ---------------------------------------------------------------------------
// The service's data, as keitora-ipc writes it.

/** A session phase. */
export type ServicePhase = "idle" | "focus" | "short_break" | "long_break";

/** The service's session state (`state` of `State` and `StateChanged`). */
export interface ServiceState {
  phase: ServicePhase;
  cycle: number;
  remaining_ms: number;
  paused: boolean;
  lock: { kind: string; len?: number } | null;
  blocklist_id: string | null;
  preset: {
    focus_min: number;
    short_break_min: number;
    long_break_min: number;
    cycles: number;
  } | null;
  started_at_unix_ms: number | null;
  session_remaining_ms: number | null;
}

/** A blocklist target. */
export type ServiceTarget =
  | { kind: "site"; pattern: string }
  | { kind: "app"; name: string; ids: Record<string, string> };

/** A blocklist, as `get_blocklist` returns it. */
export interface ServiceBlocklist {
  id: string;
  name: string;
  color: string;
  targets: ServiceTarget[];
  exceptions: string[];
  block_during_breaks: boolean;
}

/** The preset of the sessions in these tests. */
export const PRESET = {
  focus_min: 25,
  short_break_min: 5,
  long_break_min: 15,
  cycles: 4,
};

/** No session, as the service reports it. */
export function idleState(): ServiceState {
  return {
    phase: "idle",
    cycle: 0,
    remaining_ms: 0,
    paused: false,
    lock: null,
    blocklist_id: null,
    preset: null,
    started_at_unix_ms: null,
    session_remaining_ms: null,
  };
}

/** A strict focus on the blocklist `work`, unless overridden. */
export function sessionState(
  overrides: Partial<ServiceState> = {},
): ServiceState {
  return {
    phase: "focus",
    cycle: 2,
    remaining_ms: 872_000,
    paused: false,
    lock: { kind: "until_timer_ends" },
    blocklist_id: "work",
    preset: { ...PRESET },
    started_at_unix_ms: NOW - 2_000_000,
    session_remaining_ms: 3_000_000,
    ...overrides,
  };
}

/** A blocklist whose targets are the sites `patterns`. */
export function blocklist(
  id: string,
  patterns: string[],
  overrides: Partial<ServiceBlocklist> = {},
): ServiceBlocklist {
  return {
    id,
    name: `List ${id}`,
    color: "#e5484d",
    targets: patterns.map((pattern) => ({ kind: "site", pattern })),
    exceptions: [],
    block_during_breaks: false,
    ...overrides,
  };
}

/** An application target. */
export function appTarget(name: string, exe: string): ServiceTarget {
  return { kind: "app", name, ids: { windows_exe: exe } };
}

/** A redirect rule as a previous run of the extension may have left it. */
export function persistedRule(id: number, host: string): DnrRule {
  return {
    id,
    priority: 1,
    action: {
      type: "redirect",
      redirect: {
        extensionPath: `${BLOCK_PAGE_PATH}?url=${encodeURIComponent(`https://${host}/`)}`,
      },
    },
    condition: {
      requestDomains: [host],
      resourceTypes: ["main_frame", "sub_frame"],
    },
  };
}

// ---------------------------------------------------------------------------
// Chrome events.

type Listener = (...args: never[]) => unknown;

/** A `chrome.events.Event`. */
export class EventFake<T extends Listener> {
  readonly listeners: T[] = [];

  addListener(listener: T): void {
    this.listeners.push(listener);
  }

  removeListener(listener: T): void {
    const at = this.listeners.indexOf(listener);
    if (at >= 0) {
      this.listeners.splice(at, 1);
    }
  }

  hasListener(listener: T): boolean {
    return this.listeners.includes(listener);
  }

  hasListeners(): boolean {
    return this.listeners.length > 0;
  }
}

/** What a `webNavigation` event tells its listeners. */
export interface NavigationDetails {
  tabId: number;
  /** 0 for the tab's top frame, more for a frame inside it. */
  frameId: number;
  /** -1 for the top frame. */
  parentFrameId: number;
  /** The frame's address, as the browser canonicalizes it (fragment kept). */
  url: string;
  processId: number;
  timeStamp: number;
  frameType: "outermost_frame" | "sub_frame";
  documentLifecycle: "active";
}

type NavigationListener = (details: NavigationDetails) => void;

/** A filter of `webNavigation` events, as far as the fake honors one. */
interface NavigationFilter {
  url: { schemes?: string[] }[];
}

/** A `webNavigation` event, with Chrome's optional `url` filter. */
export class NavigationEventFake {
  readonly listeners: {
    listener: NavigationListener;
    filter: NavigationFilter | undefined;
  }[] = [];

  addListener(listener: NavigationListener, filter?: unknown): void {
    if (filter !== undefined) {
      const urls = (filter as { url?: unknown }).url;
      if (
        Object.keys(filter as object).some((key) => key !== "url") ||
        !Array.isArray(urls) ||
        !urls.every(
          (entry) =>
            typeof entry === "object" &&
            entry !== null &&
            Object.keys(entry as object).every((key) => key === "schemes"),
        )
      ) {
        throw new Error(
          `a webNavigation filter the tests do not evaluate: ${JSON.stringify(filter)}`,
        );
      }
    }
    this.listeners.push({
      listener,
      filter: filter as NavigationFilter | undefined,
    });
  }

  removeListener(listener: NavigationListener): void {
    const at = this.listeners.findIndex((entry) => entry.listener === listener);
    if (at >= 0) {
      this.listeners.splice(at, 1);
    }
  }

  hasListener(listener: NavigationListener): boolean {
    return this.listeners.some((entry) => entry.listener === listener);
  }

  hasListeners(): boolean {
    return this.listeners.length > 0;
  }

  /** Calls every listener whose filter takes the address. */
  dispatch(details: NavigationDetails): void {
    const scheme = new URL(details.url).protocol.slice(0, -1);
    for (const { listener, filter } of [...this.listeners]) {
      const taken =
        filter === undefined ||
        filter.url.some(
          (entry) =>
            entry.schemes === undefined || entry.schemes.includes(scheme),
        );
      if (taken) {
        listener(structuredClone(details));
      }
    }
  }
}

// ---------------------------------------------------------------------------
// The native messaging host.

/** A request the worker sent, as the tests read it. */
export interface SentRequest {
  v: unknown;
  id: string;
  kind: unknown;
  payload: { type: string; [field: string]: unknown };
}

function asRequest(message: unknown): SentRequest | null {
  if (typeof message !== "object" || message === null) {
    return null;
  }
  const { id, payload } = message as { id?: unknown; payload?: unknown };
  if (
    typeof id !== "string" ||
    typeof payload !== "object" ||
    payload === null
  ) {
    return null;
  }
  if (typeof (payload as { type?: unknown }).type !== "string") {
    return null;
  }
  return message as SentRequest;
}

/** One `chrome.runtime.Port` to the host. */
export class NativePortFake {
  /** Every message the worker posted on this port, in order. */
  readonly sent: unknown[] = [];
  readonly onMessage = new EventFake<
    (message: unknown, port: NativePortFake) => void
  >();
  readonly onDisconnect = new EventFake<(port: NativePortFake) => void>();
  /** `Date.now()` when the worker opened the port. */
  readonly openedAt = Date.now();
  /** False once either side has disconnected. */
  connected = true;
  /** Whether the worker itself called `disconnect()`. */
  closedByWorker = false;

  private nextEvent = 1;

  constructor(
    readonly name: string,
    private readonly host: NativeHostFake,
  ) {}

  /** Chrome: posts a message to the host. */
  postMessage(message: unknown): void {
    if (!this.connected) {
      throw new Error("Attempting to use a disconnected port object");
    }
    const copy = structuredClone(message);
    this.sent.push(copy);
    this.host.received(this, copy);
  }

  /** Chrome: closes the port; the caller's own `onDisconnect` does not fire. */
  disconnect(): void {
    this.connected = false;
    this.closedByWorker = true;
  }

  /** The requests the worker sent here, of one type or of any. */
  requests(type?: string): SentRequest[] {
    return this.sent
      .map(asRequest)
      .filter((request): request is SentRequest => request !== null)
      .filter((request) => type === undefined || request.payload.type === type);
  }

  /** The last request of a type; fails the test if there is none. */
  last(type: string): SentRequest {
    const found = this.requests(type).at(-1);
    if (found === undefined) {
      throw new Error(`the worker sent no ${type} on this port`);
    }
    return found;
  }

  /** Delivers any frame to the worker, as the host would. */
  deliver(frame: unknown): void {
    if (!this.connected) {
      return;
    }
    for (const listener of [...this.onMessage.listeners]) {
      listener(structuredClone(frame), this);
    }
  }

  /** Answers a request (or an id) with a response payload. */
  respond(request: SentRequest | string, payload: unknown): void {
    const id = typeof request === "string" ? request : request.id;
    this.deliver({ v: 1, id, kind: "response", payload });
  }

  /** Sends an event. */
  emit(payload: unknown): void {
    this.deliver({ v: 1, id: `e-${this.nextEvent}`, kind: "event", payload });
    this.nextEvent += 1;
  }

  /** The host goes away: `onDisconnect` fires with `lastError` set. */
  drop(lastError: string | undefined = "Native host has exited."): void {
    if (!this.connected) {
      return;
    }
    this.connected = false;
    this.host.setLastError(lastError);
    for (const listener of [...this.onDisconnect.listeners]) {
      listener(this);
    }
    this.host.setLastError(undefined);
  }
}

/** How the host answers `get_blocklist` for one id. */
export type BlocklistReply =
  | { kind: "list"; blocklist: unknown }
  | { kind: "payload"; payload: unknown }
  | { kind: "silent" };

/**
 * The native messaging host, with the service behind it. By default it
 * answers as the service would: `subscribed`, the current `state`, and the
 * blocklists it serves (`not_found` for others). Each answer can be replaced.
 */
export class NativeHostFake {
  /** Every port the worker opened, in order. */
  readonly ports: NativePortFake[] = [];
  /** Every name passed to `connectNative`. */
  readonly names: string[] = [];
  /** `Date.now()` of every `connectNative` call. */
  readonly connectTimes: number[] = [];
  /** How many of the next connections fail as if the host were missing. */
  failConnections = 0;
  /** Whether `connectNative` throws instead of returning a port. */
  throwOnConnect = false;
  /** Whether the host answers on its own; when false, tests answer. */
  autoAnswer = true;
  /** The state the service reports. */
  state: unknown = idleState();
  /** Replaces the `state` answer to `get_state` (`silent`: no answer). */
  stateReply:
    | { kind: "state" }
    | { kind: "payload"; payload: unknown }
    | {
        kind: "silent";
      } = { kind: "state" };
  /**
   * Answers to the requests of a type, before any other answer; `undefined`
   * is no answer.
   */
  readonly answers = new Map<
    string,
    (payload: SentRequest["payload"]) => unknown
  >();
  /** How `get_blocklist` is answered, by id. */
  readonly blocklists = new Map<string, BlocklistReply>();

  constructor(readonly setLastError: (message: string | undefined) => void) {}

  /** The latest port; fails the test if the worker never connected. */
  get port(): NativePortFake {
    const port = this.ports.at(-1);
    if (port === undefined) {
      throw new Error("the worker never called connectNative");
    }
    return port;
  }

  /** Ports neither side has closed. */
  get openPorts(): NativePortFake[] {
    return this.ports.filter((port) => port.connected);
  }

  /** Every request the worker sent, on every port. */
  allRequests(type?: string): SentRequest[] {
    return this.ports.flatMap((port) => port.requests(type));
  }

  /** Every message the worker posted, on every port. */
  allSent(): unknown[] {
    return this.ports.flatMap((port) => port.sent);
  }

  /** Serves a blocklist to `get_blocklist`. */
  serve(list: ServiceBlocklist | unknown, id?: string): void {
    const key = id ?? (list as { id: string }).id;
    this.blocklists.set(key, { kind: "list", blocklist: list });
  }

  /** Answers `get_blocklist {id}` with any payload (an error, say). */
  replyToBlocklist(id: string, payload: unknown): void {
    this.blocklists.set(id, { kind: "payload", payload });
  }

  /** Never answers `get_blocklist {id}`. */
  ignoreBlocklist(id: string): void {
    this.blocklists.set(id, { kind: "silent" });
  }

  /** The service's state changes: `state_changed` on the open port. */
  setState(state: unknown): void {
    this.state = state;
    this.ifOpen((port) => {
      port.emit({ type: "state_changed", state });
    });
  }

  /** A blocklist changes: `blocklist_changed {id}` on the open port. */
  changeBlocklist(list: ServiceBlocklist): void {
    this.serve(list);
    this.notifyBlocklistChanged(list.id);
  }

  /** Sends `blocklist_changed {id}` without changing what is served. */
  notifyBlocklistChanged(id: string): void {
    this.ifOpen((port) => {
      port.emit({ type: "blocklist_changed", id });
    });
  }

  /** Chrome's `connectNative`. */
  connect(name: string): NativePortFake {
    this.names.push(name);
    this.connectTimes.push(Date.now());
    if (this.throwOnConnect) {
      throw new Error("Error connecting to native messaging host.");
    }
    const port = new NativePortFake(name, this);
    this.ports.push(port);
    if (name !== HOST_NAME) {
      queueMicrotask(() => {
        port.drop(HOST_NOT_FOUND);
      });
    } else if (this.failConnections > 0) {
      this.failConnections -= 1;
      queueMicrotask(() => {
        port.drop(HOST_NOT_FOUND);
      });
    }
    return port;
  }

  /** A message from the worker reached the host. */
  received(port: NativePortFake, message: unknown): void {
    if (!this.autoAnswer) {
      return;
    }
    const request = asRequest(message);
    if (request === null) {
      return;
    }
    const reply = this.replyTo(request);
    if (reply === undefined) {
      return;
    }
    queueMicrotask(() => {
      port.respond(request, reply);
    });
  }

  private replyTo(request: SentRequest): unknown {
    const answer = this.answers.get(request.payload.type);
    if (answer !== undefined) {
      return answer(request.payload);
    }
    switch (request.payload.type) {
      case "subscribe":
        return { type: "subscribed" };
      case "report_extension":
        return { type: "ok" };
      case "get_state":
        if (this.stateReply.kind === "silent") {
          return undefined;
        }
        return this.stateReply.kind === "payload"
          ? this.stateReply.payload
          : { type: "state", state: this.state };
      case "get_blocklist": {
        const id = request.payload.id;
        const reply =
          typeof id === "string" ? this.blocklists.get(id) : undefined;
        if (reply === undefined) {
          return { type: "error", error: { code: "not_found" } };
        }
        if (reply.kind === "silent") {
          return undefined;
        }
        return reply.kind === "payload"
          ? reply.payload
          : { type: "blocklist", blocklist: reply.blocklist };
      }
      default:
        return { type: "error", error: { code: "not_permitted" } };
    }
  }

  private ifOpen(action: (port: NativePortFake) => void): void {
    const port = this.ports.at(-1);
    if (port?.connected === true) {
      action(port);
    }
  }
}

// ---------------------------------------------------------------------------
// The `chrome` object.

/** A `runtime.MessageSender`. */
export interface Sender {
  id?: string;
  url?: string;
  origin?: string;
  tab?: { id: number; url?: string };
  frameId?: number;
}

type MessageListener = (
  message: unknown,
  sender: Sender,
  sendResponse: (response?: unknown) => void,
) => unknown;

/** What came back to a message sent to the worker. */
export interface Answer {
  /** Whether `sendResponse` was called while the channel was open. */
  answered: boolean;
  /** What it was called with. */
  response: unknown;
}

/** A block page open in a tab, as the worker sees it as a sender. */
export function blockPageSender(blockedUrl = "https://reddit.com/"): Sender {
  const url = `chrome-extension://${EXTENSION_ID}${BLOCK_PAGE_PATH}?url=${encodeURIComponent(blockedUrl)}`;
  return {
    id: EXTENSION_ID,
    url,
    origin: `chrome-extension://${EXTENSION_ID}`,
    tab: { id: 7, url },
    frameId: 0,
  };
}

/** What `webNavigation` reports of a navigation of a tab to `url`. */
function navigationDetails(
  url: string,
  tabId: number,
  frameId: number,
): NavigationDetails {
  return {
    tabId,
    frameId,
    parentFrameId: frameId === 0 ? -1 : 0,
    url: new URL(url).href,
    processId: 4,
    timeStamp: Date.now(),
    frameType: frameId === 0 ? "outermost_frame" : "sub_frame",
    documentLifecycle: "active",
  };
}

/** A tab open in the browser, as a test opens it with `openTab`. */
export interface OpenTab {
  id: number;
  windowId: number;
  /** Its top frame's address, as the browser canonicalizes it. */
  url: string;
}

/** What `tabs.query` tells the worker of a tab, with no `tabs` permission. */
export interface QueriedTab {
  id: number;
  windowId: number;
  index: number;
  active: boolean;
  status: "complete";
  discarded: false;
  /** Only where the extension has host access; see the header. */
  url?: string;
}

/** Whether the extension may read the address of a tab at `url`. */
function urlVisible(url: string): boolean {
  if (url.startsWith(`chrome-extension://${EXTENSION_ID}/`)) {
    return true;
  }
  try {
    const parsed = new URL(url);
    if (parsed.protocol === "http:" || parsed.protocol === "https:") {
      return true;
    }
    // A blob: address belongs to the origin that made it.
    return parsed.protocol === "blob:" && /^https?:\/\//.test(parsed.origin);
  } catch {
    return false;
  }
}

/** A tab's address as the browser reports it: canonical when it parses. */
function canonicalTabUrl(url: string): string {
  try {
    return new URL(url).href;
  } catch {
    return url;
  }
}

/** The host access the manifest asks for (`host_permissions`). */
export const SITE_ORIGINS = ["http://*/*", "https://*/*"] as const;

/** The API permissions the manifest asks for (`permissions`). */
const MANIFEST_PERMISSIONS = [
  "declarativeNetRequestWithHostAccess",
  "nativeMessaging",
  "webNavigation",
];

/** What `permissions.onAdded` and `onRemoved` tell their listeners. */
export interface PermissionsChange {
  origins: string[];
  permissions: string[];
}

/** The `chrome` APIs the service worker is given. */
export class ChromeWorkerFake {
  /**
   * The text on the toolbar icon (T-6.16). The browser keeps it after the
   * worker that set it is gone, so a test can leave one before launching.
   */
  badge = "";
  /** Whether `action.setBadgeText` rejects. */
  badgeFails = false;
  readonly host: NativeHostFake;
  readonly dnr: DnrFake;
  /** The host access the user grants now; all of it unless a test changes it. */
  readonly granted = new Set<string>(SITE_ORIGINS);
  /** What the worker passed to every `permissions.contains`, in order. */
  readonly permissionQueries: unknown[] = [];
  /** How `permissions.contains` fails, if it does. */
  permissionFailure: "reject" | "throw" | null = null;
  readonly onPermissionsAdded = new EventFake<
    (change: PermissionsChange) => void
  >();
  readonly onPermissionsRemoved = new EventFake<
    (change: PermissionsChange) => void
  >();
  /** Every message the worker passed to `runtime.sendMessage`, in order. */
  readonly pushes: unknown[] = [];
  /** Whether a page of the extension is open to receive `sendMessage`. */
  pageOpen = false;

  readonly onMessage = new EventFake<MessageListener>();
  readonly onMessageExternal = new EventFake<MessageListener>();
  readonly onConnect = new EventFake<(port: unknown) => void>();
  readonly onConnectExternal = new EventFake<(port: unknown) => void>();
  readonly onStartup = new EventFake<() => void>();
  readonly onInstalled = new EventFake<(details: unknown) => void>();

  readonly onBeforeNavigate = new NavigationEventFake();
  readonly onCommitted = new NavigationEventFake();
  readonly onHistoryStateUpdated = new NavigationEventFake();
  readonly onReferenceFragmentUpdated = new NavigationEventFake();
  /** Every `tabs.update` the worker made, in order. */
  readonly tabUpdates: { tabId: number; url: string }[] = [];
  /** The tabs open in the browser, in every window (`openTab`). */
  readonly openTabs: OpenTab[] = [];
  /** What the worker passed to every `tabs.query`, in order. */
  readonly tabQueries: unknown[] = [];
  /** How `tabs.query` fails, if it does: rejecting, or throwing at once. */
  tabQueryFailure: "reject" | "throw" | null = null;
  /** Tabs that close as the next `tabs.query` answers. */
  readonly closeAfterQuery = new Set<number>();
  /** Tabs that have been closed. */
  readonly closedTabs = new Set<number>();
  /** How many more updates each tab resolves without leaving its page. */
  private readonly staying = new Map<number, number>();
  /** How many more updates of each tab reject. */
  private readonly rejecting = new Map<number, number>();

  readonly api: {
    runtime: {
      readonly id: string;
      readonly lastError: { message: string } | undefined;
      getURL(path: string): string;
      connectNative(application: string): NativePortFake;
      sendMessage(
        message: unknown,
        callback?: (response?: unknown) => void,
      ): Promise<unknown> | undefined;
      onMessage: EventFake<MessageListener>;
      onMessageExternal: EventFake<MessageListener>;
      onConnect: EventFake<(port: unknown) => void>;
      onConnectExternal: EventFake<(port: unknown) => void>;
      onStartup: EventFake<() => void>;
      onInstalled: EventFake<(details: unknown) => void>;
    };
    declarativeNetRequest: DnrFake["api"];
    action: {
      setBadgeText(details: { text: string }): Promise<void>;
      setBadgeBackgroundColor(details: unknown): Promise<void>;
      setBadgeTextColor(details: unknown): Promise<void>;
    };
    webNavigation: {
      onBeforeNavigate: NavigationEventFake;
      onCommitted: NavigationEventFake;
      onHistoryStateUpdated: NavigationEventFake;
      onReferenceFragmentUpdated: NavigationEventFake;
    };
    tabs: {
      query(
        queryInfo: unknown,
        callback?: (tabs?: QueriedTab[]) => void,
      ): Promise<QueriedTab[]> | undefined;
      update(
        tabId: number,
        properties: { url?: string },
        callback?: (tab?: { id: number; url: string }) => void,
      ): Promise<{ id: number; url: string }> | undefined;
    };
    permissions: {
      contains(
        permissions: unknown,
        callback?: (result?: boolean) => void,
      ): Promise<boolean> | undefined;
      onAdded: EventFake<(change: PermissionsChange) => void>;
      onRemoved: EventFake<(change: PermissionsChange) => void>;
    };
  };

  private lastError: { message: string } | undefined;
  /** The tabs sent elsewhere during the navigation `navigate` is firing. */
  private readonly sentAway = new Set<number>();

  constructor() {
    const setLastError = (message: string | undefined): void => {
      this.lastError = message === undefined ? undefined : { message };
    };
    this.host = new NativeHostFake(setLastError);
    this.dnr = new DnrFake(EXTENSION_ID, setLastError);
    const currentLastError = (): { message: string } | undefined =>
      this.lastError;
    this.api = {
      runtime: {
        id: EXTENSION_ID,
        get lastError() {
          return currentLastError();
        },
        getURL: (path) =>
          `chrome-extension://${EXTENSION_ID}/${path.replace(/^\//, "")}`,
        connectNative: (application) => this.host.connect(application),
        sendMessage: (message, callback) => this.send(message, callback),
        onMessage: this.onMessage,
        onMessageExternal: this.onMessageExternal,
        onConnect: this.onConnect,
        onConnectExternal: this.onConnectExternal,
        onStartup: this.onStartup,
        onInstalled: this.onInstalled,
      },
      declarativeNetRequest: this.dnr.api,
      action: {
        setBadgeText: (details) => {
          if (this.badgeFails) {
            return Promise.reject(new Error("setBadgeText failed"));
          }
          // The badge of every tab: one set for a single tab would leave
          // the others with the old text.
          if (Object.keys(details).join() !== "text") {
            throw new Error(`setBadgeText ${JSON.stringify(details)}`);
          }
          this.badge = details.text;
          return Promise.resolve();
        },
        setBadgeBackgroundColor: () => Promise.resolve(),
        setBadgeTextColor: () => Promise.resolve(),
      },
      webNavigation: {
        onBeforeNavigate: this.onBeforeNavigate,
        onCommitted: this.onCommitted,
        onHistoryStateUpdated: this.onHistoryStateUpdated,
        onReferenceFragmentUpdated: this.onReferenceFragmentUpdated,
      },
      tabs: {
        query: (queryInfo, callback) => this.queryTabs(queryInfo, callback),
        update: (tabId, properties, callback) =>
          this.updateTab(tabId, properties, callback),
      },
      permissions: {
        contains: (permissions, callback) =>
          this.containsPermissions(permissions, callback),
        onAdded: this.onPermissionsAdded,
        onRemoved: this.onPermissionsRemoved,
      },
    };
  }

  /**
   * The user withholds the extension's access to `origins` (both of the
   * manifest's unless given), and `permissions.onRemoved` fires.
   */
  withholdSiteAccess(origins: readonly string[] = SITE_ORIGINS): void {
    for (const origin of origins) {
      this.granted.delete(origin);
    }
    const change = { origins: [...origins], permissions: [] };
    for (const listener of [...this.onPermissionsRemoved.listeners]) {
      listener(structuredClone(change));
    }
  }

  /**
   * The user gives the extension access to `origins` (both of the
   * manifest's unless given), and `permissions.onAdded` fires.
   */
  grantSiteAccess(origins: readonly string[] = SITE_ORIGINS): void {
    for (const origin of origins) {
      this.granted.add(origin);
    }
    const change = { origins: [...origins], permissions: [] };
    for (const listener of [...this.onPermissionsAdded.listeners]) {
      listener(structuredClone(change));
    }
  }

  private containsPermissions(
    query: unknown,
    callback?: (result?: boolean) => void,
  ): Promise<boolean> | undefined {
    this.permissionQueries.push(structuredClone(query));
    if (this.permissionFailure === "throw") {
      throw new Error("permissions.contains: extension context invalidated");
    }
    const failure =
      this.permissionFailure === "reject"
        ? "permissions.contains failed"
        : undefined;
    const { origins = [], permissions = [] } = (query ?? {}) as {
      origins?: unknown[];
      permissions?: unknown[];
    };
    const result =
      origins.every(
        (origin) => typeof origin === "string" && this.granted.has(origin),
      ) &&
      permissions.every(
        (name) =>
          typeof name === "string" && MANIFEST_PERMISSIONS.includes(name),
      );
    if (callback !== undefined) {
      void Promise.resolve().then(() => {
        if (failure !== undefined) {
          this.lastError = { message: failure };
        }
        callback(failure === undefined ? result : undefined);
        this.lastError = undefined;
      });
      return undefined;
    }
    return failure === undefined
      ? Promise.resolve(result)
      : Promise.reject(new Error(failure));
  }

  /** A tab at `url` is open in window `windowId` (1 unless given). */
  openTab(url: string, id: number, windowId = 1): void {
    this.openTabs.push({ id, windowId, url: canonicalTabUrl(url) });
  }

  /** The tab `id` is closed: it is gone from queries and cannot be updated. */
  closeTab(id: number): void {
    const at = this.openTabs.findIndex((tab) => tab.id === id);
    if (at >= 0) {
      this.openTabs.splice(at, 1);
    }
    this.closedTabs.add(id);
  }

  /**
   * The tab's next `times` updates resolve but leave it where it is, as when
   * its page's `beforeunload` prompt makes the user stay.
   */
  refuseToLeave(tabId: number, times = 1): void {
    this.staying.set(tabId, times);
  }

  /**
   * The tab's next `times` updates reject, as when the user is dragging a
   * tab.
   */
  rejectUpdates(tabId: number, times = 1): void {
    this.rejecting.set(tabId, times);
  }

  /** Takes one from `tabId`'s count in `counts`; whether there was one. */
  private static takeOne(counts: Map<number, number>, tabId: number): boolean {
    const left = counts.get(tabId) ?? 0;
    if (left <= 0) {
      return false;
    }
    counts.set(tabId, left - 1);
    return true;
  }

  private queryTabs(
    queryInfo: unknown,
    callback?: (tabs?: QueriedTab[]) => void,
  ): Promise<QueriedTab[]> | undefined {
    this.tabQueries.push(structuredClone(queryInfo));
    if (
      typeof queryInfo !== "object" ||
      queryInfo === null ||
      Object.keys(queryInfo).length > 0
    ) {
      throw new Error(
        `a tabs.query the tests do not evaluate: ${JSON.stringify(queryInfo)}`,
      );
    }
    if (this.tabQueryFailure === "throw") {
      throw new Error("Tabs cannot be queried right now.");
    }
    const failure =
      this.tabQueryFailure === "reject"
        ? "Tabs cannot be queried right now."
        : undefined;
    const tabs = this.openTabs.map((tab, index): QueriedTab => {
      const queried: QueriedTab = {
        id: tab.id,
        windowId: tab.windowId,
        index,
        active: index === 0,
        status: "complete",
        discarded: false,
      };
      if (urlVisible(tab.url)) {
        queried.url = tab.url;
      }
      return queried;
    });
    if (failure === undefined) {
      for (const id of this.closeAfterQuery) {
        this.closeTab(id);
      }
      this.closeAfterQuery.clear();
    }
    if (callback !== undefined) {
      void Promise.resolve().then(() => {
        if (failure !== undefined) {
          this.lastError = { message: failure };
        }
        callback(failure === undefined ? tabs : undefined);
        this.lastError = undefined;
      });
      return undefined;
    }
    return failure === undefined
      ? Promise.resolve(tabs)
      : Promise.reject(new Error(failure));
  }

  /** The addresses the worker sent `tabId` to, in order. */
  tabSentTo(tabId: number): string[] {
    return this.tabUpdates
      .filter((update) => update.tabId === tabId)
      .map((update) => update.url);
  }

  /**
   * The tab `tabId` goes to `url` in its top frame (`frameId` 0) or in a
   * frame inside it, and the worker's listeners hear of it:
   *
   * - `commit`: a navigation the browser carries out without a
   *   `declarativeNetRequest` request, as when the site's own service worker
   *   serves it: onBeforeNavigate, then onCommitted unless the worker sent
   *   the tab elsewhere meanwhile.
   * - `history`: the page changes its address with `history.pushState`
   *   (onHistoryStateUpdated).
   * - `fragment`: only the fragment changes (onReferenceFragmentUpdated).
   *
   * The address is canonicalized as the browser reports it.
   */
  async navigate(
    url: string,
    how: "commit" | "history" | "fragment" = "commit",
    { tabId = 1, frameId = 0 }: { tabId?: number; frameId?: number } = {},
  ): Promise<void> {
    const details = navigationDetails(url, tabId, frameId);
    if (how === "history") {
      this.onHistoryStateUpdated.dispatch(details);
    } else if (how === "fragment") {
      this.onReferenceFragmentUpdated.dispatch(details);
    } else {
      this.sentAway.delete(tabId);
      this.onBeforeNavigate.dispatch(details);
      await settle();
      if (!this.sentAway.has(tabId)) {
        this.onCommitted.dispatch(details);
      }
    }
    await settle();
  }

  private updateTab(
    tabId: number,
    properties: { url?: string },
    callback?: (tab?: { id: number; url: string }) => void,
  ): Promise<{ id: number; url: string }> | undefined {
    const url = properties.url;
    if (typeof url !== "string") {
      throw new Error("tabs.update without a url is not one the tests use");
    }
    const refusal = this.closedTabs.has(tabId)
      ? `No tab with id: ${tabId}.`
      : ChromeWorkerFake.takeOne(this.rejecting, tabId)
        ? "Tabs cannot be edited right now (user may be dragging a tab)."
        : undefined;
    if (refusal !== undefined) {
      if (callback !== undefined) {
        void Promise.resolve().then(() => {
          this.lastError = { message: refusal };
          callback(undefined);
          this.lastError = undefined;
        });
        return undefined;
      }
      return Promise.reject(new Error(refusal));
    }
    this.tabUpdates.push({ tabId, url });
    if (this.tabUpdates.length > 50) {
      throw new Error(`more than 50 tab updates: ${JSON.stringify(url)}`);
    }
    if (ChromeWorkerFake.takeOne(this.staying, tabId)) {
      // The page keeps the tab: the update resolves, and nothing navigates.
      const current = this.openTabs.find((entry) => entry.id === tabId);
      const kept = { id: tabId, url: current?.url ?? url };
      if (callback !== undefined) {
        void Promise.resolve().then(() => {
          callback({ ...kept });
        });
        return undefined;
      }
      return Promise.resolve({ ...kept });
    }
    this.sentAway.add(tabId);
    const tab = { id: tabId, url };
    // The tab then loads the new address, which the listeners hear of too.
    void Promise.resolve().then(() => {
      const details = navigationDetails(url, tabId, 0);
      this.onBeforeNavigate.dispatch(details);
      const open = this.openTabs.find((entry) => entry.id === tabId);
      if (open !== undefined) {
        open.url = canonicalTabUrl(url);
      }
      this.onCommitted.dispatch(details);
    });
    if (callback !== undefined) {
      void Promise.resolve().then(() => {
        callback({ ...tab });
      });
      return undefined;
    }
    return Promise.resolve({ ...tab });
  }

  /**
   * Sends a message to the worker as a page of the extension would, and waits
   * for its answer, for `waitMs` of the faked clock if given. As in Chrome, the
   * channel closes after the listeners run unless one of them returned `true`.
   */
  async ask(
    message: unknown,
    sender: Sender = blockPageSender(),
    waitMs = 0,
  ): Promise<Answer> {
    let open = true;
    let answered = false;
    let response: unknown;
    const sendResponse = (value?: unknown): void => {
      if (!open || answered) {
        return;
      }
      answered = true;
      response = structuredClone(value);
    };
    let keepOpen = false;
    for (const listener of [...this.onMessage.listeners]) {
      if (listener(structuredClone(message), sender, sendResponse) === true) {
        keepOpen = true;
      }
    }
    if (!keepOpen) {
      open = false;
    }
    await settle();
    if (waitMs > 0) {
      await elapse(waitMs);
    }
    open = false;
    return { answered, response };
  }

  /**
   * What the browser does now with a request for `url`, made inside
   * `frames` (top frame first) if given.
   */
  verdict(
    url: string,
    type: ResourceType = "main_frame",
    frames: readonly string[] = [],
  ): Verdict {
    return this.dnr.verdict(url, type, frames);
  }

  private send(
    message: unknown,
    callback?: (response?: unknown) => void,
  ): Promise<unknown> | undefined {
    this.pushes.push(structuredClone(message));
    if (callback !== undefined) {
      void Promise.resolve().then(() => {
        if (!this.pageOpen) {
          this.lastError = { message: NO_RECEIVER };
        }
        callback(undefined);
        this.lastError = undefined;
      });
      return undefined;
    }
    return this.pageOpen
      ? Promise.resolve(undefined)
      : Promise.reject(new Error(NO_RECEIVER));
  }
}

// ---------------------------------------------------------------------------
// Running the worker.

/** Lets pending work run without moving the faked clock. */
export async function settle(): Promise<void> {
  for (let round = 0; round < 25; round += 1) {
    if (vi.isFakeTimers()) {
      await vi.advanceTimersByTimeAsync(0);
    } else {
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
  }
}

/** Moves the faked clock on by `ms`, letting everything due run. */
export async function elapse(ms: number): Promise<void> {
  await vi.advanceTimersByTimeAsync(ms);
  await settle();
}

/**
 * Starts the real worker against `chrome`, from a fresh copy of its module,
 * and lets its first round of work run.
 */
export async function launchWorker(chrome: ChromeWorkerFake): Promise<void> {
  vi.resetModules();
  const { startWorker } = await import("../../../src/worker/worker");
  // The fake offers the subset of `chrome` the worker uses, typed loosely; the
  // worker's own declarations may be narrower (literal unions), so the one
  // boundary between them is cast here.
  startWorker(chrome.api as unknown as Parameters<typeof startWorker>[0]);
  await settle();
}

/**
 * Starts the worker with the service in a strict focus on `list`, and checks
 * that the list is enforced before the test goes on.
 */
export async function launchBlocking(
  chrome: ChromeWorkerFake,
  list: ServiceBlocklist,
  state: ServiceState = sessionState({ blocklist_id: list.id }),
): Promise<void> {
  chrome.host.state = state;
  chrome.host.serve(list);
  await launchWorker(chrome);
}

// ---------------------------------------------------------------------------
// Assertions on what the browser would do.

/**
 * A host as the block page may name it: without the trailing dots the
 * matcher ignores, and an IPv4-mapped IPv6 address in its IPv4 form, which
 * the matcher takes for the same host.
 */
function comparableHost(host: string): string {
  const bare = host.replace(/\.+$/, "");
  const mapped = /^\[::ffff:([0-9a-f]{1,4}):([0-9a-f]{1,4})\]$/.exec(bare);
  if (mapped === null) {
    return bare;
  }
  const high = Number.parseInt(mapped[1] ?? "", 16);
  const low = Number.parseInt(mapped[2] ?? "", 16);
  return [
    Math.floor(high / 256),
    high % 256,
    Math.floor(low / 256),
    low % 256,
  ].join(".");
}

/**
 * Whether the block page may name `shown` for a request to `requested`: the
 * request's own host, or a domain it is a subdomain of (the host of the
 * pattern that blocked it, as a rule that redirects to a fixed address
 * names it), never a bare top-level domain or another site. Both are
 * compared as `comparableHost` gives them.
 */
function namesTheBlockedSite(shown: string, requested: string): boolean {
  if (shown === requested) {
    return true;
  }
  const isAddress = /^[0-9.]+$/.test(shown) || shown.startsWith("[");
  return !isAddress && shown.includes(".") && requested.endsWith(`.${shown}`);
}

/**
 * Checks that a request for `url` (inside `frames`, top first, if given)
 * lands on the extension's block page, and that the page, reading its own
 * address with `blockedHost()` (T-4.4), names the host of the request or a
 * domain above it (the blocking pattern's host), trailing dots aside.
 *
 * T-4.3 relaxed this from "the host of the request" (2026-12-21): Chrome
 * refuses a regex much past 120 characters, so a worker may redirect a path
 * target with a fixed `extensionPath` that names the pattern's host instead
 * of a `regexSubstitution` that copies the request's.
 */
export function expectBlocked(
  chrome: ChromeWorkerFake,
  url: string,
  type: ResourceType = "main_frame",
  frames: readonly string[] = [],
): void {
  const verdict = chrome.verdict(url, type, frames);
  expect(verdict.kind, `${type} ${url} should be redirected`).toBe("redirect");
  if (verdict.kind !== "redirect") {
    return;
  }
  expectBlockPageFor(verdict.to, url);
}

/**
 * Checks that `address` is the extension's block page and that the page,
 * reading it with `blockedHost()` (T-4.4), names the host of `url` or a
 * domain above it, trailing dots aside, and nothing of its path, query or
 * fragment.
 */
function expectBlockPageFor(address: string, url: string): void {
  const target = new URL(address);
  expect(target.protocol, address).toBe("chrome-extension:");
  expect(target.host, address).toBe(EXTENSION_ID);
  expect(target.pathname, address).toBe(BLOCK_PAGE_PATH);
  const shown = blockedHost(target.search);
  expect(shown, `the block page names no host for ${address}`).not.toBe(null);
  const shownHost = comparableHost(new URL(`http://${shown ?? ""}/`).hostname);
  const requestHost = comparableHost(new URL(url).hostname);
  expect(
    namesTheBlockedSite(shownHost, requestHost),
    `${address} names ${shownHost} for a request to ${requestHost}`,
  ).toBe(true);
}

/**
 * Checks that a request for `url` (inside `frames`, top first, if given)
 * reaches the site: no rule blocks or redirects it to a page of the
 * extension, though an `allow` rule may match it.
 */
export function expectNotBlocked(
  chrome: ChromeWorkerFake,
  url: string,
  type: ResourceType = "main_frame",
  frames: readonly string[] = [],
): void {
  const verdict = chrome.verdict(url, type, frames);
  expect(
    ["none", "allow"],
    `${type} ${url}: ${JSON.stringify(verdict)}`,
  ).toContain(verdict.kind);
}

/** Checks that the worker left no dynamic rule in place. */
export function expectNoRules(chrome: ChromeWorkerFake): void {
  expect(chrome.dnr.current).toEqual([]);
}

/**
 * Checks that the worker sent the tab `tabId` (1 unless given), which went to
 * `url`, to the block page, naming its host as {@link expectBlocked} does.
 */
export function expectTabBlocked(
  chrome: ChromeWorkerFake,
  url: string,
  tabId = 1,
): void {
  const sent = chrome.tabSentTo(tabId);
  expect(
    sent.length,
    `tab ${tabId} at ${url} should be sent to the block page`,
  ).toBeGreaterThan(0);
  const last = sent.at(-1);
  if (last !== undefined) {
    expectBlockPageFor(last, url);
  }
}

/** Checks that the worker never sent the tab `tabId` (1 unless given) anywhere. */
export function expectTabNotBlocked(
  chrome: ChromeWorkerFake,
  url: string,
  tabId = 1,
): void {
  expect(chrome.tabSentTo(tabId), `tab ${tabId} at ${url}`).toEqual([]);
}

// ---------------------------------------------------------------------------
// Failures that escape the worker.

/**
 * Collects what escapes the worker without being handled until `stop` is
 * called: rejected promises nobody caught and exceptions thrown from a
 * callback. Leaves real time running for a moment first, so that Node
 * reports them.
 */
export function watchForEscapes(): { stop: () => Promise<unknown[]> } {
  const escaped: unknown[] = [];
  const record = (reason: unknown): void => {
    escaped.push(reason);
  };
  process.on("unhandledRejection", record);
  process.on("uncaughtException", record);
  return {
    stop: async () => {
      vi.useRealTimers();
      await new Promise((resolve) => setTimeout(resolve, 10));
      process.off("unhandledRejection", record);
      process.off("uncaughtException", record);
      return escaped;
    },
  };
}
