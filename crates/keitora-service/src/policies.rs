// SPDX-License-Identifier: MIT OR Apache-2.0

//! Browser policies (T-5.1): the values the service sets in the registry
//! while a session blocks a website, so that Chrome, Edge and Brave can't
//! open a window the extension doesn't run in, add a profile without it,
//! inspect the extension, or talk to a native messaging host a user installed
//! (#238, #266, #269, #274).
//!
//! # The session values
//!
//! [`BrowserPolicies::apply`] sets, all as `REG_DWORD`, under
//! `<root>\SOFTWARE\Policies\…`:
//!
//! | Key | Value | Set to | Why |
//! |---|---|---|---|
//! | `Google\Chrome`, `BraveSoftware\Brave` | `IncognitoModeAvailability` | 1 | no incognito window |
//! | `Microsoft\Edge` | `InPrivateModeAvailability` | 1 | no InPrivate window |
//! | `BraveSoftware\Brave` | `TorDisabled` | 1 | no private window with Tor |
//! | all three | `BrowserGuestModeEnabled` | 0 | no guest window |
//! | `Google\Chrome`, `BraveSoftware\Brave` | `BrowserAddPersonEnabled` | 0 | no new profile, which wouldn't have the extension |
//! | `Microsoft\Edge` | `BrowserAddProfileEnabled` | 0 | the same |
//! | all three | `NativeMessagingUserLevelHosts` | 0 | only hosts registered under `HKEY_LOCAL_MACHINE` |
//! | all three | `DeveloperToolsAvailability` | 0 (2 is kept) | no developer tools on force-installed extensions |
//! | `Microsoft\Edge` | `InternetExplorerIntegrationReloadInIEModeAllowed` | 0 | no reloading a page in IE mode |
//!
//! A value that already meets its target (the same `REG_DWORD`, or 2 for
//! `DeveloperToolsAvailability`, which disallows developer tools entirely)
//! is left as it is, and stays after the session. Any other value, of any
//! type, is overwritten; before that, its earlier state (absent, or its type
//! and data) is recorded under `<root>\`[`RECORD_KEY`], unless a record is
//! already there, as after a crash, so that the service's own values are
//! never taken for the originals. [`BrowserPolicies::restore`] puts back
//! exactly what is recorded (only a string stored without its NUL may come
//! back with one, as Windows reads it so) and forgets each record it put back, so a value
//! it couldn't put back is tried again later, at the latest at the next
//! start. Nothing else in the policy keys is ever touched.
//!
//! # The force-install list
//!
//! [`BrowserPolicies::ensure_forcelist`] adds the extension to each
//! browser's `ExtensionInstallForcelist`, for good: Chrome and Brave install
//! it from the Chrome Web Store, Edge from Edge Add-ons. The ids are
//! compiled in ([`RELEASE_EXTENSION_IDS`]); until the extension is published
//! (T-6.3) there are none, and nothing is written. Each entry it adds is
//! recorded under `<root>\`[`ADDED_ENTRIES_KEY`], so that uninstalling removes
//! those and leaves an identical one that an administrator had already added
//! ([`BrowserPolicies::remove_added_entries`]).
//!
//! # Where
//!
//! The installed service writes `HKEY_LOCAL_MACHINE`
//! ([`PolicyRoot::local_machine`]), which only administrators and `SYSTEM`
//! can write and where the browsers' policies win over a user's.
//! `--console` never does: it writes under `HKEY_CURRENT_USER\`
//! [`CONSOLE_POLICY_ROOT`], or the development root of
//! [`DEV_POLICY_ROOT_ENV`], which no browser reads
//! ([`PolicyRoot::from_dev_env`]).
//!
//! Chromium-based browsers don't watch their policy keys: a running one
//! reads them again on Group Policy's machine notification, or on a timer of
//! about 15 minutes. So after [`BrowserPolicies::apply_counted`] or
//! [`BrowserPolicies::restore_counted`] changed a value of the machine's
//! ([`BrowserPolicies::is_machine_wide`]), the service asks Windows to
//! refresh Group Policy (`keitora_sys::group_policy`, from
//! [`crate::runtime`]).
//!
//! No client chooses any of this: no IPC message reaches this module.

use std::fmt;
use std::io;

use keitora_sys::registry::{Access, Hive, Key, REG_BINARY, REG_DWORD, REG_SZ, Value, delete_tree};

use crate::error_chain;

/// The development setting that replaces `--console`'s policy root with
/// another subkey of `HKEY_CURRENT_USER`. Only builds with debug assertions
/// read it ([`PolicyRoot::from_dev_env`]).
pub const DEV_POLICY_ROOT_ENV: &str = "KEITORA_DEV_POLICY_ROOT";

/// The subkey of `HKEY_CURRENT_USER` that `--console` writes its policies
/// under, unless [`DEV_POLICY_ROOT_ENV`] names another. No browser reads it.
pub const CONSOLE_POLICY_ROOT: &str = r"Software\Keitora-dev";

/// The key, under the root, where the service records the earlier state of
/// each session value it changed, until it puts it back.
pub const RECORD_KEY: &str = r"SOFTWARE\Keitora\BrowserPolicies";

