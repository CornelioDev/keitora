// SPDX-License-Identifier: MIT OR Apache-2.0

//! The protocol's values as the interface sends and receives them, from
//! which `tauri-specta` writes the TypeScript bindings
//! (`apps/desktop/src/services/bindings.ts`).
//!
//! `keitora-ipc` and `keitora-core` define the protocol and stay free of
//! anything but `serde` (ADR-0014), so their types don't describe themselves
//! to TypeScript. These types do it in their place: each has the JSON shape
//! of the protocol type of the same name, field for field, and nothing here
//! checks a value. The interface's arguments go through `keitora-ipc`'s
//! decoder before they are sent (`crate::commands`), and what the service
//! answers is decoded by it before it is turned into these types. The unit
//! tests check that every one reads and writes the JSON of its protocol type
//! unchanged, so the two can't drift apart unnoticed.
//!
//! Times are whole milliseconds in a `u64`, which TypeScript sees as a
//! `number`: the largest the protocol carries, a Unix time in milliseconds,
//! is far below 2^53, where a `number` starts losing precision.

use serde::{Deserialize, Serialize};
use specta::Type;
use specta_typescript::Number;

/// A phase of a session; `idle` when there is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// No session is running.
    Idle,
    /// Working; the blocklist is enforced.
    Focus,
    /// The break after every focus but the last.
    ShortBreak,
    /// The break after the last focus.
    LongBreak,
}

/// How firmly a session is locked against being cut short.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LockKind {
    /// The session can be paused and stopped at any time.
    None,
    /// Strict: the session can't be stopped, paused or shortened until its
    /// timer ends.
    UntilTimerEnds,
    /// To stop early, the user types `len` random characters.
    RandomText {
        /// How many characters.
        len: u32,
    },
}

/// The durations, in minutes, and the number of cycles of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct PomodoroPreset {
    /// Length of each focus.
    pub focus_min: u32,
    /// Length of each short break.
    pub short_break_min: u32,
    /// Length of the long break.
    pub long_break_min: u32,
    /// Number of focus phases.
    pub cycles: u32,
}

/// What the service reports about the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct SessionState {
    /// The phase the session is in.
    pub phase: Phase,
    /// The number of the focus phase the session is in, from 1.
    pub cycle: u32,
    /// Time left in the phase, in milliseconds.
    #[specta(type = Number)]
    pub remaining_ms: u64,
    /// Whether the session is paused.
    pub paused: bool,
    /// How the session is locked; `null` when there is no session.
    pub lock: Option<LockKind>,
    /// The blocklist the session uses; `null` when there is no session.
    pub blocklist_id: Option<String>,
    /// The preset the session was started with; `null` when there is no
    /// session.
    pub preset: Option<PomodoroPreset>,
    /// When the session started, by the service's wall clock, in
    /// milliseconds since the Unix epoch; `null` when there is no session.
    #[specta(type = Option<Number>)]
    pub started_at_unix_ms: Option<u64>,
    /// Active time left in the whole session, the current phase's
    /// `remaining_ms` included, in milliseconds; `null` when there is no
    /// session. Pauses and sleep don't count, so an end time worked out
    /// from it is an estimate.
    #[specta(type = Option<Number>)]
    pub session_remaining_ms: Option<u64>,
}

/// The user's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Settings {
    /// The preset a new session starts with.
    pub default_preset: PomodoroPreset,
    /// Whether the next strict sessions also end Task Manager and the
    /// service management tools. Off when left out, and left out when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub block_system_tools: bool,
}

/// Whether `value` is false, so that serde leaves an off flag out, as the
/// protocol does. Serde's `skip_serializing_if` passes the field by
/// reference.
fn is_false(value: &bool) -> bool {
    !*value
}

/// Which part of a list a request asks for; `limit` is 1 to 100.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct PageRequest {
    /// How many items to skip.
    pub offset: u32,
    /// How many items to return.
    pub limit: u32,
}

/// A page of a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Page<T> {
    /// The items of the page.
    pub items: Vec<T>,
    /// Where the next page starts; `null` after the last.
    pub next_offset: Option<u32>,
}

/// A blocklist as listed, without its targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct BlocklistSummary {
    /// The blocklist's id.
    pub id: String,
    /// The name shown to the user.
    pub name: String,
    /// The color shown next to the name, as `#rrggbb`.
    pub color: String,
}

