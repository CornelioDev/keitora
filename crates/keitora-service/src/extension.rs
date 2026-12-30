// SPDX-License-Identifier: MIT OR Apache-2.0

//! The browser extension's heartbeat (T-4.6): which supported browser has
//! its extension active, and for how long one hasn't.
//!
//! # Reports
//!
//! The extension's worker sends `report_extension { site_access }` through
//! the native messaging host when it connects, when the user changes its
//! site access, and every 30 seconds. The message never says which browser
//! sent it: the pipe server hands the handler the client's process id and
//! token, and [`identify`] walks up from that process to the browser that
//! started it. A report from any other client is refused (`not_permitted`)
//! and changes nothing.
//!
//! [`Extensions`] keeps the last report of each connection, and from them
//! the status of each browser ([`ExtensionState`]):
//!
//! - `active` while at least one open connection from it last reported
//!   `site_access: true`;
//! - `no_site_access` while its connections report `false` and none `true`;
//! - `inactive` with none.
//!
//! A closed connection's report goes at once; any report expires
//! [`REPORT_EXPIRY`] after it arrived unless the connection reports again,
//! checked on every tick of the service. Each change of status is published
//! as `extension_status_changed` to the pipe's subscribers.
//!
//! # Enforcement
//!
//! The process monitor asks [`Extensions::inactive_since`] when it scans
//! during a session that blocks a website: a browser that hasn't been
//! `active` for a whole [`BROWSER_GRACE`] is treated as a blocked app
//! (`crate::monitor`). The supported browsers are Chrome, Edge and Brave
//! ([`Browser::ALL`]), which read Chrome's or Edge's native messaging hosts.
//!
//! A browser the extension can't run in ([`UNSUPPORTED_BROWSERS`], T-4.7)
//! never reports, and gets no grace: during such a session the monitor ends
//! it as soon as it sees it
//! ([`ExtensionSettings::unsupported_browser_of_exe`]).
//!
//! # Locks
//!
//! The registry's lock is only held to read or change a few maps and to
//! hand an event to the event sink, which never waits on a client. No
//! system call, store access or other lock but the sink's is taken under
//! it, so the monitor, which reads it during a scan, never waits on the
//! engine, the store or a client (ADR-0017, ADR-0018).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use keitora_core::clock::{Clock, MonotonicInstant};
use keitora_ipc::{Browser, BrowserStatus, Event, ExtensionState};

use crate::engine::EventSink;

mod identify;

pub use self::identify::{MAX_ANCESTORS, identify};

/// How long a browser may go without an active extension, during a session
/// that blocks a website, before its processes are ended: long enough for
/// a browser just started to load its extension and connect, and for the
/// worker to reconnect after its host went away.
pub const BROWSER_GRACE: Duration = Duration::from_secs(15);

/// How long a report counts unless the connection reports again. The worker
/// reports every 30 seconds, so three reports can be missed.
pub const REPORT_EXPIRY: Duration = Duration::from_secs(90);

/// Development setting, read by `--console` in builds with debug assertions
/// only: the browsers, supported or not, are the programs named
/// `<prefix>chrome.exe`, `<prefix>msedge.exe`, `<prefix>brave.exe`,
/// `<prefix>firefox.exe` and so on, so that tests never end a real browser.
pub const BROWSER_EXE_PREFIX_ENV: &str = "KEITORA_DEV_BROWSER_EXE_PREFIX";

/// Development setting, as [`BROWSER_EXE_PREFIX_ENV`]: the grace, in
/// milliseconds, instead of [`BROWSER_GRACE`].
pub const BROWSER_GRACE_ENV: &str = "KEITORA_DEV_BROWSER_GRACE_MS";

/// Development setting, as [`BROWSER_EXE_PREFIX_ENV`]: the expiry, in
/// milliseconds, instead of [`REPORT_EXPIRY`].
pub const REPORT_EXPIRY_ENV: &str = "KEITORA_DEV_EXTENSION_REPORT_EXPIRY_MS";

/// The longest prefix [`BROWSER_EXE_PREFIX_ENV`] may set.
const MAX_PREFIX_LEN: usize = 64;

/// The longest grace or expiry a development setting may set: an hour.
const MAX_DEV_DURATION_MS: u64 = 60 * 60 * 1000;

