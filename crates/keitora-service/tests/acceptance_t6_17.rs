// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.17, service part: what `AddSite` does to a
//! blocklist, and when it is refused. Test depth: critical. Everything here
//! runs in the test's process, with no `\\.\pipe\keitora`; the way from the
//! extension to a real service is in `acceptance_t6_17_service.rs`.
//!
//! # What these tests expect
//!
//! `ServiceEngine::handle` answers `Request::AddSite { blocklist_id, site }`,
//! in this order, all under the engine's lock:
//!
//! 1. a strict session, in any phase and whatever its blocklist:
//!    `strict_session_locked`;
//! 2. no such blocklist: `not_found`;
//! 3. its site targets already block the whole host, whatever its exceptions
//!    say: `SiteAdded { already_blocked: true }`;
//! 4. an exception would keep the host's home page allowed: `validation` of
//!    `site`, `invalid`;
//! 5. it has `MAX_TARGETS` targets: `validation` of `site`, `too_many`;
//! 6. otherwise it adds one site target at the end, publishes
//!    `BlocklistChanged` and answers `SiteAdded { already_blocked: false }`.
//!
//! A site that isn't a bare host the matcher can use is a `validation` of
//! `site`; when it is found out isn't pinned, only that nothing changes.
//!
//! # Criteria covered
//!
//! - **S1** it adds one site and changes nothing else, stores it and
//!   publishes it: `a_site_is_added_at_the_end_and_nothing_else_changes`.
//! - **S2** it says when the site is already there or an exception would keep
//!   it open, by the matcher's rules, with subdomains, paths, IDN and IP
//!   hosts, and then changes nothing:
//!   `it_is_added_only_when_the_list_does_not_block_or_except_it`.
//! - **S3** the other refusals change nothing: `an_unknown_blocklist_is_not_found`,
//!   `a_full_blocklist_takes_no_more`,
//!   `a_site_that_is_not_a_bare_host_is_refused_by_the_service_too`.
//! - **S4** a strict session refuses it in every phase and for every
//!   blocklist, and lets it through once it ends:
//!   `a_strict_session_refuses_it_in_every_phase_and_for_every_blocklist`.
//! - **S5** a session that isn't strict enforces the site at once:
//!   `a_session_that_is_not_strict_enforces_it_at_once`,
//!   `another_blocklist_does_not_change_what_a_session_enforces`.
//! - **S6** two changes at once lose nothing:
//!   `additions_at_once_are_all_kept`,
//!   `additions_at_once_never_pass_the_limit`,
//!   `an_edit_at_the_same_time_is_never_undone`.
//! - **S7** the site and the blocklist stay out of the logs:
//!   `it_logs_neither_the_site_nor_the_blocklist`.
//!
//! # Verified by review, not here
//!
//! - The answer when the store can't be written (`internal`, as for
//!   `UpsertBlocklist`).

#![cfg(test)]
// The harness is for builds with debug assertions (T-2.9).
#![cfg(debug_assertions)]

#[path = "acceptance_fixtures/engine_watch.rs"]
#[expect(dead_code, reason = "this file takes the events, never counts them")]
mod engine_watch;
#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses only the harness's folders")]
mod harness;
#[path = "acceptance_fixtures/test_clock.rs"]
mod test_clock;

use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_core::model::{AppIdentifiers, Blocklist, MAX_TARGETS, SitePattern, Target};
use keitora_ipc::{
    Event, LockReason, ProtocolError, Request, Response, ValidatedBlocklist, ValidationKind,
};
use keitora_service::engine::{EventSink, ServiceEngine};
use keitora_service::pipe::RequestHandler as _;
use keitora_service::store::Store;
use serde_json::Value;

use self::engine_watch::{Published, keep_logs, logs};
use self::harness::Sandbox;
use self::test_clock::TestClock;

/// The name of this suite's folder under Cargo's temporary folder.
const SUITE: &str = "acceptance_t6_17";

/// The blocklist the tests add to, unless they say otherwise.
const WORK: &str = "work";

/// A second blocklist.
const PLAY: &str = "play";

/// The cases the extension's tests read too.
const CASES: &str = include_str!("acceptance_fixtures/add_site.json");

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// An engine on a store of its own.
struct Harness {
    sandbox: Sandbox,
    clock: TestClock,
    published: Arc<Published>,
    engine: Arc<ServiceEngine>,
}

