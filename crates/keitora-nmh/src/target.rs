// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which pipe the host connects to, and whom it trusts to serve it.
//!
//! A release build always connects to the installed service, and nothing at
//! runtime changes that (ADR-0021). A debug build talks to the developer's
//! own `keitora-service --console` on the same pipe, and its tests may point
//! it elsewhere through two environment variables.

use keitora_sys::server_identity::ServerIdentity;

/// The pipe the installed service serves (docs/architecture.md).
pub(crate) const SERVICE_PIPE: &str = r"\\.\pipe\keitora";

/// Debug builds only: the full name of the pipe to connect to instead of
/// [`SERVICE_PIPE`].
pub(crate) const PIPE_ENV: &str = "KEITORA_NMH_PIPE";

/// Debug builds only: set to `system`, the host trusts only the installed
/// service, as a release build does. Any other value is ignored, so it can
/// only make the check stricter.
pub(crate) const TRUST_ENV: &str = "KEITORA_NMH_TRUST";

/// Where the host connects and whom it trusts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    /// The full name of the pipe.
    pub(crate) pipe_name: String,
    /// Who must serve it.
    pub(crate) identity: ServerIdentity,
}

impl Target {
    /// The installed service: [`SERVICE_PIPE`], served by `SYSTEM`.
    fn installed_service() -> Self {
        Self {
            pipe_name: SERVICE_PIPE.to_owned(),
            identity: ServerIdentity::LocalSystem,
        }
    }

    /// The target of a build. A release build (`debug_build` false) ignores
    /// `pipe` and `trust` and returns the installed service; a debug build
    /// trusts a pipe of its own user, on `pipe` if given, unless `trust` is
    /// `system`.
    pub(crate) fn for_build(debug_build: bool, pipe: Option<String>, trust: Option<&str>) -> Self {
        if !debug_build {
            return Self::installed_service();
        }
        let identity = if trust == Some("system") {
            ServerIdentity::LocalSystem
        } else {
            ServerIdentity::CurrentUser
        };
        Self {
            pipe_name: pipe.unwrap_or_else(|| SERVICE_PIPE.to_owned()),
            identity,
        }
    }

    /// This build's target. Only a debug build reads [`PIPE_ENV`] and
    /// [`TRUST_ENV`].
    pub(crate) fn from_environment() -> Self {
        if cfg!(debug_assertions) {
            let pipe = std::env::var(PIPE_ENV).ok();
            let trust = std::env::var(TRUST_ENV).ok();
            Self::for_build(true, pipe, trust.as_deref())
        } else {
            Self::for_build(false, None, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_build_ignores_both_overrides() {
        let target = Target::for_build(false, Some(r"\\.\pipe\decoy".to_owned()), Some("anything"));
        assert_eq!(target, Target::installed_service());
        assert_eq!(target.pipe_name, r"\\.\pipe\keitora");
        assert_eq!(target.identity, ServerIdentity::LocalSystem);
    }

    #[test]
    fn a_debug_build_trusts_its_own_user_on_the_service_s_pipe() {
        let target = Target::for_build(true, None, None);
        assert_eq!(target.pipe_name, SERVICE_PIPE);
        assert_eq!(target.identity, ServerIdentity::CurrentUser);
    }

    #[test]
    fn a_debug_build_takes_a_pipe_and_a_stricter_rule_only() {
        let pipe = r"\\.\pipe\keitora-test".to_owned();
        let target = Target::for_build(true, Some(pipe.clone()), Some("system"));
        assert_eq!(target.pipe_name, pipe);
        assert_eq!(target.identity, ServerIdentity::LocalSystem);
        for other in ["SYSTEM", "user", ""] {
            let target = Target::for_build(true, None, Some(other));
            assert_eq!(target.identity, ServerIdentity::CurrentUser, "{other}");
        }
    }
}