/// A blocklist with its targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Blocklist {
    /// The blocklist's id: ASCII letters, digits and `-`.
    pub id: String,
    /// The name shown to the user.
    pub name: String,
    /// The color shown next to the name, as `#rrggbb`.
    pub color: String,
    /// What the list blocks.
    pub targets: Vec<Target>,
    /// Site patterns that stay allowed even when a target covers them.
    pub exceptions: Vec<String>,
    /// Whether the list keeps blocking during breaks.
    pub block_during_breaks: bool,
}

/// Something a blocklist blocks: a website or an application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// A website.
    Site {
        /// Which pages of the site are blocked, such as `youtube.com`.
        pattern: String,
    },
    /// An application.
    App {
        /// The name shown to the user.
        name: String,
        /// How the application is recognized on each platform.
        ids: AppIdentifiers,
    },
}

/// How an application is recognized on each platform; at least one is set,
/// and one that isn't is left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct AppIdentifiers {
    /// The Windows executable's file name, such as `steam.exe`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows_exe: Option<String>,
    /// The Windows executable's full path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows_path: Option<String>,
    /// The Android package name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub android_package: Option<String>,
    /// The iOS application token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ios_token: Option<String>,
}

/// An application the picker offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct InstalledApp {
    /// The name shown to the user.
    pub name: String,
    /// The executable's file name, if it is known.
    pub windows_exe: Option<String>,
    /// The executable's full path, if it is known.
    pub path: Option<String>,
    /// Whether a process of the user runs it now.
    pub running: bool,
}

/// The span of history a request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum HistoryRange {
    /// Since midnight, local time.
    Today,
    /// The last seven days.
    Week,
    /// The last thirty days.
    Month,
    /// Everything kept.
    All,
}

/// How a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Every phase ran to its end.
    Completed,
    /// The user stopped it early.
    Stopped,
}

/// A finished session, as listed in the history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct HistoryEntry {
    /// When the session started, in milliseconds since the Unix epoch.
    #[specta(type = Number)]
    pub started_at_unix_ms: u64,
    /// The blocklist it used.
    pub blocklist_id: String,
    /// The preset it ran with.
    pub preset: PomodoroPreset,
    /// How it was locked.
    pub lock: LockKind,
    /// How it ended.
    pub outcome: Outcome,
    /// Time spent in focus phases, in milliseconds.
    #[specta(type = Number)]
    pub focus_ms: u64,
}

/// What kind of thing a blocklist target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    /// A website.
    Site,
    /// An application.
    App,
}

/// A site or an application that was blocked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct BlockEvent {
    /// When it happened, in milliseconds since the Unix epoch.
    #[specta(type = Number)]
    pub at_unix_ms: u64,
    /// Whether it was a site or an application.
    pub kind: TargetKind,
    /// The pattern or the name of the program that was blocked.
    pub target: String,
}

/// A browser the extension supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Browser {
    /// Google Chrome.
    Chrome,
    /// Microsoft Edge.
    Edge,
    /// Brave.
    Brave,
}

/// What the service knows of a browser's extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionState {
    /// The extension is connected and has site access.
    Active,
    /// The extension is connected, but the user withheld its site access.
    NoSiteAccess,
    /// The extension hasn't reported lately.
    Inactive,
}

/// One browser and the status of its extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct BrowserStatus {
    /// The browser.
    pub browser: Browser,
    /// The status of its extension.
    pub status: ExtensionState,
}

/// What the service tells the interface, under the Tauri event
/// `service-event` ([`SERVICE_EVENT`](crate::SERVICE_EVENT)), with the
/// protocol's flat payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, tauri_specta::Event)]
#[serde(tag = "type", rename_all = "snake_case")]
#[tauri_specta(event_name = "service-event")]
pub enum ServiceEvent {
    /// The session changed: a new phase, a pause, a resume, a start or an end.
    StateChanged {
        /// The new state.
        state: SessionState,
    },
    /// A site or an application was blocked.
    TargetBlocked {
        /// What was blocked.
        event: BlockEvent,
    },
    /// A blocklist was created, changed or deleted.
    BlocklistChanged {
        /// The blocklist's id.
        id: String,
    },
    /// The session ended.
    SessionEnded {
        /// How.
        outcome: Outcome,
    },
    /// The extension status of a browser changed.
    ExtensionStatusChanged {
        /// The status of each supported browser, Chrome, Edge, then Brave.
        browsers: Vec<BrowserStatus>,
    },
}