/// The key, under the root, where the service records each force-install entry
/// it added: a value named `<browser>\<the entry's name>`, such as
/// `Google\Chrome\1`, with the entry's text.
pub const ADDED_ENTRIES_KEY: &str = r"SOFTWARE\Keitora\ForceInstallEntries";

/// The key, under the root, that holds everything Keitora keeps in the
/// registry.
pub(crate) const KEITORA_KEY: &str = r"SOFTWARE\Keitora";

/// The update URL of the Chrome Web Store, for Chrome's and Brave's
/// force-install list.
pub const CHROME_UPDATE_URL: &str = "https://clients2.google.com/service/update2/crx";

/// The update URL of Edge Add-ons, for Edge's force-install list.
pub const EDGE_UPDATE_URL: &str = "https://edge.microsoft.com/extensionwebstorebase/v1/crx";

/// The extension's ids in the stores it is published in, compiled into the
/// service; never read from the environment or a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExtensionIds {
    /// Its id in the Chrome Web Store, which Chrome and Brave install from.
    pub chrome_web_store: Option<&'static str>,
    /// Its id in Edge Add-ons, which Edge installs from.
    pub edge_add_ons: Option<&'static str>,
}

/// The released extension's ids: none until it is published (T-6.3).
pub const RELEASE_EXTENSION_IDS: ExtensionIds = ExtensionIds {
    chrome_web_store: None,
    edge_add_ons: None,
};

/// Where the policies, and the uninstall guard
/// ([`crate::uninstall_guard`]), are written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyRoot(Root);

/// A [`PolicyRoot`]'s hive and subkey.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Root {
    /// `HKEY_LOCAL_MACHINE` itself.
    LocalMachine,
    /// A subkey of `HKEY_CURRENT_USER`, never the hive itself.
    CurrentUser(String),
}

impl PolicyRoot {
    /// `HKEY_LOCAL_MACHINE`: the installed service's root, whose
    /// `SOFTWARE\Policies` the browsers read.
    #[must_use]
    pub fn local_machine() -> Self {
        Self(Root::LocalMachine)
    }

    /// `HKEY_CURRENT_USER\<subkey>`, for development and tests.
    ///
    /// # Errors
    ///
    /// [`PolicyError::InvalidRoot`] if `subkey` is empty or has an empty
    /// part: one that starts or ends with a backslash, or has two in a row.
    /// An empty one would be `HKEY_CURRENT_USER` itself, whose
    /// `SOFTWARE\Policies` the browsers read.
    pub fn current_user(subkey: &str) -> Result<Self, PolicyError> {
        if subkey.split('\\').any(str::is_empty) {
            return Err(PolicyError::InvalidRoot);
        }
        Ok(Self(Root::CurrentUser(subkey.to_owned())))
    }

    /// The root of `--console`, given the value of [`DEV_POLICY_ROOT_ENV`]:
    /// `HKEY_CURRENT_USER\<dev_root>` for a valid one, and
    /// `HKEY_CURRENT_USER\`[`CONSOLE_POLICY_ROOT`] with none, or an invalid
    /// one, which is ignored with a warning.
    #[must_use]
    pub fn console(dev_root: Option<&str>) -> Self {
        let Some(dev_root) = dev_root else {
            return Self::console_default();
        };
        match Self::current_user(dev_root) {
            Ok(root) => {
                tracing::info!(
                    "development setting: the browser policies are written under {root}"
                );
                root
            }
            Err(_) => {
                tracing::warn!(
                    "ignored {DEV_POLICY_ROOT_ENV}: not a subkey of HKEY_CURRENT_USER; the browser \
                     policies are written under HKEY_CURRENT_USER\\{CONSOLE_POLICY_ROOT}"
                );
                Self::console_default()
            }
        }
    }

    /// What `--console` uses: [`PolicyRoot::console`] of the environment
    /// variable [`DEV_POLICY_ROOT_ENV`] in a build with debug assertions,
    /// and `console(None)` in a release build, which ignores the
    /// environment. Never `HKEY_LOCAL_MACHINE`.
    #[must_use]
    pub fn from_dev_env() -> Self {
        if cfg!(debug_assertions) {
            Self::console(std::env::var(DEV_POLICY_ROOT_ENV).ok().as_deref())
        } else {
            Self::console(None)
        }
    }

    /// `HKEY_CURRENT_USER\`[`CONSOLE_POLICY_ROOT`].
    fn console_default() -> Self {
        Self(Root::CurrentUser(CONSOLE_POLICY_ROOT.to_owned()))
    }

    /// The hive, and the path in it, of `key`, a path under the root.
    fn locate(&self, key: &str) -> (Hive, String) {
        match &self.0 {
            Root::LocalMachine => (Hive::LocalMachine, key.to_owned()),
            Root::CurrentUser(subkey) => (Hive::CurrentUser, format!(r"{subkey}\{key}")),
        }
    }

