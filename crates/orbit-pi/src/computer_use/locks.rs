//! App-wide exclusivity for computer use: an app (bundle id) is granted to
//! one chat at a time, and full-screen control is held by one chat at a time,
//! across every session's host in the Orbit process. A refusal carries the
//! holder's label (its chat title) so the model can name the other chat.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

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

/// One claim: who holds it, and the generation `claim_*` handed out for it.
/// A release names the generation it read beside the grant, so a late release
/// of an older claim never drops a newer one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Claim {
    owner: SessionId,
    gen: u64,
}

#[derive(Debug, Default)]
pub(crate) struct LockTable {
    /// Bundle id → its claim.
    apps: HashMap<String, Claim>,
    /// The claim on full-screen control, if any.
    screen: Option<Claim>,
    /// Each session's label (its chat title), for refusals.
    labels: HashMap<SessionId, String>,
    /// The last generation handed out.
    gen: u64,
    /// Full-control actions in flight, by token: their owner and the last
    /// generation handed out when their `held` list was read.
    screen_actions: HashMap<u64, (SessionId, u64)>,
    next_action: u64,
}

impl LockTable {
    fn label(&self, owner: SessionId) -> String {
        self.labels.get(&owner).cloned().unwrap_or_default()
    }

    fn next(&mut self, owner: SessionId) -> Claim {
        self.gen += 1;
        Claim {
            owner,
            gen: self.gen,
        }
    }
}

/// The lock map every session's host shares.
///
/// **Lock order (R1):** `Locks` is a leaf lock and is never taken while a
/// host's `State` lock is held, nor is `State` taken while `Locks` is held.
/// A grant claims its apps before the `State` section that records it (and
/// records the claim's generation beside the grant there, or hands the claim
/// back after that section when the grant was not recorded); a revocation
/// reads the generation in the `State` section that drops the grant and
/// releases `(bundle, generation)` after it. Every claim gets a fresh
/// generation and a release removes a claim only when owner and generation
/// both match, so a late release never drops a newer grant's claim.
#[derive(Clone, Default)]
pub(crate) struct Locks(Arc<Inner>);

#[derive(Default)]
struct Inner {
    table: Mutex<LockTable>,
    /// Signalled whenever a full-control action ends.
    quiet: Condvar,
}

/// A full-control action in flight, from the moment its `held` list was
/// read until it is dropped (after the helper answered). An app claimed by
/// another chat after that read is not on the list, so that chat's first
/// acting app call waits for this to end ([`Locks::wait_for_screen_actions`]):
/// the claim then takes effect as if it came after the action.
pub(crate) struct ScreenAction {
    locks: Locks,
    token: u64,
    /// The bundle ids other sessions held when the action started, sorted.
    pub held: Vec<String>,
}

impl Drop for ScreenAction {
    fn drop(&mut self) {
        self.locks.table().screen_actions.remove(&self.token);
        self.locks.0.quiet.notify_all();
    }
}

impl Locks {
    fn table(&self) -> MutexGuard<'_, LockTable> {
        self.0.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts a full-control action for `owner`: reads the apps other
    /// sessions hold and records the action in the same step.
    pub(crate) fn begin_screen_action(&self, owner: SessionId) -> ScreenAction {
        let mut table = self.table();
        let held = held_by_others(&table, owner);
        table.next_action += 1;
        let token = table.next_action;
        let start = table.gen;
        table.screen_actions.insert(token, (owner, start));
        drop(table);
        ScreenAction {
            locks: self.clone(),
            token,
            held,
        }
    }

