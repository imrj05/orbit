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

/// Model text for a helper `detail`, which replaces the code's own text.
/// Fixed English (model-facing, not localized). `None`: an unknown detail,
/// for which the code's text stands.
pub(crate) fn detail_message(detail: &str) -> Option<&'static str> {
    match detail {
        "pointer_over_protected" => Some(POINTER_OVER_PROTECTED),
        "clipboard_needs_allow" => Some(CLIPBOARD_NEEDS_ALLOW),
        "orbit_in_front" => Some(ORBIT_IN_FRONT),
        "held_by_other_chat" => Some(HELD_BY_OTHER_CHAT),
        "focus_in_other_window" => Some(FOCUS_IN_OTHER_WINDOW),
        _ => None,
    }
}

/// `blocked` with detail `pointer_over_protected`.
pub(crate) const POINTER_OVER_PROTECTED: &str = "Typing was refused because the pointer is over an app Orbit does not let the agent control. Move the pointer over the app you are typing into (mouse_move), then try again.";
/// `blocked` with detail `clipboard_needs_allow`.
pub(crate) const CLIPBOARD_NEEDS_ALLOW: &str = "macOS asks before another app reads the clipboard. The person must allow Orbit Computer Use under System Settings → Privacy & Security → Paste from Other Apps, then you can try again.";
/// `blocked` with detail `orbit_in_front`: keys or text would land in Orbit.
pub(crate) const ORBIT_IN_FRONT: &str = "Orbit is the frontmost app, so keys and text would go to Orbit. Click into the target app's window first (left_click), or ask the person to switch to that app.";
/// `blocked` with detail `held_by_other_chat`: one chat per app.
pub(crate) const HELD_BY_OTHER_CHAT: &str = "An app in the way (in front, under the pointer or holding keyboard focus) is being controlled by another chat. Ask the person to stop it there first, or work in another app.";
/// `unsupported_by_app` with detail `focus_in_other_window`: the app's
/// keyboard focus is in another of its windows, where text and keys would land.
pub(crate) const FOCUS_IN_OTHER_WINDOW: &str = "Keyboard focus is in another of this app's windows, so text and keys would go there. Click into the window you mean (app_click on a field in it), then try again.";
/// A capability needed while Settings has computer use off altogether.
pub(crate) const COMPUTER_USE_OFF: &str =
    "Computer use is off. The person can enable it in Settings → Permissions.";
/// An app action (click, typing, keys, scroll, drag, menu, focus, open)
/// whose grant ended while the helper worked.
pub(crate) const APP_ENDED_MIDWAY: &str = "App access ended while this action was in progress; it may or may not have happened. If the task still needs the app, call request_access again, then take an app_screenshot to check before retrying.";
/// `request_access` while Settings has app control off.
pub(crate) const APP_CONTROL_OFF: &str =
    "App control is off. The person can enable it in Settings → Permissions.";
/// `request_access` while app control is off and the person, asked on a card
/// in this chat, kept it off.
pub(crate) const APP_CONTROL_DECLINED: &str = "App control is off, and the person chose to keep it off in this chat. Do not ask again. They can enable it in Settings → Permissions.";
/// A clipboard write whose grant ended while the helper worked.
pub(crate) const CLIPBOARD_WRITE_ENDED_MIDWAY: &str = "Clipboard access ended while this write was in progress; it may or may not have happened. Read the clipboard to check.";
/// A full-control tool called while this chat does not hold full control.
pub(crate) const FULL_CONTROL_INACTIVE: &str =
    "Full-screen control is not active for this chat. Call request_full_control first.";
/// A second `request_full_control` while one waits for its card.
pub(crate) const FULL_CONTROL_ALREADY_ASKING: &str =
    "A full-control request is already waiting for the person's answer.";
/// A full-control action whose control ended while the helper worked.
pub(crate) const CONTROL_ENDED_MIDWAY: &str = "Control ended while this action was in progress; it may or may not have happened. Take a screenshot to check.";
/// A clipboard tool while Settings has the clipboard off.
pub(crate) const CLIPBOARD_OFF: &str =
    "Clipboard access is off. The person can enable it in Settings → Permissions.";
