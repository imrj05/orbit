//! The sidebar's attention section: which sessions need the reader, gathered
//! across every project into four queues, and the filter a queue applies to
//! the session list.
//!
//! Nothing here is a new source of truth. A session's queue is read from its
//! [`StatusLane`] — the same lane its row paints — so a count can never
//! disagree with the glyphs under it (`DESIGN.md` §Zones, "Attention belongs
//! to the left"). The model is pure; `view.rs` paints it and `sidebar.rs`
//! applies the filter.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::sidebar::{status_lane, BlockReason, StatusLane};
use super::{ReviewMark, SessionStatus};

/// One attention queue. Declared in urgency order — the order the section
/// lists them and the order [`next_filter`] walks — matching
/// `collapsed_group_lane`: a person-blocked agent first, then a failure nobody
/// has read, then an unread result, then work still in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AttentionQueue {
    /// Blocked on an approval or a question: only the reader can move it.
    Waiting,
    /// A background run failed and nobody has opened it.
    Failed,
    /// A run finished while the reader was elsewhere.
    Review,
    /// A run is in flight.
    Running,
}

impl AttentionQueue {
    pub(crate) const ALL: [Self; 4] = [Self::Waiting, Self::Failed, Self::Review, Self::Running];

    /// The queue a lane belongs to, or `None` for a lane that needs nothing:
    /// a read result, a read failure, a stop, idle, or never observed.
    pub(crate) fn of(lane: StatusLane) -> Option<Self> {
        match lane {
            StatusLane::Blocked(_) => Some(Self::Waiting),
            StatusLane::UnreadFailed => Some(Self::Failed),
            StatusLane::UnreadDone => Some(Self::Review),
            StatusLane::Progress => Some(Self::Running),
            StatusLane::Done
            | StatusLane::Failed
            | StatusLane::Stopped
            | StatusLane::Idle
            | StatusLane::Unknown => None,
        }
    }

    /// The lane whose glyph and ink the queue's row wears, so the section
    /// speaks the status lane's vocabulary instead of inventing its own.
    pub(crate) fn lane(self) -> StatusLane {
        match self {
            Self::Waiting => StatusLane::Blocked(BlockReason::Approval),
            Self::Failed => StatusLane::UnreadFailed,
            Self::Review => StatusLane::UnreadDone,
            Self::Running => StatusLane::Progress,
        }
    }

    pub(crate) fn label_key(self) -> &'static str {
        match self {
            Self::Waiting => "sidebar.attention_waiting",
            Self::Failed => "sidebar.attention_failed",
            Self::Review => "sidebar.attention_review",
            Self::Running => "sidebar.attention_running",
        }
    }

    /// A stable id fragment for the row's element id and debug selector.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Failed => "failed",
            Self::Review => "review",
            Self::Running => "running",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Waiting => 0,
            Self::Failed => 1,
            Self::Review => 2,
            Self::Running => 3,
        }
    }
}

/// A row's lane from what the app knows about its session: the same rule both
/// lane call sites in `sidebar.rs` apply. A run in flight supersedes an unread
/// mark — the spinner is the current truth, and the settle that ends the run
/// sets a fresh mark.
pub(crate) fn session_lane(
    running: bool,
    status: Option<SessionStatus>,
    review: Option<ReviewMark>,
) -> StatusLane {
    let lane = status_lane(status, review.filter(|_| !running));
    // A parked run can be busy before its first event reaches the status
    // map; the row's spinner already shows it, so the count follows it.
    if running && AttentionQueue::of(lane).is_none() {
        StatusLane::Progress
    } else {
        lane
    }
}

/// How many sessions sit in each queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AttentionCounts([usize; 4]);

impl AttentionCounts {
    pub(crate) fn tally(lanes: impl IntoIterator<Item = StatusLane>) -> Self {
        let mut counts = [0; 4];
        for queue in lanes.into_iter().filter_map(AttentionQueue::of) {
            counts[queue.index()] += 1;
        }
        Self(counts)
    }

    pub(crate) fn get(self, queue: AttentionQueue) -> usize {
        self.0[queue.index()]
    }
}