    /// Opens `key`, a path under the root, for `access`; `None` if it
    /// doesn't exist.
    pub(crate) fn open(&self, key: &str, access: Access) -> Result<Option<Key>, PolicyError> {
        let (hive, path) = self.locate(key);
        Key::open(hive, &path, access).map_err(|source| PolicyError::Registry {
            action: "open",
            key: key.to_owned(),
            source,
        })
    }

    /// Opens `key`, a path under the root, for reading and writing,
    /// creating it if needed.
    pub(crate) fn create(&self, key: &str) -> Result<Key, PolicyError> {
        let (hive, path) = self.locate(key);
        Key::create(hive, &path, Access::ReadWrite).map_err(|source| PolicyError::Registry {
            action: "open or create",
            key: key.to_owned(),
            source,
        })
    }

    /// Deletes `key`, a path under the root, with all it holds, if it exists.
    fn delete_tree(&self, key: &str) -> Result<(), PolicyError> {
        let (hive, path) = self.locate(key);
        delete_tree(hive, &path)
            .map(|_existed| ())
            .map_err(|source| PolicyError::Registry {
                action: "delete",
                key: key.to_owned(),
                source,
            })
    }
}

impl fmt::Display for PolicyRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Root::LocalMachine => f.write_str("HKEY_LOCAL_MACHINE"),
            Root::CurrentUser(subkey) => write!(f, r"HKEY_CURRENT_USER\{subkey}"),
        }
    }
}

/// Why a policy couldn't be set, put back or added, or the uninstall guard
/// ([`crate::uninstall_guard`]) published.
#[derive(Debug, thiserror::Error)]
pub enum PolicyError {
    /// [`PolicyRoot::current_user`] was given an empty subkey, or one with
    /// an empty part.
    #[error("not a subkey of HKEY_CURRENT_USER")]
    InvalidRoot,
    /// [`BrowserPolicies::ensure_forcelist`] was given an id that isn't one:
    /// 32 letters from `a` to `p`.
    #[error("not an extension id")]
    InvalidExtensionId,
    /// A registry call failed.
    #[error("couldn't {action} {key}")]
    Registry {
        /// What it was doing.
        action: &'static str,
        /// The key or value, under the root.
        key: String,
        /// The Win32 error.
        #[source]
        source: io::Error,
    },
    /// The record of a value isn't one the service writes, so it can't be
    /// put back. It is kept.
    #[error("the record of {0} is damaged")]
    DamagedRecord(String),
    /// More than one of the above.
    #[error("{} browser policies failed: {}", .0.len(), describe_all(.0))]
    Several(Vec<PolicyError>),
}

/// Each of `errors` with its sources, joined by `"; "`.
fn describe_all(errors: &[PolicyError]) -> String {
    errors
        .iter()
        .map(|error| error_chain(error))
        .collect::<Vec<_>>()
        .join("; ")
}

/// `Ok` with no failures, the one failure, or [`PolicyError::Several`].
pub(crate) fn collect(mut failures: Vec<PolicyError>) -> Result<(), PolicyError> {
    match failures.pop() {
        None => Ok(()),
        Some(only) if failures.is_empty() => Err(only),
        Some(last) => {
            failures.push(last);
            Err(PolicyError::Several(failures))
        }
    }
}

/// What [`BrowserPolicies::apply_counted`] or
/// [`BrowserPolicies::restore_counted`] did.
#[derive(Debug)]
pub struct Outcome {
    /// How many session values it changed in the registry.
    pub changed: usize,
    /// `Ok`, or what failed, as [`BrowserPolicies::apply`] and
    /// [`BrowserPolicies::restore`] return it.
    pub result: Result<(), PolicyError>,
}

/// The [`Outcome`] of one result per session value: `Ok(true)` for a value
/// changed.
fn tally(results: impl Iterator<Item = Result<bool, PolicyError>>) -> Outcome {
    let mut changed = 0_usize;
    let mut failures = Vec::new();
    for result in results {
        match result {
            Ok(true) => changed = changed.saturating_add(1),
            Ok(false) => {}
            Err(error) => failures.push(error),
        }
    }
    Outcome {
        changed,
        result: collect(failures),
    }
}

/// The policy key of every browser, under `SOFTWARE\Policies`.
const POLICIES: &str = r"SOFTWARE\Policies";

/// Where a browser installs extensions from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Store {
    /// The Chrome Web Store.
    ChromeWebStore,
    /// Edge Add-ons.
    EdgeAddOns,
}

/// The browsers whose policies the service sets: each one's key under
/// [`POLICIES`], and its store.
const BROWSERS: [(&str, Store); 3] = [
    (r"Google\Chrome", Store::ChromeWebStore),
    (r"Microsoft\Edge", Store::EdgeAddOns),
    (r"BraveSoftware\Brave", Store::ChromeWebStore),
];

/// A session value: its browser's key under [`POLICIES`], its name, what it
/// is set to, and another `REG_DWORD` that meets the target too.
#[derive(Debug, Clone, Copy)]
struct SessionValue {
    /// The browser's key under [`POLICIES`], such as `Google\Chrome`.
    browser: &'static str,
    /// The value's name.
    name: &'static str,
    /// What the service sets it to.
    target: u32,
    /// Another value that is at least as strict, kept if found.
    also: Option<u32>,
}

