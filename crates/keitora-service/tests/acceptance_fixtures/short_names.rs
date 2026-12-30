// SPDX-License-Identifier: MIT OR Apache-2.0

//! A dummy program with a long file name and the 8.3 short form of its path,
//! to launch it through its short names. Moved here from
//! `acceptance_t2_6.rs` for T-6.18, unchanged.
//!
//! An integration test of this package includes it with
//!
//! ```text
//! #[path = "acceptance_fixtures/short_names.rs"]
//! mod short_names;
//! ```
//!
//! right after `#![cfg(test)]`. It is under `tests/acceptance_fixtures/`,
//! so it is an acceptance test (`**/tests/acceptance*`): only the QA
//! engineer changes it, in a `test(` commit of its own.

use std::fs;
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A copy of this test binary under a long file name in a fresh folder of
/// the system's temporary folder, on a local drive, which has 8.3 short
/// names; removed when dropped.
pub(crate) struct LongNamedDummy {
    dir: PathBuf,
    /// The long form of its full path, as `GetLongPathNameW` gives it.
    pub(crate) long: String,
    /// Its full path in 8.3 short form, folders and file name alike.
    pub(crate) short: String,
}

impl Drop for LongNamedDummy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A copy of this test binary named `file_name` (which must not fit 8.3),
/// with the long and short forms of its path.
pub(crate) fn long_named_dummy(test_name: &str, file_name: &str) -> LongNamedDummy {
    let dir = std::env::temp_dir().join(format!(
        "keitora-acceptance-{test_name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("couldn't create a folder in the temporary folder");
    let path = dir.join(file_name);
    let exe = std::env::current_exe().expect("this test binary's path");
    fs::copy(&exe, &path).expect("couldn't copy the dummy");

    let canonical = fs::canonicalize(&path).expect("the copy's long path");
    let long = canonical.to_str().expect("a path in UTF-8");
    let long = long.strip_prefix(r"\\?\").unwrap_or(long).to_owned();
    // `%~sI` is the 8.3 form of the path, in every component that has one.
    let output = Command::new("cmd.exe")
        .raw_arg(format!("/d /c for %I in (\"{long}\") do @echo %~sI"))
        .output()
        .expect("cmd.exe runs");
    let short = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let short_name = short.rsplit('\\').next().unwrap_or_default();
    assert!(
        short_name.contains('~') && Path::new(&short).is_file(),
        "test environment: 8.3 short names must be enabled on the drive of the temporary \
         folder ({}); `cmd /c for %I in (…) do @echo %~sI` gave `{short}`",
        dir.display()
    );
    assert!(
        !long.contains('~'),
        "the long form has no short name: {long}"
    );
    LongNamedDummy { dir, long, short }
}