/// The browsers the extension can't run in (T-4.7): the lowercase file name
/// of each one's executable, without a prefix, and the name a block event
/// gives it. While what the session blocks includes a website, the monitor
/// ends them at once, as blocked apps, since nothing could block a site in
/// them. The supported browsers (Chrome, Edge, Brave) and
/// `msedgewebview2.exe`, which runs the desktop app, are never on it.
pub const UNSUPPORTED_BROWSERS: &[(&str, &str)] = &[
    ("firefox.exe", "Mozilla Firefox"),
    ("opera.exe", "Opera"),
    ("vivaldi.exe", "Vivaldi"),
    ("waterfox.exe", "Waterfox"),
    ("librewolf.exe", "LibreWolf"),
    ("floorp.exe", "Floorp"),
    ("zen.exe", "Zen Browser"),
    ("palemoon.exe", "Pale Moon"),
    ("mullvadbrowser.exe", "Mullvad Browser"),
    ("thorium.exe", "Thorium"),
    ("arc.exe", "Arc"),
    ("seamonkey.exe", "SeaMonkey"),
    ("iexplore.exe", "Internet Explorer"),
];

/// How many browsers are supported: the length of the registry's arrays.
const BROWSER_COUNT: usize = Browser::ALL.len();

/// The file name of each browser's executable, without a prefix.
const fn base_exe_name(browser: Browser) -> &'static str {
    match browser {
        Browser::Chrome => "chrome.exe",
        Browser::Edge => "msedge.exe",
        Browser::Brave => "brave.exe",
    }
}

/// The name a block event gives a browser that was ended: never a path or
/// an executable's name.
#[must_use]
pub const fn display_name(browser: Browser) -> &'static str {
    match browser {
        Browser::Chrome => "Google Chrome",
        Browser::Edge => "Microsoft Edge",
        Browser::Brave => "Brave",
    }
}

/// Where `browser` sits in [`Browser::ALL`] and in the registry's arrays.
const fn index(browser: Browser) -> usize {
    match browser {
        Browser::Chrome => 0,
        Browser::Edge => 1,
        Browser::Brave => 2,
    }
}

/// Which programs are the browsers, and the times the heartbeat uses.
///
/// The installed service always uses [`ExtensionSettings::default`]; only
/// `--console`, in a build with debug assertions, reads the development
/// settings ([`ExtensionSettings::from_dev_env`]). No client can change
/// them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionSettings {
    /// What starts the browsers' file names: empty, but in tests.
    exe_prefix: String,
    /// How long a browser may go without an active extension.
    grace: Duration,
    /// How long a report counts.
    report_expiry: Duration,
}

impl Default for ExtensionSettings {
    /// The browsers' real file names (`chrome.exe`, `msedge.exe`,
    /// `brave.exe`, `firefox.exe`…), [`BROWSER_GRACE`] and
    /// [`REPORT_EXPIRY`].
    fn default() -> Self {
        Self {
            exe_prefix: String::new(),
            grace: BROWSER_GRACE,
            report_expiry: REPORT_EXPIRY,
        }
    }
}

impl ExtensionSettings {
    /// The settings of `--console`: the defaults, with the development
    /// settings of the environment ([`BROWSER_EXE_PREFIX_ENV`],
    /// [`BROWSER_GRACE_ENV`], [`REPORT_EXPIRY_ENV`]) in a build with debug
    /// assertions. A release build ignores the environment entirely.
    #[must_use]
    pub fn from_dev_env() -> Self {
        if cfg!(debug_assertions) {
            Self::from_vars(|name| std::env::var(name).ok())
        } else {
            Self::default()
        }
    }

    /// The defaults, with the development settings that `read` returns by
    /// name. A value that isn't valid is ignored, with a warning.
    fn from_vars(read: impl Fn(&str) -> Option<String>) -> Self {
        let mut settings = Self::default();
        if let Some(prefix) = read(BROWSER_EXE_PREFIX_ENV) {
            if is_valid_prefix(&prefix) {
                tracing::info!("development setting: the browsers' file names have a prefix");
                settings.exe_prefix = prefix;
            } else {
                tracing::warn!("ignored {BROWSER_EXE_PREFIX_ENV}: not a valid prefix");
            }
        }
        if let Some(grace) = read(BROWSER_GRACE_ENV) {
            match dev_duration(&grace) {
                Some(grace) => {
                    tracing::info!(?grace, "development setting: the browsers' grace");
                    settings.grace = grace;
                }
                None => tracing::warn!("ignored {BROWSER_GRACE_ENV}: not a valid duration"),
            }
        }
        if let Some(expiry) = read(REPORT_EXPIRY_ENV) {
            match dev_duration(&expiry) {
                Some(expiry) => {
                    tracing::info!(?expiry, "development setting: the reports' expiry");
                    settings.report_expiry = expiry;
                }
                None => tracing::warn!("ignored {REPORT_EXPIRY_ENV}: not a valid duration"),
            }
        }
        settings
    }