impl SessionValue {
    /// A value that only `target` meets.
    const fn exactly(browser: &'static str, name: &'static str, target: u32) -> Self {
        Self {
            browser,
            name,
            target,
            also: None,
        }
    }

    /// `DeveloperToolsAvailability`: 0 disallows developer tools on
    /// force-installed extensions, and 2, entirely, which is kept.
    const fn developer_tools(browser: &'static str) -> Self {
        Self {
            browser,
            name: "DeveloperToolsAvailability",
            target: 0,
            also: Some(2),
        }
    }

    /// Whether `current`, the value as it is, meets the target: a
    /// `REG_DWORD` of the target or the other strict value. An absent value,
    /// or one of another type, never does.
    fn is_met_by(&self, current: Option<&Value>) -> bool {
        let Some(current) = current else {
            return false;
        };
        match dword_of(current) {
            Some(number) => number == self.target || Some(number) == self.also,
            None => false,
        }
    }

    /// The browser's policy key, under the root.
    fn key(&self) -> String {
        format!(r"{POLICIES}\{}", self.browser)
    }

    /// The name of its record under [`RECORD_KEY`], such as
    /// `Google\Chrome\IncognitoModeAvailability`.
    fn record_name(&self) -> String {
        format!(r"{}\{}", self.browser, self.name)
    }
}

/// Every session value (see the [module documentation](self)).
const SESSION_VALUES: [SessionValue; 17] = [
    SessionValue::exactly(r"Google\Chrome", "IncognitoModeAvailability", 1),
    SessionValue::exactly(r"Google\Chrome", "BrowserGuestModeEnabled", 0),
    SessionValue::exactly(r"Google\Chrome", "BrowserAddPersonEnabled", 0),
    SessionValue::exactly(r"Google\Chrome", "NativeMessagingUserLevelHosts", 0),
    SessionValue::developer_tools(r"Google\Chrome"),
    SessionValue::exactly(r"Microsoft\Edge", "InPrivateModeAvailability", 1),
    SessionValue::exactly(r"Microsoft\Edge", "BrowserGuestModeEnabled", 0),
    SessionValue::exactly(r"Microsoft\Edge", "BrowserAddProfileEnabled", 0),
    SessionValue::exactly(r"Microsoft\Edge", "NativeMessagingUserLevelHosts", 0),
    SessionValue::developer_tools(r"Microsoft\Edge"),
    SessionValue::exactly(
        r"Microsoft\Edge",
        "InternetExplorerIntegrationReloadInIEModeAllowed",
        0,
    ),
    SessionValue::exactly(r"BraveSoftware\Brave", "IncognitoModeAvailability", 1),
    SessionValue::exactly(r"BraveSoftware\Brave", "TorDisabled", 1),
    SessionValue::exactly(r"BraveSoftware\Brave", "BrowserGuestModeEnabled", 0),
    SessionValue::exactly(r"BraveSoftware\Brave", "BrowserAddPersonEnabled", 0),
    SessionValue::exactly(r"BraveSoftware\Brave", "NativeMessagingUserLevelHosts", 0),
    SessionValue::developer_tools(r"BraveSoftware\Brave"),
];

/// The force-install list's subkey of a browser's policy key.
const FORCELIST: &str = "ExtensionInstallForcelist";

/// The force-install list of `browser`, a key of [`BROWSERS`], under the root.
fn forcelist_key(browser: &str) -> String {
    format!(r"{POLICIES}\{browser}\{FORCELIST}")
}

/// `value`'s number if it is a `REG_DWORD` of four bytes.
fn dword_of(value: &Value) -> Option<u32> {
    if value.kind != REG_DWORD {
        return None;
    }
    let bytes: [u8; 4] = value.data.as_slice().try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

/// `number` as a `REG_DWORD`.
pub(crate) fn dword(number: u32) -> Value {
    Value {
        kind: REG_DWORD,
        data: number.to_le_bytes().to_vec(),
    }
}

/// `text` as a `REG_SZ`, with its NUL.
pub(crate) fn string_value(text: &str) -> Value {
    let data = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    Value { kind: REG_SZ, data }
}

/// `value`'s text if it is a `REG_SZ`, without the NULs that end it.
fn text_of(value: &Value) -> Option<String> {
    if value.kind != REG_SZ {
        return None;
    }
    let mut units: Vec<u16> = value
        .data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    String::from_utf16(&units).ok()
}

/// The first byte of a record of a value that was absent.
const RECORD_ABSENT: u8 = 0;

/// The first byte of a record of a value that existed; its type, in four
/// little-endian bytes, and its data follow.
const RECORD_PRESENT: u8 = 1;

/// The state of a value before the service changed it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Earlier {
    /// It didn't exist.
    Absent,
    /// It was this.
    Present(Value),
}

impl Earlier {
    /// The record of this state, a `REG_BINARY`: [`RECORD_ABSENT`], or
    /// [`RECORD_PRESENT`] followed by the type and the data.
    fn encode(&self) -> Value {
        let data = match self {
            Self::Absent => vec![RECORD_ABSENT],
            Self::Present(value) => [RECORD_PRESENT]
                .into_iter()
                .chain(value.kind.to_le_bytes())
                .chain(value.data.iter().copied())
                .collect(),
        };
        Value {
            kind: REG_BINARY,
            data,
        }
    }

