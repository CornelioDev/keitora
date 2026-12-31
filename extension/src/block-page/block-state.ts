// SPDX-License-Identifier: MIT OR Apache-2.0

// The block page's reasoning, with no browser in it: what the page may
// believe, and how it turns that into the strings it shows. Everything here
// comes from outside the page (the address of the site that was blocked, a
// state from a service worker the page cannot verify), so every function here
// treats its input as untrusted.

/** The block page's path in the extension. */
export const BLOCK_PAGE_PATH = "block-page/index.html";

/** Message type of the state contract, for the request and for the pushes. */
export const BLOCK_STATE = "keitora:block-state";

/** Phase of the session that is blocking the site. */
export type Phase = "focus" | "short_break" | "long_break";

/** The session state the block page shows. */
export interface BlockState {
  /** Phase that is blocking the site. */
  phase: Phase;
  /** 1-based number of the current cycle. */
  cycle: number;
  /** Total cycles of the session. */
  cycles: number;
  /** Milliseconds left in the current phase at `asOf`. */
  remainingMs: number;
  /** `Date.now()` on the service worker when it read the state. */
  asOf: number;
  /** Whether the session cannot be stopped early (strict mode). */
  strict: boolean;
  /** Epoch milliseconds when the strict lock ends, `null` when not strict. */
  strictEndsAt: number | null;
  /**
   * Whether the session is paused: the time left then stands still. A
   * state without the field is running.
   */
  paused: boolean;
}

/**
 * Why the worker has no state to show, when it says (T-4.6, #252): the
 * service says no session is running, one is running but its break does not
 * block (T-6.13), or the worker has no state from the service at all. The
 * worker says `idle` and `break` only once the browser's blocking rules are
 * gone.
 */
export type NoStateReason = "idle" | "break" | "unreachable";

/**
 * The reason a state message gives for having no state, or `null` when it
 * gives none the page knows. A reason next to a state counts for nothing, also
 * when the page cannot read that state: it may be a session that blocks.
 */
export function parseReason(message: unknown): NoStateReason | null {
  if (!isRecord(message) || message.state !== null) {
    return null;
  }
  const { reason } = message;
  return reason === "idle" || reason === "break" || reason === "unreachable"
    ? reason
    : null;
}

/** Whether a reason means that nothing blocks the site now. */
export function isUnblocked(reason: NoStateReason | null): boolean {
  return reason === "idle" || reason === "break";
}

/**
 * The most cycles a state may claim. It is a sanity bound, well above what the
 * engine allows (keitora-core's `MAX_CYCLES`, 8), so that the page never shows
 * an absurd number, yet does not go blank if the engine allows a few more.
 */
export const MAX_CYCLES = 99;

/**
 * The longest a phase may claim to have left: a day. The engine's longest
 * phase is 120 minutes (`MAX_FOCUS_MIN`); anything beyond a day is a broken
 * state, not a long phase.
 */
export const MAX_REMAINING_MS = 24 * 60 * 60 * 1000;

/** The longest host name DNS allows, which the URL parser does not enforce. */
export const MAX_HOST_LENGTH = 253;

/** Whether `value` is an object whose fields can be read. */
export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

/** Whether `value` names a phase of a session. */
export function isPhase(value: unknown): value is Phase {
  return value === "focus" || value === "short_break" || value === "long_break";
}

/** Whether `value` is a number a page can compute with. */
export function isFiniteNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

/** Whether `value` is a cycle, or a number of cycles, that a page may show. */
export function isCount(value: unknown): value is number {
  return (
    isFiniteNumber(value) &&
    Number.isInteger(value) &&
    value >= 1 &&
    value <= MAX_CYCLES
  );
}

/**
 * Whether a message, or an answer to the request, carries a state. The page's
 * own request, `{ type: "keitora:block-state" }`, has the same type but no
 * `state`; Chrome delivers it to every other page of the extension too, so it
 * must never count as a state. A real answer or push always has `state`, even
 * when it is `null`.
 */
export function isStateMessage(
  message: unknown,
): message is { state: unknown; returnTo?: unknown } {
  return (
    isRecord(message) &&
    message.type === BLOCK_STATE &&
    Object.hasOwn(message, "state")
  );
}

/**
 * Whether a message comes from the extension's service worker, the only
 * sender whose state the page believes. `extensionId` is
 * `chrome.runtime.id`. A sender with a `tab` is a page of the extension open
 * in a tab or in a frame, such as another block page, possibly framed by a
 * hostile site; a sender with another `id` is another extension. The popup
 * has no `tab` either, but no site can frame it and it never sends a state.
 */
export function isFromServiceWorker(
  sender: unknown,
  extensionId: string,
): boolean {
  return (
    isRecord(sender) && sender.id === extensionId && sender.tab === undefined
  );
}

/**
 * Reads a state, field by field, from a value the page did not produce.
 * Returns `null` for anything unexpected, including the `null` that means "no
 * active session": the page would rather say nothing than show a time it
 * cannot stand behind. Values of the right type but out of range, such as
 * cycle 9 of 4 or a phase with years left, are unexpected too. A slightly
 * negative remaining time is not: a state read as the phase ends reads as 0.
 */
