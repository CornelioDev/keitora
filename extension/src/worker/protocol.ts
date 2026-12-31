// SPDX-License-Identifier: MIT OR Apache-2.0

// The keitora-ipc protocol as the worker speaks it through the native
// messaging host (docs/architecture.md): `{ v: 1, id, kind, payload }`
// envelopes, of which the worker sends the few requests below and reads their
// answers and two events.
//
// The host is no more trusted than the service trusts the extension: a
// frame, a state or a blocklist that does not read exactly as expected is
// refused here, and the worker then changes nothing (it fails closed).

import { MAX_PATTERN_BYTES } from "./patterns";

/** The protocol version the worker speaks. */
export const PROTOCOL_VERSION = 1;

/** keitora-core's `MAX_TARGETS`: a blocklist with more is refused whole. */
export const MAX_TARGETS = 500;

/** keitora-core's `MAX_EXCEPTIONS`: a blocklist with more is refused whole. */
export const MAX_EXCEPTIONS = 200;

/** A message id: 1 to 64 ASCII letters, digits and `-` (keitora-ipc). */
const ID = /^[A-Za-z0-9-]{1,64}$/;

/** The lock kind of a strict session (keitora-core's `UntilTimerEnds`). */
export const STRICT_LOCK = "until_timer_ends";

/** The requests the host forwards; it refuses any other. */
export type RequestPayload =
  | { type: "subscribe" }
  | { type: "get_state" }
  | { type: "list_blocklists"; page: { offset: number; limit: number } }
  | { type: "get_blocklist"; id: string }
  /**
   * Adds one bare host to a blocklist (T-6.17): the only change the extension
   * can ask for, and only the popup makes the worker send it.
   */
  | { type: "add_site"; blocklist_id: string; site: string }
  /**
   * The heartbeat (T-4.6): whether the extension has site access on every
   * http and https site. The service tells the browser on its own.
   */
  | { type: "report_extension"; site_access: boolean };

/** A request envelope, as the worker posts it on the port. */
export interface RequestEnvelope {
  /** Always {@link PROTOCOL_VERSION}. */
  v: typeof PROTOCOL_VERSION;
  /** Unique among the worker's requests. */
  id: string;
  /** Always `"request"`. */
  kind: "request";
  /** What is asked. */
  payload: RequestPayload;
}

/** The payload of a frame from the host: a `type` and its fields. */
export type Payload = Record<string, unknown> & { type: string };

/** A frame from the host the worker can use. */
export type Frame =
  | { kind: "response"; id: string; payload: Payload }
  | { kind: "event"; payload: Payload };

/** A phase of the service's session. */
export type ServicePhase = "idle" | "focus" | "short_break" | "long_break";

/** The parts of the service's `SessionState` the worker uses. */
export interface ServiceState {
  /** The phase the session is in. */
  phase: ServicePhase;
  /** The number of the focus phase, from 1; 0 when idle. */
  cycle: number;
  /** Milliseconds left in the phase. */
  remainingMs: number;
  /** Whether the session is paused. It blocks all the same. */
  paused: boolean;
  /** The lock's kind (`until_timer_ends` is strict), `null` when idle. */
  lockKind: string | null;
  /** The blocklist the session enforces, `null` when there is none. */
  blocklistId: string | null;
  /** The session's number of cycles, `null` without a preset. */
  cycles: number | null;
  /** Active time left in the whole session, `null` when unknown. */
  sessionRemainingMs: number | null;
}