    /// The defaults, with the browsers' file names starting with `prefix`.
    #[cfg(test)]
    pub(crate) fn with_exe_prefix(prefix: &str) -> Self {
        Self::from_vars(|name| (name == BROWSER_EXE_PREFIX_ENV).then(|| prefix.to_owned()))
    }

    /// How long a browser may go without an active extension, during a
    /// session that blocks a website, before it is ended.
    #[must_use]
    pub fn grace(&self) -> Duration {
        self.grace
    }

    /// How long a report counts unless it is repeated.
    #[must_use]
    pub fn report_expiry(&self) -> Duration {
        self.report_expiry
    }

    /// The file name of `browser`'s executable, such as `chrome.exe`.
    #[must_use]
    pub fn exe_name(&self, browser: Browser) -> String {
        format!("{}{}", self.exe_prefix, base_exe_name(browser))
    }

    /// The browser whose executable has the file name `file_name`, compared
    /// without regard to ASCII case, as Windows compares file names; `None`
    /// for any other program, such as `msedgewebview2.exe` or
    /// `chrome_proxy.exe`.
    #[must_use]
    pub fn browser_of_exe(&self, file_name: &str) -> Option<Browser> {
        let base = self.base_name(file_name)?;
        Browser::ALL
            .into_iter()
            .find(|&browser| base_exe_name(browser).eq_ignore_ascii_case(base))
    }

    /// The display name of the unsupported browser ([`UNSUPPORTED_BROWSERS`])
    /// whose executable has the file name `file_name`, compared as in
    /// [`ExtensionSettings::browser_of_exe`]; `None` for any other program,
    /// such as a supported browser or `msedgewebview2.exe`.
    #[must_use]
    pub fn unsupported_browser_of_exe(&self, file_name: &str) -> Option<&'static str> {
        let base = self.base_name(file_name)?;
        UNSUPPORTED_BROWSERS
            .iter()
            .find(|(exe, _)| exe.eq_ignore_ascii_case(base))
            .map(|&(_, name)| name)
    }

    /// `file_name` without the development prefix, which it must start
    /// with (compared without regard to ASCII case); `file_name` itself
    /// when there is no prefix.
    fn base_name<'a>(&self, file_name: &'a str) -> Option<&'a str> {
        let prefix_len = self.exe_prefix.len();
        let head = file_name.get(..prefix_len)?;
        if head.eq_ignore_ascii_case(&self.exe_prefix) {
            file_name.get(prefix_len..)
        } else {
            None
        }
    }
}

/// Whether `prefix` may start the browsers' file names: 1 to 64 ASCII
/// letters, digits, `-` and `_`, so that it can't name a folder.
pub(crate) fn is_valid_prefix(prefix: &str) -> bool {
    !prefix.is_empty()
        && prefix.len() <= MAX_PREFIX_LEN
        && prefix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// A development setting's duration: whole milliseconds, from 1 to an hour.
fn dev_duration(text: &str) -> Option<Duration> {
    let millis: u64 = text.trim().parse().ok()?;
    (1..=MAX_DEV_DURATION_MS)
        .contains(&millis)
        .then(|| Duration::from_millis(millis))
}

/// The statuses of [`Browser::ALL`], in order, as messages carry them.
fn list(states: [ExtensionState; BROWSER_COUNT]) -> Vec<BrowserStatus> {
    Browser::ALL
        .into_iter()
        .zip(states)
        .map(|(browser, status)| BrowserStatus { browser, status })
        .collect()
}

/// The last report of one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Report {
    /// The browser that started the connection's client.
    browser: Browser,
    /// What it reported.
    site_access: bool,
    /// When it arrived, by the service's clock.
    at: MonotonicInstant,
}

