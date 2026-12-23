// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which browser started the client of a pipe connection: never from the
//! message, always from the process tree (T-4.6, #238).
//!
//! Chrome, Edge and Brave start the native messaging host themselves,
//! directly or through `cmd.exe`, so the host's first ancestors include the
//! browser's main process. [`identify`] walks up from the pipe client's
//! process, at most [`MAX_ANCESTORS`] steps, and accepts the first ancestor
//! whose image file name, read from the kernel, is a supported browser's
//! (`chrome.exe`, `msedge.exe` or `brave.exe`, in any folder), only if:
//!
//! - the client process runs as the user of the token Windows captured when
//!   it opened the pipe, and the browser's process as that user too;
//! - each process on the way was created no later than its child, so a
//!   parent id that Windows gave to a newer process after the parent exited
//!   never counts.
//!
//! Every process on the way is kept open until the walk ends, so that no id
//! can be reused meanwhile. Any failure to learn something refuses the
//! report.
//!
//! What it doesn't prove: a program of the user can name any of the user's
//! processes as the parent of a process it creates, and the user can
//! register a native messaging host of their own (`docs/threat-model.md`).
//! It keeps out the desktop app, scripts and any program that merely sends
//! the message; it isn't a boundary against the user.

use std::collections::HashMap;

use keitora_ipc::Browser;
use keitora_sys::process::{ProcessAccess, ProcessHandle, parent_process_ids};
use keitora_sys::security::Token;

use super::ExtensionSettings;
use crate::pipe::Reporter;

/// How many ancestors of the pipe client are looked at: the browser, or a
/// launcher such as `cmd.exe`, then the browser, with one step to spare.
pub const MAX_ANCESTORS: usize = 3;

/// The browser that started `reporter`'s process, by the names of
/// `settings`; `None` if no supported browser did, or if it can't be told.
///
/// It walks up at most [`MAX_ANCESTORS`] ancestors, each created no later
/// than its child, to the first whose image file name is a browser's, and
/// accepts it only if it and the client run as the user of the pipe's token.
/// It keeps out programs that merely send the message, not the user.
#[must_use]
pub fn identify(reporter: &Reporter, settings: &ExtensionSettings) -> Option<Browser> {
    walk(
        &mut SystemProcesses::default(),
        reporter.process_id,
        &reporter.identity.sid,
        settings,
    )
}

/// What the walk needs to know about processes, so that it can be tested
/// without starting any.
trait Processes {
    /// A process, open for as long as the value lives.
    type Process;

    /// Opens the process `id` for reading.
    fn open(&mut self, id: u32) -> Option<Self::Process>;

    /// The id of the process that created the process `id`, as Windows
    /// recorded it.
    fn parent_id(&mut self, id: u32) -> Option<u32>;

    /// When `process` was created, in 100 ns units.
    fn created(&self, process: &Self::Process) -> Option<u64>;

    /// The file name of `process`'s executable, from the kernel.
    fn file_name(&self, process: &Self::Process) -> Option<String>;

    /// The SID of `process`'s token user, in text form.
    fn sid(&self, process: &Self::Process) -> Option<String>;
}

/// Walks up from the client `client_id`, whose pipe token's user is
/// `client_sid`, to the browser that started it.
fn walk<P: Processes>(
    processes: &mut P,
    client_id: u32,
    client_sid: &str,
    settings: &ExtensionSettings,
) -> Option<Browser> {
    let client = processes.open(client_id)?;
    if processes.sid(&client)? != client_sid {
        return None;
    }
    let mut child_created = processes.created(&client)?;
    let mut child_id = client_id;
    // Kept open until the walk ends, so that no id on the way is reused.
    let mut held = vec![client];
    for _ in 0..MAX_ANCESTORS {
        let parent_id = processes.parent_id(child_id)?;
        if parent_id == child_id || parent_id == 0 {
            return None;
        }
        let parent = processes.open(parent_id)?;
        let created = processes.created(&parent)?;
        if created > child_created {
            // The parent exited and its id went to a newer process.
            return None;
        }
        let browser = processes
            .file_name(&parent)
            .and_then(|name| settings.browser_of_exe(&name));
        if let Some(browser) = browser {
            return (processes.sid(&parent)? == client_sid).then_some(browser);
        }
        child_created = created;
        child_id = parent_id;
        held.push(parent);
    }
    None
}

/// The real processes, with one snapshot of their parents taken when first
/// needed.
#[derive(Debug, Default)]
struct SystemProcesses {
    /// The parent of each process, once read.
    parents: Option<HashMap<u32, u32>>,
}

impl Processes for SystemProcesses {
    type Process = ProcessHandle;

    fn open(&mut self, id: u32) -> Option<ProcessHandle> {
        ProcessHandle::open(id, ProcessAccess::Inspect).ok()
    }

    fn parent_id(&mut self, id: u32) -> Option<u32> {
        if self.parents.is_none() {
            self.parents = parent_process_ids().ok();
        }
        self.parents.as_ref()?.get(&id).copied()
    }

    fn created(&self, process: &ProcessHandle) -> Option<u64> {
        process.creation_time().ok()
    }

