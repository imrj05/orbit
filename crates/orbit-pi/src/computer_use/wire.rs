//! Wire types for the extension <-> app relay (JSON lines over a Unix socket).

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ErrorCode {
    NotGranted,
    WindowGone,
    PermissionScreen,
    PermissionAx,
    PermissionEvents,
    Blocked,
    UnsupportedByApp,
    NotRunning,
    Timeout,
    Cancelled,
    Internal,
}

impl ErrorCode {
    /// Fixed English sent to the model. Not localized: it is model-facing.
    #[allow(dead_code)] // The extension maps codes itself; kept as the reference table.
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::NotGranted => "This app is not granted for this chat. Call request_access first.",
            Self::WindowGone => "The window changed or closed. Take a new screenshot.",
            Self::PermissionScreen => "Orbit's computer-use helper lacks Screen Recording permission. The user can grant it in Settings → Permissions.",
            Self::PermissionAx => "Orbit's computer-use helper lacks Accessibility permission. The user can grant it in Settings → Permissions.",
            Self::PermissionEvents => "Orbit's computer-use helper cannot post input events. The user can grant Accessibility permission in Settings → Permissions.",
            Self::Blocked => "Computer use is off, the Mac is locked, or Orbit does not allow this app or action. The user can change the settings in Settings → Permissions.",
            Self::UnsupportedByApp => "This app does not support that action. Try a different approach.",
            Self::NotRunning => "The app is not running. Call open_application first.",
            Self::Timeout => "The action timed out. Take a new screenshot and retry if needed.",
            Self::Cancelled => "The action was cancelled.",
            Self::Internal => "Computer use hit an internal error. Try again.",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct RelayRequest {
    pub id: String,
    pub tool: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct RelayCancel {
    pub cancel: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub(crate) enum RelayIn {
    Request(RelayRequest),
    Cancel(RelayCancel),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct RelayReply {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorCode>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_round_trip() {
        let r: RelayIn =
            serde_json::from_str(r#"{"id":"a","tool":"app_click","params":{"x":1}}"#).unwrap();
        assert_eq!(
            r,
            RelayIn::Request(RelayRequest {
                id: "a".into(),
                tool: "app_click".into(),
                params: serde_json::json!({"x":1}),
            })
        );
        let c: RelayIn = serde_json::from_str(r#"{"cancel":"a"}"#).unwrap();
        assert_eq!(c, RelayIn::Cancel(RelayCancel { cancel: "a".into() }));
        let e = RelayReply {
            id: "a".into(),
            result: None,
            error: Some(ErrorCode::WindowGone),
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"id":"a","error":"window_gone"}"#
        );
        let n = RelayReply {
            id: "a".into(),
            result: None,
            error: Some(ErrorCode::NotRunning),
        };
        assert_eq!(
            serde_json::to_string(&n).unwrap(),
            r#"{"id":"a","error":"not_running"}"#
        );
    }

    #[test]
    fn error_messages_are_set() {
        assert!(ErrorCode::NotGranted.message().contains("request_access"));
    }
}