/// What the registry's lock guards.
#[derive(Debug)]
struct Registry {
    /// The last report of each connection, by the pipe server's number.
    reports: HashMap<u64, Report>,
    /// The statuses last published, in the order of [`Browser::ALL`].
    published: [ExtensionState; BROWSER_COUNT],
    /// Since when each browser hasn't been active, or `None` while it is.
    inactive_since: [Option<MonotonicInstant>; BROWSER_COUNT],
}

impl Registry {
    /// No report yet: every browser inactive since `now`.
    fn new(now: MonotonicInstant) -> Self {
        Self {
            reports: HashMap::new(),
            published: [ExtensionState::Inactive; BROWSER_COUNT],
            inactive_since: [Some(now); BROWSER_COUNT],
        }
    }

    /// The status of `browser` from the reports still alive.
    fn status(&self, browser: Browser) -> ExtensionState {
        let mut connected = false;
        for report in self.reports.values().filter(|r| r.browser == browser) {
            if report.site_access {
                return ExtensionState::Active;
            }
            connected = true;
        }
        if connected {
            ExtensionState::NoSiteAccess
        } else {
            ExtensionState::Inactive
        }
    }

    /// Drops the reports that expired at `now`, brings the statuses up to
    /// date, and returns them if they changed since last published.
    fn refresh(
        &mut self,
        now: MonotonicInstant,
        expiry: Duration,
    ) -> Option<[ExtensionState; BROWSER_COUNT]> {
        self.reports
            .retain(|_, report| now.saturating_duration_since(report.at) < expiry);
        let next = Browser::ALL.map(|browser| self.status(browser));
        for (since, state) in self.inactive_since.iter_mut().zip(next) {
            if state == ExtensionState::Active {
                *since = None;
            } else if since.is_none() {
                *since = Some(now);
            }
        }
        (next != self.published).then(|| {
            self.published = next;
            next
        })
    }
}

/// The extension status of each browser, from the reports of the open
/// connections. See the [module documentation](self).
pub struct Extensions {
    /// The browsers' names and the times.
    settings: ExtensionSettings,
    /// The service's clock.
    clock: Arc<dyn Clock + Send + Sync>,
    /// Where a change of status is published.
    sink: Arc<dyn EventSink>,
    /// The reports and statuses.
    registry: Mutex<Registry>,
}

