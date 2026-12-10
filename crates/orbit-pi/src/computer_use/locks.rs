//! App-wide exclusivity for computer use: an app (bundle id) is granted to
//! one chat at a time, and full-screen control is held by one chat at a time,
//! across every session's host in the Orbit process. A refusal carries the
//! holder's label (its chat title) so the model can name the other chat.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// One host's identity in the lock table, allocated per host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SessionId(u64);

impl SessionId {
    /// A fresh id, never handed out before in this process.
    pub(crate) fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Debug, Default)]
pub(crate) struct LockTable {
    /// Bundle id → the session holding it.
    apps: HashMap<String, SessionId>,
    /// The session in full-screen control, if any.
    screen: Option<SessionId>,
    /// Each session's label (its chat title), for refusals.
    labels: HashMap<SessionId, String>,
}

impl LockTable {
    fn label(&self, owner: SessionId) -> String {
        self.labels.get(&owner).cloned().unwrap_or_default()
    }
}

/// The lock map every session's host shares.
///
/// **Lock order (R1):** `Locks` is a leaf lock and is never taken while a
/// host's `State` lock is held, nor is `State` taken while `Locks` is held.
/// A grant claims its apps before the `State` section that records it (and
/// releases the claims again when that section fails to record them); a
/// revocation releases them after the `State` section that dropped the grant.
/// The cost is a brief window where a claim outlives its grant (or precedes
/// it), never a deadlock.
#[derive(Clone, Default)]
pub(crate) struct Locks(Arc<Mutex<LockTable>>);

impl Locks {
    fn table(&self) -> MutexGuard<'_, LockTable> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Claims `bundle` for `owner`; a claim it already holds succeeds. Err:
    /// the holder's label.
    pub(crate) fn claim_app(&self, owner: SessionId, bundle: &str) -> Result<(), String> {
        let mut table = self.table();
        match table.apps.get(bundle) {
            Some(&holder) if holder != owner => Err(table.label(holder)),
            Some(_) => Ok(()),
            None => {
                table.apps.insert(bundle.to_owned(), owner);
                Ok(())
            }
        }
    }

    /// Who holds `bundle`, if someone other than `owner` does: their label.
    pub(crate) fn app_holder(&self, owner: SessionId, bundle: &str) -> Option<String> {
        let table = self.table();
        match table.apps.get(bundle) {
            Some(&holder) if holder != owner => Some(table.label(holder)),
            _ => None,
        }
    }

    /// Releases those of `bundles` that `owner` holds.
    pub(crate) fn release_apps(&self, owner: SessionId, bundles: &[String]) {
        let mut table = self.table();
        for bundle in bundles {
            if table.apps.get(bundle) == Some(&owner) {
                table.apps.remove(bundle);
            }
        }
    }

    /// Claims full-screen control for `owner`; a claim it already holds
    /// succeeds. Err: the holder's label.
    #[allow(dead_code)] // Full-screen control (Task 3) claims it.
    pub(crate) fn claim_screen(&self, owner: SessionId) -> Result<(), String> {
        let mut table = self.table();
        match table.screen {
            Some(holder) if holder != owner => Err(table.label(holder)),
            _ => {
                table.screen = Some(owner);
                Ok(())
            }
        }
    }

    /// Releases full-screen control if `owner` holds it.
    #[allow(dead_code)] // Full-screen control (Task 3) releases it.
    pub(crate) fn release_screen(&self, owner: SessionId) {
        let mut table = self.table();
        if table.screen == Some(owner) {
            table.screen = None;
        }
    }

    /// Releases everything `owner` holds and forgets its label.
    pub(crate) fn release_all(&self, owner: SessionId) {
        let mut table = self.table();
        table.apps.retain(|_, holder| *holder != owner);
        if table.screen == Some(owner) {
            table.screen = None;
        }
        table.labels.remove(&owner);
    }

    /// Sets the label a refusal shows for `owner`'s claims.
    pub(crate) fn set_label(&self, owner: SessionId, label: String) {
        let mut table = self.table();
        if table.labels.get(&owner) != Some(&label) {
            table.labels.insert(owner, label);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_lock_is_exclusive() {
        let locks = Locks::default();
        let (a, b) = (SessionId::next(), SessionId::next());
        locks.set_label(a, "Fix the README".into());
        assert_eq!(locks.claim_screen(a), Ok(()));
        assert_eq!(locks.claim_screen(a), Ok(()), "a holder may claim again");
        assert_eq!(locks.claim_screen(b), Err("Fix the README".into()));
        locks.release_screen(b);
        assert!(locks.claim_screen(b).is_err(), "only the holder releases");
        locks.release_screen(a);
        assert_eq!(locks.claim_screen(b), Ok(()));
        assert!(locks.claim_screen(a).is_err());
    }

    #[test]
    fn app_locks_are_per_bundle_and_release_all_frees_everything() {
        let locks = Locks::default();
        let (a, b) = (SessionId::next(), SessionId::next());
        locks.set_label(a, "A".into());
        assert_eq!(locks.claim_app(a, "com.apple.TextEdit"), Ok(()));
        assert_eq!(locks.claim_app(a, "com.apple.Notes"), Ok(()));
        assert_eq!(locks.claim_app(a, "com.apple.TextEdit"), Ok(()));
        assert_eq!(locks.claim_app(b, "com.apple.TextEdit"), Err("A".into()));
        assert_eq!(locks.app_holder(b, "com.apple.TextEdit"), Some("A".into()));
        assert_eq!(locks.app_holder(a, "com.apple.TextEdit"), None);
        assert_eq!(locks.claim_app(b, "com.apple.calculator"), Ok(()));
        locks.release_apps(b, &["com.apple.TextEdit".into()]);
        assert!(locks.claim_app(b, "com.apple.TextEdit").is_err());
        locks.release_apps(a, &["com.apple.TextEdit".into()]);
        assert_eq!(locks.claim_app(b, "com.apple.TextEdit"), Ok(()));
        locks.claim_screen(a).unwrap();
        locks.release_all(a);
        assert_eq!(locks.claim_app(b, "com.apple.Notes"), Ok(()));
        assert_eq!(locks.claim_screen(b), Ok(()));
    }

    #[test]
    fn a_label_change_shows_in_later_refusals() {
        let locks = Locks::default();
        let (a, b) = (SessionId::next(), SessionId::next());
        locks.set_label(a, "Old".into());
        locks.claim_app(a, "x").unwrap();
        locks.set_label(a, "New".into());
        assert_eq!(locks.claim_app(b, "x"), Err("New".into()));
    }
}