/// The queues the section lists: every non-empty one, plus the active filter
/// even once it has emptied, so the way back to the full list never vanishes
/// under the reader.
pub(crate) fn visible_queues(
    counts: AttentionCounts,
    active: Option<AttentionQueue>,
) -> Vec<AttentionQueue> {
    AttentionQueue::ALL
        .into_iter()
        .filter(|queue| counts.get(*queue) > 0 || active == Some(*queue))
        .collect()
}

/// What a click on `clicked` leaves the filter at: the queue, or nothing when
/// it was already the filter (a second click is the way back).
pub(crate) fn toggle_filter(
    active: Option<AttentionQueue>,
    clicked: AttentionQueue,
) -> Option<AttentionQueue> {
    (active != Some(clicked)).then_some(clicked)
}

/// The keyboard route: each press moves to the next non-empty queue in
/// urgency order, and past the last one back to the full list. With nothing
/// waiting it clears the filter, so the command never selects an empty queue.
pub(crate) fn next_filter(
    active: Option<AttentionQueue>,
    counts: AttentionCounts,
) -> Option<AttentionQueue> {
    let start = active.map_or(0, |queue| queue.index() + 1);
    AttentionQueue::ALL[start.min(AttentionQueue::ALL.len())..]
        .iter()
        .copied()
        .find(|queue| counts.get(*queue) > 0)
}

/// Keep the sessions in `queue`, plus the open one: opening a session from the
/// filtered list reads its result and clears its mark, and the row the reader
/// just clicked must not vanish from under the pointer.
pub(crate) fn retain_queue<T>(
    items: &mut Vec<T>,
    path: impl Fn(&T) -> &Path,
    lanes: &HashMap<PathBuf, StatusLane>,
    queue: AttentionQueue,
    open: Option<&Path>,
) {
    items.retain(|item| {
        let path = path(item);
        open == Some(path)
            || lanes
                .get(path)
                .is_some_and(|lane| AttentionQueue::of(*lane) == Some(queue))
    });
}

