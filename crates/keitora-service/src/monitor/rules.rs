// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which programs a published blocklist blocks, given both forms of an
//! image path: the decision of `keitora_core::app`'s contract, "What the
//! service must do", without any system call.

use keitora_core::app::{AppMatcher, AppVerdict, ProtectedProcesses};
use keitora_core::model::{Blocklist, Target};

/// The matchers of one published blocklist.
#[derive(Debug)]
pub(super) struct Rules {
    /// Every app target of the blocklist, with the protected programs.
    all: AppMatcher,
    /// Each app target on its own, without protection, to name the target
    /// that blocked a program: its display name and its matcher, in the
    /// blocklist's order.
    by_target: Vec<(String, AppMatcher)>,
}

/// What [`Rules::decide`] concludes about a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Decision {
    /// No app target matches it.
    Allowed,
    /// It is protected, whatever the blocklist says.
    Protected,
    /// An app target blocks it; the text is that target's name, as the
    /// block event records it.
    Blocked(String),
}

impl Rules {
    /// The matchers of `blocklist`, with `protected` never blocked.
    pub(super) fn new(blocklist: &Blocklist, protected: &ProtectedProcesses) -> Self {
        let unprotected = ProtectedProcesses::new("", &[]);
        let by_target = blocklist
            .targets
            .iter()
            .filter_map(|target| match target {
                Target::App { name, .. } => {
                    let alone = Blocklist {
                        id: String::new(),
                        name: String::new(),
                        color: String::new(),
                        targets: vec![target.clone()],
                        exceptions: Vec::new(),
                        block_during_breaks: false,
                    };
                    Some((name.clone(), AppMatcher::new(&alone, &unprotected)))
                }
                Target::Site { .. } => None,
            })
            .collect();
        Self {
            all: AppMatcher::new(blocklist, protected),
            by_target,
        }
    }

    /// Whether the blocklist has no app target, so that no program can be
    /// blocked and a scan has nothing to look at.
    pub(super) fn blocks_nothing(&self) -> bool {
        self.by_target.is_empty()
    }

    /// Decides about a program whose image path is `short`, as Windows
    /// reports it, and `long`, its long form when it was expanded.
    ///
    /// Protected wins: the program is protected if either form is
    /// (`short` can only be protected when it holds no short name, and then
    /// is its own long form). Otherwise it is blocked if either form is.
    pub(super) fn decide(&self, short: &str, long: Option<&str>) -> Decision {
        let short_verdict = self.all.verdict(short);
        let long_verdict = long.map(|long| self.all.verdict(long));
        if short_verdict == AppVerdict::Protected || long_verdict == Some(AppVerdict::Protected) {
            return Decision::Protected;
        }
        if short_verdict != AppVerdict::Blocked && long_verdict != Some(AppVerdict::Blocked) {
            return Decision::Allowed;
        }
        let blocks = |matcher: &AppMatcher| {
            matcher.is_blocked(short) || long.is_some_and(|long| matcher.is_blocked(long))
        };
        let name = self
            .by_target
            .iter()
            .find(|(_, matcher)| blocks(matcher))
            .map_or_else(
                || file_name(long.unwrap_or(short)),
                |(name, _)| name.as_str(),
            );
        Decision::Blocked(name.to_owned())
    }
}

