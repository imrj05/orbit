//! Autonomous computer use, the app side: the session grant table and the
//! wire types shared with the pi extension. Pure data and logic, no I/O.

pub(crate) mod grants;
pub(crate) mod wire;

#[allow(unused_imports)] // used by the host (next task)
pub(crate) use grants::{Action, AppIdentity, Grants, Level};
#[allow(unused_imports)] // used by the host (next task)
pub(crate) use wire::{ErrorCode, RelayCancel, RelayIn, RelayReply, RelayRequest};