    /// The state that `record` holds, or `None` if it isn't a record that
    /// [`Earlier::encode`] writes.
    fn decode(record: &Value) -> Option<Self> {
        if record.kind != REG_BINARY {
            return None;
        }
        match record.data.split_first()? {
            (&RECORD_ABSENT, []) => Some(Self::Absent),
            (&RECORD_PRESENT, rest) => {
                let (kind, data) = rest.split_first_chunk::<4>()?;
                Some(Self::Present(Value {
                    kind: u32::from_le_bytes(*kind),
                    data: data.to_vec(),
                }))
            }
            _ => None,
        }
    }
}

/// Whether `id` is an extension id: 32 letters from `a` to `p`.
fn is_extension_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| (b'a'..=b'p').contains(&byte))
}

/// The first numeric name, from 1, that none of `names` is.
fn first_free_name(names: &[String]) -> String {
    (1..=usize::MAX)
        .map(|number| number.to_string())
        .find(|candidate| !names.iter().any(|name| name == candidate))
        .unwrap_or_default()
}

/// The service's browser policies on one root (see the [module
/// documentation](self)). It keeps no state of its own: what it changed is
/// in the record under the root, so a new instance, as at the next start,
/// carries on where an earlier one stopped.
#[derive(Debug)]
pub struct BrowserPolicies {
    /// Where it writes.
    root: PolicyRoot,
}

impl BrowserPolicies {
    /// The policies under `root`. Creating them writes nothing.
    #[must_use]
    pub fn new(root: PolicyRoot) -> Self {
        Self { root }
    }

    /// Where they are written.
    #[must_use]
    pub fn root(&self) -> &PolicyRoot {
        &self.root
    }

    /// Whether they are the machine's own, under `HKEY_LOCAL_MACHINE`,
    /// which the browsers read: only then does a change need a Group Policy
    /// refresh to reach running browsers.
    #[must_use]
    pub fn is_machine_wide(&self) -> bool {
        self.root == PolicyRoot::local_machine()
    }

    /// Sets every session value that doesn't already meet its target,
    /// recording its earlier state first unless a record is already there.
    /// If the record can't be written, the value is set anyway, which is
    /// logged: a session is never left without its policies to keep the
    /// originals.
    ///
    /// # Errors
    ///
    /// If a value couldn't be read or set; every other value is still set.
    pub fn apply(&self) -> Result<(), PolicyError> {
        self.apply_counted().result
    }

    /// [`BrowserPolicies::apply`], telling how many values it set.
    #[must_use]
    pub fn apply_counted(&self) -> Outcome {
        tally(SESSION_VALUES.iter().map(|value| self.apply_one(value)))
    }

    /// Sets `value` unless it already meets its target. Returns whether it
    /// set it.
    fn apply_one(&self, value: &SessionValue) -> Result<bool, PolicyError> {
        let key = value.key();
        let current = match self.root.open(&key, Access::Read)? {
            Some(browser) => browser
                .query(value.name)
                .map_err(|source| PolicyError::Registry {
                    action: "read",
                    key: format!(r"{key}\{}", value.name),
                    source,
                })?,
            None => None,
        };
        if value.is_met_by(current.as_ref()) {
            return Ok(false);
        }
        let earlier = current.map_or(Earlier::Absent, Earlier::Present);
        let recorded = match self.record(value, &earlier) {
            Ok(recorded) => recorded,
            Err(error) => {
                tracing::error!(
                    "couldn't record a browser policy's earlier value, so it is set but won't be \
                     put back: {}",
                    error_chain(&error)
                );
                false
            }
        };
        let set = self.root.create(&key).and_then(|browser| {
            browser
                .set(value.name, &dword(value.target))
                .map_err(|source| PolicyError::Registry {
                    action: "set",
                    key: format!(r"{key}\{}", value.name),
                    source,
                })
        });
        if set.is_err() && recorded {
            // Nothing changed, so there is nothing to put back.
            if let Err(error) = self.forget(value) {
                tracing::debug!(
                    "couldn't forget a browser policy that wasn't set: {}",
                    error_chain(&error)
                );
            }
        }
        set.map(|()| true)
    }

    /// Records `earlier` as `value`'s state before the service changed it,
    /// unless a record is already there. Returns whether it wrote one.
    fn record(&self, value: &SessionValue, earlier: &Earlier) -> Result<bool, PolicyError> {
        let record = self.root.create(RECORD_KEY)?;
        let name = value.record_name();
        let failed = |action, source| PolicyError::Registry {
            action,
            key: format!(r"{RECORD_KEY}\{name}"),
            source,
        };
        if record
            .query(&name)
            .map_err(|source| failed("read", source))?
            .is_some()
        {
            return Ok(false);
        }
        record
            .set(&name, &earlier.encode())
            .map_err(|source| failed("write", source))?;
        Ok(true)
    }