#[cfg(test)]
mod tests {
    use keitora_core::engine::{LockKind as CoreLock, PomodoroPreset as CorePreset};
    use keitora_core::model::Blocklist as CoreBlocklist;
    use keitora_ipc::{
        BlockEvent as IpcBlockEvent, BlocklistSummary as IpcSummary, Browser as IpcBrowser,
        BrowserStatus as IpcBrowserStatus, Event, ExtensionState as IpcExtensionState,
        HistoryEntry as IpcHistoryEntry, HistoryRange as IpcRange, InstalledApp as IpcApp,
        Outcome as IpcOutcome, PageRequest as IpcPage, Phase as IpcPhase, SessionState as IpcState,
        Settings as IpcSettings, TargetKind as IpcTargetKind, ValidatedBlocklist,
    };
    use serde::de::DeserializeOwned;
    use serde_json::json;

    use super::*;

    /// Checks that `T` reads the JSON of `protocol` and writes it back
    /// unchanged, so it has the protocol type's shape: no field missing,
    /// none renamed, none added.
    #[track_caller]
    fn same_json<T: Serialize + DeserializeOwned>(protocol: &impl Serialize) {
        let json = serde_json::to_value(protocol).expect("a protocol value serializes");
        let read: T = serde_json::from_value(json.clone())
            .unwrap_or_else(|error| panic!("{json} doesn't read: {error}"));
        assert_eq!(serde_json::to_value(&read).expect("serializes"), json);
    }

    fn locks() -> [CoreLock; 3] {
        [
            CoreLock::None,
            CoreLock::UntilTimerEnds,
            CoreLock::RandomText { len: 8 },
        ]
    }

    fn preset() -> CorePreset {
        CorePreset::new(50, 10, 20, 3).expect("a valid preset")
    }

    #[test]
    fn session_states_have_the_protocol_s_shape() {
        for phase in [
            IpcPhase::Idle,
            IpcPhase::Focus,
            IpcPhase::ShortBreak,
            IpcPhase::LongBreak,
        ] {
            same_json::<Phase>(&phase);
        }
        for lock in locks() {
            same_json::<LockKind>(&lock);
            same_json::<SessionState>(&IpcState {
                phase: IpcPhase::Focus,
                cycle: 2,
                remaining_ms: 1_500_000,
                paused: true,
                lock: Some(lock),
                blocklist_id: Some("work".to_owned()),
                preset: Some(preset()),
                started_at_unix_ms: Some(1_765_000_000_000),
                session_remaining_ms: Some(5_700_000),
            });
        }
        same_json::<SessionState>(&IpcState {
            phase: IpcPhase::Idle,
            cycle: 0,
            remaining_ms: 0,
            paused: false,
            lock: None,
            blocklist_id: None,
            preset: None,
            started_at_unix_ms: None,
            session_remaining_ms: None,
        });
    }

    #[test]
    fn settings_and_pages_have_the_protocol_s_shape() {
        same_json::<PomodoroPreset>(&preset());
        for block_system_tools in [false, true] {
            same_json::<Settings>(&IpcSettings {
                default_preset: preset(),
                block_system_tools,
            });
        }
        same_json::<PageRequest>(&IpcPage::new(20, 100).expect("a valid page"));
        for range in [
            IpcRange::Today,
            IpcRange::Week,
            IpcRange::Month,
            IpcRange::All,
        ] {
            same_json::<HistoryRange>(&range);
        }
        same_json::<Page<BlocklistSummary>>(&json!({
            "items": [IpcSummary {
                id: "work".to_owned(),
                name: "Work".to_owned(),
                color: "#3366ff".to_owned(),
            }],
            "next_offset": 1,
        }));
        same_json::<Page<BlocklistSummary>>(&json!({ "items": [], "next_offset": null }));
    }

