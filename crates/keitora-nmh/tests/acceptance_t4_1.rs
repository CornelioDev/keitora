// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-4.1: `keitora-nmh.exe`, the native messaging host
//! that bridges the browser extension (stdin/stdout) and the service's named
//! pipe; the native messaging manifests for Chrome and Edge; and
//! `installer/dev/register-nmh.ps1`. Test depth: critical.
//!
//! The protocol part (the new error code `not_permitted`) is in
//! `crates/keitora-ipc/tests/acceptance_t4_1.rs`; the end-to-end test
//! against a real `keitora-service --console` is in
//! `crates/keitora-service/tests/acceptance_t4_1.rs`.
//!
//! # Criteria and the tests that cover them
//!
//! - **AC1 Native framing.** Browser and host exchange Chrome/Edge native
//!   messages: a 4-byte little-endian length, then that many bytes of UTF-8
//!   JSON, each one keitora-ipc envelope (`v` 1). The host accepts the
//!   arguments the browser starts it with (the caller's origin and
//!   `--parent-window=…`; every test passes them).
//!   - `get_state_reaches_the_service_and_its_answer_comes_back_as_a_native_message`
//!   - `a_message_split_across_several_writes_is_read_whole`
//!   - `several_messages_in_one_write_are_each_handled_in_order`
//! - **AC2 Browser to service: decoded, allowlisted, re-encoded.** Each
//!   message is decoded with keitora-ipc; only `get_state`, `get_blocklist`,
//!   `subscribe` and, since T-6.17, `list_blocklists` are forwarded,
//!   re-encoded by keitora-ipc as one pipe frame, so nothing the extension
//!   sends can add a line (`report_extension` and `add_site`, which the
//!   fixture doesn't have, are in T-4.6's and T-6.17's tests). Every other
//!   request never reaches the service and is answered by the host with an
//!   error response under the request's id, code `not_permitted`. A message
//!   that fails to decode gets the decoder's error response (with its id if
//!   valid, else `"unknown"`) and the stream goes on. Responses and events
//!   sent by the browser never reach the service either.
//!   - `allowed_requests_are_forwarded_re_encoded_as_one_frame_each`
//!   - `every_other_request_is_answered_not_permitted_and_never_reaches_the_service`
//!   - `a_message_that_fails_to_decode_gets_the_decoder_s_error_and_the_stream_goes_on`
//!   - `a_message_cannot_smuggle_a_second_frame_to_the_service`
//!   - `responses_and_events_from_the_browser_never_reach_the_service`
//! - **AC3 Size limits.** A declared length above keitora-ipc's
//!   `MAX_FRAME_LEN` (8 MiB) is refused without being read or allocated and
//!   the host exits non-zero; exactly `MAX_FRAME_LEN` is accepted. A service
//!   frame longer than 1 MiB (1,048,576 bytes, Chrome's cap) is never
//!   written to the browser: for a response the extension gets a
//!   `frame_too_large` error under that response's id; an oversize event is
//!   dropped. Every other service frame reaches the browser as it is, minus
//!   its `\n`, without re-encoding.
//!   - `a_service_frame_reaches_the_browser_byte_for_byte_without_its_newline`
//!   - `a_declared_length_over_the_frame_limit_ends_the_host_without_reading_the_body`
//!   - `a_message_of_exactly_the_frame_limit_is_accepted`
//!   - `a_response_over_one_mib_becomes_frame_too_large_under_its_request_s_id`
//!   - `an_event_over_one_mib_is_dropped_and_later_events_still_arrive`
//! - **AC4 Server identity (#7).** Before writing anything to the pipe the
//!   host applies the desktop app's rule (ADR-0021): a release build trusts
//!   only the installed service (owner `SYSTEM` or Administrators, primary
//!   group `SYSTEM`), a debug build a pipe of its own user. An untrusted or
//!   absent server is written nothing and the host exits non-zero.
//!   - `a_server_that_is_not_the_installed_service_is_sent_nothing`
//!   - `with_no_server_the_host_exits_with_failure`
//!   - `a_release_build_ignores_the_overrides_and_refuses_a_user_s_pipe`
//!     (compiled only without debug assertions: run it with
//!     `cargo test --release -p keitora-nmh --test acceptance_t4_1 -- a_release_build`
//!     (the other host tests need the debug-only overrides), with
//!     `\\.\pipe\keitora` free; `just check` doesn't)
//!   - every other host test talks to a pipe served by this test process,
//!     which a debug build must trust.
//! - **AC5 Lifecycle and diagnostics.** stdin closing (the browser
//!   disconnected) ends the host with exit code 0; the service closing the
//!   pipe ends it non-zero; the host never reconnects or retries. No log
//!   files; diagnostics go only to stderr and never hold message contents.
//!   The host never panics on any input here.
//!   - `closing_stdin_ends_the_host_with_success`
//!   - `the_service_closing_the_pipe_ends_the_host_with_failure_and_no_reconnection`
//!   - `stdin_ending_inside_a_message_forwards_nothing`
//!   - `the_host_writes_no_files_and_its_stderr_holds_no_message_contents`
//! - **AC6 Manifests.** Templates for Chrome and Edge in `installer/nmh/`:
//!   `type: "stdio"`, `name` `io.github.corneliodev.keitora`, a
//!   description, a `path`, and `allowed_origins` of `chrome-extension://…/`
//!   origins without wildcards.
//!   - `the_manifest_templates_declare_the_stdio_host_for_named_extensions_only`
//! - **AC7 `installer/dev/register-nmh.ps1`.**
//!   - `the_dev_script_registers_the_host_for_chrome_and_edge`
//!   - `the_dev_script_defaults_to_the_workspace_s_debug_build`
//!   - `the_dev_script_refuses_an_invalid_extension_id_and_registers_nothing`
//!   - `unregister_removes_both_keys_and_nothing_else`
//!   - `the_dev_script_starts_with_the_spdx_header`
//!
//! # What these tests expect
//!
//! ## The host binary
//!
//! - `keitora-nmh` with no options of its own; it ignores the arguments the
//!   browser passes (`chrome-extension://<id>/ --parent-window=<n>`).
//! - Debug builds only (`cfg(debug_assertions)`), read once at start:
//!   - `KEITORA_NMH_PIPE`: the full pipe name to connect to instead of
//!     `\\.\pipe\keitora`, so tests can serve a pipe of their own;
//!   - `KEITORA_NMH_TRUST=system`: apply the release rule (trust only the
//!     installed service) instead of the debug one. It can only make the
//!     check stricter; any other value is ignored.
//!
//!   Release builds ignore both: nothing at runtime picks a release build's
//!   pipe or identity (ADR-0021).
//! - Exit code 0 when stdin ends between messages; non-zero (but no panic)
//!   for an untrusted or absent server, a lost pipe, or a declared length
//!   over `MAX_FRAME_LEN`.
//!
//! ## Protocol
//!
//! `keitora_ipc::ProtocolError::NotPermitted`, a unit variant, on the wire
//! `{ "code": "not_permitted" }` (see keitora-ipc's `acceptance_t4_1.rs`).
//! The `max` of the `frame_too_large` sent for a response over 1 MiB isn't
//! pinned (1,048,576 is the natural value).
//!
//! ## Manifests
//!
//! `installer/nmh/chrome.json` and `installer/nmh/edge.json`: exactly the
//! keys `name`, `description`, `path`, `type` and `allowed_origins`.
//! `path` and the extension id in each origin may be placeholders, such as
//! `chrome-extension://__EXTENSION_ID__/`.
//!
//! ## The development script
//!
//! `pwsh -NoProfile -NonInteractive -File installer/dev/register-nmh.ps1`
//! with:
//!
//! - `-ExtensionId <id>`: required to register; exactly 32 lowercase
//!   letters `a` to `p` (case-sensitive: uppercase is refused), anything else
//!   refused with a non-zero exit and nothing written;
//! - `-HostPath <path>`: optional, default
//!   `<workspace>\target\debug\keitora-nmh.exe`;
//! - `-ManifestDir <dir>`: optional, default `<workspace>\target\nmh-dev`
//!   (gitignored). The generated manifests go there. Tests pass a folder of
//!   their own so they never overwrite a developer's real registration;
//! - `-RegistryRoot <provider path>`: optional, default `HKCU:\Software`.
//!   Tests use a unique key under `HKCU:\Software\KeitoraTest\` and delete
//!   it;
//! - `-Unregister`: removes both keys; needs no `-ExtensionId`.
//!
//! Registering writes, as UTF-8 without a BOM, a manifest with the five keys
//! above, the absolute host path and `allowed_origins` exactly
//! `["chrome-extension://<id>/"]`, and sets the default value of
//! `<root>\Google\Chrome\NativeMessagingHosts\io.github.corneliodev.keitora`
//! and of `<root>\Microsoft\Edge\NativeMessagingHosts\io.github.corneliodev.keitora`
//! to the absolute path of a manifest (one file for both, or one each).
//! Running it again overwrites.
//!
//! ## Dev-dependencies of `keitora-nmh`
//!
//! `keitora-ipc`, `serde_json`, and `tokio` with `rt`, `net`, `io-util`,
//! `sync`, `macros` and `time` (the fake service below).
//!
//! The fake service (`acceptance_nmh/fake_service.rs`) and the browser side
//! (`acceptance_nmh/native.rs`) are shared modules for later F4 tasks.

