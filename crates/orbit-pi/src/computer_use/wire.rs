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
    /// Full-screen control is paused: the person moved the mouse.
    Paused,
    /// Another chat holds the app or full-screen control.
    InUse,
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
            Self::Paused => "The person moved the mouse, so control is paused. Wait until they press Resume.",
            Self::InUse => "Another chat is controlling this. Ask the person to stop it there first.",
            Self::Timeout => "The action timed out. Take a new screenshot and retry if needed.",
            Self::Cancelled => "The action was cancelled.",
            Self::Internal => "Computer use hit an internal error. Try again.",
        }
    }
}

/// A helper's error reply: the code, and an optional machine-readable
/// `detail` (e.g. `{"error":"blocked","detail":"pointer_over_protected"}`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HelperError {
    pub error: ErrorCode,
    #[allow(dead_code)] // Carried for full-screen control's model text (Task 3).
    pub detail: Option<String>,
}

impl HelperError {
    /// Reads `error` and `detail` independently, so neither can spoil the
    /// other: an unknown or missing code is `internal`, and a `detail` that
    /// is not a string is dropped without touching the code.
    pub(crate) fn from_reply(reply: &serde_json::Map<String, Value>) -> Self {
        let error = reply
            .get("error")
            .and_then(|e| ErrorCode::deserialize(e).ok())
            .unwrap_or(ErrorCode::Internal);
        let detail = reply
            .get("detail")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Self { error, detail }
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
    fn paused_and_in_use_round_trip_after_not_running() {
        for (code, text) in [(ErrorCode::Paused, "paused"), (ErrorCode::InUse, "in_use")] {
            let json = format!("\"{text}\"");
            assert_eq!(serde_json::to_string(&code).unwrap(), json);
            assert_eq!(serde_json::from_str::<ErrorCode>(&json).unwrap(), code);
        }
        // Same order as Swift `ServeError` and Node `ERROR_TEXT`.
        assert_eq!(ErrorCode::NotRunning as u8 + 1, ErrorCode::Paused as u8);
        assert_eq!(ErrorCode::Paused as u8 + 1, ErrorCode::InUse as u8);
        assert_eq!(ErrorCode::InUse as u8 + 1, ErrorCode::Timeout as u8);
        assert!(ErrorCode::InUse.message().contains("Another chat"));
    }

    #[test]
    fn helper_errors_carry_an_optional_detail() {
        let parse = |line: &str| {
            let Value::Object(reply) = serde_json::from_str::<Value>(line).unwrap() else {
                unreachable!()
            };
            HelperError::from_reply(&reply)
        };
        let e = parse(r#"{"id":4,"error":"blocked","detail":"pointer_over_protected"}"#);
        assert_eq!(e.error, ErrorCode::Blocked);
        assert_eq!(e.detail.as_deref(), Some("pointer_over_protected"));
        let e = parse(r#"{"id":4,"error":"in_use"}"#);
        assert_eq!((e.error, e.detail), (ErrorCode::InUse, None));
        // A detail of another shape never loses a known code.
        let e = parse(r#"{"id":4,"error":"paused","detail":{"why":1}}"#);
        assert_eq!((e.error, e.detail), (ErrorCode::Paused, None));
        // An unknown code is internal; its detail still rides along.
        let e = parse(r#"{"id":4,"error":"brand_new","detail":"x"}"#);
        assert_eq!(e.error, ErrorCode::Internal);
        assert_eq!(e.detail.as_deref(), Some("x"));
        assert_eq!(parse(r#"{"id":4}"#).error, ErrorCode::Internal);
    }

    #[test]
    fn error_messages_are_set() {
        assert!(ErrorCode::NotGranted.message().contains("request_access"));
    }
}