    fn file_name(&self, process: &ProcessHandle) -> Option<String> {
        let path = process.image_path().ok()?;
        let path = path.to_string_lossy();
        path.rsplit(['\\', '/']).next().map(str::to_owned)
    }

    fn sid(&self, process: &ProcessHandle) -> Option<String> {
        Token::of_process(process).ok()?.user_sid().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipe::ClientIdentity;

    const USER: &str = "S-1-5-21-1-2-3-1001";

    /// A fake process: its parent, creation time, file name and user.
    #[derive(Debug, Clone)]
    struct Fake {
        parent: u32,
        created: u64,
        name: &'static str,
        sid: &'static str,
    }

    #[derive(Debug, Default)]
    struct FakeTree(HashMap<u32, Fake>);

    impl FakeTree {
        fn with(mut self, id: u32, parent: u32, created: u64, name: &'static str) -> Self {
            self.0.insert(
                id,
                Fake {
                    parent,
                    created,
                    name,
                    sid: USER,
                },
            );
            self
        }

        fn sid(mut self, id: u32, sid: &'static str) -> Self {
            self.0.get_mut(&id).expect("a process").sid = sid;
            self
        }
    }

    impl Processes for FakeTree {
        type Process = Fake;

        fn open(&mut self, id: u32) -> Option<Fake> {
            self.0.get(&id).cloned()
        }

        fn parent_id(&mut self, id: u32) -> Option<u32> {
            self.0.get(&id).map(|process| process.parent)
        }

        fn created(&self, process: &Fake) -> Option<u64> {
            Some(process.created)
        }

        fn file_name(&self, process: &Fake) -> Option<String> {
            Some(process.name.to_owned())
        }

        fn sid(&self, process: &Fake) -> Option<String> {
            Some(process.sid.to_owned())
        }
    }

    fn identify_in(tree: FakeTree, client: u32) -> Option<Browser> {
        let mut tree = tree;
        walk(&mut tree, client, USER, &ExtensionSettings::default())
    }

    #[test]
    fn finds_the_browser_among_the_first_three_ancestors() {
        let tree = || {
            FakeTree::default()
                .with(8, 4, 1, "explorer.exe")
                .with(12, 8, 2, "chrome.exe")
                .with(16, 12, 3, "cmd.exe")
                .with(20, 16, 4, "launcher.exe")
                .with(24, 20, 5, "keitora-nmh.exe")
                .with(28, 24, 6, "keitora-nmh.exe")
        };
        assert_eq!(identify_in(tree(), 16), Some(Browser::Chrome), "parent");
        assert_eq!(identify_in(tree(), 24), Some(Browser::Chrome), "third");
        assert_eq!(identify_in(tree(), 28), None, "fourth");
        assert_eq!(identify_in(tree(), 12), None, "the browser itself");
        let edge =
            FakeTree::default()
                .with(8, 4, 1, "MSEDGE.EXE")
                .with(12, 8, 2, "keitora-nmh.exe");
        assert_eq!(identify_in(edge, 12), Some(Browser::Edge));
    }

    #[test]
    fn a_parent_created_after_its_child_never_counts() {
        let reused =
            FakeTree::default()
                .with(8, 4, 9, "chrome.exe")
                .with(12, 8, 5, "keitora-nmh.exe");
        assert_eq!(identify_in(reused, 12), None);
        let same_tick =
            FakeTree::default()
                .with(8, 4, 5, "chrome.exe")
                .with(12, 8, 5, "keitora-nmh.exe");
        assert_eq!(identify_in(same_tick, 12), Some(Browser::Chrome));
    }

    #[test]
    fn the_browser_and_the_client_must_be_the_pipe_clients_user() {
        let tree = || {
            FakeTree::default()
                .with(8, 4, 1, "chrome.exe")
                .with(12, 8, 2, "keitora-nmh.exe")
        };
        assert_eq!(
            identify_in(tree().sid(8, "S-1-5-21-1-2-3-1002"), 12),
            None,
            "another user's browser"
        );
        assert_eq!(
            identify_in(tree().sid(12, "S-1-5-18"), 12),
            None,
            "a client process that isn't the pipe's client"
        );
    }

    #[test]
    fn a_missing_or_looping_tree_is_refused() {
        assert_eq!(identify_in(FakeTree::default(), 12), None, "no client");
        let orphan = FakeTree::default().with(12, 8, 2, "keitora-nmh.exe");
        assert_eq!(identify_in(orphan, 12), None, "parent gone");
        let looping = FakeTree::default().with(12, 12, 2, "keitora-nmh.exe");
        assert_eq!(identify_in(looping, 12), None);
        let idle = FakeTree::default().with(12, 0, 2, "keitora-nmh.exe");
        assert_eq!(identify_in(idle, 12), None);
    }

    #[test]
    fn this_process_was_started_by_no_browser() {
        let own = ClientIdentity::of_current_process().expect("the identity");
        let reporter = Reporter {
            connection: 0,
            process_id: keitora_sys::process::current_process_id(),
            identity: own,
        };
        let settings = ExtensionSettings::from_vars(|name| {
            (name == super::super::BROWSER_EXE_PREFIX_ENV).then(|| "zq-unit-none-".to_owned())
        });
        assert_eq!(identify(&reporter, &settings), None);
    }
}