#![cfg(test)]

#[path = "acceptance_nmh/fake_service.rs"]
mod fake_service;
#[path = "acceptance_nmh/native.rs"]
mod native;

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use keitora_ipc::{MAX_FRAME_LEN, decode, encode};
use serde_json::{Value, json};

use self::fake_service::{FakeService, golden, golden_frames, line, unique_pipe_name};
use self::native::{
    BROWSER_MAX, EXIT_LIMIT, EXTENSION_ID, HOST_NAME, Host, OBSERVE, PIPE_ENV, Received, TRUST_ENV,
    WAIT, json_bytes, native_message, parse,
};

/// The requests the host forwards; every other is refused.
const ALLOWED: [&str; 4] = ["get_state", "list_blocklists", "get_blocklist", "subscribe"];

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn host_binary() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_keitora-nmh"))
}

/// The host, pointed at the pipe `pipe`.
fn start_host(pipe: &str) -> Host {
    Host::spawn(host_binary(), |command| {
        command.env(PIPE_ENV, pipe);
    })
}

/// A fake service on a pipe of its own and a host connected to it.
fn bridge(test: &str) -> (FakeService, Host) {
    let pipe = unique_pipe_name(test);
    let service = FakeService::start(&pipe);
    let host = start_host(&pipe);
    (service, host)
}

fn request(id: &str, payload: Value) -> Value {
    json!({ "v": 1, "id": id, "kind": "request", "payload": payload })
}

fn get_state(id: &str) -> Value {
    request(id, json!({ "type": "get_state" }))
}

/// What a frame carrying `body` must look like on the pipe: keitora-ipc's
/// own encoding of what it decodes, `\n` included.
fn re_encoded(body: &[u8]) -> Vec<u8> {
    encode(&decode(body).expect("the test message decodes")).expect("it encodes")
}

/// A pipe frame as recorded (no `\n`) with its `\n` back.
fn with_newline(frame: &[u8]) -> Vec<u8> {
    let mut bytes = frame.to_vec();
    bytes.push(b'\n');
    bytes
}

/// The host's refusal of a request it doesn't forward.
fn not_permitted(id: &str) -> Value {
    json!({
        "v": 1, "id": id, "kind": "response",
        "payload": { "type": "error", "error": { "code": "not_permitted" } }
    })
}

/// The error response keitora-ipc's decoder gives for `body`.
fn decoder_answer(body: &[u8]) -> Value {
    let rejected = decode(body).expect_err("the test message must not decode");
    let mut frame = encode(&rejected.into_response()).expect("an error encodes");
    frame.pop();
    parse(&frame)
}

/// A frame of exactly `length` bytes of JSON (no `\n`):
/// `{"v":1,"id":<id>,"kind":<kind>,"payload":{"type":<type><fields>,"pad":"aaa…"}}`.
fn padded(id: &str, kind: &str, payload_type: &str, fields: &str, length: usize) -> Vec<u8> {
    let build = |pad: &str| {
        format!(
            r#"{{"v":1,"id":"{id}","kind":"{kind}","payload":{{"type":"{payload_type}"{fields},"pad":"{pad}"}}}}"#
        )
    };
    let base = build("").len();
    let pad = "a".repeat(length.checked_sub(base).expect("the length fits the frame"));
    let frame = build(&pad).into_bytes();
    assert_eq!(frame.len(), length);
    frame
}

/// Exchanges a `get_state` under `id`, so the host is connected and working.
fn warm_up(host: &mut Host, id: &str) {
    host.send(&get_state(id));
    let answer = host.response_to(id);
    assert_eq!(answer["payload"]["type"], "state", "{answer}");
}

fn golden_requests() -> Vec<(String, Value)> {
    golden_frames()
        .into_iter()
        .filter(|(_, frame)| frame["kind"] == "request")
        .collect()
}