/** The parts of a blocklist the worker uses. */
export interface Blocklist {
  /** The blocklist's id. */
  id: string;
  /** The patterns of its site targets, unchecked; app targets are left out. */
  sitePatterns: string[];
  /** Its exceptions: text of at most 512 bytes, otherwise unchecked. */
  exceptions: string[];
  /** Whether it also blocks during breaks. */
  blockDuringBreaks: boolean;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isCount(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

/** Whether `value` is an id keitora-core would accept. */
export function isId(value: unknown): value is string {
  return typeof value === "string" && ID.test(value);
}

/** Builds a request envelope. */
export function request(id: string, payload: RequestPayload): RequestEnvelope {
  return { v: PROTOCOL_VERSION, id, kind: "request", payload };
}

/**
 * Reads a frame from the host, or returns `null` for anything that is not a
 * version 1 response or event with an id and a typed payload.
 */
export function parseFrame(value: unknown): Frame | null {
  if (!isRecord(value) || value.v !== PROTOCOL_VERSION) {
    return null;
  }
  const { id, kind, payload } = value;
  if (typeof id !== "string" || !isRecord(payload)) {
    return null;
  }
  if (typeof payload.type !== "string") {
    return null;
  }
  const typed = payload as Payload;
  if (kind === "response") {
    return { kind, id, payload: typed };
  }
  if (kind === "event") {
    return { kind, payload: typed };
  }
  return null;
}

function isPhase(value: unknown): value is ServicePhase {
  return (
    value === "idle" ||
    value === "focus" ||
    value === "short_break" ||
    value === "long_break"
  );
}

/** A count, or `null` for a field that is `null` or absent. */
function optionalCount(value: unknown): number | null | undefined {
  if (value === null || value === undefined) {
    return null;
  }
  return isCount(value) ? value : undefined;
}

/**
 * Reads the session's number of cycles from its `preset`: `null` when there
 * is none (absent or `null`, as keitora-ipc allows), `undefined` when the
 * preset is malformed.
 */
function presetCycles(value: unknown): number | null | undefined {
  if (value === null || value === undefined) {
    return null;
  }
  if (!isRecord(value)) {
    return undefined;
  }
  const fields = [
    value.focus_min,
    value.short_break_min,
    value.long_break_min,
    value.cycles,
  ];
  if (!fields.every(isCount)) {
    return undefined;
  }
  return value.cycles as number;
}

/**
 * Reads the service's `SessionState`, or returns `null` if any field is
 * missing or of the wrong type. Only `preset`, `started_at_unix_ms` and
 * `session_remaining_ms` may be absent, as keitora-ipc allows.
 */
export function parseServiceState(value: unknown): ServiceState | null {
  if (!isRecord(value)) {
    return null;
  }
  const { phase, cycle, remaining_ms, paused, lock, blocklist_id } = value;
  if (!isPhase(phase) || !isCount(cycle) || !isCount(remaining_ms)) {
    return null;
  }
  if (typeof paused !== "boolean") {
    return null;
  }
  if (lock !== null && !(isRecord(lock) && typeof lock.kind === "string")) {
    return null;
  }
  if (blocklist_id !== null && !isId(blocklist_id)) {
    return null;
  }
  const cycles = presetCycles(value.preset);
  const startedAt = optionalCount(value.started_at_unix_ms);
  const sessionRemainingMs = optionalCount(value.session_remaining_ms);
  if (
    cycles === undefined ||
    startedAt === undefined ||
    sessionRemainingMs === undefined
  ) {
    return null;
  }
  return {
    phase,
    cycle,
    remainingMs: remaining_ms,
    paused,
    lockKind: lock === null ? null : (lock.kind as string),
    blocklistId: blocklist_id,
    cycles,
    sessionRemainingMs,
  };
}

/**
 * Reads the blocklist `id` from the `blocklist` of a `get_blocklist` answer,
 * or returns `null` if it is not that list or does not read as one: targets
 * that are not a list or more than {@link MAX_TARGETS}, exceptions that are
 * not a list or more than {@link MAX_EXCEPTIONS}, or a `block_during_breaks`
 * that is not a boolean. A target that is not a site with a text pattern (an
 * app, say) is left out, and so is an exception that is not text or is
 * longer than the core allows; patterns are checked later, one at a time.
 */
export function parseBlocklist(value: unknown, id: string): Blocklist | null {
  if (!isRecord(value) || value.id !== id) {
    return null;
  }
  const { targets, exceptions, block_during_breaks } = value;
  if (!Array.isArray(targets) || targets.length > MAX_TARGETS) {
    return null;
  }
  if (!Array.isArray(exceptions) || exceptions.length > MAX_EXCEPTIONS) {
    return null;
  }
  if (typeof block_during_breaks !== "boolean") {
    return null;
  }
  const sitePatterns: string[] = [];
  for (const target of targets as unknown[]) {
    if (
      isRecord(target) &&
      target.kind === "site" &&
      typeof target.pattern === "string"
    ) {
      sitePatterns.push(target.pattern);
    }
  }
  const encoder = new TextEncoder();
  const usableExceptions = (exceptions as unknown[]).filter(
    (exception): exception is string =>
      typeof exception === "string" &&
      encoder.encode(exception).length <= MAX_PATTERN_BYTES,
  );
  return {
    id,
    sitePatterns,
    exceptions: usableExceptions,
    blockDuringBreaks: block_during_breaks,
  };
}

/**
 * Reads a blocklist like {@link parseBlocklist}, with its number of targets,
 * apps included, or returns `null` if that would leave anything out but the
 * apps: who asks whether a site can be added must know the whole list.
 */
export function parseWholeBlocklist(
  value: unknown,
  id: string,
): (Blocklist & { targetCount: number }) | null {
  const list = parseBlocklist(value, id);
  if (list === null || !isRecord(value)) {
    return null;
  }
  // `parseBlocklist` checked that both are lists.
  const targets = value.targets as unknown[];
  const exceptions = value.exceptions as unknown[];
  const apps = targets.filter(
    (target) => isRecord(target) && target.kind === "app",
  );
  return list.sitePatterns.length + apps.length === targets.length &&
    list.exceptions.length === exceptions.length
    ? { ...list, targetCount: targets.length }
    : null;
}

/** A page of the names of the blocklists. */
export interface BlocklistPage {
  /** The id and the name, unchecked text, of each blocklist. */
  items: { id: string; name: string }[];
  /** Where the next page starts, `null` after the last. */
  nextOffset: number | null;
}

/**
 * Reads the answer to `list_blocklists`, or returns `null` if it is not one
 * or anything in it does not read as a blocklist's summary.
 */
export function parseBlocklistPage(
  answer: Payload | null,
): BlocklistPage | null {
  if (answer?.type !== "blocklists" || !Array.isArray(answer.items)) {
    return null;
  }
  const nextOffset = optionalCount(answer.next_offset);
  if (nextOffset === undefined) {
    return null;
  }
  const items: BlocklistPage["items"] = [];
  for (const item of answer.items as unknown[]) {
    if (!isRecord(item) || !isId(item.id) || typeof item.name !== "string") {
      return null;
    }
    items.push({ id: item.id, name: item.name });
  }
  return { items, nextOffset };
}