    #[test]
    fn blocklists_have_the_protocol_s_shape() {
        let blocklist: CoreBlocklist = serde_json::from_value(json!({
            "id": "work",
            "name": "Work",
            "color": "#3366ff",
            "targets": [
                { "kind": "site", "pattern": "youtube.com" },
                { "kind": "app", "name": "Steam", "ids": { "windows_exe": "steam.exe" } },
                {
                    "kind": "app",
                    "name": "Everything",
                    "ids": {
                        "windows_exe": "notes.exe",
                        "windows_path": "C:\\Tools\\notes.exe",
                        "android_package": "com.example.notes",
                        "ios_token": "token",
                    },
                },
            ],
            "exceptions": ["youtube.com/feed/subscriptions"],
            "block_during_breaks": true,
        }))
        .expect("a blocklist");
        same_json::<Blocklist>(&ValidatedBlocklist::new(blocklist).expect("a valid blocklist"));
    }

    #[test]
    fn lists_have_the_protocol_s_shape() {
        same_json::<InstalledApp>(&IpcApp {
            name: "Steam".to_owned(),
            windows_exe: Some("steam.exe".to_owned()),
            path: Some(r"C:\Program Files (x86)\Steam\steam.exe".to_owned()),
            running: true,
        });
        same_json::<InstalledApp>(&IpcApp {
            name: "Notes".to_owned(),
            windows_exe: None,
            path: None,
            running: false,
        });
        for (lock, outcome) in locks().into_iter().zip([
            IpcOutcome::Completed,
            IpcOutcome::Stopped,
            IpcOutcome::Stopped,
        ]) {
            same_json::<HistoryEntry>(&IpcHistoryEntry {
                started_at_unix_ms: 1_765_000_000_000,
                blocklist_id: "work".to_owned(),
                preset: preset(),
                lock,
                outcome,
                focus_ms: 6_000_000,
            });
        }
        for kind in [IpcTargetKind::Site, IpcTargetKind::App] {
            same_json::<BlockEvent>(&IpcBlockEvent {
                at_unix_ms: 1_765_000_000_000,
                kind,
                target: "x.com".to_owned(),
            });
        }
    }

    #[test]
    fn events_have_the_protocol_s_shape() {
        let events = [
            Event::StateChanged {
                state: IpcState {
                    phase: IpcPhase::LongBreak,
                    cycle: 4,
                    remaining_ms: 900_000,
                    paused: false,
                    lock: Some(CoreLock::UntilTimerEnds),
                    blocklist_id: Some("work".to_owned()),
                    preset: Some(preset()),
                    started_at_unix_ms: Some(1_765_000_000_000),
                    session_remaining_ms: Some(900_000),
                },
            },
            Event::TargetBlocked {
                event: IpcBlockEvent {
                    at_unix_ms: 1_765_000_000_000,
                    kind: IpcTargetKind::App,
                    target: "Steam".to_owned(),
                },
            },
            Event::BlocklistChanged {
                id: "work".to_owned(),
            },
            Event::SessionEnded {
                outcome: IpcOutcome::Completed,
            },
            Event::ExtensionStatusChanged {
                browsers: vec![
                    IpcBrowserStatus {
                        browser: IpcBrowser::Chrome,
                        status: IpcExtensionState::Active,
                    },
                    IpcBrowserStatus {
                        browser: IpcBrowser::Edge,
                        status: IpcExtensionState::NoSiteAccess,
                    },
                ],
            },
        ];
        for event in &events {
            same_json::<ServiceEvent>(event);
        }
    }

    #[test]
    fn extension_statuses_have_the_protocol_s_shape() {
        for browser in IpcBrowser::ALL {
            for status in [
                IpcExtensionState::Active,
                IpcExtensionState::NoSiteAccess,
                IpcExtensionState::Inactive,
            ] {
                same_json::<BrowserStatus>(&IpcBrowserStatus { browser, status });
            }
        }
    }

    #[test]
    fn the_event_is_named_as_the_frontend_listens_to_it() {
        assert_eq!(
            <ServiceEvent as tauri_specta::Event>::NAME,
            crate::SERVICE_EVENT
        );
    }

    #[test]
    fn an_unknown_lock_or_target_kind_is_refused() {
        assert!(serde_json::from_value::<LockKind>(json!({ "kind": "forever" })).is_err());
        assert!(serde_json::from_value::<LockKind>(json!({ "kind": "random_text" })).is_err());
        assert!(
            serde_json::from_value::<Target>(json!({ "kind": "url", "pattern": "x" })).is_err()
        );
    }
}
