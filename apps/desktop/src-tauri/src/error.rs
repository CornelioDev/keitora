// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a failed command rejects with.

use keitora_ipc::ProtocolError;
use serde::{Serialize, Serializer};
use specta::datatype::DataType;
use specta::{Type, Types};

/// Why a command failed. The interface receives it as an object with a
/// `code` (`ServiceError` in `services/types.ts`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum CommandError {
    /// The service refused the request, or `keitora-ipc`'s decoder refused
    /// the arguments before anything was sent: the protocol's error object,
    /// passed on unchanged, so `strict_session_locked` stays distinguishable.
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    /// Nobody serves the pipe, or the connection was lost or not answered in
    /// time: `{ "code": "service_unavailable" }`.
    #[error("the Keitora service is not available")]
    ServiceUnavailable,
    /// Something other than the Keitora service serves the pipe, so nothing
    /// was sent to it: `{ "code": "service_untrusted" }`.
    #[error("the pipe is not served by the Keitora service")]
    ServiceUntrusted,
    /// The service answered something that isn't a valid answer to the
    /// request: `{ "code": "invalid_response" }`.
    #[error("the Keitora service's answer is not valid")]
    InvalidResponse,
    /// The file the user chose in the open-file dialog has a path that
    /// isn't valid Unicode, so it can't be sent to the service:
    /// `{ "code": "unusable_path" }` (`pick_executable`, T-3.8).
    #[error("the chosen file's path is not valid Unicode")]
    UnusablePath,
    /// Windows' launch-at-login setting couldn't be read or changed:
    /// `{ "code": "launch_at_login_failed" }`, with no message from Windows
    /// (`get_launch_at_login` and `set_launch_at_login`, T-3.13).
    #[error("the launch-at-login setting could not be read or changed")]
    LaunchAtLoginFailed,
}

impl CommandError {
    /// The error's `code`, as the interface sees it.
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Protocol(error) => error.code(),
            Self::ServiceUnavailable => "service_unavailable",
            Self::ServiceUntrusted => "service_untrusted",
            Self::InvalidResponse => "invalid_response",
            Self::UnusablePath => "unusable_path",
            Self::LaunchAtLoginFailed => "launch_at_login_failed",
        }
    }
}

/// An error of the client's own: a code and nothing else.
#[derive(Serialize)]
struct CodeOnly {
    code: &'static str,
}

/// What the bindings say a failed command rejects with: an object with a
/// `code`, and for some codes more fields (`ServiceError` in
/// `services/types.ts` lists them).
#[derive(Type)]
#[expect(
    dead_code,
    reason = "only describes the JSON of a `CommandError` to TypeScript"
)]
struct ServiceError {
    /// Which error: `strict_session_locked`, `validation`,
    /// `service_unavailable`…
    code: String,
}

impl Type for CommandError {
    fn definition(types: &mut Types) -> DataType {
        ServiceError::definition(types)
    }
}

impl Serialize for CommandError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Protocol(error) => error.serialize(serializer),
            Self::ServiceUnavailable
            | Self::ServiceUntrusted
            | Self::InvalidResponse
            | Self::UnusablePath
            | Self::LaunchAtLoginFailed => CodeOnly { code: self.code() }.serialize(serializer),
        }
    }
}

#[cfg(test)]
mod tests {
    use keitora_ipc::{LockReason, ValidationKind};
    use serde_json::json;

    use super::*;

    #[test]
    fn a_protocol_error_is_passed_on_unchanged() {
        let locked = CommandError::from(ProtocolError::StrictSessionLocked {
            reason: LockReason::UntilTimerEnds,
        });
        assert_eq!(
            serde_json::to_value(&locked).expect("serializes"),
            json!({ "code": "strict_session_locked", "reason": "until_timer_ends" })
        );
        let invalid = CommandError::from(ProtocolError::Validation {
            field: "page.limit".to_owned(),
            kind: ValidationKind::OutOfRange,
        });
        assert_eq!(
            serde_json::to_value(&invalid).expect("serializes"),
            json!({ "code": "validation", "field": "page.limit", "kind": "out_of_range" })
        );
        assert_eq!(invalid.code(), "validation");
    }

    #[test]
    fn the_client_s_own_errors_are_a_code_only() {
        for (error, code) in [
            (CommandError::ServiceUnavailable, "service_unavailable"),
            (CommandError::ServiceUntrusted, "service_untrusted"),
            (CommandError::InvalidResponse, "invalid_response"),
            (CommandError::UnusablePath, "unusable_path"),
            (CommandError::LaunchAtLoginFailed, "launch_at_login_failed"),
        ] {
            assert_eq!(
                serde_json::to_value(&error).expect("serializes"),
                json!({ "code": code })
            );
        }
    }
}