impl std::fmt::Debug for Extensions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Extensions")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl Extensions {
    /// No report yet, with `settings`, timed by `clock` (the service's), and
    /// publishing each change of status to `sink`.
    pub fn new(
        settings: ExtensionSettings,
        clock: Arc<dyn Clock + Send + Sync>,
        sink: Arc<dyn EventSink>,
    ) -> Self {
        let registry = Registry::new(clock.monotonic());
        Self {
            settings,
            clock,
            sink,
            registry: Mutex::new(registry),
        }
    }

    /// The browsers' names and the times.
    #[must_use]
    pub fn settings(&self) -> &ExtensionSettings {
        &self.settings
    }

    /// The registry, behind its lock. Nothing panics while it is held, but
    /// should it be poisoned, the maps inside are still whole.
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies `change` at the clock's reading, then publishes the statuses
    /// if they changed. The event is handed to the sink under the lock, so
    /// that two changes are published in the order they were made.
    fn update(&self, change: impl FnOnce(&mut Registry, MonotonicInstant)) {
        let now = self.clock.monotonic();
        let mut registry = self.lock();
        change(&mut registry, now);
        if let Some(states) = registry.refresh(now, self.settings.report_expiry) {
            self.sink.publish(Event::ExtensionStatusChanged {
                browsers: list(states),
            });
        }
    }

    /// Records that `browser`'s extension, on the connection numbered
    /// `connection`, reported `site_access`. The caller has identified the
    /// browser from the client's process tree ([`identify`]).
    pub fn report(&self, connection: u64, browser: Browser, site_access: bool) {
        self.update(|registry, now| {
            registry.reports.insert(
                connection,
                Report {
                    browser,
                    site_access,
                    at: now,
                },
            );
        });
    }

    /// Forgets the report of the connection numbered `connection`, which
    /// closed.
    pub fn disconnected(&self, connection: u64) {
        self.update(|registry, _| {
            registry.reports.remove(&connection);
        });
    }

    /// Drops the reports that expired; the service calls it every tick.
    pub fn expire(&self) {
        self.update(|_, _| {});
    }

    /// The status of each browser, Chrome, Edge, then Brave, as last
    /// published.
    #[must_use]
    pub fn statuses(&self) -> Vec<BrowserStatus> {
        list(self.lock().published)
    }

    /// Since when `browser`'s extension hasn't been active, by the service's
    /// clock; `None` while it is. Before any report, since the registry was
    /// created.
    #[must_use]
    pub fn inactive_since(&self, browser: Browser) -> Option<MonotonicInstant> {
        self.lock()
            .inactive_since
            .get(index(browser))
            .copied()
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    use ExtensionState::{Active, Inactive, NoSiteAccess};

    /// A clock moved by hand. The crate's `clippy.toml` bans `FakeClock`,
    /// and these tests need nothing more than this.
    #[derive(Debug, Default)]
    struct HandClock {
        millis: AtomicU64,
    }

    impl HandClock {
        fn advance(&self, millis: u64) {
            self.millis.fetch_add(millis, Ordering::SeqCst);
        }
    }

    impl Clock for HandClock {
        fn monotonic(&self) -> MonotonicInstant {
            MonotonicInstant::from_duration_since_origin(Duration::from_millis(
                self.millis.load(Ordering::SeqCst),
            ))
        }

        fn wall(&self) -> SystemTime {
            UNIX_EPOCH
        }
    }

    /// Keeps every event published.
    #[derive(Debug, Default)]
    struct Events(Mutex<Vec<Event>>);

    impl EventSink for Events {
        fn publish(&self, event: Event) {
            self.0.lock().expect("not poisoned").push(event);
        }
    }

    impl Events {
        fn take(&self) -> Vec<[ExtensionState; 3]> {
            self.0
                .lock()
                .expect("not poisoned")
                .drain(..)
                .map(|event| match event {
                    Event::ExtensionStatusChanged { browsers } => {
                        [browsers[0].status, browsers[1].status, browsers[2].status]
                    }
                    other => panic!("unexpected event {other:?}"),
                })
                .collect()
        }
    }

    fn setup() -> (Arc<HandClock>, Arc<Events>, Extensions) {
        let clock = Arc::new(HandClock::default());
        let events = Arc::new(Events::default());
        let extensions = Extensions::new(
            ExtensionSettings::default(),
            Arc::<HandClock>::clone(&clock),
            Arc::<Events>::clone(&events),
        );
        (clock, events, extensions)
    }

    fn states(extensions: &Extensions) -> [ExtensionState; 3] {
        let browsers = extensions.statuses();
        assert_eq!(
            browsers.iter().map(|b| b.browser).collect::<Vec<_>>(),
            Browser::ALL
        );
        [browsers[0].status, browsers[1].status, browsers[2].status]
    }

    fn at(millis: u64) -> Option<MonotonicInstant> {
        Some(MonotonicInstant::from_duration_since_origin(
            Duration::from_millis(millis),
        ))
    }

    #[test]
    fn the_defaults_are_the_real_names_and_times() {
        let settings = ExtensionSettings::default();
        assert_eq!(settings.exe_name(Browser::Chrome), "chrome.exe");
        assert_eq!(settings.exe_name(Browser::Edge), "msedge.exe");
        assert_eq!(settings.grace(), BROWSER_GRACE);
        assert_eq!(settings.report_expiry(), REPORT_EXPIRY);
        assert_eq!(settings.browser_of_exe("CHROME.EXE"), Some(Browser::Chrome));
        assert_eq!(settings.browser_of_exe("msedge.exe"), Some(Browser::Edge));
        for other in [
            "msedgewebview2.exe",
            "chrome_proxy.exe",
            "chrome.exe.exe",
            "xchrome.exe",
            "chrome",
            "",
        ] {
            assert_eq!(settings.browser_of_exe(other), None, "{other}");
        }
        assert_eq!(display_name(Browser::Chrome), "Google Chrome");
        assert_eq!(display_name(Browser::Edge), "Microsoft Edge");
    }

    #[test]
    fn development_settings_replace_the_defaults() {
        let settings = ExtensionSettings::from_vars(|name| match name {
            BROWSER_EXE_PREFIX_ENV => Some("zq-e2e-1-".to_owned()),
            BROWSER_GRACE_ENV => Some("3000".to_owned()),
            REPORT_EXPIRY_ENV => Some(" 4000 ".to_owned()),
            _ => None,
        });
        assert_eq!(settings.exe_name(Browser::Chrome), "zq-e2e-1-chrome.exe");
        assert_eq!(
            settings.browser_of_exe("zq-e2e-1-msedge.exe"),
            Some(Browser::Edge)
        );
        assert_eq!(settings.browser_of_exe("msedge.exe"), None);
        assert_eq!(settings.grace(), Duration::from_secs(3));
        assert_eq!(settings.report_expiry(), Duration::from_secs(4));
    }

    #[test]
    fn brave_is_a_supported_browser() {
        let settings = ExtensionSettings::default();
        assert_eq!(settings.exe_name(Browser::Brave), "brave.exe");
        assert_eq!(settings.browser_of_exe("Brave.EXE"), Some(Browser::Brave));
        assert_eq!(settings.unsupported_browser_of_exe("brave.exe"), None);
        assert_eq!(display_name(Browser::Brave), "Brave");
        for browser in Browser::ALL {
            assert_eq!(Browser::ALL.get(index(browser)), Some(&browser));
        }
    }

    #[test]
    fn unsupported_browsers_are_found_by_file_name_without_regard_to_case() {
        let settings = ExtensionSettings::default();
        assert_eq!(
            settings.unsupported_browser_of_exe("firefox.exe"),
            Some("Mozilla Firefox")
        );
        assert_eq!(
            settings.unsupported_browser_of_exe("Vivaldi.EXE"),
            Some("Vivaldi")
        );
        for &(exe, name) in UNSUPPORTED_BROWSERS {
            assert_eq!(exe, exe.to_ascii_lowercase(), "lowercase");
            assert_eq!(settings.unsupported_browser_of_exe(exe), Some(name));
            assert_eq!(settings.browser_of_exe(exe), None, "{exe} isn't supported");
        }
        for other in [
            "chrome.exe",
            "msedge.exe",
            "brave.exe",
            "msedgewebview2.exe",
            "firefox.exe.exe",
            "xfirefox.exe",
            "firefox",
            "zen",
            "",
        ] {
            assert_eq!(settings.unsupported_browser_of_exe(other), None, "{other}");
        }
    }

    #[test]
    fn the_prefix_applies_to_every_browser() {
        let settings = ExtensionSettings::from_vars(|name| {
            (name == BROWSER_EXE_PREFIX_ENV).then(|| "zq-e2e-7-".to_owned())
        });
        assert_eq!(
            settings.browser_of_exe("zq-e2e-7-brave.exe"),
            Some(Browser::Brave)
        );
        assert_eq!(
            settings.browser_of_exe("ZQ-E2E-7-CHROME.EXE"),
            Some(Browser::Chrome)
        );
        assert_eq!(
            settings.unsupported_browser_of_exe("zq-e2e-7-firefox.exe"),
            Some("Mozilla Firefox")
        );
        assert_eq!(
            settings.unsupported_browser_of_exe("Zq-E2E-7-iexplore.EXE"),
            Some("Internet Explorer")
        );
        // Under the prefix, the real names are no browser's: a test never
        // ends a real browser.
        for real in ["brave.exe", "chrome.exe", "msedge.exe"] {
            assert_eq!(settings.browser_of_exe(real), None, "{real}");
        }
        for &(real, _) in UNSUPPORTED_BROWSERS {
            assert_eq!(settings.unsupported_browser_of_exe(real), None, "{real}");
        }
        for other in [
            "zq-e2e-7-",
            "zq-e2e-7-firefox.exe.exe",
            "zq-e2e-7-msedgewebview2.exe",
            "zq-e2e-8-firefox.exe",
            "zq-e2e-7",
            "é",
            "",
        ] {
            assert_eq!(settings.unsupported_browser_of_exe(other), None, "{other}");
            assert_eq!(settings.browser_of_exe(other), None, "{other}");
        }
    }

    #[test]
    fn brave_has_a_status_of_its_own() {
        let (_clock, events, extensions) = setup();
        extensions.report(1, Browser::Brave, true);
        assert_eq!(states(&extensions), [Inactive, Inactive, Active]);
        assert_eq!(extensions.inactive_since(Browser::Brave), None);
        assert_eq!(extensions.inactive_since(Browser::Chrome), at(0));
        extensions.report(1, Browser::Brave, false);
        extensions.disconnected(1);
        assert_eq!(
            events.take(),
            vec![
                [Inactive, Inactive, Active],
                [Inactive, Inactive, NoSiteAccess],
                [Inactive, Inactive, Inactive],
            ]
        );
    }

    #[test]
    fn invalid_development_settings_are_ignored() {
        for value in ["", "..\\", "a/b", "a b", &"x".repeat(65), "é"] {
            assert!(!is_valid_prefix(value), "{value:?}");
        }
        for value in ["0", "-1", "abc", "3600001", "1.5", ""] {
            assert_eq!(dev_duration(value), None, "{value:?}");
        }
        let settings = ExtensionSettings::from_vars(|name| match name {
            BROWSER_EXE_PREFIX_ENV => Some(r"C:\evil\".to_owned()),
            BROWSER_GRACE_ENV | REPORT_EXPIRY_ENV => Some("0".to_owned()),
            _ => None,
        });
        assert_eq!(settings, ExtensionSettings::default());
        assert_eq!(
            ExtensionSettings::from_vars(|_| None),
            ExtensionSettings::default()
        );
    }

    #[test]
    fn one_connection_with_site_access_makes_its_browser_active() {
        let (clock, events, extensions) = setup();
        assert_eq!(states(&extensions), [Inactive, Inactive, Inactive]);
        assert_eq!(extensions.inactive_since(Browser::Chrome), at(0));

        clock.advance(10);
        extensions.report(1, Browser::Chrome, false);
        assert_eq!(states(&extensions), [NoSiteAccess, Inactive, Inactive]);
        extensions.report(2, Browser::Chrome, true);
        assert_eq!(states(&extensions), [Active, Inactive, Inactive]);
        assert_eq!(extensions.inactive_since(Browser::Chrome), None);
        extensions.report(3, Browser::Edge, false);
        assert_eq!(states(&extensions), [Active, NoSiteAccess, Inactive]);

        clock.advance(10);
        extensions.disconnected(2);
        assert_eq!(states(&extensions), [NoSiteAccess, NoSiteAccess, Inactive]);
        assert_eq!(extensions.inactive_since(Browser::Chrome), at(20));
        extensions.disconnected(1);
        extensions.disconnected(3);
        assert_eq!(states(&extensions), [Inactive, Inactive, Inactive]);
        assert_eq!(
            extensions.inactive_since(Browser::Chrome),
            at(20),
            "still since it stopped being active"
        );
        assert_eq!(extensions.inactive_since(Browser::Edge), at(0));
        assert_eq!(
            events.take(),
            vec![
                [NoSiteAccess, Inactive, Inactive],
                [Active, Inactive, Inactive],
                [Active, NoSiteAccess, Inactive],
                [NoSiteAccess, NoSiteAccess, Inactive],
                [Inactive, NoSiteAccess, Inactive],
                [Inactive, Inactive, Inactive],
            ]
        );
    }

    #[test]
    fn a_report_that_changes_nothing_publishes_nothing() {
        let (_clock, events, extensions) = setup();
        extensions.report(1, Browser::Edge, true);
        extensions.report(1, Browser::Edge, true);
        extensions.report(2, Browser::Edge, false);
        extensions.disconnected(9);
        extensions.expire();
        assert_eq!(events.take(), vec![[Inactive, Active, Inactive]]);
    }

    #[test]
    fn a_connections_last_report_is_the_one_that_counts() {
        let (_clock, _events, extensions) = setup();
        extensions.report(1, Browser::Chrome, true);
        extensions.report(1, Browser::Chrome, false);
        assert_eq!(states(&extensions), [NoSiteAccess, Inactive, Inactive]);
    }

    #[test]
    fn a_report_expires_unless_it_is_repeated() {
        let (clock, events, extensions) = setup();
        extensions.report(1, Browser::Chrome, true);
        clock.advance(89_999);
        extensions.expire();
        assert_eq!(states(&extensions), [Active, Inactive, Inactive]);
        extensions.report(1, Browser::Chrome, true);
        clock.advance(89_999);
        extensions.expire();
        assert_eq!(
            states(&extensions),
            [Active, Inactive, Inactive],
            "repeated"
        );
        clock.advance(1);
        extensions.expire();
        assert_eq!(
            states(&extensions),
            [Inactive, Inactive, Inactive],
            "expired"
        );
        assert_eq!(extensions.inactive_since(Browser::Chrome), at(179_999));
        assert_eq!(
            events.take(),
            vec![[Active, Inactive, Inactive], [Inactive, Inactive, Inactive]]
        );
    }
}
