//! Autonomous computer use, the app side: the session grant table, the wire
//! types shared with the pi extension, and the host that serves the relay
//! socket and drives the native helper.

pub(crate) mod grants;
pub(crate) mod host;
pub(crate) mod peer;
pub(crate) mod preview;
mod relay;
mod tools;
pub(crate) mod wire;

pub(crate) use grants::{Action, AppIdentity, Grants, Level};
pub(crate) use wire::{ErrorCode, RelayCancel, RelayIn, RelayReply, RelayRequest};
