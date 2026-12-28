// SPDX-License-Identifier: MIT OR Apache-2.0

//! The browser policies the service sets, a registry root of a test's own
//! to set them under, and what they should read.
//!
//! T-5.1 wrote it; T-6.1 uses it too. A test file includes it with
//! `#[path = "acceptance_t5_1/registry.rs"] mod registry;` after
//! `#![cfg(test)]`, and silences `dead_code` there if it uses only part of
//! it. It is an acceptance test (`**/tests/acceptance*`): only the QA
//! engineer changes it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

use keitora_service::policies::{BrowserPolicies, ExtensionIds, PolicyRoot};

// ---------------------------------------------------------------------------
// The policies
// ---------------------------------------------------------------------------

/// Chrome's policy key, under the root.
pub(crate) const CHROME: &str = r"SOFTWARE\Policies\Google\Chrome";
/// Edge's policy key, under the root.
pub(crate) const EDGE: &str = r"SOFTWARE\Policies\Microsoft\Edge";
/// Brave's policy key, under the root.
pub(crate) const BRAVE: &str = r"SOFTWARE\Policies\BraveSoftware\Brave";
/// Where the service records what it changed, under the root.
pub(crate) const RECORD: &str = r"SOFTWARE\Keitora\BrowserPolicies";
/// The force-install list's subkey of a browser's policy key.
pub(crate) const FORCELIST: &str = "ExtensionInstallForcelist";

/// Every session value: its key, its name, and what the service sets it to.
pub(crate) const SESSION_VALUES: [(&str, &str, u32); 17] = [
    (CHROME, "IncognitoModeAvailability", 1),
    (CHROME, "BrowserGuestModeEnabled", 0),
    (CHROME, "BrowserAddPersonEnabled", 0),
    (CHROME, "NativeMessagingUserLevelHosts", 0),
    (CHROME, "DeveloperToolsAvailability", 0),
    (EDGE, "InPrivateModeAvailability", 1),
    (EDGE, "BrowserGuestModeEnabled", 0),
    (EDGE, "BrowserAddProfileEnabled", 0),
    (EDGE, "NativeMessagingUserLevelHosts", 0),
    (EDGE, "DeveloperToolsAvailability", 0),
    (EDGE, "InternetExplorerIntegrationReloadInIEModeAllowed", 0),
    (BRAVE, "IncognitoModeAvailability", 1),
    (BRAVE, "TorDisabled", 1),
    (BRAVE, "BrowserGuestModeEnabled", 0),
    (BRAVE, "BrowserAddPersonEnabled", 0),
    (BRAVE, "NativeMessagingUserLevelHosts", 0),
    (BRAVE, "DeveloperToolsAvailability", 0),
];

/// A Chrome Web Store id: 32 letters from `a` to `p`.
pub(crate) const CWS_ID: &str = "aaaabbbbccccddddeeeeffffgggghhhh";
/// An Edge Add-ons id.
pub(crate) const EDGE_ID: &str = "ppppoooonnnnmmmmllllkkkkjjjjiiii";

/// Chrome's and Brave's force-list entry for [`CWS_ID`].
pub(crate) fn cws_entry() -> String {
    format!("{CWS_ID};https://clients2.google.com/service/update2/crx")
}

/// Edge's force-list entry for [`EDGE_ID`].
pub(crate) fn edge_entry() -> String {
    format!("{EDGE_ID};https://edge.microsoft.com/extensionwebstorebase/v1/crx")
}

/// The force-install list's key of a browser's policy key.
pub(crate) fn forcelist(browser: &str) -> String {
    format!(r"{browser}\{FORCELIST}")
}

// ---------------------------------------------------------------------------
// The registry, through reg.exe
// ---------------------------------------------------------------------------

/// A registry value, as `reg.exe` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reg {
    Dword(u32),
    Sz(String),
    Other { kind: String, data: String },
}

/// `reg.exe`, from the Windows folder.
pub(crate) fn reg_exe() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot is set"))
        .join("System32")
        .join("reg.exe")
}

pub(crate) fn reg(args: &[&str]) -> Output {
    Command::new(reg_exe())
        .args(args)
        .output()
        .expect("runs reg.exe")
}

/// The value on one line of `reg query`'s output, which shows each as four
/// spaces, its name, four spaces, its type, four spaces and its data.
pub(crate) fn parse_value_line(line: &str) -> Option<(String, Reg)> {
    let rest = line.strip_prefix("    ")?;
    let mut parts = rest.splitn(3, "    ");
    let name = parts.next()?.to_owned();
    if name.starts_with('(') {
        // The unnamed default value, whose label is localized.
        return None;
    }
    let kind = parts.next()?.trim().to_owned();
    let data = parts.next().unwrap_or("").trim_end().to_owned();
    let value = match kind.as_str() {
        "REG_DWORD" => Reg::Dword(
            u32::from_str_radix(data.trim_start_matches("0x"), 16).expect("a DWORD in hex"),
        ),
        "REG_SZ" => Reg::Sz(data),
        _ => Reg::Other { kind, data },
    };
    Some((name, value))
}

