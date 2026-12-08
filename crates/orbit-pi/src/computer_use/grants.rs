//! The per-chat grant table: which apps the model may drive, and how far.

use serde::{Deserialize, Serialize};

use super::wire::ErrorCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Level {
    View,
    Click,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Observe,
    Click,
}

impl Level {
    pub(crate) fn permits(self, a: Action) -> bool {
        match (self, a) {
            (_, Action::Observe) => true,
            (Level::View, Action::Click) => false,
            (Level::Click | Level::Full, Action::Click) => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AppIdentity {
    pub name: String,
    pub bundle: String,
    pub pid: i32,
    pub level: Level,
}

#[derive(Debug, Default)]
pub(crate) struct Grants {
    apps: Vec<AppIdentity>,
}

impl Grants {
    /// Grants (or re-grants, replacing) an app; bundles compare exactly.
    pub(crate) fn grant(&mut self, app: AppIdentity) {
        self.apps.retain(|a| a.bundle != app.bundle);
        self.apps.push(app);
    }
    pub(crate) fn release(&mut self, bundle: &str) -> bool {
        let before = self.apps.len();
        self.apps.retain(|a| a.bundle != bundle);
        self.apps.len() != before
    }
    pub(crate) fn revoke_all(&mut self) -> Vec<AppIdentity> {
        std::mem::take(&mut self.apps)
    }
    pub(crate) fn list(&self) -> Vec<AppIdentity> {
        self.apps.clone()
    }
    /// Drops and returns a grant whose process is no longer the one granted.
    #[allow(dead_code)] // For the app-quit revocation trigger (later milestone).
    pub(crate) fn prune_pid(&mut self, bundle: &str, live_pid: i32) -> Option<AppIdentity> {
        let ix = self
            .apps
            .iter()
            .position(|a| a.bundle == bundle && a.pid != live_pid)?;
        Some(self.apps.remove(ix))
    }
    pub(crate) fn check(
        &self,
        bundle: &str,
        live_pid: i32,
        a: Action,
    ) -> Result<&AppIdentity, ErrorCode> {
        let app = self
            .apps
            .iter()
            .find(|g| g.bundle == bundle && g.pid == live_pid)
            .ok_or(ErrorCode::NotGranted)?;
        if app.level.permits(a) {
            Ok(app)
        } else {
            Err(ErrorCode::NotGranted)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(bundle: &str, pid: i32, level: Level) -> AppIdentity {
        AppIdentity {
            name: "App".into(),
            bundle: bundle.into(),
            pid,
            level,
        }
    }

    #[test]
    fn view_level_cannot_click() {
        let mut g = Grants::default();
        g.grant(app("com.apple.Safari", 10, Level::View));
        assert_eq!(
            g.check("com.apple.Safari", 10, Action::Click).unwrap_err(),
            ErrorCode::NotGranted
        );
        assert!(g.check("com.apple.Safari", 10, Action::Observe).is_ok());
        assert_eq!(
            g.check("com.other", 10, Action::Observe).unwrap_err(),
            ErrorCode::NotGranted
        );
    }

    #[test]
    fn click_and_full_permit_both() {
        for l in [Level::Click, Level::Full] {
            assert!(l.permits(Action::Observe) && l.permits(Action::Click));
        }
    }

    #[test]
    fn grant_is_void_when_pid_changes() {
        let mut g = Grants::default();
        g.grant(app("com.apple.TextEdit", 10, Level::Click));
        assert_eq!(
            g.check("com.apple.TextEdit", 11, Action::Observe)
                .unwrap_err(),
            ErrorCode::NotGranted
        );
        assert!(g.prune_pid("com.apple.TextEdit", 10).is_none());
        let dropped = g.prune_pid("com.apple.TextEdit", 11).unwrap();
        assert_eq!(dropped.pid, 10);
        assert!(g.list().is_empty());
    }

    #[test]
    fn regrant_replaces_and_bundles_are_case_sensitive() {
        let mut g = Grants::default();
        g.grant(app("com.apple.TextEdit", 10, Level::View));
        g.grant(app("com.apple.TextEdit", 12, Level::Click));
        assert_eq!(g.list().len(), 1);
        assert!(g.check("com.apple.TextEdit", 12, Action::Click).is_ok());
        assert!(g.check("com.apple.textedit", 12, Action::Click).is_err());
    }

    #[test]
    fn release_and_revoke_all() {
        let mut g = Grants::default();
        g.grant(app("a", 1, Level::Click));
        g.grant(app("b", 2, Level::View));
        assert!(g.release("a"));
        assert!(!g.release("a"));
        let revoked = g.revoke_all();
        assert_eq!(revoked.len(), 1);
        assert!(g.list().is_empty());
    }
}