fn payload_type(frame: &Value) -> String {
    frame["payload"]["type"]
        .as_str()
        .expect("a payload type")
        .to_owned()
}

// ---------------------------------------------------------------------------
// AC1: native framing
// ---------------------------------------------------------------------------

#[test]
fn get_state_reaches_the_service_and_its_answer_comes_back_as_a_native_message() {
    let (service, mut host) = bridge("framing");
    let message = get_state("ext-1");

    host.send(&message);
    let body = host.response_body_to("ext-1");

    let mut expected = line(&golden("res_state", "ext-1"));
    expected.pop();
    assert_eq!(
        body, expected,
        "the service's answer comes back whole, as one native message"
    );
    assert_eq!(
        service
            .frames()
            .iter()
            .map(|f| with_newline(f))
            .collect::<Vec<_>>(),
        vec![re_encoded(&json_bytes(&message))],
        "the service received exactly one frame: the request"
    );
    host.assert_running("after one exchange");
    host.assert_stderr_clean(&[]);
}

#[test]
fn a_message_split_across_several_writes_is_read_whole() {
    let (_service, mut host) = bridge("split");
    let bytes = native_message(&json_bytes(&get_state("ext-split")));

    for byte in bytes.get(..4).expect("the length") {
        host.write(&[*byte]);
        thread::sleep(Duration::from_millis(30));
    }
    let body = bytes.get(4..).expect("the body");
    let (first, rest) = body.split_at_checked(10).expect("a long body");
    let (second, third) = rest.split_at_checked(10).expect("a long body");
    for part in [first, second, third] {
        host.write(part);
        thread::sleep(Duration::from_millis(30));
    }

    let answer = host.response_to("ext-split");
    assert_eq!(answer["payload"]["type"], "state", "{answer}");
    host.assert_stderr_clean(&[]);
}

#[test]
fn several_messages_in_one_write_are_each_handled_in_order() {
    let (service, mut host) = bridge("batch");
    let mut bytes = Vec::new();
    for id in ["ext-a", "ext-b", "ext-c"] {
        bytes.extend(native_message(&json_bytes(&get_state(id))));
    }

    host.write(&bytes);

    for id in ["ext-a", "ext-b", "ext-c"] {
        match host.receive(WAIT) {
            Received::Message(body) => {
                let answer = parse(&body);
                assert_eq!(answer["id"], id, "answers come back in order: {answer}");
                assert_eq!(answer["payload"]["type"], "state");
            }
            other => panic!("no answer to {id}: {other:?}"),
        }
    }
    let ids: Vec<String> = service
        .frames()
        .iter()
        .map(|frame| {
            decode(frame)
                .expect("a valid frame")
                .id()
                .as_str()
                .to_owned()
        })
        .collect();
    assert_eq!(ids, ["ext-a", "ext-b", "ext-c"]);
}

// ---------------------------------------------------------------------------
// AC2: decoded, allowlisted, re-encoded
// ---------------------------------------------------------------------------

#[test]
fn allowed_requests_are_forwarded_re_encoded_as_one_frame_each() {
    let (service, mut host) = bridge("allowed");
    let allowed: Vec<(String, Value)> = golden_requests()
        .into_iter()
        .filter(|(_, frame)| ALLOWED.contains(&payload_type(frame).as_str()))
        .collect();
    assert_eq!(
        allowed.len(),
        ALLOWED.len(),
        "the fixture has each allowed request"
    );

    let mut expected_frames = Vec::new();
    for (index, (name, _)) in allowed.iter().enumerate() {
        let id = format!("ext-allowed-{index}");
        let mut frame = golden(name, &id);
        // Fields the protocol doesn't know, and whitespace with newlines in
        // it: neither may reach the pipe.
        frame["zq_extra"] = json!("dropped");
        frame["payload"]["zq_extra"] = json!({ "nested": [1, 2, 3] });
        let body = serde_json::to_vec_pretty(&frame).expect("serializes");
        assert!(body.contains(&b'\n'), "the test message spans lines");

        host.send_body(&body);
        let answer = host.response_to(&id);

        let expected_type = match payload_type(&frame).as_str() {
            "get_state" => "state",
            "get_blocklist" => "blocklist",
            // What the fake service answers it (`default_answer`).
            "list_blocklists" => "ok",
            _ => "subscribed",
        };
        assert_eq!(answer["payload"]["type"], expected_type, "{name}: {answer}");
        expected_frames.push(re_encoded(&body));
    }

    let received: Vec<Vec<u8>> = service.frames().iter().map(|f| with_newline(f)).collect();
    assert_eq!(
        received, expected_frames,
        "each allowed request reached the service exactly as keitora-ipc encodes it"
    );

    // After `subscribe`, the service's events reach the browser.
    let event = line(&golden("evt_blocklist_changed", "ev-1"));
    service.push(&event);
    let body = host
        .next_event_body(WAIT)
        .expect("the event reaches the browser");
    assert_eq!(with_newline(&body), event);
    host.assert_stderr_clean(&[]);
}

#[test]
fn every_other_request_is_answered_not_permitted_and_never_reaches_the_service() {
    let (service, mut host) = bridge("denied");
    let denied: Vec<(String, Value)> = golden_requests()
        .into_iter()
        .filter(|(_, frame)| !ALLOWED.contains(&payload_type(frame).as_str()))
        .collect();
    let types: BTreeSet<String> = denied
        .iter()
        .map(|(_, frame)| payload_type(frame))
        .collect();
    for expected in [
        "list_installed_apps",
        "get_history",
        "get_block_events",
        "get_settings",
        "update_settings",
        "start_session",
        "stop_session",
        "pause_session",
        "resume_session",
        "skip_break",
        "upsert_blocklist",
        "delete_blocklist",
    ] {
        assert!(types.contains(expected), "the fixture has {expected}");
    }

    for (index, (name, _)) in denied.iter().enumerate() {
        let id = format!("ext-denied-{index}");
        host.send(&golden(name, &id));
        assert_eq!(
            host.response_to(&id),
            not_permitted(&id),
            "{name} is refused by the host with not_permitted under its id"
        );
    }
    assert_eq!(
        service.bytes_received(),
        0,
        "no refused request, not even list_installed_apps, reached the service"
    );

    // The stream goes on, and the service sees only what is allowed.
    let after = get_state("ext-after-denied");
    host.send(&after);
    assert_eq!(
        host.response_to("ext-after-denied")["payload"]["type"],
        "state"
    );
    assert_eq!(
        service
            .frames()
            .iter()
            .map(|f| with_newline(f))
            .collect::<Vec<_>>(),
        vec![re_encoded(&json_bytes(&after))]
    );
    host.assert_stderr_clean(&[]);
}

