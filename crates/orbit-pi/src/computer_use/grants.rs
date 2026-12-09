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
    Interact,
    Focus,
}

impl Level {
    pub(crate) fn permits(self, a: Action) -> bool {
        match (self, a) {
            (_, Action::Observe) => true,
            (Level::View, Action::Click) => false,
            (Level::Click | Level::Full, Action::Click) => true,
            (Level::Full, Action::Interact | Action::Focus) => true,
            (Level::View | Level::Click, Action::Interact | Action::Focus) => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AppIdentity {
    pub name: String,
    pub bundle: String,
    /// `None`: granted while not running; bound by `Grants::bind_pid`.
    pub pid: Option<i32>,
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
            .position(|a| a.bundle == bundle && a.pid.is_some() && a.pid != Some(live_pid))?;
        Some(self.apps.remove(ix))
    }
    /// Binds the pid of a grant made while the app was not running. Only once.
    pub(crate) fn bind_pid(&mut self, bundle: &str, pid: i32) -> bool {
        match self
            .apps
            .iter_mut()
            .find(|a| a.bundle == bundle && a.pid.is_none())
        {
            Some(a) => {
                a.pid = Some(pid);
                true
            }
            None => false,
        }
    }
    /// The grant for `bundle` (compared exactly), whatever its level.
    pub(crate) fn get(&self, bundle: &str) -> Option<&AppIdentity> {
        self.apps.iter().find(|a| a.bundle == bundle)
    }
    pub(crate) fn check(
        &self,
        bundle: &str,
        live_pid: Option<i32>,
        a: Action,
    ) -> Result<&AppIdentity, ErrorCode> {
        let app = self
            .apps
            .iter()
            .find(|g| g.bundle == bundle)
            .ok_or(ErrorCode::NotGranted)?;
        if app.pid.is_none() {
            return Err(ErrorCode::NotRunning);
        }
        if app.pid != live_pid {
            return Err(ErrorCode::NotGranted);
        }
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
            pid: Some(pid),
            level,
        }
    }

    #[test]
    fn view_level_cannot_click() {
        let mut g = Grants::default();
        g.grant(app("com.apple.Safari", 10, Level::View));
        assert_eq!(
            g.check("com.apple.Safari", Some(10), Action::Click)
                .unwrap_err(),
            ErrorCode::NotGranted
        );
        assert!(g
            .check("com.apple.Safari", Some(10), Action::Observe)
            .is_ok());
        assert_eq!(
            g.check("com.other", Some(10), Action::Observe).unwrap_err(),
            ErrorCode::NotGranted
        );
    }

    #[test]
    fn levels_permit_actions() {
        use Action::*;
        let all = [Observe, Click, Interact, Focus];
        let table = [
            (Level::View, [true, false, false, false]),
            (Level::Click, [true, true, false, false]),
            (Level::Full, [true, true, true, true]),
        ];
        for (level, want) in table {
            for (a, w) in all.into_iter().zip(want) {
                assert_eq!(level.permits(a), w, "{level:?} {a:?}");
            }
        }
    }

    #[test]
    fn not_running_grant_binds_once_and_dies_with_its_pid() {
        let mut g = Grants::default();
        g.grant(AppIdentity {
            name: "App".into(),
            bundle: "b".into(),
            pid: None,
            level: Level::Full,
        });
        assert_eq!(
            g.check("b", None, Action::Observe).unwrap_err(),
            ErrorCode::NotRunning
        );
        assert!(g.bind_pid("b", 10));
        assert!(!g.bind_pid("b", 12));
        assert!(g.check("b", Some(10), Action::Click).is_ok());
        assert_eq!(
            g.check("b", Some(11), Action::Observe).unwrap_err(),
            ErrorCode::NotGranted
        );
        assert!(g.prune_pid("b", 11).is_some());
        assert!(g.list().is_empty());
    }

    #[test]
    fn grant_is_void_when_pid_changes() {
        let mut g = Grants::default();
        g.grant(app("com.apple.TextEdit", 10, Level::Click));
        assert_eq!(
            g.check("com.apple.TextEdit", Some(11), Action::Observe)
                .unwrap_err(),
            ErrorCode::NotGranted
        );
        assert!(g.prune_pid("com.apple.TextEdit", 10).is_none());
        let dropped = g.prune_pid("com.apple.TextEdit", 11).unwrap();
        assert_eq!(dropped.pid, Some(10));
        assert!(g.list().is_empty());
    }

    #[test]
    fn regrant_replaces_and_bundles_are_case_sensitive() {
        let mut g = Grants::default();
        g.grant(app("com.apple.TextEdit", 10, Level::View));
        g.grant(app("com.apple.TextEdit", 12, Level::Click));
        assert_eq!(g.list().len(), 1);
        assert!(g
            .check("com.apple.TextEdit", Some(12), Action::Click)
            .is_ok());
        assert!(g
            .check("com.apple.textedit", Some(12), Action::Click)
            .is_err());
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
