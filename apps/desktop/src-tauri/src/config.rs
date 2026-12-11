// SPDX-License-Identifier: MIT OR Apache-2.0

//! Where the client connects, and whom it trusts to serve that pipe.
//!
//! The configuration is chosen when the app is built, never by the
//! interface: no command takes a pipe name or an identity.

/// The pipe the installed service serves (docs/architecture.md).
pub(crate) const SERVICE_PIPE: &str = r"\\.\pipe\keitora";

/// Who the pipe's server must be.
///
/// The client reads who owns the pipe it opened before it writes anything
/// to it (`crate::client`), and refuses a server that isn't this one with
/// `service_untrusted`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerIdentity {
    /// The installed service: the server's process runs as `SYSTEM`.
    LocalSystem,
    /// The server's process runs as the same user as the app
    /// (`keitora-service --console` in development, and tests).
    CurrentUser,
}

/// Where the client connects and whom it trusts.
///
/// Release builds use [`ClientConfig::installed_service`]; debug builds talk
/// to `keitora-service --console`, which serves the same pipe as the user
/// who runs it (see `ClientConfig::for_build`).
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// The full name of the pipe, such as `\\.\pipe\keitora`.
    pipe_name: String,
    /// Who must serve it.
    server: ServerIdentity,
}

impl ClientConfig {
    /// `\\.\pipe\keitora`, served by `SYSTEM`: the installed service.
    #[must_use]
    pub fn installed_service() -> Self {
        Self::new(SERVICE_PIPE.to_owned(), ServerIdentity::LocalSystem)
    }

    /// The pipe `pipe_name`, served by `server`.
    #[must_use]
    pub fn new(pipe_name: String, server: ServerIdentity) -> Self {
        Self { pipe_name, server }
    }

    /// The configuration a build uses: the installed service in a release
    /// build, so that nothing a user runs can stand in for it; the same pipe
    /// served by the developer's own `keitora-service --console` in a debug
    /// build.
    pub(crate) fn for_build(debug_build: bool) -> Self {
        if debug_build {
            Self::new(SERVICE_PIPE.to_owned(), ServerIdentity::CurrentUser)
        } else {
            Self::installed_service()
        }
    }

    /// The full name of the pipe.
    #[must_use]
    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }

    /// Who must serve the pipe.
    #[must_use]
    pub fn server_identity(&self) -> ServerIdentity {
        self.server
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_build_trusts_only_the_installed_service() {
        let config = ClientConfig::for_build(false);
        assert_eq!(config.pipe_name(), r"\\.\pipe\keitora");
        assert_eq!(config.server_identity(), ServerIdentity::LocalSystem);
    }

    #[test]
    fn a_debug_build_talks_to_the_console_service_on_the_same_pipe() {
        let config = ClientConfig::for_build(true);
        assert_eq!(config.pipe_name(), r"\\.\pipe\keitora");
        assert_eq!(config.server_identity(), ServerIdentity::CurrentUser);
    }
}