#[test]
fn a_message_that_fails_to_decode_gets_the_decoder_s_error_and_the_stream_goes_on() {
    let (service, mut host) = bridge("undecodable");
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("not JSON", b"zq not json".to_vec()),
        ("invalid UTF-8", vec![0xff, 0xfe, b'{', b'}']),
        ("an empty message", Vec::new()),
        ("JSON that isn't an object", b"[1,2,3]".to_vec()),
        (
            "an unknown request type, with a valid id",
            json_bytes(&request(
                "ext-unknown-type",
                json!({ "type": "zq_unknown" }),
            )),
        ),
        (
            "a newer protocol version",
            json_bytes(&json!({
                "v": 2, "id": "ext-v2", "kind": "request", "payload": { "type": "get_state" }
            })),
        ),
        (
            "an invalid id",
            json_bytes(&json!({
                "v": 1, "id": "bad id!", "kind": "request", "payload": { "type": "get_state" }
            })),
        ),
        (
            "an allowed request with an invalid value",
            json_bytes(&request(
                "ext-bad-value",
                json!({ "type": "get_blocklist", "id": "not an id!" }),
            )),
        ),
        (
            "a kind that doesn't match its payload",
            json_bytes(&json!({
                "v": 1, "id": "ext-kind", "kind": "zq_kind", "payload": { "type": "get_state" }
            })),
        ),
    ];

    for (what, body) in &cases {
        let expected = decoder_answer(body);
        host.send_body(body);
        match host.receive(WAIT) {
            Received::Message(answer) => {
                assert_eq!(parse(&answer), expected, "{what}: the decoder's own answer");
            }
            other => panic!("{what}: no answer ({other:?}); stderr:\n{}", host.stderr()),
        }
    }
    assert_eq!(
        service.bytes_received(),
        0,
        "nothing undecodable reached the service"
    );

    warm_up(&mut host, "ext-after-undecodable");
    assert_eq!(service.frames().len(), 1);
    host.assert_stderr_clean(&[]);
}

#[test]
fn a_message_cannot_smuggle_a_second_frame_to_the_service() {
    let (service, mut host) = bridge("smuggle");
    let smuggled =
        r#"{"v":1,"id":"zq-evil","kind":"request","payload":{"type":"stop_session","text":null}}"#;

    // Raw newlines between tokens, and a second request hidden in a string
    // the protocol doesn't know.
    let body = format!(
        "{{\"v\":1,\n\"id\":\"ext-smuggle\",\n\"kind\":\"request\",\n\"payload\":{{\"type\":\"get_state\",\"zq\":{}}}\n}}",
        serde_json::to_string(&format!("\n{smuggled}\n")).expect("a JSON string")
    );
    host.send_body(body.as_bytes());
    assert_eq!(host.response_to("ext-smuggle")["payload"]["type"], "state");

    // Two envelopes in one message are not a message.
    let two = format!(
        "{}{smuggled}",
        serde_json::to_string(&get_state("ext-two")).expect("serializes")
    );
    let expected = decoder_answer(two.as_bytes());
    host.send_body(two.as_bytes());
    match host.receive(WAIT) {
        Received::Message(answer) => assert_eq!(parse(&answer), expected),
        other => panic!("no answer to two envelopes in one message: {other:?}"),
    }

    thread::sleep(OBSERVE);
    let frames = service.frames();
    assert_eq!(
        frames.iter().map(|f| with_newline(f)).collect::<Vec<_>>(),
        vec![encode(&decode(body.as_bytes()).expect("decodes")).expect("encodes")],
        "the service received one frame, the get_state as keitora-ipc encodes it"
    );
    assert!(
        !String::from_utf8_lossy(&frames.concat()).contains("zq-evil"),
        "nothing of the hidden request reached the pipe"
    );
}

#[test]
fn responses_and_events_from_the_browser_never_reach_the_service() {
    let (service, mut host) = bridge("not-requests");

    host.send(&golden("res_ok", "ext-response"));
    host.send(&golden("res_state", "ext-response-state"));
    host.send(&golden("evt_state_changed", "ext-event"));
    let after = get_state("ext-after-messages");
    host.send(&after);

    assert_eq!(
        host.response_to("ext-after-messages")["payload"]["type"],
        "state"
    );
    assert_eq!(
        service
            .frames()
            .iter()
            .map(|f| with_newline(f))
            .collect::<Vec<_>>(),
        vec![re_encoded(&json_bytes(&after))],
        "only the request reached the service"
    );
    host.assert_stderr_clean(&[]);
}

// ---------------------------------------------------------------------------
// AC3: size limits and forwarding as-is
// ---------------------------------------------------------------------------

#[test]
fn a_service_frame_reaches_the_browser_byte_for_byte_without_its_newline() {
    let (service, mut host) = bridge("as-is");
    // A valid answer with a field the protocol doesn't know, keys in an order
    // keitora-ipc doesn't write, and a space: re-encoding would change it.
    service.answer_with(|request| {
        let mut frame = golden("res_state", request.id().as_str());
        frame["payload"]["zq_future_field"] = json!([1, 2, 3]);
        let compact = serde_json::to_string(&frame).expect("serializes");
        let mut bytes = format!("{{ {}", compact.get(1..).expect("an object")).into_bytes();
        bytes.push(b'\n');
        vec![bytes]
    });

    host.send(&get_state("ext-as-is"));
    let body = host.response_body_to("ext-as-is");

    let mut expected = golden("res_state", "ext-as-is");
    expected["payload"]["zq_future_field"] = json!([1, 2, 3]);
    let compact = serde_json::to_string(&expected).expect("serializes");
    assert_eq!(
        String::from_utf8(body).expect("UTF-8"),
        format!("{{ {}", compact.get(1..).expect("an object")),
        "the frame is forwarded exactly, minus its newline"
    );
}

