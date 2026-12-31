// SPDX-License-Identifier: MIT OR Apache-2.0

// The one seam between the frontend and Tauri: typed wrappers around
// `invoke` and the service's event stream. Components never import
// `@tauri-apps/api` themselves; they use the composables, which use this.
//
// Command names are the snake_case form of the requests in
// docs/architecture.md, and argument names are the camelCase form of the
// request fields (Tauri's convention). The Rust side (`src-tauri`, T-3.1)
// registers the same names, which `bindings.ts`, generated from it, lists
// with their types. A command that fails rejects with the service's error
// (`{ code, ... }`, see `ServiceError`), passed on untouched, or with a code
// of the client's own, such as `service_unavailable`. Nothing here
// uses the network (only `lib/updates.ts` does), and no request carries a
// time: the service owns the clock.
//
// Seven commands are the app's own and never reach the service:
// `pick_executable`, the native open-file dialog (T-3.8), `set_tray_texts`,
// the tray's texts in the app's language (T-3.11),
// `set_notification_texts`, the notifications' texts and alarm (T-3.12),
// `play_alarm`, which plays an alarm (T-6.15), `get_launch_at_login` and
// `set_launch_at_login`, whether Windows starts the app at login (T-3.13),
// and `open_releases_page`, which opens the releases page (T-6.20).

import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type {
  Alarm,
  BlockEvent,
  Blocklist,
  BlocklistInput,
  BlocklistSummary,
  BrowserStatus,
  HistoryEntry,
  HistoryRange,
  InstalledApp,
  NotificationTexts,
  Page,
  PageRequest,
  ServiceEvent,
  SessionState,
  Settings,
  StartSessionRequest,
  TrayTexts,
} from "./types";

/** The Tauri event under which the Rust side forwards service events. */
export const SERVICE_EVENT = "service-event";

/** The running app's version, such as `0.1.0-beta.1`. */
export function getAppVersion(): Promise<string> {
  return getVersion();
}

/** Opens the project's releases page in the user's browser. */
export function openReleasesPage(): Promise<void> {
  return invoke<void>("open_releases_page");
}

/** The state of the session. */
export function getState(): Promise<SessionState> {
  return invoke<SessionState>("get_state");
}

/** Starts a session with what the user chose. */
export function startSession(request: StartSessionRequest): Promise<void> {
  return invoke<void>("start_session", {
    blocklistId: request.blocklist_id,
    preset: request.preset,
    lock: request.lock,
  });
}

/**
 * Asks to stop the session. `text` is what the user typed for a
 * `random_text` lock. A strict session refuses.
 */
export function stopSession(text?: string): Promise<void> {
  return invoke<void>("stop_session", { text: text ?? null });
}

/** Pauses the session; a strict one refuses. */
export function pauseSession(): Promise<void> {
  return invoke<void>("pause_session");
}

/** Resumes a paused session. */
export function resumeSession(): Promise<void> {
  return invoke<void>("resume_session");
}

/** Ends the current break early. */
export function skipBreak(): Promise<void> {
  return invoke<void>("skip_break");
}

/** One page of the blocklists. */
export function listBlocklists(
  page: PageRequest,
): Promise<Page<BlocklistSummary>> {
  return invoke<Page<BlocklistSummary>>("list_blocklists", { page });
}

/** One blocklist, with its targets. */
export function getBlocklist(id: string): Promise<Blocklist> {
  return invoke<Blocklist>("get_blocklist", { id });
}

/** Creates a blocklist or replaces the one with the same id. */
export function upsertBlocklist(blocklist: BlocklistInput): Promise<void> {
  return invoke<void>("upsert_blocklist", { blocklist });
}

/** Deletes a blocklist. */
export function deleteBlocklist(id: string): Promise<void> {
  return invoke<void>("delete_blocklist", { id });
}

/**
 * One page of the applications the Add application dialog offers: the
 * user's Start Menu shortcuts and running programs, running ones first.
 */
export function listInstalledApps(
  page: PageRequest,
): Promise<Page<InstalledApp>> {
  return invoke<Page<InstalledApp>>("list_installed_apps", { page });
}

