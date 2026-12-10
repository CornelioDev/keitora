// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-2.8, protocol part: the installed and running
//! apps endpoint for the app picker. The service part is in
//! `crates/keitora-service/tests/acceptance_t2_8.rs` and
//! `acceptance_t2_8_service.rs`.
//!
//! # The change these tests expect (`keitora_ipc::InstalledApp`)
//!
//! ```text
//! #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
//! pub struct InstalledApp {
//!     /// The name shown to the user.
//!     pub name: String,
//!     /// The executable's file name, if it is known.
//!     pub windows_exe: Option<String>,
//!     /// The executable's full path, if it is known.
//!     pub path: Option<String>,
//!     /// Whether a process of the requesting user runs it now.
//!     pub running: bool,
//! }
//! ```
//!
//! On the wire an item is `{ "name", "windows_exe", "path", "running" }`.
//! Encoding writes every field, `null` for an empty option, as every other
//! message does (T-2.3).
//!
//! # Decisions taken for this task (orchestrator, standing authorization)
//!
//! - **Additive, `v` stays 1** (ADR-0014): the new fields are additions to
//!   `InstalledApp`; no other message changes.
//! - **`running` is required.** ADR-0014: required fields never default.
//!   A frame whose item has no `running`, or a `running` that isn't a
//!   boolean, is `malformed`. No compatibility is lost: before T-2.8 the
//!   service answered `ListInstalledApps` with an empty list, so no frame
//!   with an item and without `running` was ever produced, and no client
//!   consumes `InstalledApps` yet (F3 hasn't started).
//! - **`path` is optional**, like `windows_exe`: absent or `null` is
//!   `None`.
//! - **No icon.** The service sends no icon (it would have to parse
//!   user-controlled PE resources and shortcut icon locations as `SYSTEM`);
//!   an `icon` field a newer peer might add is ignored, as every unknown
//!   field is.
//!
//! The golden frame `res_installed_apps` in
//! `tests/acceptance/wire_v1.json` and the matching sample in
//! `acceptance_t2_3.rs` carry the new fields too (changed in the same
//! commit as this file).
//!
//! # Criteria covered
//!
//! - **P1** an item carries whether it runs and its path, with every field
//!   written: `an_item_carries_its_path_and_whether_it_runs_on_the_wire`.
//! - **P2** round trip: `installed_apps_round_trip_with_every_combination_of_the_new_fields`.
//! - **P3** `running` is required and a boolean:
//!   `an_item_without_running_is_malformed`,
//!   `running_must_be_a_boolean`.
//! - **P4** `path` may be absent or `null`, and is text otherwise:
//!   `path_may_be_absent_or_null`, `path_must_be_text_or_null`.
//! - **P5** additive change, `v` stays 1, unknown fields of an item (such
//!   as an icon) are ignored: `the_change_keeps_protocol_version_1`,
//!   `unknown_fields_of_an_item_are_ignored`.
//! - **P6** a full page of the largest entries the service may list fits
//!   in one frame: `a_full_page_of_the_largest_entries_fits_in_a_frame`.

#![cfg(test)]

use keitora_core::model::{MAX_APP_ID_LEN, MAX_NAME_LEN};
use keitora_ipc::{
    Envelope, InstalledApp, MAX_FRAME_LEN, MAX_PAGE_LIMIT, Message, MessageId, PROTOCOL_VERSION,
    ProtocolError, Response, decode, encode,
};
use serde_json::{Value, json};

/// The id of every frame in this file.
const ID: &str = "t-apps";

/// An installed program that runs.
fn steam() -> InstalledApp {
    InstalledApp {
        name: "Steam".to_owned(),
        windows_exe: Some("steam.exe".to_owned()),
        path: Some(r"C:\Program Files (x86)\Steam\steam.exe".to_owned()),
        running: true,
    }
}

/// An installed program that doesn't run, with neither file name nor path.
fn bare() -> InstalledApp {
    InstalledApp {
        name: "Editor".to_owned(),
        windows_exe: None,
        path: None,
        running: false,
    }
}

/// The response `InstalledApps` with `items`, in an envelope.
fn response(items: Vec<InstalledApp>, next_offset: Option<u32>) -> Envelope {
    Envelope::new(
        MessageId::new(ID).expect("a valid id"),
        Message::Response(Response::InstalledApps { items, next_offset }),
    )
}