#[test]
fn a_declared_length_over_the_frame_limit_ends_the_host_without_reading_the_body() {
    let over = u32::try_from(MAX_FRAME_LEN + 1).expect("fits");
    for declared in [over, u32::MAX] {
        let (service, mut host) = bridge("too-long");
        warm_up(&mut host, "ext-before");

        // The length, and a little of a body; stdin stays open, so a host
        // that waited for (or allocated) the rest would never exit.
        let mut bytes = declared.to_le_bytes().to_vec();
        bytes.extend_from_slice(br#"{"v":1,"id":"zq-long""#);
        host.write(&bytes);

        let status = host.wait_exit(EXIT_LIMIT, &format!("a declared length of {declared}"));
        assert!(
            !status.success(),
            "{declared}: the host exits non-zero, not {status}"
        );
        assert_eq!(
            service.frames().len(),
            1,
            "{declared}: nothing more reached the service"
        );
        host.assert_stderr_clean(&["zq-long"]);
        assert!(
            !host.stderr().contains("memory allocation"),
            "{declared}: the host tried to allocate the declared length:\n{}",
            host.stderr()
        );
    }
}

#[test]
fn a_message_of_exactly_the_frame_limit_is_accepted() {
    let (service, mut host) = bridge("at-limit");
    let body = padded("ext-max", "request", "get_state", "", MAX_FRAME_LEN);

    host.send_body(&body);

    assert_eq!(host.response_to("ext-max")["payload"]["type"], "state");
    assert_eq!(
        service
            .frames()
            .iter()
            .map(|f| with_newline(f))
            .collect::<Vec<_>>(),
        vec![re_encoded(&body)],
        "the service received the request re-encoded, without the padding"
    );
    host.assert_running("after a message of exactly the limit");
}

#[test]
fn a_response_over_one_mib_becomes_frame_too_large_under_its_request_s_id() {
    let (service, mut host) = bridge("big-response");
    service.answer_with(|request| {
        let id = request.id().as_str();
        let length = match id {
            "ext-fits" => Some(BROWSER_MAX),
            "ext-too-big" => Some(BROWSER_MAX + 1),
            "ext-much-too-big" => Some(4 * BROWSER_MAX),
            _ => None,
        };
        match length {
            Some(length) => vec![with_newline(&padded(id, "response", "ok", "", length))],
            None => fake_service::default_answer(request),
        }
    });

    host.send(&request(
        "ext-fits",
        json!({ "type": "get_blocklist", "id": "work" }),
    ));
    let body = host.response_body_to("ext-fits");
    assert_eq!(
        body,
        padded("ext-fits", "response", "ok", "", BROWSER_MAX),
        "a response of exactly 1 MiB is forwarded as it is"
    );

    for id in ["ext-too-big", "ext-much-too-big"] {
        host.send(&request(
            id,
            json!({ "type": "get_blocklist", "id": "work" }),
        ));
        let answer = host.response_to(id);
        assert_eq!(answer["v"], 1, "{answer}");
        assert_eq!(answer["payload"]["type"], "error", "{id}: {answer}");
        assert_eq!(
            answer["payload"]["error"]["code"], "frame_too_large",
            "{id}: the extension learns its answer was too large: {answer}"
        );
    }

    warm_up(&mut host, "ext-after-big");
    host.assert_stderr_clean(&[]);
}

#[test]
fn an_event_over_one_mib_is_dropped_and_later_events_still_arrive() {
    let (service, mut host) = bridge("big-event");
    host.send(&request("ext-sub", json!({ "type": "subscribe" })));
    assert_eq!(host.response_to("ext-sub")["payload"]["type"], "subscribed");

    let big = padded(
        "ev-big",
        "event",
        "blocklist_changed",
        r#","id":"work""#,
        BROWSER_MAX + 1,
    );
    service.push(&with_newline(&big));
    let small = line(&golden("evt_blocklist_changed", "ev-small"));
    service.push(&small);

    let body = host.next_event_body(WAIT).expect("the later event arrives");
    assert_eq!(with_newline(&body), small, "the oversize event was dropped");
    host.assert_silent(OBSERVE, "after the events");
    host.assert_running("after an oversize event");
    host.assert_stderr_clean(&[]);
}

// ---------------------------------------------------------------------------
// AC4: server identity
// ---------------------------------------------------------------------------

#[test]
fn a_server_that_is_not_the_installed_service_is_sent_nothing() {
    let pipe = unique_pipe_name("untrusted");
    let service = FakeService::start(&pipe);
    let mut host = Host::spawn(host_binary(), |command| {
        command.env(PIPE_ENV, &pipe).env(TRUST_ENV, "system");
    });

    let _ = host.try_send(&get_state("ext-untrusted"));
    let _ = host.try_send(&request(
        "ext-untrusted-sub",
        json!({ "type": "subscribe" }),
    ));

    let status = host.wait_exit(EXIT_LIMIT, "a server run by a user, not SYSTEM");
    assert!(!status.success(), "the host exits non-zero, not {status}");
    thread::sleep(OBSERVE);
    assert_eq!(
        service.bytes_received(),
        0,
        "nothing, not even a subscription, was written to a server that isn't the service"
    );
    host.assert_stderr_clean(&[]);
}

#[test]
fn with_no_server_the_host_exits_with_failure() {
    let pipe = unique_pipe_name("absent");
    let mut host = start_host(&pipe);

    let _ = host.try_send(&get_state("ext-absent"));

    let status = host.wait_exit(EXIT_LIMIT, "nobody serves the pipe");
    assert!(!status.success(), "the host exits non-zero, not {status}");
    host.assert_stderr_clean(&[]);
}

#[cfg(not(debug_assertions))]
#[test]
fn a_release_build_ignores_the_overrides_and_refuses_a_user_s_pipe() {
    let decoy = unique_pipe_name("release-decoy");
    let decoy_service = FakeService::start(&decoy);
    // This test process, a user's, serves the installed service's name.
    let impostor = FakeService::start(r"\\.\pipe\keitora");
    let mut host = Host::spawn(host_binary(), |command| {
        command.env(PIPE_ENV, &decoy).env(TRUST_ENV, "anything");
    });

    let _ = host.try_send(&get_state("ext-release"));

    let status = host.wait_exit(EXIT_LIMIT, "a release build facing a user's pipe");
    assert!(!status.success(), "the host exits non-zero, not {status}");
    thread::sleep(OBSERVE);
    assert_eq!(
        decoy_service.connections(),
        0,
        "KEITORA_NMH_PIPE is ignored"
    );
    assert_eq!(impostor.bytes_received(), 0, "a user's pipe gets nothing");
}

// ---------------------------------------------------------------------------
// AC5: lifecycle and diagnostics
// ---------------------------------------------------------------------------

#[test]
fn closing_stdin_ends_the_host_with_success() {
    // Before any message.
    let (_service, mut host) = bridge("eof-first");
    host.close_stdin();
    let status = host.wait_exit(EXIT_LIMIT, "stdin closed at once");
    assert!(
        status.success(),
        "the host exits 0 when the browser disconnects, not {status}"
    );

    // After a subscription.
    let (service, mut host) = bridge("eof-later");
    host.send(&request("ext-sub", json!({ "type": "subscribe" })));
    assert_eq!(host.response_to("ext-sub")["payload"]["type"], "subscribed");
    host.close_stdin();
    let status = host.wait_exit(EXIT_LIMIT, "stdin closed after a subscription");
    assert!(
        status.success(),
        "the host exits 0 when the browser disconnects, not {status}"
    );
    service.wait_until_no_connection_is_open(WAIT);
    assert_eq!(
        service.connections(),
        1,
        "one connection for the whole session"
    );
    host.assert_stderr_clean(&[]);
}

#[test]
fn the_service_closing_the_pipe_ends_the_host_with_failure_and_no_reconnection() {
    let (service, mut host) = bridge("service-gone");
    host.send(&request("ext-sub", json!({ "type": "subscribe" })));
    assert_eq!(host.response_to("ext-sub")["payload"]["type"], "subscribed");
    service.push(&line(&golden("evt_session_ended", "ev-before-close")));
    let event = host
        .next_event(WAIT)
        .expect("events flow before the pipe closes");
    assert_eq!(event["payload"]["type"], "session_ended", "{event}");

    service.close_connections();

    let status = host.wait_exit(EXIT_LIMIT, "the service closed the pipe");
    assert!(!status.success(), "the host exits non-zero, not {status}");
    thread::sleep(OBSERVE);
    assert_eq!(service.connections(), 1, "the host never reconnects");
    host.assert_stderr_clean(&[]);
}

#[test]
fn stdin_ending_inside_a_message_forwards_nothing() {
    let (service, mut host) = bridge("truncated");
    warm_up(&mut host, "ext-before-truncated");

    let body = json_bytes(&get_state("zq-truncated"));
    let message = native_message(&body);
    host.write(message.get(..message.len() - 5).expect("a prefix"));
    host.close_stdin();

    host.wait_exit(EXIT_LIMIT, "stdin ended inside a message");
    assert_eq!(
        service.frames().len(),
        1,
        "the incomplete message wasn't forwarded"
    );
    host.assert_stderr_clean(&["zq-truncated"]);
}

#[test]
fn the_host_writes_no_files_and_its_stderr_holds_no_message_contents() {
    let pipe = unique_pipe_name("private");
    let service = FakeService::start(&pipe);
    service.answer_with(|request| {
        let id = request.id().as_str();
        if id == "zqsecret-msg-blocklist" {
            let mut frame = golden("res_blocklist", id);
            frame["payload"]["blocklist"]["name"] = json!("zqsecret-response-name");
            vec![line(&frame)]
        } else {
            fake_service::default_answer(request)
        }
    });

    let sandbox = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("acceptance_t4_1")
        .join(format!("private-{}", std::process::id()));
    let _ = fs::remove_dir_all(&sandbox);
    let folders = [
        "cwd",
        "TEMP",
        "LOCALAPPDATA",
        "APPDATA",
        "ProgramData",
        "USERPROFILE",
    ];
    for folder in folders {
        fs::create_dir_all(sandbox.join(folder)).expect("creates the sandbox");
    }
    let next_to_binary = || -> BTreeSet<OsString> {
        fs::read_dir(host_binary().parent().expect("a folder"))
            .expect("lists the binary's folder")
            .map(|entry| entry.expect("an entry").file_name())
            .collect()
    };
    let before = next_to_binary();

    let mut host = Host::spawn(host_binary(), |command| {
        command
            .env(PIPE_ENV, &pipe)
            .current_dir(sandbox.join("cwd"))
            .env("TEMP", sandbox.join("TEMP"))
            .env("TMP", sandbox.join("TEMP"))
            .env("LOCALAPPDATA", sandbox.join("LOCALAPPDATA"))
            .env("APPDATA", sandbox.join("APPDATA"))
            .env("ProgramData", sandbox.join("ProgramData"))
            .env("ALLUSERSPROFILE", sandbox.join("ProgramData"))
            .env("USERPROFILE", sandbox.join("USERPROFILE"));
    });

    host.send(&request(
        "zqsecret-msg-blocklist",
        json!({ "type": "get_blocklist", "id": "zqsecret-blocklist-id" }),
    ));
    let answer = host.response_to("zqsecret-msg-blocklist");
    assert_eq!(
        answer["payload"]["blocklist"]["name"],
        "zqsecret-response-name"
    );
    host.send(&request(
        "zqsecret-msg-stop",
        json!({ "type": "stop_session", "text": "zqsecret-stop-text" }),
    ));
    assert_eq!(
        host.response_to("zqsecret-msg-stop"),
        not_permitted("zqsecret-msg-stop")
    );
    host.send_body(b"zqsecret-garbage that isn't JSON");
    let _ = host.receive(WAIT);
    host.send(&request("zqsecret-msg-sub", json!({ "type": "subscribe" })));
    let _ = host.response_to("zqsecret-msg-sub");
    service.push(&with_newline(&padded(
        "zqsecret-ev-big",
        "event",
        "blocklist_changed",
        r#","id":"zqsecret-big-event""#,
        BROWSER_MAX + 1,
    )));
    thread::sleep(OBSERVE);
    host.close_stdin();
    let status = host.wait_exit(EXIT_LIMIT, "stdin closed");
    assert!(status.success(), "{status}");

    host.assert_stderr_clean(&["zqsecret"]);
    for folder in folders {
        let left: Vec<PathBuf> = fs::read_dir(sandbox.join(folder))
            .expect("lists a sandbox folder")
            .map(|entry| entry.expect("an entry").path())
            .collect();
        assert!(
            left.is_empty(),
            "the host wrote files in {folder}: {left:?}"
        );
    }
    assert_eq!(
        next_to_binary(),
        before,
        "the host wrote no file next to itself"
    );
}

// ---------------------------------------------------------------------------
// AC6: manifest templates
// ---------------------------------------------------------------------------

/// The workspace's folder, as a plain drive path: without the `\\?\` prefix
/// `canonicalize` adds, which `pwsh -File` refuses under its default
/// execution policy (RemoteSigned).
fn workspace() -> PathBuf {
    let canonical = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("the workspace exists");
    let text = canonical.to_str().expect("a UTF-8 path");
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text))
}

