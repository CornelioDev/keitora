// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[test]
fn the_limits_are_the_documented_ones() {
    assert_eq!(PROTOCOL_VERSION, 1);
    assert_eq!(MAX_PAGE_LIMIT, 100);
    assert_eq!(MAX_STOP_TEXT_BYTES, 1024);
    assert_eq!(MAX_FRAME_LEN, 8 * 1024 * 1024);
}

#[test]
fn a_request_survives_encode_reader_decode() {
    let id = MessageId::new("a-1").expect("a valid id");
    let envelope = Envelope::new(id, Message::Request(Request::Subscribe));
    let bytes = encode(&envelope).expect("encodes");
    let frames = FrameReader::new().push(&bytes);
    let frame = frames.into_iter().next().expect("one frame").expect("ok");
    assert_eq!(decode(&frame).expect("decodes"), envelope);
}

#[test]
fn a_client_cant_say_whose_open_apps_it_asks_about() {
    let frame = br#"{"v":1,"id":"a-1","kind":"request","payload":{
        "type":"list_apps_to_close","blocklist_id":"work","sid":"S-1-5-21-1","path":"C:\\a.exe"
    }}"#;
    let decoded = decode(frame).expect("decodes");
    assert_eq!(
        decoded.message(),
        &Message::Request(Request::ListAppsToClose {
            blocklist_id: "work".to_owned()
        })
    );
}