/// Every value of the key at the full path `path`; none if it doesn't
/// exist.
pub(crate) fn values_at(path: &str) -> Vec<(String, Reg)> {
    let output = reg(&["query", path]);
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse_value_line)
        .collect()
}

/// Windows PowerShell's script that adds (or, with `KEITORA_T51_UNLOCK`,
/// removes) an entry denying the current user the right to set values,
/// create subkeys and delete, on the `HKEY_CURRENT_USER` subkey
/// `KEITORA_T51_KEY`, creating the key first.
pub(crate) const ACL_SCRIPT: &str = r"
$ErrorActionPreference = 'Stop'
$path = $env:KEITORA_T51_KEY
if (-not $env:KEITORA_T51_UNLOCK) { [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($path).Close() }
$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($path, [Microsoft.Win32.RegistryKeyPermissionCheck]::ReadWriteSubTree, [System.Security.AccessControl.RegistryRights]'ChangePermissions, ReadPermissions')
$acl = $key.GetAccessControl()
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
$rule = [System.Security.AccessControl.RegistryAccessRule]::new($sid, [System.Security.AccessControl.RegistryRights]'SetValue, CreateSubKey, Delete', [System.Security.AccessControl.AccessControlType]::Deny)
if ($env:KEITORA_T51_UNLOCK) { $acl.RemoveAccessRuleSpecific($rule) } else { $acl.AddAccessRule($rule) }
$key.SetAccessControl($acl)
$key.Close()
";

/// Runs [`ACL_SCRIPT`] on the `HKEY_CURRENT_USER` subkey `subkey`.
pub(crate) fn change_acl(subkey: &str, lock: bool) -> Output {
    let powershell = PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot is set"))
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut command = Command::new(powershell);
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            ACL_SCRIPT,
        ])
        // PowerShell 7's module path, inherited from a `pwsh` that runs the
        // tests, breaks Windows PowerShell.
        .env_remove("PSModulePath")
        .env("KEITORA_T51_KEY", subkey);
    if lock {
        command.env_remove("KEITORA_T51_UNLOCK");
    } else {
        command.env("KEITORA_T51_UNLOCK", "1");
    }
    command.output().expect("runs Windows PowerShell")
}

/// One test's own registry root, `HKEY_CURRENT_USER\Software\Keitora-test-
/// <task>-<process id>-<test>`, deleted when dropped.
#[derive(Debug)]
pub(crate) struct TestRoot {
    /// The root, as a subkey of `HKEY_CURRENT_USER`.
    pub(crate) subkey: String,
    /// The keys under it made unwritable, unlocked when dropped.
    locked: RefCell<Vec<String>>,
}

impl Drop for TestRoot {
    fn drop(&mut self) {
        for key in self.locked.take() {
            let _ = change_acl(&format!(r"{}\{key}", self.subkey), false);
        }
        self.delete();
    }
}

impl TestRoot {
    /// The root of `test`, one of the task `task`'s, such as `t5-1`.
    pub(crate) fn new(task: &str, test: &str) -> Self {
        let root = Self {
            subkey: format!(
                r"Software\Keitora-test-{task}-{}-{test}",
                std::process::id()
            ),
            locked: RefCell::new(Vec::new()),
        };
        root.delete();
        root
    }

    pub(crate) fn delete(&self) {
        let _ = reg(&[
            "delete",
            &format!(r"HKEY_CURRENT_USER\{}", self.subkey),
            "/f",
        ]);
    }

    /// The full path of `key`, under the root.
    pub(crate) fn path(&self, key: &str) -> String {
        format!(r"HKEY_CURRENT_USER\{}\{key}", self.subkey)
    }

    pub(crate) fn policy_root(&self) -> PolicyRoot {
        PolicyRoot::current_user(&self.subkey).expect("a test root is a valid subkey")
    }

    /// The service's policies on this root, as a new run of it would have.
    pub(crate) fn policies(&self) -> BrowserPolicies {
        BrowserPolicies::new(self.policy_root())
    }