/// The JSON of an `installed_apps` response frame with `items`.
fn frame_with(items: Value) -> Value {
    json!({
        "v": 1,
        "id": ID,
        "kind": "response",
        "payload": { "type": "installed_apps", "items": items, "next_offset": null }
    })
}

/// The JSON of an `installed_apps` response frame with one item, `item`.
fn frame_with_item(item: Value) -> Value {
    frame_with(json!([item]))
}

/// A frame as the bytes `decode` takes: one line, without its `\n`.
fn bytes(frame: &Value) -> Vec<u8> {
    serde_json::to_vec(frame).expect("serializes")
}

/// The JSON of an encoded frame, without its `\n`.
fn wire(envelope: &Envelope) -> Value {
    let line = encode(envelope).expect("encodes");
    assert_eq!(line.last(), Some(&b'\n'), "a frame ends with a newline");
    let without = line
        .split_last()
        .map(|(_, rest)| rest)
        .expect("a non-empty frame");
    serde_json::from_slice(without).expect("a frame is JSON")
}

/// The items of a frame that must decode as `InstalledApps`.
fn decoded_items(frame: &Value) -> Vec<InstalledApp> {
    let envelope = decode(&bytes(frame)).unwrap_or_else(|error| panic!("{frame}: {error:?}"));
    match envelope.message() {
        Message::Response(Response::InstalledApps { items, .. }) => items.clone(),
        other => panic!("expected InstalledApps, got {other:?}"),
    }
}

/// Fails the test unless `frame` is rejected as `malformed`, keeping its id.
fn assert_malformed(frame: &Value) {
    let Err(error) = decode(&bytes(frame)) else {
        panic!("{frame} should be malformed, but it decodes");
    };
    assert_eq!(error.error(), &ProtocolError::Malformed, "{frame}");
    assert_eq!(
        error.id().map(MessageId::as_str),
        Some(ID),
        "the id of a malformed frame is kept: {frame}"
    );
}

/// The wire form of `steam()`.
fn steam_json() -> Value {
    json!({
        "name": "Steam",
        "windows_exe": "steam.exe",
        "path": r"C:\Program Files (x86)\Steam\steam.exe",
        "running": true
    })
}

// ---------------------------------------------------------------------------
// P1, P2 — the new fields on the wire
// ---------------------------------------------------------------------------

#[test]
fn an_item_carries_its_path_and_whether_it_runs_on_the_wire() {
    let frame = wire(&response(vec![steam(), bare()], Some(2)));
    assert_eq!(frame["v"], json!(1));
    assert_eq!(frame["kind"], json!("response"));
    assert_eq!(
        frame["payload"],
        json!({
            "type": "installed_apps",
            "items": [
                steam_json(),
                { "name": "Editor", "windows_exe": null, "path": null, "running": false }
            ],
            "next_offset": 2
        }),
        "every field of an item is written, null for an empty option"
    );
}

#[test]
fn installed_apps_round_trip_with_every_combination_of_the_new_fields() {
    let mut items = Vec::new();
    for running in [false, true] {
        for path in [None, Some(r"C:\Tools\zq.exe".to_owned())] {
            for windows_exe in [None, Some("zq.exe".to_owned())] {
                items.push(InstalledApp {
                    name: "Zq Tool".to_owned(),
                    windows_exe: windows_exe.clone(),
                    path: path.clone(),
                    running,
                });
            }
        }
    }
    // Text that JSON must escape, and text that isn't ASCII.
    items.push(InstalledApp {
        name: "Caf\u{e9} \"Zq\" \\ \u{65e5}\u{672c}".to_owned(),
        windows_exe: Some("caf\u{e9}.exe".to_owned()),
        path: Some("C:\\Users\\Jos\u{e9}\\AppData\\Local\\Programs\\caf\u{e9}.exe".to_owned()),
        running: true,
    });
    for (index, item) in items.into_iter().enumerate() {
        let envelope = response(vec![item.clone()], None);
        let line = encode(&envelope).expect("encodes");
        let frame = line
            .split_last()
            .map(|(_, rest)| rest)
            .expect("a non-empty frame");
        let again = decode(frame).unwrap_or_else(|error| panic!("item {index}: {error:?}"));
        assert_eq!(again, envelope, "item {index}: {item:?}");
        assert_eq!(
            encode(&again).expect("encodes"),
            line,
            "item {index} encodes the same again"
        );
    }
}

// ---------------------------------------------------------------------------
// P3, P4 — required and optional fields
// ---------------------------------------------------------------------------