/// An engine on a fresh store that holds `blocklists`.
fn harness(test_name: &str, blocklists: &[Blocklist]) -> Harness {
    keep_logs();
    let sandbox = Sandbox::new(SUITE, test_name);
    let mut store = Store::open(sandbox.data()).expect("test setup: the store opens");
    for blocklist in blocklists {
        blocklist.validate().expect("test setup: a valid blocklist");
        store
            .put_blocklist(blocklist)
            .expect("test setup: stores the blocklist");
    }
    let now = UNIX_EPOCH
        .checked_add(Duration::from_secs(1_800_000_000))
        .expect("a valid time");
    let clock = TestClock::new(now);
    let published = Arc::new(Published::default());
    let sink: Arc<dyn EventSink> = published.clone();
    let engine = ServiceEngine::new(store, clock.shared(), sink).expect("the engine starts");
    Harness {
        sandbox,
        clock,
        published,
        engine: Arc::new(engine),
    }
}

impl Harness {
    /// Adds `site` to the blocklist `id`.
    fn add(&self, id: &str, site: &str) -> Response {
        self.engine.handle(add_site(id, site))
    }

    /// The blocklist `id`, as the service gives it.
    fn list(&self, id: &str) -> Blocklist {
        match self
            .engine
            .handle(Request::GetBlocklist { id: id.to_owned() })
        {
            Response::Blocklist { blocklist } => blocklist.into_blocklist(),
            other => panic!("GetBlocklist {id} answered {other:?}"),
        }
    }

    /// Starts a session on `WORK`.
    fn start(&self, preset: PomodoroPreset, lock: LockKind) {
        assert_eq!(
            self.engine.handle(Request::StartSession {
                blocklist_id: WORK.to_owned(),
                preset,
                lock,
            }),
            Response::Ok
        );
        self.published.take();
    }

    /// The targets being enforced now; none when nothing blocks.
    fn enforced(&self) -> Vec<Target> {
        self.engine
            .enforcement()
            .blocking_at(&self.clock)
            .map(|blocking| blocking.blocklist().targets.clone())
            .unwrap_or_default()
    }

    /// Checks that `refused` was the answer and that nothing changed:
    /// `before` is `WORK` as it was.
    fn assert_unchanged(&self, before: &Blocklist, what: &str) {
        assert_eq!(&self.list(WORK), before, "{what}");
        assert_eq!(self.published.take(), Vec::new(), "{what}");
    }
}

fn add_site(id: &str, site: &str) -> Request {
    Request::AddSite {
        blocklist_id: id.to_owned(),
        site: SitePattern::new(site),
    }
}

fn site(pattern: &str) -> Target {
    Target::Site {
        pattern: SitePattern::new(pattern),
    }
}

/// An app no test starts.
fn app() -> Target {
    Target::App {
        name: "Steam".to_owned(),
        ids: AppIdentifiers {
            windows_exe: Some("zq-t617-never.exe".to_owned()),
            ..AppIdentifiers::default()
        },
    }
}

/// A blocklist with an app, then the site targets `sites`.
fn blocklist(id: &str, sites: &[&str], exceptions: &[&str]) -> Blocklist {
    let mut targets = vec![app()];
    targets.extend(sites.iter().map(|pattern| site(pattern)));
    Blocklist {
        id: id.to_owned(),
        name: format!("List {id}"),
        color: "#336699".to_owned(),
        targets,
        exceptions: exceptions
            .iter()
            .map(|pattern| SitePattern::new(*pattern))
            .collect(),
        block_during_breaks: true,
    }
}

/// `blocklist` with app targets until it has `count` targets.
fn filled(mut blocklist: Blocklist, count: usize) -> Blocklist {
    blocklist.targets.resize(count, app());
    blocklist
}

/// `blocklist` with one more site target, at the end.
fn with_site(mut blocklist: Blocklist, pattern: &str) -> Blocklist {
    blocklist.targets.push(site(pattern));
    blocklist
}

fn added() -> Response {
    Response::SiteAdded {
        already_blocked: false,
    }
}

fn already_blocked() -> Response {
    Response::SiteAdded {
        already_blocked: true,
    }
}

/// The refusal of a site for `kind`.
fn site_refused(kind: ValidationKind) -> Response {
    Response::Error {
        error: ProtocolError::Validation {
            field: "site".to_owned(),
            kind,
        },
    }
}

