// SPDX-License-Identifier: MIT OR Apache-2.0

//! The programs the app picker never offers, though a target could name
//! them (#211): those below the Windows directory and the WebView2 runtime.
//!
//! - `the_windows_directory_and_webview2_are_never_offered`:
//!   `is_never_offered`, ignoring letter case, on a component boundary.
//! - `installed_apps_leaves_out_webview2_and_the_windows_directory`: through
//!   `installed_apps` for this test's own user, with a running program
//!   named `msedgewebview2.exe` next to a control that is offered.

#![cfg(test)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::Duration;

use keitora_service::apps::{installed_apps, is_never_offered, protected_programs};
use keitora_service::pipe::ClientIdentity;
use keitora_sys::system_information::system_windows_directory;

/// A fresh folder for `test_name`, under Cargo's temporary folder for
/// integration tests.
fn sandbox(test_name: &str) -> PathBuf {
    let test_root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("picker_never_offers")
        .join(test_name);
    let _ = fs::remove_dir_all(&test_root);
    let root = test_root.join(std::process::id().to_string());
    fs::create_dir_all(&root).expect("couldn't create the sandbox");
    root
}

/// `path` as text, without `\\?\`.
fn text(path: &Path) -> String {
    let text = path.to_str().expect("a path in UTF-8");
    text.strip_prefix(r"\\?\").unwrap_or(text).to_owned()
}

#[test]
fn the_windows_directory_and_webview2_are_never_offered() {
    let windows = r"C:\Windows";
    for path in [
        r"C:\Windows\SystemApps\Microsoft.Windows.Search_cw5n1h2txyewy\SearchHost.exe",
        r"C:\Windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe",
        r"C:\WINDOWS\system32\notepad.exe",
        r"C:\Windows\SysWOW64\zq.exe",
        r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application\120.0.1\msedgewebview2.exe",
        r"D:\Zq\MsEdgeWebView2.EXE",
    ] {
        assert!(is_never_offered(path, windows), "{path} is offered");
    }
    for path in [
        r"C:\WindowsApps\Zq\zq.exe",
        r"C:\Windows2\zq.exe",
        r"C:\Windows.old\zq.exe",
        r"D:\Windows\zq.exe",
        r"C:\Program Files\Zq\zq.exe",
        r"C:\Zq\msedgewebview2.exe.zq",
    ] {
        assert!(!is_never_offered(path, windows), "{path} is left out");
    }
    assert!(is_never_offered(r"C:\Windows\zq.exe", r"c:\windows\"));
}

/// The environment variable that makes `dummy_waits` sleep.
const DUMMY_ENV: &str = "KEITORA_APP_PICKER_DUMMY";

/// What every dummy runs: this test binary, asked to run only this test.
#[test]
#[ignore = "run only as the dummy program of another test"]
fn dummy_waits() {
    if std::env::var_os(DUMMY_ENV).is_some() {
        thread::sleep(Duration::from_secs(60));
    }
}

/// A running copy of this test binary, killed when dropped.
struct Dummy(Child);

impl Drop for Dummy {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs this test binary, hard-linked to `path`, as a dummy.
fn launch(path: &Path) -> Dummy {
    let own = std::env::current_exe().expect("this test binary's path");
    fs::hard_link(&own, path).expect("test setup: links the dummy");
    let child = Command::new(path)
        .args([
            "dummy_waits",
            "--exact",
            "--ignored",
            "--test-threads=1",
            "-q",
        ])
        .env(DUMMY_ENV, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("starts the dummy");
    Dummy(child)
}

#[test]
fn installed_apps_leaves_out_webview2_and_the_windows_directory() {
    let root = sandbox("installed_apps_leaves_out_webview2_and_the_windows_directory");
    let webview = root.join("WebView").join("msedgewebview2.exe");
    let control = root.join(format!("000-zq-control-{}.exe", std::process::id()));
    fs::create_dir_all(webview.parent().expect("a folder")).expect("creates a folder");
    let _webview = launch(&webview);
    let _control = launch(&control);
    let own = ClientIdentity::of_current_process().expect("this process's identity");
    let protected = protected_programs().expect("the protected programs");
    let windows = system_windows_directory()
        .expect("the Windows directory")
        .into_string()
        .expect("text");

    let apps = installed_apps(Some(&own), &protected);
    let paths: Vec<String> = apps
        .iter()
        .filter_map(|app| app.path.clone())
        .map(|path| path.to_lowercase())
        .collect();
    assert!(
        paths.contains(&text(&control).to_lowercase()),
        "test setup: this user's running programs are listed"
    );
    assert!(
        !paths.contains(&text(&webview).to_lowercase()),
        "a running msedgewebview2.exe is offered"
    );
    let windows_prefix = format!(r"{}\", windows.trim_end_matches('\\').to_lowercase());
    for path in &paths {
        assert!(!path.starts_with(&windows_prefix), "{path} is offered");
        assert!(!path.ends_with(r"\msedgewebview2.exe"), "{path} is offered");
    }
}
