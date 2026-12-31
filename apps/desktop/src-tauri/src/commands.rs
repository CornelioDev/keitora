// SPDX-License-Identifier: MIT OR Apache-2.0

//! The Tauri commands: one per request of the protocol but `Subscribe`, with
//! the request's name in `snake_case` and its fields as arguments, which
//! the interface passes in `camelCase` (ADR-0016).
//!
//! Each command builds the request's payload from its arguments and reads it
//! with `keitora-ipc`'s decoder, as the service will: a value out of range
//! is refused with the same `validation` error the service would give, and
//! nothing is sent. Arguments the command doesn't take, such as a time, are
//! dropped, so the interface can't add anything to a request. A request that
//! passes is sent once (`crate::client`), and the command resolves with what
//! the response carries, or `null` for `Ok`.

// `#[tauri::command]` puts, next to every async command that borrows its
// state, a constant that never runs and holds `unreachable!()`: a
// compile-time check that the command returns a `Result`. Lint attributes on
// the function don't reach that constant, so the expectation covers the
// module; it has no `unreachable!` of its own.
#![expect(
    clippy::unreachable,
    reason = "only in the compile-time check `#[tauri::command]` generates"
)]

use keitora_ipc::{Message, PROTOCOL_VERSION, ProtocolError, Request, Response, decode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tauri::State;

use crate::client::Client;
use crate::error::CommandError;
use crate::wire::{
    BlockEvent, Blocklist, BlocklistSummary, BrowserStatus, HistoryEntry, HistoryRange,
    InstalledApp, LockKind, Page, PageRequest, PomodoroPreset, SessionState, Settings,
};

/// A request's payload as the interface's arguments make it, before it is
/// checked: `type` and the request's fields, under the protocol's names.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Payload<'a> {
    GetState,
    StartSession {
        blocklist_id: &'a str,
        preset: &'a PomodoroPreset,
        lock: &'a LockKind,
    },
    StopSession {
        text: Option<&'a str>,
    },
    PauseSession,
    ResumeSession,
    SkipBreak,
    ListBlocklists {
        page: &'a PageRequest,
    },
    GetBlocklist {
        id: &'a str,
    },
    UpsertBlocklist {
        blocklist: &'a Blocklist,
    },
    DeleteBlocklist {
        id: &'a str,
    },
    GetSettings,
    UpdateSettings {
        settings: &'a Settings,
    },
    ListInstalledApps {
        page: &'a PageRequest,
    },
    ListAppsToClose {
        blocklist_id: &'a str,
    },
    GetHistory {
        range: HistoryRange,
        page: &'a PageRequest,
    },
    GetBlockEvents {
        page: &'a PageRequest,
    },
    GetExtensionStatus,
}

/// A request frame around a [`Payload`], as the decoder reads it.
#[derive(Serialize)]
struct Frame<'a> {
    v: u32,
    id: &'static str,
    kind: &'static str,
    payload: &'a Payload<'a>,
}

/// The request `payload` makes, read by `keitora-ipc`'s decoder: with the
/// same checks, and the same errors, as the service's.
fn checked(payload: &Payload<'_>) -> Result<Request, CommandError> {
    let frame = serde_json::to_vec(&Frame {
        v: PROTOCOL_VERSION,
        id: "check",
        kind: "request",
        payload,
    })
    .map_err(|_| ProtocolError::Internal)?;
    let envelope = decode(&frame).map_err(|rejected| rejected.error().clone())?;
    match envelope.message() {
        Message::Request(request) => Ok(request.clone()),
        Message::Response(_) | Message::Event(_) => Err(ProtocolError::Internal.into()),
    }
}

/// Checks `payload` and sends it once.
async fn send(client: &Client, payload: Payload<'_>) -> Result<Response, CommandError> {
    let request = checked(&payload)?;
    client.request(request).await
}

/// The value of the protocol `value` as the interface's type `T`: the same
/// JSON. It is checked by the unit tests of `crate::wire`, so it fails only
/// if the two drift apart, which an invalid response reports.
fn to_frontend<T: DeserializeOwned>(value: &impl Serialize) -> Result<T, CommandError> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|_| CommandError::InvalidResponse)
}