#[test]
fn an_item_without_running_is_malformed() {
    let mut item = steam_json();
    item.as_object_mut()
        .expect("an object")
        .remove("running")
        .expect("the item had running");
    assert_malformed(&frame_with_item(item.clone()));

    // One bad item makes the whole frame malformed, wherever it is.
    assert_malformed(&frame_with(json!([steam_json(), item])));
}

#[test]
fn running_must_be_a_boolean() {
    for bad in [
        json!(null),
        json!("true"),
        json!("yes"),
        json!(1),
        json!(0),
        json!([true]),
        json!({ "value": true }),
    ] {
        let mut item = steam_json();
        item["running"] = bad;
        assert_malformed(&frame_with_item(item));
    }
    for good in [true, false] {
        let mut item = steam_json();
        item["running"] = json!(good);
        let items = decoded_items(&frame_with_item(item));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].running, good);
    }
}

#[test]
fn path_may_be_absent_or_null() {
    let mut absent = steam_json();
    absent
        .as_object_mut()
        .expect("an object")
        .remove("path")
        .expect("the item had a path");
    let mut null = steam_json();
    null["path"] = json!(null);
    let expected = InstalledApp {
        path: None,
        ..steam()
    };
    assert_eq!(
        decoded_items(&frame_with_item(absent)),
        vec![expected.clone()]
    );
    assert_eq!(decoded_items(&frame_with_item(null)), vec![expected]);

    // `windows_exe` stays optional too.
    let mut no_exe = steam_json();
    no_exe
        .as_object_mut()
        .expect("an object")
        .remove("windows_exe")
        .expect("the item had a file name");
    assert_eq!(
        decoded_items(&frame_with_item(no_exe)),
        vec![InstalledApp {
            windows_exe: None,
            ..steam()
        }]
    );
}

#[test]
fn path_must_be_text_or_null() {
    for bad in [
        json!(5),
        json!(true),
        json!([r"C:\zq.exe"]),
        json!({ "p": 1 }),
    ] {
        let mut item = steam_json();
        item["path"] = bad;
        assert_malformed(&frame_with_item(item));
    }
}

// ---------------------------------------------------------------------------
// P5 — an additive change
// ---------------------------------------------------------------------------

#[test]
fn the_change_keeps_protocol_version_1() {
    assert_eq!(PROTOCOL_VERSION, 1);
    assert_eq!(wire(&response(vec![steam()], None))["v"], json!(1));

    // A frame of another version is refused before its items are read.
    let mut frame = frame_with_item(json!({ "no": "running" }));
    frame["v"] = json!(2);
    let Err(error) = decode(&bytes(&frame)) else {
        panic!("a frame of version 2 should be refused");
    };
    assert_eq!(
        error.error(),
        &ProtocolError::UnsupportedVersion { supported: vec![1] }
    );
}

#[test]
fn unknown_fields_of_an_item_are_ignored() {
    let mut item = steam_json();
    item["icon"] = json!("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4");
    item["publisher"] = json!({ "name": "Valve", "nested": [1, 2, { "x": null }] });
    item["pid"] = json!(4242);
    assert_eq!(decoded_items(&frame_with_item(item)), vec![steam()]);
}

// ---------------------------------------------------------------------------
// P6 — a full page fits in a frame
// ---------------------------------------------------------------------------

#[test]
fn a_full_page_of_the_largest_entries_fits_in_a_frame() {
    // The largest entry the service may list: each field at the most
    // `keitora_core` accepts for an app target (T-2.8 lists only entries
    // that make valid targets), written with characters JSON escapes.
    let name = "\u{e9}".repeat(MAX_NAME_LEN / 2);
    assert_eq!(name.len(), MAX_NAME_LEN);
    let windows_exe = format!("{}.exe", "\u{e9}".repeat(250));
    assert!(windows_exe.len() <= MAX_APP_ID_LEN);
    let path = format!("C:{}", "\\".repeat(MAX_APP_ID_LEN - 2 - windows_exe.len())) + &windows_exe;
    assert_eq!(path.len(), MAX_APP_ID_LEN);
    let limit = usize::try_from(MAX_PAGE_LIMIT).expect("fits");
    let items = vec![
        InstalledApp {
            name,
            windows_exe: Some(windows_exe),
            path: Some(path),
            running: true,
        };
        limit
    ];
    let line = encode(&response(items, Some(u32::MAX))).expect("a full page encodes");
    assert!(
        line.len() <= MAX_FRAME_LEN,
        "{} bytes is over the frame limit",
        line.len()
    );
}