/// `write_clipboard` over 100 000 UTF-16 units.
pub(crate) const CLIPBOARD_TOO_LONG: &str =
    "The text is too long for the clipboard (limit 100 000 characters).";
/// A clipboard command whose grant ended before it reached the helper (or a
/// read voided while the helper worked).
pub(crate) const CLIPBOARD_ENDED: &str =
    "Clipboard access for this chat ended. Call the clipboard tool again to ask the person.";
/// A clipboard tool whose card was answered no (or left unanswered).
pub(crate) const CLIPBOARD_DENIED: &str =
    "The person did not allow clipboard access for this chat.";

/// `in_use` for full-screen control: another chat, by its title, holds it.
pub(crate) fn screen_in_use(chat: &str) -> String {
    if chat.trim().is_empty() {
        return ErrorCode::InUse.message().to_owned();
    }
    format!(
        "Another chat is controlling the screen: “{chat}”. Ask the person to stop it there first."
    )
}

/// A helper's error reply: the code, and an optional machine-readable
/// `detail` (e.g. `{"error":"blocked","detail":"pointer_over_protected"}`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HelperError {
    pub error: ErrorCode,
    pub detail: Option<String>,
}

impl From<ErrorCode> for HelperError {
    fn from(error: ErrorCode) -> Self {
        Self {
            error,
            detail: None,
        }
    }
}

/// A tool's refusal: its code and, when set, the model text that replaces
/// the code's own (a helper detail, the other chat's title).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Failure {
    pub code: ErrorCode,
    pub message: Option<String>,
}

impl Failure {
    pub(crate) fn with(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: Some(message.into()),
        }
    }
}

impl From<ErrorCode> for Failure {
    fn from(code: ErrorCode) -> Self {
        Self {
            code,
            message: None,
        }
    }
}

impl From<HelperError> for Failure {
    fn from(e: HelperError) -> Self {
        Self {
            code: e.error,
            message: e
                .detail
                .as_deref()
                .and_then(detail_message)
                .map(str::to_owned),
        }
    }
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
    /// Model text that replaces the code's own (`Failure::message`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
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
            message: None,
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"id":"a","error":"window_gone"}"#
        );
        let n = RelayReply {
            id: "a".into(),
            result: None,
            error: Some(ErrorCode::NotRunning),
            message: None,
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
    fn helper_details_become_model_text() {
        let failure = |detail: Option<&str>| {
            Failure::from(HelperError {
                error: ErrorCode::Blocked,
                detail: detail.map(str::to_owned),
            })
        };
        let f = failure(Some("clipboard_needs_allow"));
        assert_eq!(f.code, ErrorCode::Blocked);
        assert_eq!(f.message.as_deref(), Some(CLIPBOARD_NEEDS_ALLOW));
        assert!(CLIPBOARD_NEEDS_ALLOW.contains("Paste from Other Apps"));
        let f = failure(Some("pointer_over_protected"));
        assert_eq!(f.message.as_deref(), Some(POINTER_OVER_PROTECTED));
        assert_eq!(
            failure(Some("focus_in_other_window")).message.as_deref(),
            Some(FOCUS_IN_OTHER_WINDOW)
        );
        assert_eq!(failure(Some("brand_new")).message, None);
        assert_eq!(failure(None).message, None);
        assert!(screen_in_use("Fix the README").contains("“Fix the README”"));
        assert_eq!(screen_in_use(" "), ErrorCode::InUse.message());
        let reply = RelayReply {
            id: "a".into(),
            result: None,
            error: Some(ErrorCode::Paused),
            message: Some("m".into()),
        };
        assert_eq!(
            serde_json::to_string(&reply).unwrap(),
            r#"{"id":"a","error":"paused","message":"m"}"#
        );
    }

    #[test]
    fn error_messages_are_set() {
        assert!(ErrorCode::NotGranted.message().contains("request_access"));
    }
}