/// Checks the parts of a manifest every variant shares; returns its
/// `allowed_origins` and `path`.
fn check_manifest(manifest: &Value, what: &str) -> (Vec<String>, String) {
    let keys: BTreeSet<&str> = manifest
        .as_object()
        .unwrap_or_else(|| panic!("{what}: a JSON object"))
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["allowed_origins", "description", "name", "path", "type"]),
        "{what}: exactly the keys Chrome and Edge read"
    );
    assert_eq!(manifest["name"], HOST_NAME, "{what}");
    assert_eq!(manifest["type"], "stdio", "{what}");
    assert!(
        manifest["description"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty()),
        "{what}: a description"
    );
    let path = manifest["path"]
        .as_str()
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| panic!("{what}: a path"))
        .to_owned();
    let origins: Vec<String> = manifest["allowed_origins"]
        .as_array()
        .unwrap_or_else(|| panic!("{what}: allowed_origins is a list"))
        .iter()
        .map(|origin| origin.as_str().expect("an origin is text").to_owned())
        .collect();
    assert!(!origins.is_empty(), "{what}: at least one origin");
    for origin in &origins {
        let id = origin
            .strip_prefix("chrome-extension://")
            .and_then(|rest| rest.strip_suffix('/'))
            .unwrap_or_else(|| panic!("{what}: {origin} is a chrome-extension://…/ origin"));
        assert!(
            !id.is_empty() && !id.contains(['*', '/', '?', ' ']),
            "{what}: {origin} names one extension, no wildcard"
        );
    }
    (origins, path)
}