/// Checks that the service answered `Ok`.
fn done(response: &Response) -> Result<(), CommandError> {
    match response {
        Response::Ok => Ok(()),
        _ => Err(CommandError::InvalidResponse),
    }
}

/// The state of the session.
#[tauri::command]
pub(crate) async fn get_state(client: State<'_, Client>) -> Result<SessionState, CommandError> {
    match send(&client, Payload::GetState).await? {
        Response::State { state } => to_frontend(&state),
        _ => Err(CommandError::InvalidResponse),
    }
}

/// Starts a session with the blocklist, preset and lock the user chose. It
/// never carries a time: the service keeps it.
#[tauri::command]
pub(crate) async fn start_session(
    client: State<'_, Client>,
    blocklist_id: String,
    preset: PomodoroPreset,
    lock: LockKind,
) -> Result<(), CommandError> {
    let payload = Payload::StartSession {
        blocklist_id: &blocklist_id,
        preset: &preset,
        lock: &lock,
    };
    done(&send(&client, payload).await?)
}

/// Asks to stop the session. `text` is what the user typed for a
/// `random_text` lock, or `null`. A strict session refuses.
#[tauri::command]
pub(crate) async fn stop_session(
    client: State<'_, Client>,
    text: Option<String>,
) -> Result<(), CommandError> {
    let payload = Payload::StopSession {
        text: text.as_deref(),
    };
    done(&send(&client, payload).await?)
}

/// Pauses the session; a strict one refuses.
#[tauri::command]
pub(crate) async fn pause_session(client: State<'_, Client>) -> Result<(), CommandError> {
    done(&send(&client, Payload::PauseSession).await?)
}

/// Resumes a paused session.
#[tauri::command]
pub(crate) async fn resume_session(client: State<'_, Client>) -> Result<(), CommandError> {
    done(&send(&client, Payload::ResumeSession).await?)
}

/// Ends the current break early.
#[tauri::command]
pub(crate) async fn skip_break(client: State<'_, Client>) -> Result<(), CommandError> {
    done(&send(&client, Payload::SkipBreak).await?)
}

/// One page of the blocklists, without their targets.
#[tauri::command]
pub(crate) async fn list_blocklists(
    client: State<'_, Client>,
    page: PageRequest,
) -> Result<Page<BlocklistSummary>, CommandError> {
    match send(&client, Payload::ListBlocklists { page: &page }).await? {
        Response::Blocklists { items, next_offset } => Ok(Page {
            items: to_frontend(&items)?,
            next_offset,
        }),
        _ => Err(CommandError::InvalidResponse),
    }
}

/// One blocklist, with its targets.
#[tauri::command]
pub(crate) async fn get_blocklist(
    client: State<'_, Client>,
    id: String,
) -> Result<Blocklist, CommandError> {
    match send(&client, Payload::GetBlocklist { id: &id }).await? {
        Response::Blocklist { blocklist } => to_frontend(&blocklist),
        _ => Err(CommandError::InvalidResponse),
    }
}

/// Creates a blocklist, or replaces the one with the same id; a strict
/// session refuses to change the blocklist it uses.
#[tauri::command]
pub(crate) async fn upsert_blocklist(
    client: State<'_, Client>,
    blocklist: Blocklist,
) -> Result<(), CommandError> {
    let payload = Payload::UpsertBlocklist {
        blocklist: &blocklist,
    };
    done(&send(&client, payload).await?)
}

/// Deletes a blocklist; a strict session refuses to delete its own.
#[tauri::command]
pub(crate) async fn delete_blocklist(
    client: State<'_, Client>,
    id: String,
) -> Result<(), CommandError> {
    done(&send(&client, Payload::DeleteBlocklist { id: &id }).await?)
}

/// The user's settings.
#[tauri::command]
pub(crate) async fn get_settings(client: State<'_, Client>) -> Result<Settings, CommandError> {
    match send(&client, Payload::GetSettings).await? {
        Response::Settings { settings } => to_frontend(&settings),
        _ => Err(CommandError::InvalidResponse),
    }
}

/// Replaces the user's settings. They hold the preset of later sessions
/// only, never the running one's.
#[tauri::command]
pub(crate) async fn update_settings(
    client: State<'_, Client>,
    settings: Settings,
) -> Result<(), CommandError> {
    let payload = Payload::UpdateSettings {
        settings: &settings,
    };
    done(&send(&client, payload).await?)
}

