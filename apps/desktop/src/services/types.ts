// SPDX-License-Identifier: MIT OR Apache-2.0

// The shapes of docs/architecture.md ("IPC protocol") as the frontend sees
// them. They come from `bindings.ts`, which tauri-specta generates from the
// Rust code of `src-tauri` (T-3.1), so there is one definition of every
// message. Where a type's JSON differs between what the service sends and
// what it accepts, the bindings have a `_Serialize` form (what the frontend
// receives) and a `_Deserialize` one (what it may send); the names below are
// the forms the frontend uses.
//
// `Target` is the generated union of both forms, and `Blocklist` is
// written from it, so that both generated forms of a blocklist are one: the
// frontend sends a list back as it received it, and the service accepts
// either. Two more are written here by hand: `BlocklistInput`, what
// `upsert_blocklist` may be given, and `ServiceError`, which also lists
// the codes the client itself rejects with.

export type {
  Alarm,
  AppIdentifiers,
  BlockEvent,
  BlocklistSummary,
  Browser,
  BrowserStatus,
  ExtensionState,
  HistoryEntry,
  HistoryRange,
  InstalledApp_Serialize as InstalledApp,
  LockKind,
  NotificationTexts,
  Outcome,
  Page_Serialize as Page,
  PageRequest,
  Phase,
  PomodoroPreset,
  ServiceEvent_Serialize as ServiceEvent,
  SessionState_Serialize as SessionState,
  Settings,
  Target,
  TargetKind,
  TrayTexts,
} from "./bindings";

import type {
  AppIdentifiers,
  BlocklistSummary,
  LockKind,
  PomodoroPreset,
  Target,
} from "./bindings";

/**
 * A blocklist with its targets: what `get_blocklist` returns
 * (`Blocklist_Serialize`) and what `upsert_blocklist` accepts
 * (`Blocklist_Deserialize`) are both one.
 */
export interface Blocklist extends BlocklistSummary {
  /** What the list blocks. */
  targets: Target[];
  /** Site patterns that stay allowed even when a target covers them. */
  exceptions: string[];
  /** Whether the list keeps blocking during breaks. */
  block_during_breaks: boolean;
}

/**
 * A blocklist as `upsert_blocklist` takes it. Every `Blocklist` is one;
 * this is looser, with a target's `kind` a plain string and its other
 * fields optional, because the T-3.2 acceptance tests send such a list,
 * written before `Target` was narrowed. The service validates every
 * target, whatever its type here.
 */
export interface BlocklistInput extends BlocklistSummary {
  targets: {
    kind: string;
    pattern?: string;
    name?: string;
    ids?: AppIdentifiers;
  }[];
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
 * - `invalid_response`: the service's answer wasn't a valid one;
 * - `unusable_path`: the file chosen with `pick_executable` has a path
 *   that isn't valid Unicode, so it can't be sent to the service.
 * - `launch_at_login_failed`: Windows' launch-at-login setting couldn't
 *   be read or changed (`get_launch_at_login`, `set_launch_at_login`).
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
    | "invalid_response"
    | "unusable_path"
    | "launch_at_login_failed";
  [detail: string]: unknown;
}
