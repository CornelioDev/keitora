// SPDX-License-Identifier: MIT OR Apache-2.0

//! The subscription to the service's events, re-emitted to the interface.
//!
//! When the app starts, a task opens a connection of its own to the service,
//! sends `Subscribe`, and re-emits every event it reads, in order, as the
//! Tauri event [`SERVICE_EVENT`] with the protocol's flat payload. Each frame
//! is decoded by `keitora-ipc` first: a frame it rejects, such as one over
//! the size limit or an event with an unknown phase, is dropped, and an
//! event reaches the interface with only the protocol's fields, as
//! `keitora-ipc` serializes it.
//!
//! When the connection ends, or can't be made, the task tries again after a
//! delay that starts at [`FIRST_RETRY`] and doubles up to [`LAST_RETRY`], so
//! the app follows the service when it starts or restarts later. It never
//! sends anything to a server it doesn't trust (`crate::client::connect`).
//! Events sent while it wasn't subscribed are lost.
//!
//! The tray (`crate::tray`) follows the session through this task too: each
//! time the service accepts the subscription, the tray asks it for the state
//! (`GetState`), as events may have been missed; it takes the state of every
//! `state_changed`; and it forgets the state when the subscription ends.
//! The notifications (`crate::notify`) do the same with the phase, and every
//! event is offered to them: those that get a notice show it as a toast.
//! A notice's alarm is handed to the player (`crate::alarm`), which this task
//! never waits for.

use std::time::Duration;

use keitora_ipc::{
    Envelope, Event, FrameReader, Message, MessageId, Request, Response, decode, encode,
};
use tauri::{AppHandle, Emitter as _, Manager as _, Runtime};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::SERVICE_EVENT;
use crate::alarm::Player;
use crate::client::connect;
use crate::config::ClientConfig;
use crate::{notify, tray};

/// The delay before the first new attempt after a subscription ends or
/// fails.
const FIRST_RETRY: Duration = Duration::from_millis(500);

/// The longest delay between two attempts. Once the service is up, the
/// subscription is made again within this, well within the 15 seconds the
/// interface may wait.
const LAST_RETRY: Duration = Duration::from_secs(5);

/// How many bytes one read takes from the pipe.
const READ_CHUNK: usize = 64 * 1024;

/// The id of the `Subscribe` request.
const SUBSCRIBE_ID: &str = "subscribe";

/// Starts following the service's events for `app`, on Tauri's async
/// runtime. The task runs as long as the app.
pub(crate) fn start<R: Runtime>(app: &AppHandle<R>, config: ClientConfig) {
    tauri::async_runtime::spawn(follow(app.clone(), config));
}

/// Subscribes, re-emits events until the connection ends, and starts over.
async fn follow<R: Runtime>(app: AppHandle<R>, config: ClientConfig) {
    let mut delay = FIRST_RETRY;
    loop {
        let subscribed = subscribe(&app, &config).await;
        // What happens until the next subscription is missed.
        tray::forget_state(&app);
        notify::forget_state(&app);
        if subscribed {
            // It worked until the connection ended: the service may only be
            // restarting.
            delay = FIRST_RETRY;
        }
        tokio::time::sleep(delay).await;
        delay = delay.saturating_mul(2).min(LAST_RETRY);
    }
}

/// Makes one subscription and re-emits its events until its connection
/// ends. Returns whether the service accepted it.
async fn subscribe<R: Runtime>(app: &AppHandle<R>, config: &ClientConfig) -> bool {
    let Ok(id) = MessageId::new(SUBSCRIBE_ID) else {
        return false;
    };
    let Ok(request) = encode(&Envelope::new(
        id.clone(),
        Message::Request(Request::Subscribe),
    )) else {
        return false;
    };
    let Ok(mut pipe) = connect(config).await else {
        return false;
    };
    if pipe.write_all(&request).await.is_err() {
        return false;
    }
    let mut subscribed = false;
    let mut reader = FrameReader::new();
    let mut buffer = vec![0_u8; READ_CHUNK];
    loop {
        let count = match pipe.read(&mut buffer).await {
            Ok(0) | Err(_) => return subscribed,
            Ok(count) => count,
        };
        let Some(chunk) = buffer.get(..count) else {
            return subscribed;
        };
        // A frame over the limit, or one `keitora-ipc` rejects, is skipped.
        for envelope in reader
            .push(chunk)
            .into_iter()
            .filter_map(Result::ok)
            .filter_map(|frame| decode(&frame).ok())
        {
            match envelope.message() {
                Message::Event(event) => {
                    if let Event::StateChanged { state } = event {
                        tray::state_changed(app, state.clone());
                    }
                    if let Some(notice) = notify::notice_for(app, event) {
                        // On its own, so that it sounds even if Windows
                        // doesn't show the notification.
                        if let Some(player) = app.try_state::<Player>() {
                            player.play(notice.alarm);
                        }
                        notify::show(app, notice);
                    }
                    // Emitting fails only if the app is gone, and then
                    // nobody is left to tell.
                    let _ = app.emit(SERVICE_EVENT, event);
                }
                Message::Response(Response::Subscribed) if envelope.id() == &id => {
                    subscribed = true;
                    tray::read_state(app);
                    notify::read_state(app);
                }
                // The service refused the subscription: try again later.
                Message::Response(Response::Error { .. }) if envelope.id() == &id => {
                    return subscribed;
                }
                Message::Response(_) | Message::Request(_) => {}
            }
        }
    }
}