/// The extension status of each supported browser, Chrome, Edge, then
/// Brave. The app only reads it: no command reports for a browser, which
/// only the extension's host may do.
#[tauri::command]
pub(crate) async fn get_extension_status(
    client: State<'_, Client>,
) -> Result<Vec<BrowserStatus>, CommandError> {
    match send(&client, Payload::GetExtensionStatus).await? {
        Response::ExtensionStatus { browsers } => to_frontend(&browsers),
        _ => Err(CommandError::InvalidResponse),
    }
}

/// One page of the applications the picker offers.
#[tauri::command]
pub(crate) async fn list_installed_apps(
    client: State<'_, Client>,
    page: PageRequest,
) -> Result<Page<InstalledApp>, CommandError> {
    match send(&client, Payload::ListInstalledApps { page: &page }).await? {
        Response::InstalledApps { items, next_offset } => Ok(Page {
            items: to_frontend(&items)?,
            next_offset,
        }),
        _ => Err(CommandError::InvalidResponse),
    }
}

/// The names of the open programs a session with the blocklist would close
/// at once, to warn the user before it starts. Asking closes nothing.
#[tauri::command]
pub(crate) async fn list_apps_to_close(
    client: State<'_, Client>,
    blocklist_id: String,
) -> Result<Vec<String>, CommandError> {
    let payload = Payload::ListAppsToClose {
        blocklist_id: &blocklist_id,
    };
    match send(&client, payload).await? {
        Response::AppsToClose { names } => Ok(names),
        _ => Err(CommandError::InvalidResponse),
    }
}

/// One page of the finished sessions in `range`, newest first.
#[tauri::command]
pub(crate) async fn get_history(
    client: State<'_, Client>,
    range: HistoryRange,
    page: PageRequest,
) -> Result<Page<HistoryEntry>, CommandError> {
    match send(&client, Payload::GetHistory { range, page: &page }).await? {
        Response::History { items, next_offset } => Ok(Page {
            items: to_frontend(&items)?,
            next_offset,
        }),
        _ => Err(CommandError::InvalidResponse),
    }
}

/// One page of the sites and applications that were blocked, newest first.
#[tauri::command]
pub(crate) async fn get_block_events(
    client: State<'_, Client>,
    page: PageRequest,
) -> Result<Page<BlockEvent>, CommandError> {
    match send(&client, Payload::GetBlockEvents { page: &page }).await? {
        Response::BlockEvents { items, next_offset } => Ok(Page {
            items: to_frontend(&items)?,
            next_offset,
        }),
        _ => Err(CommandError::InvalidResponse),
    }
}

#[cfg(test)]
mod tests {
    use keitora_core::engine::{LockKind as CoreLock, PomodoroPreset as CorePreset};
    use keitora_ipc::{
        HistoryRange as IpcRange, PageRequest as IpcPage, Settings as IpcSettings, ValidationKind,
    };

    use super::*;
    use crate::wire::{AppIdentifiers, Target};

    const PRESET: PomodoroPreset = PomodoroPreset {
        focus_min: 25,
        short_break_min: 5,
        long_break_min: 15,
        cycles: 4,
    };

    const PAGE: PageRequest = PageRequest {
        offset: 10,
        limit: 20,
    };

    fn ipc_page() -> IpcPage {
        IpcPage::new(10, 20).expect("a valid page")
    }

    fn blocklist(color: &str) -> Blocklist {
        Blocklist {
            id: "work".to_owned(),
            name: "Work".to_owned(),
            color: color.to_owned(),
            targets: vec![
                Target::Site {
                    pattern: "youtube.com".to_owned(),
                },
                Target::App {
                    name: "Steam".to_owned(),
                    ids: AppIdentifiers {
                        windows_exe: Some("steam.exe".to_owned()),
                        ..AppIdentifiers::default()
                    },
                },
            ],
            exceptions: vec![],
            block_during_breaks: false,
        }
    }