    /// Deletes `value`'s record.
    fn forget(&self, value: &SessionValue) -> Result<(), PolicyError> {
        let name = value.record_name();
        if let Some(record) = self.root.open(RECORD_KEY, Access::ReadWrite)? {
            record
                .delete_value(&name)
                .map_err(|source| PolicyError::Registry {
                    action: "delete",
                    key: format!(r"{RECORD_KEY}\{name}"),
                    source,
                })?;
        }
        Ok(())
    }

    /// Puts back every recorded session value exactly as it was, deleting
    /// it if it was absent, and forgets each record it put back. With
    /// nothing recorded, it changes nothing.
    ///
    /// # Errors
    ///
    /// If a value couldn't be put back, or its record is damaged; its record
    /// is kept, and every other value is still put back.
    pub fn restore(&self) -> Result<(), PolicyError> {
        self.restore_counted().result
    }

    /// [`BrowserPolicies::restore`], telling how many values it changed.
    #[must_use]
    pub fn restore_counted(&self) -> Outcome {
        let record = match self.root.open(RECORD_KEY, Access::ReadWrite) {
            Ok(Some(record)) => record,
            Ok(None) => return tally(std::iter::empty()),
            Err(error) => return tally(std::iter::once(Err(error))),
        };
        tally(
            SESSION_VALUES
                .iter()
                .map(|value| self.restore_one(&record, value)),
        )
    }

    /// Puts back `value` if `record` has it, then forgets it. Returns
    /// whether that changed the value.
    fn restore_one(&self, record: &Key, value: &SessionValue) -> Result<bool, PolicyError> {
        let name = value.record_name();
        let failed = |action, source| PolicyError::Registry {
            action,
            key: format!(r"{RECORD_KEY}\{name}"),
            source,
        };
        let Some(raw) = record
            .query(&name)
            .map_err(|source| failed("read", source))?
        else {
            return Ok(false);
        };
        let earlier =
            Earlier::decode(&raw).ok_or_else(|| PolicyError::DamagedRecord(name.clone()))?;
        let key = value.key();
        let put_back = |action, source| PolicyError::Registry {
            action,
            key: format!(r"{key}\{}", value.name),
            source,
        };
        let changed = match earlier {
            Earlier::Absent => match self.root.open(&key, Access::ReadWrite)? {
                Some(browser) => browser
                    .delete_value(value.name)
                    .map_err(|source| put_back("delete", source))?,
                None => false,
            },
            Earlier::Present(original) => {
                self.root
                    .create(&key)?
                    .set(value.name, &original)
                    .map_err(|source| put_back("put back", source))?;
                true
            }
        };
        record
            .delete_value(&name)
            .map_err(|source| failed("delete", source))?;
        Ok(changed)
    }

    /// Adds the extension to the force-install list of each browser whose
    /// store `ids` has an id for: one `REG_SZ` `<id>;<update URL>` under
    /// `<browser key>\ExtensionInstallForcelist`, named by the first free
    /// number from 1, unless that exact entry is there under any name. Other
    /// entries are left as they are. The list is kept until Keitora is
    /// uninstalled: no session changes it. An entry that can't be recorded as
    /// the service's own under [`ADDED_ENTRIES_KEY`] isn't added, since
    /// uninstalling wouldn't remove it; the next start tries again.
    ///
    /// # Errors
    ///
    /// [`PolicyError::InvalidExtensionId`] for an id that isn't one, for
    /// which nothing is written; or if a list couldn't be read or written.
    /// Every other browser's entry is still added.
    pub fn ensure_forcelist(&self, ids: &ExtensionIds) -> Result<(), PolicyError> {
        let mut failures = Vec::new();
        for (browser, store) in BROWSERS {
            let (id, url) = match store {
                Store::ChromeWebStore => (ids.chrome_web_store, CHROME_UPDATE_URL),
                Store::EdgeAddOns => (ids.edge_add_ons, EDGE_UPDATE_URL),
            };
            let Some(id) = id else {
                continue;
            };
            if !is_extension_id(id) {
                failures.push(PolicyError::InvalidExtensionId);
                continue;
            }
            if let Err(error) = self.add_entry(browser, &format!("{id};{url}")) {
                failures.push(error);
            }
        }
        collect(failures)
    }

    /// Adds `entry` to `browser`'s force-install list, unless it is there, and
    /// records it as added.
    fn add_entry(&self, browser: &str, entry: &str) -> Result<(), PolicyError> {
        let key = &forcelist_key(browser);
        let list = self.root.create(key)?;
        let failed = |action, source| PolicyError::Registry {
            action,
            key: key.to_owned(),
            source,
        };
        let mut names = Vec::new();
        for name in list
            .value_names()
            .map_err(|source| failed("list", source))?
        {
            let name = name.to_string_lossy().into_owned();
            let existing = list.query(&name).map_err(|source| failed("read", source))?;
            if existing.as_ref().and_then(text_of).as_deref() == Some(entry) {
                return Ok(());
            }
            names.push(name);
        }
        let name = first_free_name(&names);
        // Recorded first: should the service stop between the two, uninstalling
        // finds nothing to remove under that name.
        let record_name = format!(r"{browser}\{name}");
        let added = self.root.create(ADDED_ENTRIES_KEY)?;
        added
            .set(&record_name, &string_value(entry))
            .map_err(|source| PolicyError::Registry {
                action: "write",
                key: format!(r"{ADDED_ENTRIES_KEY}\{record_name}"),
                source,
            })?;
        list.set(&name, &string_value(entry)).map_err(|source| {
            // Nothing was added; a record left behind would only match an
            // identical entry.
            let _ = added.delete_value(&record_name);
            failed("write", source)
        })
    }

