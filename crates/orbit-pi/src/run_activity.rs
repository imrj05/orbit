//! Keep macOS from napping Orbit while an agent run is live.
//!
//! An app behind other windows is eligible for App Nap: its timers are
//! coalesced (the ~16/90 ms heartbeat can stretch to seconds) and its CPU and
//! I/O priority drop — and the pi processes it spawned share that treatment.
//! A run going in the background then streams, notifies and asks for approval
//! late, and the agent's own tools run slower.
//!
//! [`RunActivity`] holds one `NSProcessInfo` activity (user-initiated, idle
//! system sleep still allowed) for exactly as long as some session — the one
//! on screen or a parked one — has a run in flight, and ends it the moment the
//! last one settles, so an idle Orbit naps as usual. Other platforms have no
//! App Nap; there it is a no-op.

/// The activity token, held while a run is live. See the module docs.
#[derive(Default)]
pub(crate) struct RunActivity {
    #[cfg(target_os = "macos")]
    token: Option<
        objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2::runtime::NSObjectProtocol>>,
    >,
    #[cfg(not(target_os = "macos"))]
    live: bool,
}

impl RunActivity {
    /// Begin the activity when `live` turns true, end it when it turns false.
    /// Cheap to call on every heartbeat: it only reaches AppKit on a change.
    pub(crate) fn set_live(&mut self, live: bool) {
        if live == self.is_live() {
            return;
        }
        if live {
            self.begin();
        } else {
            self.end();
        }
    }

    pub(crate) fn is_live(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.token.is_some()
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.live
        }
    }

    #[cfg(target_os = "macos")]
    fn begin(&mut self) {
        use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
        let reason = NSString::from_str("An agent run is in progress");
        let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            &reason,
        );
        self.token = Some(token);
    }

    #[cfg(target_os = "macos")]
    fn end(&mut self) {
        if let Some(token) = self.token.take() {
            // SAFETY: `token` is the object `beginActivityWithOptions:reason:`
            // returned on this same process info, and it is ended exactly once
            // (taken out of the option here).
            unsafe { objc2_foundation::NSProcessInfo::processInfo().endActivity(&token) };
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn begin(&mut self) {
        self.live = true;
    }

    #[cfg(not(target_os = "macos"))]
    fn end(&mut self) {
        self.live = false;
    }
}

impl Drop for RunActivity {
    fn drop(&mut self) {
        self.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_activity_follows_the_run_and_ends_once_it_settles() {
        let mut activity = RunActivity::default();
        assert!(!activity.is_live());
        activity.set_live(true);
        assert!(activity.is_live());
        // A second beat with the run still going holds the same token.
        activity.set_live(true);
        assert!(activity.is_live());
        activity.set_live(false);
        assert!(!activity.is_live());
        // Ending an activity that is not held is a no-op.
        activity.set_live(false);
        assert!(!activity.is_live());
    }
}
