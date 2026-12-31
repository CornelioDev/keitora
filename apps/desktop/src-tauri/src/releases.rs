// SPDX-License-Identifier: MIT OR Apache-2.0

//! The releases page (T-6.20, [ADR-0045]): the command behind "Open releases
//! page" in the notice of a new version.
//!
//! The command takes no argument, so neither the interface nor anything it
//! read, such as GitHub's answer, can choose what is opened.
//!
//! [ADR-0045]: https://github.com/CornelioDev/keitora/blob/main/docs/adr/0045-opt-in-check-for-new-versions-from-the-webview.md

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use keitora_sys::{com, shell};
use tauri::State;

/// The one page the app opens.
const RELEASES_PAGE: &str = "https://github.com/CornelioDev/keitora/releases";

/// What opens an address for the command.
#[derive(Clone)]
pub(crate) struct Opener(Arc<dyn Fn(&str) + Send + Sync>);

impl Opener {
    /// An opener that opens through `open`, which is called on Tauri's main
    /// thread and so must not block.
    pub(crate) fn new(open: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self(Arc::new(open))
    }
}

/// Opens `address` in the user's default browser, on a thread of its own, and
/// returns at once. While one is being opened, others are dropped, so a
/// hung shell holds up one thread and nothing else. A failure is dropped.
pub(crate) fn open_in_browser(address: &str) {
    static OPENING: AtomicBool = AtomicBool::new(false);
    if OPENING.swap(true, Ordering::SeqCst) {
        return;
    }
    let address = address.to_owned();
    let spawned = thread::Builder::new()
        .name("open-releases-page".to_owned())
        .spawn(move || {
            // A new thread is in no apartment, so this can't fail for being
            // in another; if it fails anyway, opening is still worth a try.
            let apartment = com::enter_apartment();
            let _ = shell::open_web_page(&address);
            drop(apartment);
            OPENING.store(false, Ordering::SeqCst);
        });
    if spawned.is_err() {
        OPENING.store(false, Ordering::SeqCst);
    }
}

/// Opens the project's releases page. Sends nothing to the service.
#[tauri::command]
// Tauri passes the state by value.
#[expect(
    clippy::needless_pass_by_value,
    reason = "a command's State is taken by value"
)]
pub(crate) fn open_releases_page(opener: State<'_, Opener>) {
    (opener.0)(RELEASES_PAGE);
}