    /// Removes every force-install entry that the service recorded as added
    /// and that still reads as it wrote it, and forgets each record it dealt
    /// with. With nothing recorded, it changes nothing.
    #[must_use]
    pub fn remove_added_entries(&self) -> Outcome {
        let added = match self.root.open(ADDED_ENTRIES_KEY, Access::ReadWrite) {
            Ok(Some(added)) => added,
            Ok(None) => return tally(std::iter::empty()),
            Err(error) => return tally(std::iter::once(Err(error))),
        };
        let names = match added.value_names() {
            Ok(names) => names,
            Err(source) => {
                return tally(std::iter::once(Err(PolicyError::Registry {
                    action: "list",
                    key: ADDED_ENTRIES_KEY.to_owned(),
                    source,
                })));
            }
        };
        tally(
            names
                .iter()
                .map(|name| self.remove_added_entry(&added, &name.to_string_lossy())),
        )
    }

    /// Removes the entry that the record `record_name` of `added` names, if it
    /// still reads as recorded, then the record. Returns whether it removed
    /// the entry.
    fn remove_added_entry(&self, added: &Key, record_name: &str) -> Result<bool, PolicyError> {
        let failed = |action, key: &str, name: &str, source| PolicyError::Registry {
            action,
            key: format!(r"{key}\{name}"),
            source,
        };
        let damaged = || PolicyError::DamagedRecord(record_name.to_owned());
        let (browser, name) = record_name
            .rsplit_once('\\')
            .filter(|(browser, _)| BROWSERS.iter().any(|(known, _)| known == browser))
            .ok_or_else(damaged)?;
        let recorded = added
            .query(record_name)
            .map_err(|source| failed("read", ADDED_ENTRIES_KEY, record_name, source))?;
        let entry = recorded.as_ref().and_then(text_of).ok_or_else(damaged)?;
        let key = forcelist_key(browser);
        let mut removed = false;
        if let Some(list) = self.root.open(&key, Access::ReadWrite)? {
            let current = list
                .query(name)
                .map_err(|source| failed("read", &key, name, source))?;
            if current.as_ref().and_then(text_of) == Some(entry) {
                removed = list
                    .delete_value(name)
                    .map_err(|source| failed("delete", &key, name, source))?;
            }
        }
        added
            .delete_value(record_name)
            .map_err(|source| failed("delete", ADDED_ENTRIES_KEY, record_name, source))?;
        Ok(removed)
    }