/// Every listed session's lane, keyed by path.
pub(crate) fn lanes_for<'a>(
    paths: impl IntoIterator<Item = &'a Path>,
    open: Option<&Path>,
    open_running: bool,
    running: &HashSet<PathBuf>,
    statuses: &HashMap<PathBuf, SessionStatus>,
    review_marks: &HashMap<PathBuf, ReviewMark>,
) -> HashMap<PathBuf, StatusLane> {
    paths
        .into_iter()
        .map(|path| {
            let busy = (open == Some(path) && open_running) || running.contains(path);
            let lane = session_lane(
                busy,
                statuses.get(path).copied(),
                review_marks.get(path).copied(),
            );
            (path.to_path_buf(), lane)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use AttentionQueue::*;

    fn counts(waiting: usize, failed: usize, review: usize, running: usize) -> AttentionCounts {
        AttentionCounts([waiting, failed, review, running])
    }

    #[test]
    fn only_lanes_that_need_the_reader_join_a_queue() {
        assert_eq!(
            AttentionQueue::of(StatusLane::Blocked(BlockReason::Input)),
            Some(Waiting)
        );
        assert_eq!(
            AttentionQueue::of(StatusLane::Blocked(BlockReason::Approval)),
            Some(Waiting)
        );
        assert_eq!(AttentionQueue::of(StatusLane::UnreadFailed), Some(Failed));
        assert_eq!(AttentionQueue::of(StatusLane::UnreadDone), Some(Review));
        assert_eq!(AttentionQueue::of(StatusLane::Progress), Some(Running));
        for quiet in [
            StatusLane::Done,
            StatusLane::Failed,
            StatusLane::Stopped,
            StatusLane::Idle,
            StatusLane::Unknown,
        ] {
            assert_eq!(AttentionQueue::of(quiet), None, "{quiet:?} needs nothing");
        }
    }

    #[test]
    fn each_queue_wears_a_lane_of_its_own_queue() {
        for queue in AttentionQueue::ALL {
            assert_eq!(AttentionQueue::of(queue.lane()), Some(queue));
        }
    }

    #[test]
    fn the_tally_counts_each_lane_once_into_its_queue() {
        let tally = AttentionCounts::tally([
            StatusLane::Blocked(BlockReason::Approval),
            StatusLane::Blocked(BlockReason::Input),
            StatusLane::UnreadDone,
            StatusLane::Progress,
            StatusLane::Done,
            StatusLane::Unknown,
        ]);
        assert_eq!(tally, counts(2, 0, 1, 1));
        assert_eq!(
            AttentionCounts::tally([StatusLane::Done, StatusLane::Idle]),
            AttentionCounts::default(),
            "settled and never-run sessions count nowhere"
        );
    }

    #[test]
    fn a_run_in_flight_hides_a_stale_unread_mark() {
        let lane = session_lane(true, Some(SessionStatus::Running), Some(ReviewMark::Done));
        assert_eq!(lane, StatusLane::Progress);
    }

    #[test]
    fn a_busy_session_with_no_event_yet_still_counts_as_running() {
        assert_eq!(session_lane(true, None, None), StatusLane::Progress);
        assert_eq!(session_lane(false, None, None), StatusLane::Unknown);
    }

    #[test]
    fn a_settled_unread_result_needs_review() {
        let lane = session_lane(
            false,
            Some(SessionStatus::Completed),
            Some(ReviewMark::Done),
        );
        assert_eq!(AttentionQueue::of(lane), Some(Review));
    }

    #[test]
    fn empty_queues_hide_except_the_active_filter() {
        assert_eq!(
            visible_queues(counts(1, 0, 2, 0), None),
            vec![Waiting, Review]
        );
        assert_eq!(
            visible_queues(counts(0, 0, 0, 0), Some(Failed)),
            vec![Failed],
            "the active filter keeps its row so the reader can turn it off"
        );
        assert!(visible_queues(AttentionCounts::default(), None).is_empty());
    }

    #[test]
    fn clicking_the_active_queue_returns_to_the_full_list() {
        assert_eq!(toggle_filter(None, Review), Some(Review));
        assert_eq!(toggle_filter(Some(Review), Review), None);
        assert_eq!(toggle_filter(Some(Review), Waiting), Some(Waiting));
    }

    #[test]
    fn the_keyboard_walks_non_empty_queues_then_back_to_all() {
        let tally = counts(1, 0, 3, 2);
        assert_eq!(next_filter(None, tally), Some(Waiting));
        assert_eq!(
            next_filter(Some(Waiting), tally),
            Some(Review),
            "skips empty Failed"
        );
        assert_eq!(next_filter(Some(Review), tally), Some(Running));
        assert_eq!(next_filter(Some(Running), tally), None);
        assert_eq!(next_filter(None, AttentionCounts::default()), None);
    }

    #[test]
    fn the_filter_keeps_its_queue_and_the_open_session() {
        let lanes: HashMap<PathBuf, StatusLane> = [
            ("/a", StatusLane::UnreadDone),
            ("/b", StatusLane::Done),
            ("/c", StatusLane::Progress),
            ("/d", StatusLane::UnreadDone),
        ]
        .into_iter()
        .map(|(path, lane)| (PathBuf::from(path), lane))
        .collect();
        let mut paths: Vec<PathBuf> = ["/a", "/b", "/c", "/d"].map(PathBuf::from).to_vec();
        retain_queue(
            &mut paths,
            |p| p.as_path(),
            &lanes,
            Review,
            Some(Path::new("/b")),
        );
        assert_eq!(paths, ["/a", "/b", "/d"].map(PathBuf::from).to_vec());
    }

    #[test]
    fn lanes_follow_the_open_session_and_parked_runs() {
        let running: HashSet<PathBuf> = [PathBuf::from("/parked")].into();
        let statuses: HashMap<PathBuf, SessionStatus> =
            [(PathBuf::from("/blocked"), SessionStatus::WaitingInput)].into();
        let marks: HashMap<PathBuf, ReviewMark> =
            [(PathBuf::from("/read"), ReviewMark::Done)].into();
        let paths = ["/open", "/parked", "/blocked", "/read", "/quiet"].map(PathBuf::from);
        let lanes = lanes_for(
            paths.iter().map(PathBuf::as_path),
            Some(Path::new("/open")),
            true,
            &running,
            &statuses,
            &marks,
        );
        let queue = |path: &str| AttentionQueue::of(lanes[Path::new(path)]);
        assert_eq!(queue("/open"), Some(Running));
        assert_eq!(queue("/parked"), Some(Running));
        assert_eq!(queue("/blocked"), Some(Waiting));
        assert_eq!(queue("/read"), Some(Review));
        assert_eq!(queue("/quiet"), None);
    }
}