    /// Waits while another session's full-control action that read its
    /// `held` list before `owner` claimed `bundle` is still running, up to
    /// `timeout`. Ok at once when `owner` does not hold `bundle` (the grant
    /// check refuses that call anyway). Err: that action's chat label.
    pub(crate) fn wait_for_screen_actions(
        &self,
        owner: SessionId,
        bundle: &str,
        timeout: Duration,
    ) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut table = self.table();
        loop {
            let Some(claim) = table.apps.get(bundle).copied().filter(|c| c.owner == owner) else {
                return Ok(());
            };
            let Some(blocker) = table
                .screen_actions
                .values()
                .find(|(other, start)| *other != owner && *start < claim.gen)
                .map(|(other, _)| *other)
            else {
                return Ok(());
            };
            let now = Instant::now();
            if now >= deadline {
                return Err(table.label(blocker));
            }
            table = self
                .0
                .quiet
                .wait_timeout(table, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Claims `bundle` for `owner` (again, if it already holds it) and
    /// returns the claim's fresh generation. Err: the holder's label.
    pub(crate) fn claim_app(&self, owner: SessionId, bundle: &str) -> Result<u64, String> {
        let mut table = self.table();
        match table.apps.get(bundle) {
            Some(claim) if claim.owner != owner => Err(table.label(claim.owner)),
            _ => {
                let claim = table.next(owner);
                table.apps.insert(bundle.to_owned(), claim);
                Ok(claim.gen)
            }
        }
    }

    /// Who holds `bundle`, if someone other than `owner` does: their label.
    pub(crate) fn app_holder(&self, owner: SessionId, bundle: &str) -> Option<String> {
        let table = self.table();
        match table.apps.get(bundle) {
            Some(claim) if claim.owner != owner => Some(table.label(claim.owner)),
            _ => None,
        }
    }

    /// The bundle ids other sessions hold, sorted: full-screen control
    /// treats them as never (one chat per app).
    #[cfg(test)]
    pub(crate) fn held_by_others(&self, owner: SessionId) -> Vec<String> {
        held_by_others(&self.table(), owner)
    }

    /// Releases each `(bundle, generation)` that is still `owner`'s claim of
    /// exactly that generation.
    pub(crate) fn release_apps(&self, owner: SessionId, claims: &[(String, u64)]) {
        let mut table = self.table();
        for (bundle, gen) in claims {
            if table.apps.get(bundle) == Some(&Claim { owner, gen: *gen }) {
                table.apps.remove(bundle);
            }
        }
    }

    /// Claims full-screen control for `owner` (again, if it already holds
    /// it) and returns the claim's fresh generation. Err: the holder's label.
    pub(crate) fn claim_screen(&self, owner: SessionId) -> Result<u64, String> {
        let mut table = self.table();
        match table.screen {
            Some(claim) if claim.owner != owner => Err(table.label(claim.owner)),
            _ => {
                let claim = table.next(owner);
                table.screen = Some(claim);
                Ok(claim.gen)
            }
        }
    }

    /// Releases full-screen control if it is still `owner`'s claim of
    /// generation `gen`.
    pub(crate) fn release_screen(&self, owner: SessionId, gen: u64) {
        let mut table = self.table();
        if table.screen == Some(Claim { owner, gen }) {
            table.screen = None;
        }
    }

    /// Releases everything `owner` holds, whatever the generation, and
    /// forgets its label (the host is gone).
    pub(crate) fn release_all(&self, owner: SessionId) {
        let mut table = self.table();
        table.apps.retain(|_, claim| claim.owner != owner);
        if table.screen.is_some_and(|claim| claim.owner == owner) {
            table.screen = None;
        }
        table.labels.remove(&owner);
    }

    /// Sets the label a refusal shows for `owner`'s claims. Allocates only
    /// when it changed, so it is cheap on every heartbeat.
    pub(crate) fn set_label(&self, owner: SessionId, label: &str) {
        let mut table = self.table();
        if table.labels.get(&owner).map(String::as_str) != Some(label) {
            table.labels.insert(owner, label.to_owned());
        }
    }
}

fn held_by_others(table: &LockTable, owner: SessionId) -> Vec<String> {
    let mut held: Vec<String> = table
        .apps
        .iter()
        .filter(|(_, claim)| claim.owner != owner)
        .map(|(bundle, _)| bundle.clone())
        .collect();
    held.sort();
    held
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_lock_is_exclusive() {
        let locks = Locks::default();
        let (a, b) = (SessionId::next(), SessionId::next());
        locks.set_label(a, "Fix the README");
        let first = locks.claim_screen(a).unwrap();
        let again = locks.claim_screen(a).unwrap();
        assert_ne!(first, again, "a re-claim gets a fresh generation");
        assert_eq!(locks.claim_screen(b), Err("Fix the README".into()));
        locks.release_screen(b, again);
        assert!(locks.claim_screen(b).is_err(), "only the holder releases");
        locks.release_screen(a, first);
        assert!(
            locks.claim_screen(b).is_err(),
            "a stale generation releases nothing"
        );
        locks.release_screen(a, again);
        let held = locks.claim_screen(b).unwrap();
        assert!(locks.claim_screen(a).is_err());
        locks.release_all(b);
        assert!(
            locks.claim_screen(a).is_ok(),
            "release_all ignores generations"
        );
        let _ = held;
    }

    #[test]
    fn app_locks_are_per_bundle_and_release_all_frees_everything() {
        let locks = Locks::default();
        let (a, b) = (SessionId::next(), SessionId::next());
        locks.set_label(a, "A");
        let text = locks.claim_app(a, "com.apple.TextEdit").unwrap();
        locks.claim_app(a, "com.apple.Notes").unwrap();
        assert_eq!(locks.claim_app(b, "com.apple.TextEdit"), Err("A".into()));
        assert_eq!(locks.app_holder(b, "com.apple.TextEdit"), Some("A".into()));
        assert_eq!(locks.app_holder(a, "com.apple.TextEdit"), None);
        let calc = locks.claim_app(b, "com.apple.calculator").unwrap();
        locks.release_apps(b, &[("com.apple.TextEdit".into(), calc)]);
        assert!(locks.claim_app(b, "com.apple.TextEdit").is_err(), "not b's");
        locks.release_apps(a, &[("com.apple.TextEdit".into(), text)]);
        assert!(locks.claim_app(b, "com.apple.TextEdit").is_ok());
        locks.claim_screen(a).unwrap();
        locks.release_all(a);
        assert!(locks.claim_app(b, "com.apple.Notes").is_ok());
        assert!(locks.claim_screen(b).is_ok());
    }

    #[test]
    fn a_late_release_of_an_older_claim_keeps_the_newer_one() {
        let locks = Locks::default();
        let (a, b) = (SessionId::next(), SessionId::next());
        let old = locks.claim_app(a, "x").unwrap();
        let new = locks.claim_app(a, "x").unwrap();
        assert!(new > old);
        locks.release_apps(a, &[("x".into(), old)]);
        assert!(locks.claim_app(b, "x").is_err(), "the newer claim survives");
        locks.release_apps(a, &[("x".into(), new)]);
        assert!(locks.claim_app(b, "x").is_ok());
    }

    #[test]
    fn held_by_others_lists_only_other_sessions_apps() {
        let locks = Locks::default();
        let (a, b) = (SessionId::next(), SessionId::next());
        locks.claim_app(a, "com.apple.TextEdit").unwrap();
        locks.claim_app(b, "com.apple.Notes").unwrap();
        locks.claim_app(b, "com.apple.calculator").unwrap();
        assert_eq!(
            locks.held_by_others(a),
            vec!["com.apple.Notes", "com.apple.calculator"]
        );
        assert_eq!(locks.held_by_others(b), vec!["com.apple.TextEdit"]);
        locks.release_all(b);
        assert!(locks.held_by_others(a).is_empty());
    }

    #[test]
    fn a_label_change_shows_in_later_refusals() {
        let locks = Locks::default();
        let (a, b) = (SessionId::next(), SessionId::next());
        locks.set_label(a, "Old");
        locks.claim_app(a, "x").unwrap();
        locks.set_label(a, "New");
        assert_eq!(locks.claim_app(b, "x"), Err("New".into()));
    }

    #[test]
    fn a_claim_after_a_screen_action_read_its_list_waits_for_that_action() {
        let locks = Locks::default();
        let (a, b) = (SessionId::next(), SessionId::next());
        locks.set_label(a, "Screen chat");
        let short = Duration::from_millis(30);
        // Claimed before the action: on its list, so nothing to wait for.
        locks.claim_app(b, "com.apple.Notes").unwrap();
        let action = locks.begin_screen_action(a);
        assert_eq!(action.held, vec!["com.apple.Notes"]);
        assert_eq!(
            locks.wait_for_screen_actions(b, "com.apple.Notes", short),
            Ok(())
        );
        // Claimed after: the action's list is stale, so b waits for it.
        locks.claim_app(b, "com.apple.TextEdit").unwrap();
        assert_eq!(
            locks.wait_for_screen_actions(b, "com.apple.TextEdit", short),
            Err("Screen chat".into())
        );
        // The owner's own actions never hold it up, nor does an app it does not hold.
        assert_eq!(
            locks.wait_for_screen_actions(a, "com.apple.TextEdit", short),
            Ok(())
        );
        let waiter = {
            let locks = locks.clone();
            std::thread::spawn(move || {
                locks.wait_for_screen_actions(b, "com.apple.TextEdit", Duration::from_secs(10))
            })
        };
        std::thread::sleep(short);
        drop(action);
        assert_eq!(
            waiter.join().unwrap(),
            Ok(()),
            "the action ending wakes the claim"
        );
        // A later action reads the claim, so it waits for nothing.
        let later = locks.begin_screen_action(a);
        assert!(later.held.contains(&"com.apple.TextEdit".to_owned()));
        assert_eq!(
            locks.wait_for_screen_actions(b, "com.apple.TextEdit", short),
            Ok(())
        );
    }
}