export function parseState(value: unknown): BlockState | null {
  if (!isRecord(value)) {
    return null;
  }
  const {
    phase,
    cycle,
    cycles,
    remainingMs,
    asOf,
    strict,
    strictEndsAt,
    paused = false,
  } = value;
  if (!isPhase(phase) || !isCount(cycle) || !isCount(cycles)) {
    return null;
  }
  if (cycle > cycles) {
    return null;
  }
  if (!isFiniteNumber(remainingMs) || !isFiniteNumber(asOf)) {
    return null;
  }
  if (remainingMs > MAX_REMAINING_MS) {
    return null;
  }
  if (typeof strict !== "boolean") {
    return null;
  }
  if (strictEndsAt !== null && !isFiniteNumber(strictEndsAt)) {
    return null;
  }
  if (typeof paused !== "boolean") {
    return null;
  }
  return {
    phase,
    cycle,
    cycles,
    remainingMs: Math.max(0, remainingMs),
    asOf,
    strict,
    strictEndsAt,
    paused,
  };
}

/**
 * The blocked address, which reaches the page as the `url` parameter of its
 * own address (percent encoded or not), or `null` when it names no site. Only `http` and `https` name a site: keitora-core blocks no
 * other scheme, and an address the page cannot parse says nothing about who
 * was blocked. A host longer than DNS allows names no site either, so that a
 * crafted address cannot push the rest of the page off the screen.
 */
function blockedAddress(search: string): URL | null {
  const raw = new URLSearchParams(search).get("url");
  return raw === null ? null : siteAddress(raw);
}

/** Reads the address of a site, or `null` if it is not one. */
function siteAddress(raw: string): URL | null {
  let address: URL;
  try {
    address = new URL(raw);
  } catch {
    return null;
  }
  if (address.protocol !== "http:" && address.protocol !== "https:") {
    return null;
  }
  if (address.hostname === "" || address.hostname.length > MAX_HOST_LENGTH) {
    return null;
  }
  return address;
}

/**
 * The host of the blocked address, with any port, or `null` when there is none
 * to show. Nothing but the host is ever shown, so that a blocked page cannot
 * have the block page repeat a path it chose.
 *
 * @param search the query of the page's own address, `location.search`.
 */
export function blockedHost(search: string): string | null {
  return blockedAddress(search)?.host ?? null;
}

/**
 * The address to go back to, or `null` if `value` is not one: only an http(s)
 * address of the blocked site itself, whose host (with any port) is `host`,
 * and with no user info. Its scheme may differ. The worker checks what it
 * gives with this, and the page checks it again.
 *
 * @param host what {@link blockedHost} says of the page's own address.
 */
export function returnAddress(
  value: unknown,
  host: string | null,
): string | null {
  const address = typeof value === "string" ? siteAddress(value) : null;
  if (address === null || address.host !== host) {
    return null;
  }
  return address.username === "" && address.password === ""
    ? address.href
    : null;
}

/**
 * The home page of the blocked site, which the page opens once nothing blocks
 * it and it knows no {@link returnAddress}, or `null` when {@link blockedHost} names none. Only the scheme and the
 * host (with any port) are taken, so that a crafted address cannot choose the
 * path or the user info that the page opens.
 *
 * @param search the query of the page's own address, `location.search`.
 */
export function blockedSite(search: string): string | null {
  const address = blockedAddress(search);
  return address === null ? null : `${address.protocol}//${address.host}/`;
}

/**
 * What is left of the phase at `now`, never less than zero. The service worker
 * read the state at `asOf` and an MV3 service worker sleeps, so the page
 * discounts the time since then and keeps counting on its own; while the
 * session is paused, the time left stands still.
 */
export function remainingAt(
  state: Pick<BlockState, "remainingMs" | "asOf" | "paused">,
  now: number,
): number {
  if (state.paused) {
    return state.remainingMs;
  }
  const elapsed = Number.isFinite(now) ? now - state.asOf : 0;
  return Math.max(0, state.remainingMs - Math.max(0, elapsed));
}

/**
 * A countdown as `mm:ss`, both padded to two digits. Minutes are not wrapped
 * into hours: a phase of two hours reads `120:00`.
 */
export function formatClock(ms: number): string {
  const seconds = Math.floor(Math.max(0, ms) / 1000);
  return `${pad(Math.floor(seconds / 60))}:${pad(seconds % 60)}`;
}

function pad(value: number): string {
  return value < 10 ? `0${String(value)}` : String(value);
}

/**
 * A time of day written as `language` writes it, or `""` when there is none
 * to write. The strict notice leaves the time out rather than showing a
 * broken one.
 */
export function formatTimeOfDay(
  epochMs: number | null,
  language: string,
): string {
  if (epochMs === null || !Number.isFinite(epochMs)) {
    return "";
  }
  try {
    return new Intl.DateTimeFormat(language, {
      hour: "numeric",
      minute: "2-digit",
    }).format(new Date(epochMs));
  } catch {
    // An interface language Intl does not know: better no time than a crash.
    return "";
  }
}
