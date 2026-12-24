//! The checked-out branch's pull request, as session details shows it.
//!
//! The Git page owns the lookup and session details reads the same value, so
//! the two cannot disagree. Session details can be open while the page is
//! closed, so it asks for its own refresh here, on its own throttle.

use super::*;

/// What is known about the branch's pull request.
#[derive(Debug, PartialEq)]
pub(crate) enum BranchPullView<'a> {
    /// Nothing to say: another machine, no branch, or not a GitHub repository.
    Hidden,
    Loading,
    /// The `gh` CLI is not installed.
    Missing,
    SignedOut,
    /// `gh` could not answer; its own words.
    Failed(&'a str),
    /// The branch has no pull request. `can_create` when it is pushed and is
    /// not the base branch.
    None { can_create: bool },
    Found(&'a gh::GhPull),
}

/// One status of a pull request: its word, colour and glyph.
pub(crate) type PullStatus = (String, Hsla, &'static str);

/// How long to wait before reading `branch` again: zero when a read is due.
fn read_wait(last: Option<&(Instant, String)>, branch: &str, now: Instant) -> Duration {
    match last {
        Some((at, read)) if read == branch => {
            GITHUB_META_TTL.saturating_sub(now.saturating_duration_since(*at))
        }
        _ => Duration::ZERO,
    }
}

impl GitPanel {
    /// What session details shows for `branch`, the app's own reading of the
    /// checkout. The page may still hold the previous branch's answer.
    pub(crate) fn branch_pull_view(&self, branch: Option<&str>) -> BranchPullView<'_> {
        let Some(branch) = branch.filter(|_| self.remote.is_none()) else {
            return BranchPullView::Hidden;
        };
        let github = self
            .remote_web
            .as_ref()
            .is_some_and(|web| web.forge == git::Forge::Github)
            // An Enterprise host is not a forge we recognise, but `gh` answered.
            || self.branch_pull.is_some();
        if !github {
            return BranchPullView::Hidden;
        }
        if self.branch.as_deref() != Some(branch) || !self.gh_probed {
            return BranchPullView::Loading;
        }
        if !self.gh_installed {
            return BranchPullView::Missing;
        }
        if !self.gh_authenticated {
            return BranchPullView::SignedOut;
        }
        match (&self.branch_pull, &self.branch_pull_error) {
            (Some(Some(pull)), _) => BranchPullView::Found(pull),
            (Some(None), _) => BranchPullView::None {
                can_create: self.ahead_behind.is_some() && branch != self.default_base(),
            },
            (None, Some(error)) => BranchPullView::Failed(error),
            (None, None) => BranchPullView::Loading,
        }
    }

    /// How long until `branch`'s pull request may be read again, counting the
    /// Git page's own reads.
    pub(crate) fn branch_pull_wait(&self, branch: &str) -> Duration {
        let page = self
            .github_meta_at
            .as_ref()
            .and_then(|(at, read)| Some((*at, read.clone()?)));
        let now = Instant::now();
        read_wait(self.branch_pull_read.as_ref(), branch, now).max(read_wait(
            page.as_ref(),
            branch,
            now,
        ))
    }

    /// Note the checked-out branch. Another branch's pull request, or a reply
    /// about it still on its way, must not stand in for this one's.
    pub(super) fn set_checked_out(&mut self, branch: Option<String>) {
        if self.branch != branch {
            self.branch_pull = None;
            self.branch_pull_error = None;
            self.github_meta_generation = self.github_meta_generation.wrapping_add(1);
            self.branch_pull_read.take_if(|(_, read)| Some(&*read) != branch.as_ref());
        }
        self.branch = branch;
    }

    /// Read the pull request for session details, whether or not the page is
    /// open, once [`Self::branch_pull_wait`] is over. `force` is the reader
    /// asking, and does not wait.
    pub(crate) fn refresh_branch_pull(
        &mut self,
        branch: String,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if self.cwd().is_none() || !(force || self.branch_pull_wait(&branch).is_zero()) {
            return;
        }
        if force {
            self.reset_branch_pull();
        }
        self.branch_pull_read = Some((Instant::now(), branch));
        // Tests must not start `gh` on the developer's account.
        if cfg!(test) {
            return;
        }
        // The reader may have installed or signed in to `gh` since.
        if !self.gh_authenticated {
            self.gh_probed = false;
        }
        self.refresh_gh(cx);
        self.refresh_branch(cx);
        cx.notify();
    }

    /// Put a finished lookup in place without running `gh`.
    #[cfg(test)]
    pub(crate) fn show_branch_pull_for_test(
        &mut self,
        branch: &str,
        pull: Option<gh::GhPull>,
        cx: &mut Context<Self>,
    ) {
        self.branch = Some(branch.into());
        self.ahead_behind = Some((0, 0));
        self.gh_probed = true;
        self.gh_installed = true;
        self.gh_authenticated = true;
        self.branch_pull = Some(pull);
        cx.notify();
    }

    /// Forget the branch's pull request, and any reply still on its way.
    pub(super) fn reset_branch_pull(&mut self) {
        self.branch_pull = None;
        self.branch_pull_error = None;
        self.branch_pull_read = None;
        self.github_meta_at = None;
        self.github_meta_generation = self.github_meta_generation.wrapping_add(1);
    }
}

/// The glyph, colour and word for a pull request's own state.
pub(crate) fn pull_state(pull: &gh::GhPull, theme: Theme) -> PullStatus {
    let (glyph, color) = pull_state_mark(pull, theme);
    let label = if pull.is_merged() {
        tr!("git_panel.pr_merged")
    } else if !pull.is_open() {
        tr!("git_panel.issue_closed")
    } else if pull.is_draft {
        tr!("git_panel.pr_draft")
    } else {
        tr!("git_panel.issue_open")
    };
    (label, color, glyph)
}

/// The checks as one word, for a row that already says "Checks".
pub(crate) fn pull_checks(pull: &gh::GhPull, theme: Theme) -> Option<PullStatus> {
    let bucket = pull.checks_summary()?;
    let (long, color, glyph) = check_status_parts(bucket, theme);
    let label = match bucket {
        gh::CheckBucket::Passed => tr!("session.pull_checks_passed"),
        gh::CheckBucket::Failed => tr!("session.pull_checks_failed"),
        gh::CheckBucket::Pending => tr!("session.pull_checks_running"),
        gh::CheckBucket::Skipped => tr!("session.pull_checks_skipped"),
        gh::CheckBucket::Unknown => long,
    };
    Some((label, color, glyph))
}

/// Merge readiness as one word, for a row that already says "Merge".
pub(crate) fn pull_merge(pull: &gh::GhPull, theme: Theme) -> Option<PullStatus> {
    let (long, color, glyph) = merge_state_parts(pull, theme)?;
    let state = pull.merge_state_status.as_deref().unwrap_or("");
    let label = if merge_conflicts(pull) {
        tr!("session.pull_merge_conflicts")
    } else {
        match state {
            "CLEAN" => tr!("session.pull_merge_ready"),
            "BEHIND" => tr!("session.pull_merge_behind"),
            "BLOCKED" => tr!("session.pull_merge_blocked"),
            _ => long,
        }
    };
    Some((label, color, glyph))
}

/// What stops the pull request until the reader acts: conflicts first, then
/// requested changes. Failing checks have their own mark.
pub(crate) fn pull_blocker(pull: &gh::GhPull, theme: Theme) -> Option<PullStatus> {
    if !pull.is_open() {
        None
    } else if merge_conflicts(pull) {
        merge_state_parts(pull, theme)
    } else if pull.review_decision.as_deref() == Some("CHANGES_REQUESTED") {
        review_parts(pull, theme)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(state: &str, merge: &str, mergeable: &str) -> gh::GhPull {
        serde_json::from_value(serde_json::json!({
            "number": 7, "title": "Fix login", "state": state,
            "author": {"login": "octo"},
            "mergeStateStatus": merge, "mergeable": mergeable,
        }))
        .unwrap()
    }

    fn panel(cx: &mut gpui::TestAppContext) -> Entity<GitPanel> {
        cx.update(|cx| {
            cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit));
            cx.new(GitPanel::new)
        })
    }

    fn on_github(panel: &mut GitPanel) {
        panel.branch = Some("feature".into());
        panel.gh_probed = true;
        panel.gh_installed = true;
        panel.gh_authenticated = true;
        panel.remote_web = Some(git::RemoteWeb {
            base: "https://github.com/o/r".into(),
            forge: git::Forge::Github,
            owner: "o".into(),
            name: "r".into(),
        });
    }

    #[test]
    fn only_what_needs_the_reader_is_a_blocker() {
        let theme = Theme::for_id(crate::theme::ThemeId::Orbit);
        assert!(pull_blocker(&pull("OPEN", "BLOCKED", "MERGEABLE"), theme).is_none());
        assert!(pull_blocker(&pull("OPEN", "DIRTY", "CONFLICTING"), theme).is_some());
        assert!(pull_blocker(&pull("MERGED", "DIRTY", "CONFLICTING"), theme).is_none());
        let mut asked = pull("OPEN", "BLOCKED", "MERGEABLE");
        asked.review_decision = Some("CHANGES_REQUESTED".into());
        assert!(pull_blocker(&asked, theme).is_some());
    }

    #[test]
    fn skipped_checks_count_as_done() {
        let mut found = pull("OPEN", "UNSTABLE", "MERGEABLE");
        found.checks = serde_json::from_value(serde_json::json!([
            {"name": "a", "status": "COMPLETED", "conclusion": "SUCCESS"},
            {"name": "b", "status": "COMPLETED", "conclusion": "SKIPPED"},
            {"name": "c", "status": "COMPLETED", "conclusion": "FAILURE"},
            {"name": "d", "status": "IN_PROGRESS"},
        ]))
        .unwrap();
        assert_eq!(found.checks_progress(), (2, 4));
    }

    #[test]
    fn a_read_waits_out_the_minute_unless_the_branch_moved() {
        let start = Instant::now();
        let last = (start, "a".to_string());
        assert_eq!(read_wait(None, "a", start), Duration::ZERO);
        assert_eq!(read_wait(Some(&last), "b", start), Duration::ZERO);
        let later = start + Duration::from_secs(20);
        assert_eq!(read_wait(Some(&last), "a", later), GITHUB_META_TTL - Duration::from_secs(20));
        assert_eq!(read_wait(Some(&last), "a", start + GITHUB_META_TTL), Duration::ZERO);
    }

    #[gpui::test]
    fn a_checkout_drops_the_previous_branchs_answer(cx: &mut gpui::TestAppContext) {
        let panel = panel(cx);
        panel.update(cx, |panel, _| {
            on_github(panel);
            panel.branch_pull = Some(Some(pull("OPEN", "CLEAN", "MERGEABLE")));
            let in_flight = panel.github_meta_generation;
            panel.set_checked_out(Some("feature".into()));
            assert!(matches!(panel.branch_pull_view(Some("feature")), BranchPullView::Found(_)));
            assert_eq!(panel.github_meta_generation, in_flight, "same branch, same answer");

            panel.set_checked_out(Some("other".into()));
            assert_eq!(panel.branch_pull_view(Some("other")), BranchPullView::Loading);
            assert_ne!(panel.github_meta_generation, in_flight, "a late reply is dropped");
        });
    }

    #[gpui::test]
    fn the_pages_own_read_counts_toward_the_minute(cx: &mut gpui::TestAppContext) {
        let panel = panel(cx);
        panel.update(cx, |panel, _| {
            assert!(panel.branch_pull_wait("feature").is_zero());
            panel.github_meta_at = Some((Instant::now(), Some("feature".into())));
            assert!(!panel.branch_pull_wait("feature").is_zero());
            assert!(panel.branch_pull_wait("other").is_zero());
        });
    }

    #[gpui::test]
    fn every_gap_in_what_github_says_has_its_own_state(cx: &mut gpui::TestAppContext) {
        let panel = panel(cx);
        panel.update(cx, |panel, _| {
            let view = |panel: &GitPanel| format!("{:?}", panel.branch_pull_view(Some("feature")));
            assert_eq!(view(panel), "Hidden", "not known to be on GitHub");
            on_github(panel);
            assert_eq!(panel.branch_pull_view(None), BranchPullView::Hidden, "detached HEAD");
            assert_eq!(view(panel), "Loading");
            panel.branch_pull_error = Some("offline".into());
            assert_eq!(view(panel), "Failed(\"offline\")");
            panel.gh_authenticated = false;
            assert_eq!(view(panel), "SignedOut");
            panel.gh_installed = false;
            assert_eq!(view(panel), "Missing");
        });
    }

    #[gpui::test]
    fn create_is_offered_only_for_a_pushed_branch(cx: &mut gpui::TestAppContext) {
        let panel = panel(cx);
        panel.update(cx, |panel, _| {
            on_github(panel);
            panel.branch_pull = Some(None);
            let can = |panel: &GitPanel, branch| {
                panel.branch_pull_view(Some(branch)) == BranchPullView::None { can_create: true }
            };
            assert!(!can(panel, "feature"), "never pushed");
            panel.ahead_behind = Some((0, 0));
            assert!(can(panel, "feature"));
            let base = panel.default_base();
            panel.branch = Some(base.clone());
            assert!(!can(panel, &base), "the base branch");
        });
    }

    #[gpui::test]
    fn another_branchs_pull_request_is_never_shown(cx: &mut gpui::TestAppContext) {
        let panel = panel(cx);
        panel.update(cx, |panel, _| {
            on_github(panel);
            panel.branch_pull = Some(Some(pull("OPEN", "CLEAN", "MERGEABLE")));
            assert!(matches!(panel.branch_pull_view(Some("feature")), BranchPullView::Found(_)));
            assert_eq!(panel.branch_pull_view(Some("other")), BranchPullView::Loading);
        });
    }

    #[test]
    fn conflicts_win_over_the_merge_state() {
        let theme = Theme::for_id(crate::theme::ThemeId::Orbit);
        let word = |merge, mergeable| {
            pull_merge(&pull("OPEN", merge, mergeable), theme).map(|status| status.0)
        };
        assert_eq!(word("BLOCKED", "CONFLICTING"), Some(tr!("session.pull_merge_conflicts")));
        assert_eq!(word("BLOCKED", "MERGEABLE"), Some(tr!("session.pull_merge_blocked")));
        assert_eq!(word("UNKNOWN", "UNKNOWN"), None);
    }
}
