// SPDX-License-Identifier: MIT OR Apache-2.0

// The shapes of docs/architecture.md ("IPC protocol") as the frontend sees
// them. They come from `bindings.ts`, which tauri-specta generates from the
// Rust code of `src-tauri` (T-3.1), so there is one definition of every
// message. Where a type's JSON differs between what the service sends and
// what it accepts, the bindings have a `_Serialize` form (what the frontend
// receives) and a `_Deserialize` one (what it may send); the names below are
// the forms the frontend uses.
//
// Two exceptions are written here by hand: `Blocklist`, whose `Target` stays
// loose until the blocklist forms (T-3.7) narrow it, and `ServiceError`,
// which also lists the codes the client itself rejects with.

export type {
  AppIdentifiers,
  BlockEvent,
  BlocklistSummary,
  HistoryEntry,
  HistoryRange,
  InstalledApp_Serialize as InstalledApp,
  LockKind,
  Outcome,
  Page_Serialize as Page,
  PageRequest,
  Phase,
  PomodoroPreset,
  ServiceEvent_Serialize as ServiceEvent,
  SessionState_Serialize as SessionState,
  Settings,
  TargetKind,
} from "./bindings";

import type {
  AppIdentifiers,
  BlocklistSummary,
  LockKind,
  PomodoroPreset,
} from "./bindings";

/**
 * Something a blocklist blocks: a site (`kind: "site"` with a `pattern`) or
 * an application (`kind: "app"` with a `name` and `ids`). `kind` is a plain
 * string and the other fields are optional because the service validates
 * every target; the blocklist forms (T-3.7) will narrow this to the
 * generated `Target`.
 */
export interface Target {
  kind: string;
  pattern?: string;
  name?: string;
  ids?: AppIdentifiers;
}

/** A blocklist with its targets. */
export interface Blocklist extends BlocklistSummary {
  targets: Target[];
  exceptions: string[];
  block_during_breaks: boolean;
}

/** What the user chooses to start a session. It never carries a time. */
export interface StartSessionRequest {
  blocklist_id: string;
  preset: PomodoroPreset;
  lock: LockKind;
}

/**
 * Why a command failed: the service's error, as `keitora-ipc`'s
 * `ProtocolError` serializes it, or one of the client's own. `code` tells
 * `strict_session_locked` from `not_found` and the rest:
 *
 * - `service_unavailable`: the service isn't running, or didn't answer;
 * - `service_untrusted`: something other than the service serves its pipe,
 *   so nothing was sent;
 * - `invalid_response`: the service's answer wasn't a valid one.
 */
export interface ServiceError {
  code:
    | "strict_session_locked"
    | "validation"
    | "not_found"
    | "unsupported_version"
    | "frame_too_large"
    | "malformed"
    | "invalid_state"
    | "internal"
    | "service_unavailable"
    | "service_untrusted"
    | "invalid_response";
  [detail: string]: unknown;
}