    #[test]
    fn every_payload_is_a_request_of_the_protocol() {
        let settings = Settings {
            default_preset: PRESET,
            block_system_tools: true,
        };
        let list = blocklist("#3366ff");
        let cases = [
            (Payload::GetState, Request::GetState),
            (
                Payload::StartSession {
                    blocklist_id: "work",
                    preset: &PRESET,
                    lock: &LockKind::RandomText { len: 8 },
                },
                Request::StartSession {
                    blocklist_id: "work".to_owned(),
                    preset: CorePreset::default(),
                    lock: CoreLock::RandomText { len: 8 },
                },
            ),
            (
                Payload::StopSession { text: Some("abc") },
                Request::StopSession {
                    text: Some("abc".to_owned()),
                },
            ),
            (
                Payload::StopSession { text: None },
                Request::StopSession { text: None },
            ),
            (Payload::PauseSession, Request::PauseSession),
            (Payload::ResumeSession, Request::ResumeSession),
            (Payload::SkipBreak, Request::SkipBreak),
            (
                Payload::ListBlocklists { page: &PAGE },
                Request::ListBlocklists { page: ipc_page() },
            ),
            (
                Payload::GetBlocklist { id: "work" },
                Request::GetBlocklist {
                    id: "work".to_owned(),
                },
            ),
            (
                Payload::DeleteBlocklist { id: "work" },
                Request::DeleteBlocklist {
                    id: "work".to_owned(),
                },
            ),
            (Payload::GetSettings, Request::GetSettings),
            (
                Payload::UpdateSettings {
                    settings: &settings,
                },
                Request::UpdateSettings {
                    settings: IpcSettings {
                        default_preset: CorePreset::default(),
                        block_system_tools: true,
                    },
                },
            ),
            (
                Payload::ListInstalledApps { page: &PAGE },
                Request::ListInstalledApps { page: ipc_page() },
            ),
            (
                Payload::ListAppsToClose {
                    blocklist_id: "work",
                },
                Request::ListAppsToClose {
                    blocklist_id: "work".to_owned(),
                },
            ),
            (
                Payload::GetHistory {
                    range: HistoryRange::Month,
                    page: &PAGE,
                },
                Request::GetHistory {
                    range: IpcRange::Month,
                    page: ipc_page(),
                },
            ),
            (
                Payload::GetBlockEvents { page: &PAGE },
                Request::GetBlockEvents { page: ipc_page() },
            ),
        ];
        for (payload, request) in cases {
            assert_eq!(checked(&payload), Ok(request), "{payload:?}");
        }
        let upsert = checked(&Payload::UpsertBlocklist { blocklist: &list }).expect("valid");
        let Request::UpsertBlocklist { blocklist } = upsert else {
            panic!("not an upsert: {upsert:?}");
        };
        assert_eq!(
            serde_json::to_value(&blocklist).expect("serializes"),
            serde_json::to_value(&list).expect("serializes")
        );
    }

    #[test]
    fn a_value_out_of_range_gets_the_decoder_s_validation_error() {
        let page = PageRequest {
            offset: 0,
            limit: 101,
        };
        assert_eq!(
            checked(&Payload::ListBlocklists { page: &page }),
            Err(CommandError::Protocol(ProtocolError::Validation {
                field: "page.limit".to_owned(),
                kind: ValidationKind::OutOfRange,
            }))
        );
        assert_eq!(
            checked(&Payload::UpsertBlocklist {
                blocklist: &blocklist("blue")
            }),
            Err(CommandError::Protocol(ProtocolError::Validation {
                field: "blocklist.color".to_owned(),
                kind: ValidationKind::NotAColor,
            }))
        );
        let zero_focus = PomodoroPreset {
            focus_min: 0,
            ..PRESET
        };
        assert_eq!(
            checked(&Payload::StartSession {
                blocklist_id: "work",
                preset: &zero_focus,
                lock: &LockKind::None,
            }),
            Err(CommandError::Protocol(ProtocolError::Validation {
                field: "preset.focus_min".to_owned(),
                kind: ValidationKind::OutOfRange,
            }))
        );
    }

    #[test]
    fn only_ok_is_done() {
        assert_eq!(done(&Response::Ok), Ok(()));
        assert_eq!(
            done(&Response::Subscribed),
            Err(CommandError::InvalidResponse)
        );
    }
}