fn strict_locked() -> Response {
    Response::Error {
        error: ProtocolError::StrictSessionLocked {
            reason: LockReason::UntilTimerEnds,
        },
    }
}

fn not_found() -> Response {
    Response::Error {
        error: ProtocolError::NotFound,
    }
}

fn changed(id: &str) -> Vec<Event> {
    vec![Event::BlocklistChanged { id: id.to_owned() }]
}

/// Runs every job on a thread of its own, all at once, and returns their
/// answers in order.
fn at_once(engine: &Arc<ServiceEngine>, requests: Vec<Request>) -> Vec<Response> {
    let barrier = Arc::new(Barrier::new(requests.len()));
    let threads: Vec<_> = requests
        .into_iter()
        .map(|request| {
            let (engine, barrier) = (Arc::clone(engine), Arc::clone(&barrier));
            thread::spawn(move || {
                barrier.wait();
                engine.handle(request)
            })
        })
        .collect();
    threads
        .into_iter()
        .map(|thread| thread.join().expect("no thread panics"))
        .collect()
}

// ---------------------------------------------------------------------------
// S1: what it adds
// ---------------------------------------------------------------------------

#[test]
fn a_site_is_added_at_the_end_and_nothing_else_changes() {
    let work = blocklist(WORK, &["reddit.example/r"], &["docs.example"]);
    let play = blocklist(PLAY, &["games.example"], &[]);
    let h = harness("added", &[work.clone(), play.clone()]);

    assert_eq!(h.add(WORK, "news.example"), added());
    let expected = with_site(work, "news.example");
    assert_eq!(h.list(WORK), expected);
    assert_eq!(h.published.take(), changed(WORK));

    // Again, and a subdomain of it: there is nothing to add.
    for again in ["news.example", "live.news.example"] {
        assert_eq!(h.add(WORK, again), already_blocked(), "{again}");
        h.assert_unchanged(&expected, again);
    }
    assert_eq!(h.list(PLAY), play, "the other blocklist");

    // It is on the disk, not only in memory.
    let Harness {
        sandbox, engine, ..
    } = h;
    drop(engine);
    let store = Store::open(sandbox.data()).expect("the store opens again");
    assert_eq!(store.blocklist(WORK).expect("reads"), Some(expected));
}

// ---------------------------------------------------------------------------
// S2 and S3: when it doesn't add
// ---------------------------------------------------------------------------