/// The text after the last separator of `path`. Only used should no single
/// target claim a program that all of them block together, which can't
/// happen; it is still never the whole path.
fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use keitora_core::model::AppIdentifiers;

    use super::*;

    fn app(name: &str, exe: Option<&str>, path: Option<&str>) -> Target {
        Target::App {
            name: name.to_owned(),
            ids: AppIdentifiers {
                windows_exe: exe.map(str::to_owned),
                windows_path: path.map(str::to_owned),
                ..AppIdentifiers::default()
            },
        }
    }

    fn rules(targets: Vec<Target>) -> Rules {
        let blocklist = Blocklist {
            id: "work".to_owned(),
            name: "Work".to_owned(),
            color: "#123456".to_owned(),
            targets,
            exceptions: Vec::new(),
            block_during_breaks: false,
        };
        let protected =
            ProtectedProcesses::new(r"C:\Windows", &[r"C:\Keitora\keitora-service.exe"]);
        Rules::new(&blocklist, &protected)
    }

    #[test]
    fn names_the_target_that_blocked_the_program() {
        let rules = rules(vec![
            app("Steam", Some("steam.exe"), None),
            app("Epic", None, Some(r"C:\Games\Epic Games Launcher.exe")),
        ]);
        assert_eq!(
            rules.decide(r"D:\Steam\STEAM.EXE", None),
            Decision::Blocked("Steam".to_owned())
        );
        assert_eq!(
            rules.decide(r"C:\Games\Epic Games Launcher.exe", None),
            Decision::Blocked("Epic".to_owned())
        );
        assert_eq!(rules.decide(r"C:\Games\other.exe", None), Decision::Allowed);
    }

    #[test]
    fn either_form_blocks() {
        let rules = rules(vec![
            app("Epic", Some("EpicGamesLauncher.exe"), None),
            app("Tool", None, Some(r"C:\Program Files\Tool\tool.exe")),
        ]);
        assert_eq!(
            rules.decide(
                r"C:\Games\EPICGA~1.EXE",
                Some(r"C:\Games\EpicGamesLauncher.exe")
            ),
            Decision::Blocked("Epic".to_owned())
        );
        assert_eq!(
            rules.decide(
                r"C:\PROGRA~1\Tool\tool.exe",
                Some(r"C:\Program Files\Tool\tool.exe")
            ),
            Decision::Blocked("Tool".to_owned())
        );
        // A name target already 8.3 blocks through the short form alone.
        let rules = self::rules(vec![app("Steam", Some("steam.exe"), None)]);
        assert_eq!(
            rules.decide(r"C:\PROGRA~2\Steam\steam.exe", None),
            Decision::Blocked("Steam".to_owned())
        );
    }

    #[test]
    fn protected_wins_also_through_the_long_form() {
        let rules = rules(vec![
            app("Explorer", Some("explorer.exe"), None),
            app("Short", None, Some(r"C:\KEITORA~1\keitora-service.exe")),
            app("Service", Some("keitora-service.exe"), None),
        ]);
        assert_eq!(
            rules.decide(r"C:\Windows\explorer.exe", None),
            Decision::Protected
        );
        assert_eq!(
            rules.decide(
                r"C:\KEITORA~1\keitora-service.exe",
                Some(r"C:\Keitora\keitora-service.exe")
            ),
            Decision::Protected
        );
        // A copy elsewhere is not protected.
        assert_eq!(
            rules.decide(r"C:\Users\me\explorer.exe", None),
            Decision::Blocked("Explorer".to_owned())
        );
    }

    #[test]
    fn site_targets_and_paths_that_arent_full_block_nothing() {
        let rules = rules(vec![Target::Site {
            pattern: keitora_core::model::SitePattern::new("steam.exe"),
        }]);
        assert_eq!(rules.decide(r"C:\Steam\steam.exe", None), Decision::Allowed);
        let rules = self::rules(vec![app("Steam", Some("steam.exe"), None)]);
        assert_eq!(rules.decide("steam.exe", None), Decision::Allowed);
        assert_eq!(rules.decide("", Some("")), Decision::Allowed);
    }

    #[test]
    fn a_list_of_sites_only_blocks_nothing() {
        assert!(rules(Vec::new()).blocks_nothing());
        assert!(
            rules(vec![Target::Site {
                pattern: keitora_core::model::SitePattern::new("example.com"),
            }])
            .blocks_nothing()
        );
        assert!(!rules(vec![app("Game", Some("game.exe"), None)]).blocks_nothing());
    }

    #[test]
    fn the_fallback_name_is_a_file_name_never_a_path() {
        assert_eq!(file_name(r"C:\Games\game.exe"), "game.exe");
        assert_eq!(file_name("C:/Games/game.exe"), "game.exe");
        assert_eq!(file_name("game.exe"), "game.exe");
    }
}
