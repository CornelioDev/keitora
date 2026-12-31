// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which open programs a session with a blocklist would end at once
//! (`ListAppsToClose`, T-6.18, ADR-0042), for the desktop app's warning.
//!
//! It opens, filters and matches processes with the code the scan does
//! ([`Programs`], [`Rules`], [`unsupported_browser`]), so that both agree,
//! but only opens them for inspection: it ends, records and logs nothing.

use std::collections::HashSet;
use std::io;

use keitora_core::app::ProtectedProcesses;
use keitora_core::model::{Blocklist, Target};
use keitora_sys::process::process_ids;

use super::rules::{Decision, Rules};
use super::scan::{Candidates, Program, Programs, blocks_a_site, unsupported_browser};
use crate::extension::{ExtensionSettings, UNSUPPORTED_BROWSERS};
use crate::pipe::ClientIdentity;

/// The names of `client`'s open programs, in any Windows session, that a
/// session with `blocklist` would end at its first scan: the app targets, in
/// the blocklist's order, then, if it blocks a website, the browsers of
/// `browsers` that the extension can't run in. Each name comes once.
///
/// It leaves out what a session may end later or for another reason: a
/// supported browser without its extension, which has a grace, and the
/// system tools.
///
/// # Errors
///
/// The Win32 error if the processes can't be listed.
pub(crate) fn apps_to_close(
    client: &ClientIdentity,
    blocklist: &Blocklist,
    protected: &ProtectedProcesses,
    browsers: &ExtensionSettings,
) -> io::Result<Vec<String>> {
    let rules = Rules::new(blocklist, protected);
    let browsers = blocks_a_site(blocklist).then_some(browsers);
    if rules.blocks_nothing() && browsers.is_none() {
        return Ok(Vec::new());
    }
    let candidates = Candidates::everywhere(client);
    let programs = Programs::without_logging();
    let open: HashSet<String> = process_ids()?
        .into_iter()
        .filter_map(|id| programs.open(id, &candidates))
        .filter_map(|program| Some((name_to_close(&rules, browsers, &program)?, program)))
        .filter(|(_, program)| program.can_be_ended())
        .map(|(name, _)| name)
        .collect();
    Ok(in_order(blocklist, open))
}

/// The name `program` would be ended under when a session starts; `None` if
/// it wouldn't be. The scan's order: an app target or protected first, then
/// the browsers.
fn name_to_close(
    rules: &Rules,
    browsers: Option<&ExtensionSettings>,
    program: &Program,
) -> Option<String> {
    match rules.decide(program.short(), program.long()) {
        Decision::Blocked(target) => Some(target),
        Decision::Protected => None,
        Decision::Allowed => unsupported_browser(browsers?, program).map(str::to_owned),
    }
}

/// The names in `open`, each once: the app targets of `blocklist` in its
/// order, then the browsers in the order of [`UNSUPPORTED_BROWSERS`].
fn in_order(blocklist: &Blocklist, mut open: HashSet<String>) -> Vec<String> {
    let targets = blocklist.targets.iter().filter_map(|target| match target {
        Target::App { name, .. } => Some(name.as_str()),
        Target::Site { .. } => None,
    });
    let browsers = UNSUPPORTED_BROWSERS.iter().map(|&(_, name)| name);
    targets
        .chain(browsers)
        .filter_map(|name| open.take(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use keitora_core::model::{AppIdentifiers, SitePattern};

    use super::*;

    fn blocklist(targets: Vec<Target>) -> Blocklist {
        Blocklist {
            id: "work".to_owned(),
            name: "Work".to_owned(),
            color: "#123456".to_owned(),
            targets,
            exceptions: Vec::new(),
            block_during_breaks: false,
        }
    }

    fn app(name: &str, exe: &str) -> Target {
        Target::App {
            name: name.to_owned(),
            ids: AppIdentifiers {
                windows_exe: Some(exe.to_owned()),
                ..AppIdentifiers::default()
            },
        }
    }

    fn site() -> Target {
        Target::Site {
            pattern: SitePattern::new("example.com"),
        }
    }

    #[test]
    fn names_come_once_apps_in_the_blocklists_order_then_browsers() {
        let blocklist = blocklist(vec![
            app("Zoom", "zoom.exe"),
            site(),
            app("Opera", "launcher.exe"),
            app("Closed", "closed.exe"),
            app("Zoom", "cpthost.exe"),
            app("Asana", "asana.exe"),
        ]);
        let open = ["Vivaldi", "Asana", "Mozilla Firefox", "Opera", "Zoom"]
            .map(str::to_owned)
            .into();
        assert_eq!(
            in_order(&blocklist, open),
            ["Zoom", "Opera", "Asana", "Mozilla Firefox", "Vivaldi"]
        );
    }

    #[test]
    fn a_service_account_has_nothing_to_close() {
        let own = std::env::current_exe().expect("the test binary's path");
        let exe = own.file_name().and_then(|name| name.to_str());
        let blocklist = blocklist(vec![app("Itself", exe.expect("a name")), site()]);
        let nothing = ProtectedProcesses::new("", &[]);
        for sid in crate::monitor::SERVICE_ACCOUNT_SIDS {
            let client = ClientIdentity {
                sid: sid.to_owned(),
                session_id: 0,
            };
            let names = apps_to_close(&client, &blocklist, &nothing, &ExtensionSettings::default());
            assert_eq!(names.expect("lists"), Vec::<String>::new(), "{sid}");
        }
    }
}
