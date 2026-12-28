// SPDX-License-Identifier: MIT OR Apache-2.0

//! Task Manager and the service management tools, which a strict session
//! started with the setting `block_system_tools` on also ends (T-5.6,
//! ADR-0033).
//!
//! They are matched by the file name of the process's image, in any folder
//! and without regard to ASCII case, as the browsers are (ADR-0028). The
//! list is fixed here: no client can change it, and it is never part of a
//! blocklist.

use crate::extension::is_valid_prefix;

/// The file names of the programs a strict session ends when it started
/// with the setting `block_system_tools` on: Task Manager, the Microsoft
/// Management Console (which runs `services.msc`), the command-line tools
/// that stop services and processes, System Configuration and Resource
/// Monitor, whose `resmon.exe` only starts `perfmon.exe` and exits (#299), so
/// Performance Monitor closes too. Compared without regard to ASCII case.
pub const SYSTEM_TOOLS: &[&str] = &[
    "Taskmgr.exe",
    "mmc.exe",
    "sc.exe",
    "net.exe",
    "net1.exe",
    "taskkill.exe",
    "msconfig.exe",
    "resmon.exe",
    "perfmon.exe",
];

/// Development setting, read by `--console` in builds with debug assertions
/// only: the system tools are the programs named `<prefix>Taskmgr.exe`,
/// `<prefix>mmc.exe` and so on, so that tests never end a real one. A valid
/// prefix follows the rules of
/// [`BROWSER_EXE_PREFIX_ENV`](crate::extension::BROWSER_EXE_PREFIX_ENV).
pub const SYSTEM_TOOL_EXE_PREFIX_ENV: &str = "KEITORA_DEV_SYSTEM_TOOL_EXE_PREFIX";

/// Which programs are the system tools: [`SYSTEM_TOOLS`], under a prefix in
/// tests.
///
/// The installed service always uses [`SystemTools::default`]; only
/// `--console`, in a build with debug assertions, reads the development
/// setting ([`SystemTools::from_dev_env`]). No client can change it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemTools {
    /// What starts the tools' file names: empty, but in tests.
    exe_prefix: String,
}

impl SystemTools {
    /// The tools of `--console`: [`SYSTEM_TOOLS`], under the prefix of
    /// [`SYSTEM_TOOL_EXE_PREFIX_ENV`] in a build with debug assertions. A
    /// release build ignores the environment entirely.
    #[must_use]
    pub fn from_dev_env() -> Self {
        if cfg!(debug_assertions) {
            Self::from_vars(|name| std::env::var(name).ok())
        } else {
            Self::default()
        }
    }

    /// The tools under the prefix that `read` returns by name, if it is
    /// valid; otherwise the real names, with a warning.
    fn from_vars(read: impl Fn(&str) -> Option<String>) -> Self {
        let mut tools = Self::default();
        if let Some(prefix) = read(SYSTEM_TOOL_EXE_PREFIX_ENV) {
            if is_valid_prefix(&prefix) {
                tracing::info!("development setting: the system tools' file names have a prefix");
                tools.exe_prefix = prefix;
            } else {
                tracing::warn!("ignored {SYSTEM_TOOL_EXE_PREFIX_ENV}: not a valid prefix");
            }
        }
        tools
    }

    /// The name of the system tool whose executable has the file name
    /// `file_name`, as [`SYSTEM_TOOLS`] writes it, compared without regard
    /// to ASCII case; `None` for any other program, such as one whose name
    /// only starts like a tool's (`Taskmgr2.exe`).
    #[must_use]
    pub fn tool_of_exe(&self, file_name: &str) -> Option<&'static str> {
        let prefix_len = self.exe_prefix.len();
        let head = file_name.get(..prefix_len)?;
        if !head.eq_ignore_ascii_case(&self.exe_prefix) {
            return None;
        }
        let base = file_name.get(prefix_len..)?;
        SYSTEM_TOOLS
            .iter()
            .find(|tool| tool.eq_ignore_ascii_case(base))
            .copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_names_match_in_any_case_and_nothing_else() {
        let tools = SystemTools::default();
        assert_eq!(tools.tool_of_exe("Taskmgr.exe"), Some("Taskmgr.exe"));
        assert_eq!(tools.tool_of_exe("TASKMGR.EXE"), Some("Taskmgr.exe"));
        assert_eq!(tools.tool_of_exe("Net1.exe"), Some("net1.exe"));
        for other in [
            "Taskmgr2.exe",
            "Taskmgr",
            "xsc.exe",
            "sc.exe.bak",
            "msedge.exe",
            "",
        ] {
            assert_eq!(tools.tool_of_exe(other), None, "{other}");
        }
    }

    #[test]
    fn under_a_prefix_only_the_prefixed_names_match() {
        let tools = SystemTools::from_vars(|name| {
            (name == SYSTEM_TOOL_EXE_PREFIX_ENV).then(|| "zq-e2e-7-".to_owned())
        });
        assert_eq!(tools.tool_of_exe("zq-e2e-7-mmc.exe"), Some("mmc.exe"));
        assert_eq!(tools.tool_of_exe("ZQ-E2E-7-MMC.EXE"), Some("mmc.exe"));
        assert_eq!(tools.tool_of_exe("mmc.exe"), None, "the real name");
        assert_eq!(tools.tool_of_exe("zq-e2e-7-Taskmgr2.exe"), None);
        assert_eq!(tools.tool_of_exe("zq-e2e-7"), None);
    }

    #[test]
    fn a_prefix_that_isnt_valid_is_ignored() {
        for value in [r"C:\evil\", "", "a b", &"a".repeat(65)] {
            let tools = SystemTools::from_vars(|name| {
                (name == SYSTEM_TOOL_EXE_PREFIX_ENV).then(|| value.to_owned())
            });
            assert_eq!(tools, SystemTools::default(), "{value:?}");
        }
    }

    #[test]
    fn each_tool_is_listed_once() {
        for (index, tool) in SYSTEM_TOOLS.iter().enumerate() {
            let later = SYSTEM_TOOLS.get(index + 1..).unwrap_or_default();
            assert!(
                !later.iter().any(|other| other.eq_ignore_ascii_case(tool)),
                "{tool}"
            );
        }
    }
}