/**
 * The names of the user's open programs that a session with this blocklist
 * would close at once, to warn before it starts (T-6.18). Asking closes
 * nothing.
 */
export function listAppsToClose(blocklistId: string): Promise<string[]> {
  return invoke<string[]>("list_apps_to_close", { blocklistId });
}

/**
 * Opens Windows' open-file dialog for an `.exe` file and resolves with the
 * full path the user chose, or `null` if they cancelled. It sends nothing
 * to the service, and takes nothing that could steer the dialog. The path
 * is whatever the user chose: check it before using it.
 */
export function pickExecutable(): Promise<string | null> {
  return invoke<string | null>("pick_executable");
}

/**
 * Gives the tray icon its texts, in the app's language: the tray is built
 * in Rust, which has no translations. It sends nothing to the service, and
 * rejects with a `validation` error, leaving the tray as it was, if a text
 * is blank, too long or holds a control character, or if a tooltip
 * template lacks `{phase}` or `{time}`.
 */
export function setTrayTexts(texts: TrayTexts): Promise<void> {
  return invoke<void>("set_tray_texts", { texts });
}

/**
 * Gives the notifications their texts, in the app's language, and the alarm
 * that sounds on a phase change or a completed session: Rust shows them and
 * plays it, and has no translations. It sends nothing to the service, and
 * rejects with a `validation` error, leaving the texts and the alarm as they
 * were, if a text is blank, too long or holds a control character, or if
 * `app_blocked_body` lacks `{app}`.
 */
export function setNotificationTexts(
  texts: NotificationTexts,
  alarm: Alarm,
): Promise<void> {
  return invoke<void>("set_notification_texts", { texts, alarm });
}

/**
 * Plays `alarm` once, in place of the one playing. It sends nothing to the
 * service, and resolves without waiting for the sound to end, even if the
 * computer can't play it.
 */
export function playAlarm(alarm: Alarm): Promise<void> {
  return invoke<void>("play_alarm", { alarm });
}

/**
 * Whether Windows starts the app when the user logs in, read from Windows
 * on every call. It sends nothing to the service, and rejects with
 * `launch_at_login_failed` if the setting can't be read.
 */
export function getLaunchAtLogin(): Promise<boolean> {
  return invoke<boolean>("get_launch_at_login");
}

/**
 * Makes Windows start the app when the user logs in, or stop doing so. It
 * sends nothing to the service, so a strict session doesn't lock it, and
 * rejects with `launch_at_login_failed` if the setting can't be changed.
 */
export function setLaunchAtLogin(enabled: boolean): Promise<void> {
  return invoke<void>("set_launch_at_login", { enabled });
}

/**
 * One page of the sessions that ended in `range`, newest first. The service
 * decides where the range starts (`today` at local midnight); a caller that
 * needs whole days filters the entries itself.
 */
export function getHistory(
  range: HistoryRange,
  page: PageRequest,
): Promise<Page<HistoryEntry>> {
  return invoke<Page<HistoryEntry>>("get_history", { range, page });
}

/** One page of the sites and applications that were blocked, newest first. */
export function getBlockEvents(page: PageRequest): Promise<Page<BlockEvent>> {
  return invoke<Page<BlockEvent>>("get_block_events", { page });
}

/**
 * The extension status of each supported browser, Chrome, Edge,
 * then Brave (T-4.6, T-4.7). The app only reads it; only the extension's
 * native messaging host may report one.
 */
export function getExtensionStatus(): Promise<BrowserStatus[]> {
  return invoke<BrowserStatus[]>("get_extension_status");
}

/** The user's settings. */
export function getSettings(): Promise<Settings> {
  return invoke<Settings>("get_settings");
}

/** Replaces the user's settings. */
export function updateSettings(settings: Settings): Promise<void> {
  return invoke<void>("update_settings", { settings });
}

/**
 * Calls `handler` with every event the service sends, until the returned
 * function is called. Each call registers its own listener.
 */
export async function onServiceEvent(
  handler: (event: ServiceEvent) => void,
): Promise<() => void> {
  return listen<ServiceEvent>(SERVICE_EVENT, (event) => {
    handler(event.payload);
  });
}