    /// Deletes everything Keitora keeps in the registry under the root, its
    /// records included: only for uninstalling, once nothing recorded is left
    /// to put back ([`crate::setup`]).
    ///
    /// # Errors
    ///
    /// If the key couldn't be deleted.
    pub fn forget_everything(&self) -> Result<(), PolicyError> {
        self.root.delete_tree(KEITORA_KEY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_root_under_the_current_user_needs_a_subkey() {
        for invalid in ["", "\\", r"\Software", r"Software\", r"Software\\Keitora"] {
            assert!(
                PolicyRoot::current_user(invalid).is_err(),
                "{invalid:?} isn't a subkey"
            );
        }
        let root = PolicyRoot::current_user(r"Software\Keitora-test").expect("valid");
        assert_eq!(root.to_string(), r"HKEY_CURRENT_USER\Software\Keitora-test");
        assert_eq!(
            root.locate(RECORD_KEY),
            (
                Hive::CurrentUser,
                format!(r"Software\Keitora-test\{RECORD_KEY}")
            )
        );
        assert_eq!(
            PolicyRoot::local_machine().locate(RECORD_KEY),
            (Hive::LocalMachine, RECORD_KEY.to_owned())
        );
        assert_eq!(
            PolicyRoot::local_machine().to_string(),
            "HKEY_LOCAL_MACHINE"
        );
    }

    #[test]
    fn only_the_local_machine_is_machine_wide() {
        assert!(BrowserPolicies::new(PolicyRoot::local_machine()).is_machine_wide());
        assert!(!BrowserPolicies::new(PolicyRoot::console(None)).is_machine_wide());
    }

    #[test]
    fn an_outcome_counts_the_values_changed_and_keeps_every_failure() {
        let outcome = tally(
            [
                Ok(true),
                Ok(false),
                Err(PolicyError::InvalidExtensionId),
                Ok(true),
            ]
            .into_iter(),
        );
        assert_eq!(outcome.changed, 2);
        assert!(matches!(
            outcome.result,
            Err(PolicyError::InvalidExtensionId)
        ));
        let nothing = tally(std::iter::empty());
        assert_eq!(nothing.changed, 0);
        assert!(nothing.result.is_ok());
    }

    #[test]
    fn the_console_never_writes_the_local_machine() {
        for dev_root in [None, Some(""), Some(r"Software\Elsewhere")] {
            assert_ne!(PolicyRoot::console(dev_root), PolicyRoot::local_machine());
        }
        assert_ne!(PolicyRoot::from_dev_env(), PolicyRoot::local_machine());
    }

    #[test]
    fn only_the_target_or_a_stricter_dword_meets_it() {
        let incognito = SessionValue::exactly(r"Google\Chrome", "IncognitoModeAvailability", 1);
        assert!(incognito.is_met_by(Some(&dword(1))));
        assert!(!incognito.is_met_by(Some(&dword(2))));
        assert!(!incognito.is_met_by(None));
        assert!(!incognito.is_met_by(Some(&string_value("1"))));
        let short = Value {
            kind: REG_DWORD,
            data: vec![1, 0],
        };
        assert!(!incognito.is_met_by(Some(&short)));

        let tools = SessionValue::developer_tools(r"Microsoft\Edge");
        assert!(tools.is_met_by(Some(&dword(0))));
        assert!(tools.is_met_by(Some(&dword(2))));
        assert!(!tools.is_met_by(Some(&dword(1))));
    }

    #[test]
    fn every_session_value_is_named_once() {
        for (index, value) in SESSION_VALUES.iter().enumerate() {
            assert!(
                BROWSERS
                    .iter()
                    .any(|(browser, _)| *browser == value.browser),
                "{}",
                value.record_name()
            );
            assert!(
                SESSION_VALUES
                    .iter()
                    .skip(index + 1)
                    .all(|other| other.record_name() != value.record_name()),
                "{} is listed twice",
                value.record_name()
            );
        }
    }

    #[test]
    fn a_record_holds_the_earlier_state_exactly() {
        for earlier in [
            Earlier::Absent,
            Earlier::Present(dword(2)),
            Earlier::Present(string_value("2")),
            Earlier::Present(Value {
                kind: 0,
                data: Vec::new(),
            }),
            Earlier::Present(Value {
                kind: 0x1234_5678,
                data: vec![9; 40],
            }),
        ] {
            assert_eq!(Earlier::decode(&earlier.encode()), Some(earlier));
        }
    }

    #[test]
    fn a_damaged_record_is_not_read() {
        for data in [
            vec![],
            vec![RECORD_ABSENT, 0],
            vec![RECORD_PRESENT, 1, 0],
            vec![7],
        ] {
            let record = Value {
                kind: REG_BINARY,
                data,
            };
            assert_eq!(Earlier::decode(&record), None, "{record:?}");
        }
        assert_eq!(Earlier::decode(&dword(0)), None, "not a REG_BINARY");
    }

    #[test]
    fn extension_ids_are_32_letters_from_a_to_p() {
        assert!(is_extension_id("aaaabbbbccccddddeeeeffffgggghhhh"));
        assert!(is_extension_id("pppppppppppppppppppppppppppppppp"));
        for invalid in [
            "",
            "abc",
            "aaaabbbbccccddddeeeeffffgggghhhz",
            "AAAABBBBCCCCDDDDEEEEFFFFGGGGHHHH",
            "aaaabbbbccccddddeeeeffffgggghhhha",
            "aaaabbbbccccddddeeeeffffggggh\u{e9}",
        ] {
            assert!(!is_extension_id(invalid), "{invalid:?}");
        }
    }

    #[test]
    fn the_first_free_name_fills_the_first_gap() {
        let names = |list: &[&str]| list.iter().map(|&name| name.to_owned()).collect::<Vec<_>>();
        assert_eq!(first_free_name(&[]), "1");
        assert_eq!(first_free_name(&names(&["1", "3"])), "2");
        assert_eq!(first_free_name(&names(&["2", "1", "x"])), "3");
    }

    #[test]
    fn a_string_value_reads_back_without_its_nul() {
        let value = string_value("id;https://example.com/");
        assert_eq!(text_of(&value).as_deref(), Some("id;https://example.com/"));
        let without_nul = Value {
            kind: REG_SZ,
            data: vec![b'a', 0],
        };
        assert_eq!(text_of(&without_nul).as_deref(), Some("a"));
        let odd = Value {
            kind: REG_SZ,
            data: vec![b'a', 0, b'b'],
        };
        assert_eq!(
            text_of(&odd).as_deref(),
            Some("a"),
            "a stray byte is ignored"
        );
        assert_eq!(text_of(&dword(1)), None);
    }

    #[test]
    fn one_failure_is_reported_as_itself() {
        assert!(collect(Vec::new()).is_ok());
        assert!(matches!(
            collect(vec![PolicyError::InvalidExtensionId]),
            Err(PolicyError::InvalidExtensionId)
        ));
        let several = collect(vec![
            PolicyError::InvalidExtensionId,
            PolicyError::DamagedRecord("x".to_owned()),
        ])
        .expect_err("fails");
        assert_eq!(
            several.to_string(),
            "2 browser policies failed: not an extension id; the record of x is damaged"
        );
    }
}