#[test]
fn the_manifest_templates_declare_the_stdio_host_for_named_extensions_only() {
    for browser in ["chrome", "edge"] {
        let file = workspace()
            .join("installer")
            .join("nmh")
            .join(format!("{browser}.json"));
        let bytes = fs::read(&file).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
        let manifest: Value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|error| panic!("{} is JSON without a BOM: {error}", file.display()));
        check_manifest(&manifest, &file.display().to_string());
    }
}

// ---------------------------------------------------------------------------
// AC7: installer/dev/register-nmh.ps1
// ---------------------------------------------------------------------------

fn script() -> PathBuf {
    workspace()
        .join("installer")
        .join("dev")
        .join("register-nmh.ps1")
}

/// A `pwsh` command that shares nothing with the tests running beside it:
/// without the inherited `PSModulePath`, and with its own module analysis
/// cache. Many `pwsh` processes at once share that cache, and a race on it
/// made `Test-Path` fail to load its dynamic parameters.
fn isolated_pwsh() -> Command {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("acceptance_t4_1_pwsh");
    fs::create_dir_all(&folder).expect("creates the module cache folder");
    let mut command = Command::new("pwsh");
    command.env_remove("PSModulePath").env(
        "PSModuleAnalysisCachePath",
        folder.join(format!("cache-{}-{n}", std::process::id())),
    );
    command
}

/// Runs the development script with `args`.
fn run_script(args: &[OsString]) -> Output {
    assert!(script().is_file(), "{} doesn't exist", script().display());
    isolated_pwsh()
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(script())
        .args(args)
        .output()
        .expect("pwsh runs (PowerShell 7 must be installed)")
}

fn os(text: impl Into<OsString>) -> OsString {
    text.into()
}

/// Runs `command` in PowerShell and returns what it printed, trimmed.
fn pwsh(command: &str) -> String {
    let output = isolated_pwsh()
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!(
            "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); {command}"
        ))
        .output()
        .expect("pwsh runs");
    assert!(
        output.status.success(),
        "pwsh failed: {command}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("UTF-8 output")
        .trim()
        .to_owned()
}

/// Where the tests' registry keys go.
const TEST_PARENT: &str = r"HKCU:\Software\KeitoraTest";

/// A registry key of one test under `HKCU:\Software\KeitoraTest`, deleted
/// when dropped.
struct TestRoot {
    path: String,
}

impl TestRoot {
    fn new(test: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        Self {
            path: format!(r"{TEST_PARENT}\t4-1-{test}-{}-{n}", std::process::id()),
        }
    }

    fn chrome_key(&self) -> String {
        format!(
            r"{}\Google\Chrome\NativeMessagingHosts\{HOST_NAME}",
            self.path
        )
    }

    fn edge_key(&self) -> String {
        format!(
            r"{}\Microsoft\Edge\NativeMessagingHosts\{HOST_NAME}",
            self.path
        )
    }
}

impl Drop for TestRoot {
    fn drop(&mut self) {
        let _ = isolated_pwsh()
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(format!(
                "Remove-Item -LiteralPath '{}' -Recurse -Force -ErrorAction SilentlyContinue; \
                 if (-not (Get-ChildItem -LiteralPath '{TEST_PARENT}' -ErrorAction SilentlyContinue)) \
                 {{ Remove-Item -LiteralPath '{TEST_PARENT}' -ErrorAction SilentlyContinue }}",
                self.path
            ))
            .output();
    }
}

/// Whether each of `keys` exists.
fn keys_exist(keys: &[String]) -> Vec<bool> {
    let tests: Vec<String> = keys
        .iter()
        .map(|key| format!("(Test-Path -LiteralPath '{key}')"))
        .collect();
    pwsh(&format!("@({}) -join ','", tests.join(",")))
        .split(',')
        .map(|answer| answer == "True")
        .collect()
}

/// The default value of `key`.
fn default_value(key: &str) -> String {
    pwsh(&format!("(Get-Item -LiteralPath '{key}').GetValue('')"))
}

/// A fresh folder for one test.
fn temp_folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("acceptance_t4_1")
        .join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("creates a test folder");
    folder
}

/// Reads the manifest a registry key points to, and checks it: absolute,
/// inside `manifest_dir`, UTF-8 JSON without a BOM, for `HOST_NAME`, with
/// `extension_id`'s origin only. Returns its `path`.
fn registered_manifest(key: &str, manifest_dir: &Path, extension_id: &str) -> PathBuf {
    let file = PathBuf::from(default_value(key));
    assert!(
        file.is_absolute(),
        "{key} points to an absolute path: {}",
        file.display()
    );
    assert!(
        file.canonicalize()
            .unwrap_or_else(|error| panic!("{} exists: {error}", file.display()))
            .starts_with(manifest_dir.canonicalize().expect("the folder exists")),
        "the manifest {} is written in -ManifestDir {}",
        file.display(),
        manifest_dir.display()
    );
    let bytes = fs::read(&file).expect("reads the manifest");
    assert!(
        !bytes.starts_with(&[0xef, 0xbb, 0xbf]),
        "{}: no BOM",
        file.display()
    );
    let manifest: Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|error| panic!("{} is JSON: {error}", file.display()));
    let (origins, path) = check_manifest(&manifest, &file.display().to_string());
    assert_eq!(origins, [format!("chrome-extension://{extension_id}/")]);
    let path = PathBuf::from(path);
    assert!(
        path.is_absolute(),
        "the host path is absolute: {}",
        path.display()
    );
    path
}