    pub(crate) fn get(&self, key: &str, name: &str) -> Option<Reg> {
        values_at(&self.path(key))
            .into_iter()
            .find(|(found, _)| found.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }

    pub(crate) fn values(&self, key: &str) -> Vec<(String, Reg)> {
        values_at(&self.path(key))
    }

    pub(crate) fn exists(&self, key: &str) -> bool {
        reg(&["query", &self.path(key)]).status.success()
    }

    pub(crate) fn set(&self, key: &str, name: &str, kind: &str, data: &str) {
        let output = reg(&[
            "add",
            &self.path(key),
            "/v",
            name,
            "/t",
            kind,
            "/d",
            data,
            "/f",
        ]);
        assert!(
            output.status.success(),
            "test setup: couldn't set {key}\\{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    pub(crate) fn set_dword(&self, key: &str, name: &str, value: u32) {
        self.set(key, name, "REG_DWORD", &value.to_string());
    }

    pub(crate) fn set_sz(&self, key: &str, name: &str, value: &str) {
        self.set(key, name, "REG_SZ", value);
    }

    /// Makes `key` (created if needed) unwritable for the current user, and
    /// so for the console service and the tests' own process.
    pub(crate) fn lock(&self, key: &str) {
        let output = change_acl(&format!(r"{}\{key}", self.subkey), true);
        assert!(
            output.status.success(),
            "test setup: couldn't lock {key}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        self.locked.borrow_mut().push(key.to_owned());
        assert!(
            !reg(&[
                "add",
                &self.path(key),
                "/v",
                "Probe",
                "/t",
                "REG_DWORD",
                "/d",
                "1",
                "/f"
            ])
            .status
            .success(),
            "test setup: {key} is still writable"
        );
    }

    pub(crate) fn unlock(&self, key: &str) {
        let output = change_acl(&format!(r"{}\{key}", self.subkey), false);
        assert!(
            output.status.success(),
            "test setup: couldn't unlock {key}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        self.locked.borrow_mut().retain(|locked| locked != key);
    }
}

// ---------------------------------------------------------------------------
// Expected states
// ---------------------------------------------------------------------------

/// A session value and what it should read: `None` for absent.
pub(crate) type Expected = (&'static str, &'static str, Option<Reg>);

/// Every session value as `base` gives it, but those `overrides` names.
pub(crate) fn every_value(
    base: impl Fn(u32) -> Option<Reg>,
    overrides: &[(&'static str, &'static str, Option<Reg>)],
) -> Vec<Expected> {
    SESSION_VALUES
        .iter()
        .map(|&(key, name, target)| {
            overrides
                .iter()
                .find(|(over_key, over_name, _)| *over_key == key && *over_name == name)
                .cloned()
                .unwrap_or((key, name, base(target)))
        })
        .collect()
}

/// Every session value set to its target, but `overrides`.
pub(crate) fn applied(overrides: &[(&'static str, &'static str, Option<Reg>)]) -> Vec<Expected> {
    every_value(|target| Some(Reg::Dword(target)), overrides)
}

/// Every session value absent, but `overrides`.
pub(crate) fn absent(overrides: &[(&'static str, &'static str, Option<Reg>)]) -> Vec<Expected> {
    every_value(|_| None, overrides)
}

/// What differs from `expected`, one line each.
pub(crate) fn mismatches(root: &TestRoot, expected: &[Expected]) -> Vec<String> {
    expected
        .iter()
        .filter_map(|(key, name, want)| {
            let got = root.get(key, name);
            (got != *want).then(|| format!(r"{key}\{name} reads {got:?}, not {want:?}"))
        })
        .collect()
}

/// Fails the test unless the values read `expected` now.
pub(crate) fn assert_values(root: &TestRoot, expected: &[Expected], what: &str) {
    let wrong = mismatches(root, expected);
    assert!(wrong.is_empty(), "{what}:\n{}", wrong.join("\n"));
}

/// Waits at most `limit` for the values to read `expected`.
pub(crate) fn wait_for_values(root: &TestRoot, expected: &[Expected], limit: Duration, what: &str) {
    let start = Instant::now();
    loop {
        let wrong = mismatches(root, expected);
        if wrong.is_empty() {
            return;
        }
        assert!(
            start.elapsed() < limit,
            "{what}, {limit:?} later:\n{}",
            wrong.join("\n")
        );
        thread::sleep(Duration::from_millis(100));
    }
}

/// Fails the test unless the values read `expected` all along `window`.
pub(crate) fn assert_values_for(
    root: &TestRoot,
    expected: &[Expected],
    window: Duration,
    what: &str,
) {
    let start = Instant::now();
    while start.elapsed() < window {
        assert_values(root, expected, what);
        thread::sleep(Duration::from_millis(100));
    }
    assert_values(root, expected, what);
}

pub(crate) fn dword(value: u32) -> Option<Reg> {
    Some(Reg::Dword(value))
}

pub(crate) fn sz(value: &str) -> Option<Reg> {
    Some(Reg::Sz(value.to_owned()))
}

pub(crate) fn both_ids() -> ExtensionIds {
    ExtensionIds {
        chrome_web_store: Some(CWS_ID),
        edge_add_ons: Some(EDGE_ID),
    }
}

/// Every value of `HKEY_LOCAL_MACHINE`'s policy keys of the three
/// browsers and their force-install lists, read only.
pub(crate) fn local_machine_policies() -> Vec<(String, Vec<(String, Reg)>)> {
    [CHROME, EDGE, BRAVE]
        .into_iter()
        .flat_map(|key| [key.to_owned(), format!(r"{key}\{FORCELIST}")])
        .map(|key| {
            let values = values_at(&format!(r"HKEY_LOCAL_MACHINE\{key}"));
            (key, values)
        })
        .collect()
}