#[test]
fn it_is_added_only_when_the_list_does_not_block_or_except_it() {
    let cases: Value = serde_json::from_str(CASES).expect("the cases parse");
    let texts = |value: &Value| -> Vec<String> {
        serde_json::from_value(value.clone()).expect("a list of texts")
    };
    let h = harness("cases", &[]);
    for case in cases["cases"].as_array().expect("a list of cases") {
        let name = case["name"].as_str().expect("a name");
        let host = case["site"].as_str().expect("a site");
        let (targets, exceptions) = (texts(&case["targets"]), texts(&case["exceptions"]));
        let before = blocklist(
            WORK,
            &targets.iter().map(String::as_str).collect::<Vec<_>>(),
            &exceptions.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        assert_eq!(
            h.engine.handle(Request::UpsertBlocklist {
                blocklist: ValidatedBlocklist::new(before.clone()).expect("a valid blocklist"),
            }),
            Response::Ok,
            "{name}"
        );
        h.published.take();

        let answer = h.add(WORK, host);
        match case["result"].as_str() {
            Some("can_add") => {
                assert_eq!(answer, added(), "{name}");
                assert_eq!(h.list(WORK), with_site(before, host), "{name}");
                assert_eq!(h.published.take(), changed(WORK), "{name}");
            }
            Some("already") => {
                assert_eq!(answer, already_blocked(), "{name}");
                h.assert_unchanged(&before, name);
            }
            Some("excepted") => {
                assert_eq!(answer, site_refused(ValidationKind::Invalid), "{name}");
                h.assert_unchanged(&before, name);
            }
            other => panic!("{name}: an unknown result {other:?}"),
        }
    }
}

#[test]
fn an_unknown_blocklist_is_not_found() {
    let work = blocklist(WORK, &[], &[]);
    let h = harness("unknown", std::slice::from_ref(&work));

    assert_eq!(h.add("gone", "news.example"), not_found());

    h.assert_unchanged(&work, "the blocklist there is");
    assert_eq!(
        h.engine.handle(Request::GetBlocklist {
            id: "gone".to_owned()
        }),
        not_found(),
        "it isn't created"
    );
}

#[test]
fn a_full_blocklist_takes_no_more() {
    let almost = filled(
        blocklist(WORK, &["old.example"], &["open.example"]),
        MAX_TARGETS - 1,
    );
    let h = harness("full", std::slice::from_ref(&almost));

    assert_eq!(h.add(WORK, "last.example"), added());
    let full = with_site(almost, "last.example");
    assert_eq!(h.list(WORK), full);
    h.published.take();

    assert_eq!(
        h.add(WORK, "news.example"),
        site_refused(ValidationKind::TooMany)
    );
    // What it already has, and what an exception opens, say so all the same.
    assert_eq!(h.add(WORK, "old.example"), already_blocked());
    assert_eq!(
        h.add(WORK, "open.example"),
        site_refused(ValidationKind::Invalid)
    );
    h.assert_unchanged(&full, "a full blocklist");
}

#[test]
fn a_site_that_is_not_a_bare_host_is_refused_by_the_service_too() {
    // A request made in this process skips the decoder's checks.
    let work = blocklist(WORK, &[], &[]);
    let h = harness("not-a-host", std::slice::from_ref(&work));
    let too_long = "a".repeat(600);
    for bad in [
        "",
        "https://news.example",
        "news.example:8443",
        "news..example",
        "news.example/live",
        "*.news.example",
        "*",
        "news\n.example",
        too_long.as_str(),
    ] {
        let answer = h.add(WORK, bad);
        assert!(
            matches!(
                &answer,
                Response::Error {
                    error: ProtocolError::Validation { field, .. }
                } if field == "site"
            ),
            "{bad:?}: {answer:?}"
        );
        h.assert_unchanged(&work, bad);
    }
}

// ---------------------------------------------------------------------------
// S4: strict sessions
// ---------------------------------------------------------------------------

#[test]
fn a_strict_session_refuses_it_in_every_phase_and_for_every_blocklist() {
    let work = blocklist(WORK, &["reddit.example"], &[]);
    let play = blocklist(PLAY, &[], &[]);
    let h = harness("strict", &[work.clone(), play.clone()]);
    h.start(
        PomodoroPreset::new(1, 1, 1, 2).expect("valid"),
        LockKind::UntilTimerEnds,
    );
    let enforced = h.enforced();

    for phase in ["focus", "short break", "second focus", "long break"] {
        for (id, host) in [
            (WORK, "news.example"),
            (PLAY, "news.example"),
            // Refused before anything else is looked at.
            (WORK, "reddit.example"),
            ("gone", "news.example"),
        ] {
            assert_eq!(h.add(id, host), strict_locked(), "{phase}: {host} to {id}");
        }
        h.assert_unchanged(&work, phase);
        assert_eq!(h.list(PLAY), play, "{phase}");
        assert_eq!(h.enforced(), enforced, "{phase}");
        h.clock.advance(Duration::from_secs(60));
        h.engine.tick();
        h.published.take();
    }

    assert_eq!(h.add(WORK, "news.example"), added(), "the session ended");
}

// ---------------------------------------------------------------------------
// S5: the other sessions
// ---------------------------------------------------------------------------

#[test]
fn a_session_that_is_not_strict_enforces_it_at_once() {
    for (name, lock, paused) in [
        ("none", LockKind::None, false),
        ("none-paused", LockKind::None, true),
        ("random-text", LockKind::RandomText { len: 8 }, false),
    ] {
        // Only an app: the session had no website to block until now.
        let work = blocklist(WORK, &[], &[]);
        let h = harness(name, std::slice::from_ref(&work));
        h.start(PomodoroPreset::default(), lock);
        if paused {
            assert_eq!(h.engine.handle(Request::PauseSession), Response::Ok);
            h.published.take();
        }
        assert_eq!(h.enforced(), work.targets, "{name}");
        assert!(!h.engine.enforcement().session_has_a_website_at(&h.clock));

        assert_eq!(h.add(WORK, "news.example"), added(), "{name}");

        assert_eq!(h.published.take(), changed(WORK), "{name}");
        assert_eq!(
            h.enforced(),
            with_site(work, "news.example").targets,
            "{name}"
        );
        assert!(
            h.engine.enforcement().session_has_a_website_at(&h.clock),
            "{name}: the browsers are looked after from now on"
        );
    }
}

#[test]
fn another_blocklist_does_not_change_what_a_session_enforces() {
    let work = blocklist(WORK, &["reddit.example"], &[]);
    let h = harness("another", &[work.clone(), blocklist(PLAY, &[], &[])]);
    h.start(PomodoroPreset::default(), LockKind::None);

    assert_eq!(h.add(PLAY, "news.example"), added());

    assert_eq!(h.enforced(), work.targets);
    assert_eq!(h.published.take(), changed(PLAY));
}

// ---------------------------------------------------------------------------
// S6: changes at once
// ---------------------------------------------------------------------------

#[test]
fn additions_at_once_are_all_kept() {
    let work = blocklist(WORK, &[], &[]);
    let h = harness("additions", std::slice::from_ref(&work));
    let hosts: Vec<String> = (0..16).map(|n| format!("site{n}.example")).collect();
    // Each host twice: one of the two finds it already there.
    let requests: Vec<Request> = hosts
        .iter()
        .chain(&hosts)
        .map(|host| add_site(WORK, host))
        .collect();

    let answers = at_once(&h.engine, requests);

    let count = |wanted: &Response| answers.iter().filter(|answer| *answer == wanted).count();
    assert_eq!(count(&added()), hosts.len(), "{answers:?}");
    assert_eq!(count(&already_blocked()), hosts.len(), "{answers:?}");
    let targets = h.list(WORK).targets;
    assert_eq!(targets.len(), work.targets.len() + hosts.len());
    for host in &hosts {
        assert!(targets.contains(&site(host)), "{host} was lost");
    }
    assert_eq!(h.published.take().len(), hosts.len());
}

#[test]
fn additions_at_once_never_pass_the_limit() {
    let almost = filled(blocklist(WORK, &[], &[]), MAX_TARGETS - 1);
    let h = harness("additions-limit", &[almost]);
    let requests: Vec<Request> = (0..8)
        .map(|n| add_site(WORK, &format!("site{n}.example")))
        .collect();

    let answers = at_once(&h.engine, requests);

    let one = answers.iter().filter(|answer| **answer == added()).count();
    let refused = site_refused(ValidationKind::TooMany);
    let rest = answers.iter().filter(|answer| **answer == refused).count();
    assert_eq!((one, rest), (1, 7), "{answers:?}");
    assert_eq!(h.list(WORK).targets.len(), MAX_TARGETS);
}

#[test]
fn an_edit_at_the_same_time_is_never_undone() {
    let h = harness("edit", &[blocklist(WORK, &[], &[])]);
    for round in 0..40 {
        // The user saves the blocklist in the app, with another name and one
        // more site, while the extension adds a site of its own.
        let mut edited = blocklist(WORK, &["saved.example"], &[]);
        edited.name = format!("Round {round}");
        let answers = at_once(
            &h.engine,
            vec![
                Request::UpsertBlocklist {
                    blocklist: ValidatedBlocklist::new(edited.clone()).expect("a valid blocklist"),
                },
                add_site(WORK, "news.example"),
            ],
        );

        // Whichever came first, the user's edit is whole. The site is there
        // too, unless the edit, which replaces the list, came after it.
        assert_eq!(answers.first(), Some(&Response::Ok), "round {round}");
        let stored = h.list(WORK);
        assert!(
            stored == edited || stored == with_site(edited.clone(), "news.example"),
            "round {round}: {stored:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// S7: the logs
// ---------------------------------------------------------------------------

#[test]
fn it_logs_neither_the_site_nor_the_blocklist() {
    let mut work = blocklist(WORK, &[], &["zq-t617-open.example"]);
    work.name = "zq-t617-list-name".to_owned();
    let h = harness("logs", &[work]);

    assert_eq!(h.add(WORK, "zq-t617-host.example"), added());
    assert_eq!(h.add(WORK, "zq-t617-host.example"), already_blocked());
    assert_eq!(
        h.add(WORK, "zq-t617-open.example"),
        site_refused(ValidationKind::Invalid)
    );

    tracing::trace!("t617-capture-check");
    let logs = logs();
    assert!(logs.contains("t617-capture-check"), "the logs are captured");
    assert!(!logs.contains("zq-t617-"), "the logs name what was added");
}