/// Whether `a` and `b` name the same file: the same file on disk if both
/// exist, otherwise the same path, ignoring case and a `\\?\` prefix.
fn same_file(a: &Path, b: &Path) -> bool {
    if let (Ok(a), Ok(b)) = (a.canonicalize(), b.canonicalize()) {
        return a == b;
    }
    let plain = |path: &Path| {
        let text = path.to_string_lossy().replace('/', "\\").to_lowercase();
        text.strip_prefix(r"\\?\")
            .map_or_else(|| text.clone(), str::to_owned)
    };
    plain(a) == plain(b)
}

#[test]
fn the_dev_script_registers_the_host_for_chrome_and_edge() {
    let root = TestRoot::new("register");
    let folder = temp_folder("register");
    let manifests = folder.join("manifests");
    // A path with a space and a non-ASCII letter, which JSON must carry.
    let host = folder.join("Fake host é").join("keitora-nmh.exe");
    fs::create_dir_all(host.parent().expect("a folder")).expect("creates the folder");
    fs::write(&host, b"").expect("creates a stand-in host");

    for run in 1..=2 {
        let output = run_script(&[
            os("-ExtensionId"),
            os(EXTENSION_ID),
            os("-HostPath"),
            host.clone().into_os_string(),
            os("-ManifestDir"),
            manifests.clone().into_os_string(),
            os("-RegistryRoot"),
            os(&root.path),
        ]);
        assert!(
            output.status.success(),
            "run {run}: the script succeeds\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        for key in [root.chrome_key(), root.edge_key()] {
            let path = registered_manifest(&key, &manifests, EXTENSION_ID);
            assert!(
                same_file(&path, &host),
                "{key}: the manifest names {}",
                path.display()
            );
        }
    }
}

#[test]
fn the_dev_script_defaults_to_the_workspace_s_debug_build() {
    let root = TestRoot::new("default-host");
    let manifests = temp_folder("default-host").join("manifests");
    let expected = workspace()
        .join("target")
        .join("debug")
        .join("keitora-nmh.exe");

    let output = run_script(&[
        os("-ExtensionId"),
        os(EXTENSION_ID),
        os("-ManifestDir"),
        manifests.clone().into_os_string(),
        os("-RegistryRoot"),
        os(&root.path),
    ]);

    assert!(
        output.status.success(),
        "the script succeeds\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for key in [root.chrome_key(), root.edge_key()] {
        let path = registered_manifest(&key, &manifests, EXTENSION_ID);
        assert!(
            same_file(&path, &expected),
            "{key}: the default host is {}, not {}",
            expected.display(),
            path.display()
        );
    }
}

#[test]
fn the_dev_script_refuses_an_invalid_extension_id_and_registers_nothing() {
    let folder = temp_folder("invalid-id");
    let host = folder.join("keitora-nmh.exe");
    fs::write(&host, b"").expect("creates a stand-in host");

    // The same setup with a valid id succeeds, so the refusals below come
    // from the script's check, not from PowerShell failing to run it.
    let control = TestRoot::new("invalid-id-control");
    let valid = run_script(&[
        os("-ExtensionId"),
        os(EXTENSION_ID),
        os("-HostPath"),
        host.clone().into_os_string(),
        os("-ManifestDir"),
        folder.join("manifests-valid").into_os_string(),
        os("-RegistryRoot"),
        os(&control.path),
    ]);
    assert!(
        valid.status.success(),
        "the script runs and accepts a valid id in this setup\n{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    drop(control);

    for (what, id) in [
        ("empty", String::new()),
        ("31 letters", "a".repeat(31)),
        ("33 letters", "a".repeat(33)),
        ("uppercase", EXTENSION_ID.to_uppercase()),
        ("a letter after p", format!("{}q", "a".repeat(31))),
        ("a digit", format!("{}1", "a".repeat(31))),
        ("a wildcard", format!("{}*", "a".repeat(31))),
        ("an origin", format!("chrome-extension://{EXTENSION_ID}/")),
        ("a leading space", format!(" {}", "a".repeat(31))),
        ("a quote", format!("{}\"", "a".repeat(31))),
    ] {
        let root = TestRoot::new("invalid-id");
        let manifests = folder.join(format!("manifests-{}", what.replace(' ', "-")));
        let output = run_script(&[
            os("-ExtensionId"),
            os(id),
            os("-HostPath"),
            host.clone().into_os_string(),
            os("-ManifestDir"),
            manifests.clone().into_os_string(),
            os("-RegistryRoot"),
            os(&root.path),
        ]);

        assert!(
            !output.status.success(),
            "{what}: the script refuses the id"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stderr.contains("AuthorizationManager") && !stderr.contains("SecurityError"),
            "{what}: PowerShell ran the script, which refused the id itself\n{stderr}"
        );
        assert_eq!(
            keys_exist(&[root.chrome_key(), root.edge_key()]),
            [false, false],
            "{what}: nothing is registered"
        );
        let written = fs::read_dir(&manifests).map_or(0, Iterator::count);
        assert_eq!(written, 0, "{what}: no manifest is written");
    }
}

#[test]
fn unregister_removes_both_keys_and_nothing_else() {
    let root = TestRoot::new("unregister");
    let folder = temp_folder("unregister");
    let host = folder.join("keitora-nmh.exe");
    fs::write(&host, b"").expect("creates a stand-in host");
    let registered = run_script(&[
        os("-ExtensionId"),
        os(EXTENSION_ID),
        os("-HostPath"),
        host.into_os_string(),
        os("-ManifestDir"),
        folder.join("manifests").into_os_string(),
        os("-RegistryRoot"),
        os(&root.path),
    ]);
    assert!(registered.status.success(), "registering succeeds");
    let chrome_other = format!(
        r"{}\Google\Chrome\NativeMessagingHosts\com.example.other",
        root.path
    );
    let edge_other = format!(
        r"{}\Microsoft\Edge\NativeMessagingHosts\com.example.other",
        root.path
    );
    pwsh(&format!(
        "New-Item -Path '{chrome_other}' -Force | Out-Null; New-Item -Path '{edge_other}' -Force | Out-Null"
    ));

    let output = run_script(&[os("-Unregister"), os("-RegistryRoot"), os(&root.path)]);

    assert!(
        output.status.success(),
        "unregistering succeeds without an extension id\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        keys_exist(&[root.chrome_key(), root.edge_key(), chrome_other, edge_other]),
        [false, false, true, true],
        "both Keitora keys are gone; other hosts' keys stay"
    );
}

#[test]
fn the_dev_script_starts_with_the_spdx_header() {
    let text = fs::read_to_string(script()).expect("installer/dev/register-nmh.ps1 exists");
    assert_eq!(
        text.lines().next(),
        Some("# SPDX-License-Identifier: MIT OR Apache-2.0")
    );
}
