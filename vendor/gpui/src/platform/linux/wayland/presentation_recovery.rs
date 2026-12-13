use std::time::Duration;

#[derive(Default)]
pub(super) enum PresentationRecovery {
    #[default]
    Idle,
    Waiting,
    Retry,
    Closed,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PresentationOutcome<E> {
    Skipped,
    Presented { recovered: bool },
    RetryAfter { delay: Duration, error: E },
}

impl PresentationRecovery {
    /// A retry uses the scene supplied by the current frame request. No scene
    /// or renderer is retained by the retry timer.
    pub(super) fn present<S, E>(
        &mut self,
        scene: &S,
        draw: impl FnOnce(&S, bool) -> Result<(), E>,
    ) -> PresentationOutcome<E> {
        let recovering = match self {
            Self::Idle => false,
            Self::Retry => true,
            Self::Waiting | Self::Closed => return PresentationOutcome::Skipped,
        };
        match draw(scene, recovering) {
            Ok(()) => {
                *self = Self::Idle;
                PresentationOutcome::Presented {
                    recovered: recovering,
                }
            }
            Err(error) => {
                *self = Self::Waiting;
                let delay = if recovering { 250 } else { 16 };
                PresentationOutcome::RetryAfter {
                    delay: Duration::from_millis(delay),
                    error,
                }
            }
        }
    }

    /// The caller requests presentation only when a pending timer fires.
    pub(super) fn retry_timer_elapsed(&mut self) -> bool {
        if matches!(self, Self::Waiting) {
            *self = Self::Retry;
            true
        } else {
            false
        }
    }

    pub(super) fn close(&mut self) {
        *self = Self::Closed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum OutOfDate {
        Acquire,
        Present,
    }

    fn assert_recovers(error: OutOfDate) {
        let mut recovery = PresentationRecovery::default();
        assert_eq!(
            recovery.present(&1, |_, rebuild| {
                assert!(!rebuild);
                Err(error)
            }),
            PresentationOutcome::RetryAfter {
                delay: Duration::from_millis(16),
                error,
            },
        );
        assert!(recovery.retry_timer_elapsed());
        assert_eq!(
            recovery.present(&1, |_, rebuild| {
                assert!(rebuild);
                Ok::<_, OutOfDate>(())
            }),
            PresentationOutcome::Presented { recovered: true },
        );
    }

    #[test]
    fn acquires_again_after_recreating_an_out_of_date_swapchain() {
        assert_recovers(OutOfDate::Acquire);
    }

    #[test]
    fn presents_again_after_recreating_an_out_of_date_swapchain() {
        assert_recovers(OutOfDate::Present);
    }

    #[test]
    fn repeat_failures_back_off_until_a_successful_present() {
        let mut recovery = PresentationRecovery::default();
        recovery.present(&1, |_, _| Err(OutOfDate::Acquire));
        for error in [OutOfDate::Acquire, OutOfDate::Present] {
            assert!(recovery.retry_timer_elapsed());
            assert_eq!(
                recovery.present(&1, |_, rebuild| {
                    assert!(rebuild);
                    Err(error)
                }),
                PresentationOutcome::RetryAfter {
                    delay: Duration::from_millis(250),
                    error,
                },
            );
        }
        assert!(recovery.retry_timer_elapsed());
        recovery.present(&1, |_, _| Ok::<_, OutOfDate>(()));
        assert_eq!(
            recovery.present(&1, |_, rebuild| {
                assert!(!rebuild);
                Err(OutOfDate::Present)
            }),
            PresentationOutcome::RetryAfter {
                delay: Duration::from_millis(16),
                error: OutOfDate::Present,
            },
        );
    }

    #[test]
    fn retry_presents_the_latest_scene() {
        let mut recovery = PresentationRecovery::default();
        recovery.present(&1, |_, _| Err(OutOfDate::Present));
        assert_eq!(
            recovery.present::<_, OutOfDate>(&2, |_, _| panic!("draw during backoff")),
            PresentationOutcome::Skipped,
        );
        assert!(recovery.retry_timer_elapsed());
        assert!(!recovery.retry_timer_elapsed());
        assert_eq!(
            recovery.present(&3, |scene, rebuild| {
                assert_eq!(*scene, 3);
                assert!(rebuild);
                Ok::<_, OutOfDate>(())
            }),
            PresentationOutcome::Presented { recovered: true },
        );
    }

    #[test]
    fn closing_with_a_retry_pending_cancels_the_retry() {
        let mut recovery = PresentationRecovery::default();
        recovery.present(&1, |_, _| Err(OutOfDate::Acquire));
        recovery.close();
        assert!(!recovery.retry_timer_elapsed());
        assert_eq!(
            recovery.present::<_, OutOfDate>(&2, |_, _| panic!("draw after closing")),
            PresentationOutcome::Skipped,
        );
    }
}
