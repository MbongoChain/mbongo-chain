//! When the authority may produce (RFC 0006 §3, plan S1-10).
//!
//! An authority node starts **waiting**: it produces nothing until it is
//! caught up, which is [`CATCH_UP_PERIOD`] without progress, counted from the
//! first answer from any peer. Progress is a valid block applied, or the first
//! answer that shows a height above the tip; after that answer, neither new
//! peers nor further answers extend the period. If no peer ever answers, the
//! wait has no limit, unless the node was started with
//! `--producer-start-alone`, which counts the period from the start instead.
//!
//! Once caught up, it **stops** only on a block above its tip that passes rules
//! (t) and (u), and resumes once that block is applied. A block that cannot be
//! applied leaves it stopped, with an alert, until an operator restarts it. A
//! height a peer merely reports never stops it. Stopping is not persisted.
//!
//! Under `--dev`, and on a node that does not produce, none of this applies:
//! the gate is open.
//!
//! The state is behind a plain mutex that is never held across an `.await`.
//! Every decision about a block is taken by the backend with its writer held,
//! so the gate and the chain tip never disagree.

use std::sync::Mutex;
use std::time::Duration;

use log::{error, info};
use tokio::time::Instant;

/// The catch-up period (RFC 0006 §3).
pub(crate) const CATCH_UP_PERIOD: Duration = Duration::from_secs(30);

/// Whether, and why not, the authority may produce now.
pub(crate) struct ProducerGate {
    state: Mutex<State>,
}

#[derive(Debug)]
enum State {
    /// `--dev`, or a node that does not produce.
    Open,
    Enforced {
        catch_up: CatchUp,
        stop: Option<Stop>,
    },
}

#[derive(Debug)]
enum CatchUp {
    /// The period runs from `since`, or has not started: no peer answered.
    Waiting {
        since: Option<Instant>,
        /// The first answer above the tip was counted as progress.
        height_counted: bool,
    },
    CaughtUp,
}

#[derive(Debug)]
struct Stop {
    /// The height of the signed block above the tip.
    height: u64,
    /// Set when that block could not be applied: the node stays stopped.
    alert: Option<String>,
}

impl ProducerGate {
    /// No wait and no stop: `--dev`, or a node that does not produce.
    pub(crate) fn open() -> Self {
        Self {
            state: Mutex::new(State::Open),
        }
    }

    /// An authority that has just started. With `alone_since`
    /// (`--producer-start-alone`) the period counts from then, with no
    /// answer needed; otherwise it starts at the first answer.
    pub(crate) fn waiting(alone_since: Option<Instant>) -> Self {
        Self {
            state: Mutex::new(State::Enforced {
                catch_up: CatchUp::Waiting {
                    since: alone_since,
                    height_counted: false,
                },
                stop: None,
            }),
        }
    }

    /// Runs `f` on the state, once a period that has run its course at `now`
    /// has ended the wait: progress arriving after that is not progress of a
    /// catch-up that is already over.
    fn with<T>(&self, now: Instant, f: impl FnOnce(&mut State) -> T) -> T {
        // A poisoned lock means a panic while deciding; the state is used as
        // left, and a stop or a wait it holds still refuses production.
        let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let State::Enforced { catch_up, .. } = &mut *state {
            if let CatchUp::Waiting { since: Some(t), .. } = catch_up {
                let quiet = now.saturating_duration_since(*t);
                if quiet >= CATCH_UP_PERIOD {
                    info!("Caught up: {}s without progress", quiet.as_secs());
                    *catch_up = CatchUp::CaughtUp;
                }
            }
        }
        f(&mut state)
    }

    /// A peer answered with its height. The first answer starts the period;
    /// the first one above the tip restarts it, once.
    pub(crate) fn peer_answered(&self, now: Instant, remote_height: u64, tip: u64) {
        self.with(now, |state| {
            if let State::Enforced {
                catch_up:
                    CatchUp::Waiting {
                        since,
                        height_counted,
                    },
                ..
            } = state
            {
                if since.is_none() {
                    *since = Some(now);
                }
                if remote_height > tip && !*height_counted {
                    *height_counted = true;
                    *since = Some(now);
                }
            }
        });
    }

    /// A block from a peer that passes rules (t) and (u) lies above the tip:
    /// production stops until the tip reaches it.
    pub(crate) fn signed_block_above_tip(&self, now: Instant, height: u64) {
        self.with(now, |state| {
            if let State::Enforced { stop, .. } = state {
                match stop {
                    Some(s) => s.height = s.height.max(height),
                    None => {
                        info!("A block signed by the authority at height {height} is above the tip: production stops until it is applied");
                        *stop = Some(Stop {
                            height,
                            alert: None,
                        });
                    }
                }
            }
        });
    }

    /// A block from a peer was applied, and the tip is now `tip`. It is
    /// progress for the catch-up, and it ends a stop it reached.
    pub(crate) fn block_applied(&self, now: Instant, tip: u64) {
        self.with(now, |state| {
            if let State::Enforced { catch_up, stop } = state {
                if let CatchUp::Waiting { since: Some(t), .. } = catch_up {
                    *t = now;
                }
                if let Some(s) = stop {
                    if s.alert.is_none() && tip >= s.height {
                        info!("The tip reached height {}: production may resume", s.height);
                        *stop = None;
                    }
                }
            }
        });
    }

    /// The signed block at `height` above the tip could not be applied. The
    /// node stays stopped, and says so, until an operator restarts it.
    pub(crate) fn cannot_apply(&self, now: Instant, height: u64, reason: &str) {
        self.with(now, |state| {
            if let State::Enforced { stop, .. } = state {
                let message = format!(
                    "ALERT: a block signed by the authority at height {height} cannot be \
                     applied ({reason}); production stays stopped. Remove the source of that \
                     block and restart the node (RFC 0006 §3, Recovery)"
                );
                let first = stop.as_ref().is_none_or(|s| s.alert.is_none());
                if first {
                    error!("{message}");
                    eprintln!("{message}");
                }
                *stop = Some(Stop {
                    height: stop.as_ref().map_or(height, |s| s.height.max(height)),
                    alert: Some(message),
                });
            }
        });
    }

    /// The same as [`Self::check`], as a short name for the status endpoint,
    /// which does not show the details: `catching_up`, `production_stopped`
    /// (until a block is applied), `operator_needed` (until a restart), or
    /// nothing when the authority may produce.
    pub(crate) fn blocked_by(&self, now: Instant) -> Option<&'static str> {
        self.with(now, |state| match state {
            State::Enforced { stop: Some(s), .. } if s.alert.is_some() => Some("operator_needed"),
            State::Enforced { stop: Some(_), .. } => Some("production_stopped"),
            State::Enforced {
                catch_up: CatchUp::Waiting { .. },
                ..
            } => Some("catching_up"),
            State::Open | State::Enforced { .. } => None,
        })
    }

    /// `Ok` when the authority may produce now; otherwise why not.
    pub(crate) fn check(&self, now: Instant) -> Result<(), String> {
        self.with(now, |state| match state {
            State::Open => Ok(()),
            State::Enforced { catch_up, stop } => {
                if let Some(s) = stop {
                    return Err(s.alert.clone().unwrap_or_else(|| {
                        format!(
                            "production stopped: a block signed by the authority at height {} \
                             is above the tip; it resumes once that block is applied",
                            s.height
                        )
                    }));
                }
                match catch_up {
                    CatchUp::CaughtUp => Ok(()),
                    CatchUp::Waiting { since: None, .. } => Err(
                        "waiting to catch up: no peer has answered yet (an operator can start \
                         alone with --producer-start-alone <height>)"
                            .to_string(),
                    ),
                    // Still running: `with` ended any period already over.
                    CatchUp::Waiting { since: Some(_), .. } => Err(format!(
                        "waiting to catch up: {}s without progress are needed",
                        CATCH_UP_PERIOD.as_secs()
                    )),
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, secs: u64) -> Instant {
        start + Duration::from_secs(secs)
    }

    #[test]
    fn an_open_gate_never_refuses() {
        let gate = ProducerGate::open();
        let t = Instant::now();
        gate.signed_block_above_tip(t, 10);
        gate.cannot_apply(t, 10, "test");
        assert_eq!(gate.check(t), Ok(()));
        assert_eq!(gate.blocked_by(t), None);
    }

    /// The short name and the full check always agree on whether.
    #[test]
    fn the_status_name_follows_the_check() {
        let gate = ProducerGate::waiting(None);
        let t = Instant::now();
        let agree = |secs, name: Option<&str>| {
            assert_eq!(gate.blocked_by(at(t, secs)), name);
            assert_eq!(gate.check(at(t, secs)).is_err(), name.is_some());
        };
        agree(0, Some("catching_up"));
        gate.peer_answered(t, 0, 0);
        agree(29, Some("catching_up"));
        agree(30, None);
        gate.signed_block_above_tip(at(t, 31), 5);
        agree(31, Some("production_stopped"));
        gate.block_applied(at(t, 32), 5);
        agree(32, None);
        gate.cannot_apply(at(t, 33), 6, "a reason that is not shown");
        agree(33, Some("operator_needed"));
    }

    #[test]
    fn with_no_answer_the_wait_has_no_limit() {
        let gate = ProducerGate::waiting(None);
        let t = Instant::now();
        for secs in [0, 31, 3_600, 86_400] {
            let err = gate.check(at(t, secs)).unwrap_err();
            assert!(err.contains("no peer has answered"), "{err}");
        }
    }

    #[test]
    fn the_period_starts_at_the_first_answer_even_a_late_one() {
        let gate = ProducerGate::waiting(None);
        let t = Instant::now();
        assert!(gate.check(at(t, 100)).is_err());
        gate.peer_answered(at(t, 100), 0, 0);
        assert!(gate.check(at(t, 129)).is_err());
        assert_eq!(gate.check(at(t, 130)), Ok(()));
        // Caught up for good: nothing ends it but a stop.
        assert_eq!(gate.check(at(t, 10_000)), Ok(()));
    }

    #[test]
    fn progress_after_the_period_ran_its_course_does_not_reopen_the_wait() {
        // Nobody asked in between: the period is over at 30 s whether or not
        // anything checked it then.
        let t = Instant::now();
        let gate = ProducerGate::waiting(Some(t));
        gate.block_applied(at(t, 45), 1);
        gate.peer_answered(at(t, 46), 9, 1);
        assert_eq!(gate.check(at(t, 47)), Ok(()));
    }

    #[test]
    fn further_answers_and_new_peers_do_not_extend_the_period() {
        let gate = ProducerGate::waiting(None);
        let t = Instant::now();
        gate.peer_answered(at(t, 0), 5, 5);
        // Silent or equal answers later on, from new peers: no effect.
        for secs in [5, 10, 20, 29] {
            gate.peer_answered(at(t, secs), 5, 5);
            gate.peer_answered(at(t, secs), 3, 5);
        }
        assert_eq!(gate.check(at(t, 30)), Ok(()));
    }

    #[test]
    fn only_the_first_answer_above_the_tip_counts_as_progress() {
        let gate = ProducerGate::waiting(None);
        let t = Instant::now();
        gate.peer_answered(at(t, 0), 0, 0);
        gate.peer_answered(at(t, 10), 99, 0); // restarts the period, once
        gate.peer_answered(at(t, 20), 120, 0); // ignored
        gate.peer_answered(at(t, 39), 150, 0); // ignored
        assert!(gate.check(at(t, 39)).is_err());
        assert_eq!(gate.check(at(t, 40)), Ok(()));
    }

    #[test]
    fn each_applied_block_restarts_the_period_and_a_false_low_height_ends_nothing() {
        let gate = ProducerGate::waiting(None);
        let t = Instant::now();
        gate.peer_answered(at(t, 0), 10, 2); // an honest peer ahead
        for (secs, tip) in [(20, 3), (40, 4), (60, 5)] {
            gate.peer_answered(at(t, secs), 0, tip); // a false low height
            gate.block_applied(at(t, secs), tip);
        }
        assert!(gate.check(at(t, 89)).is_err());
        assert_eq!(gate.check(at(t, 90)), Ok(()));
    }

    #[test]
    fn starting_alone_counts_the_period_from_the_start_and_blocks_still_count() {
        let t = Instant::now();
        let gate = ProducerGate::waiting(Some(t));
        assert!(gate.check(at(t, 29)).is_err());
        assert_eq!(gate.check(at(t, 30)), Ok(()));
        // Blocks arriving in the period are applied first, and restart it.
        let alone = ProducerGate::waiting(Some(t));
        alone.block_applied(at(t, 10), 1);
        assert!(alone.check(at(t, 39)).is_err());
        assert_eq!(alone.check(at(t, 40)), Ok(()));
    }

    #[test]
    fn a_signed_block_above_the_tip_stops_until_the_tip_reaches_it() {
        let t = Instant::now();
        let gate = ProducerGate::waiting(Some(t));
        assert_eq!(gate.check(at(t, 31)), Ok(()));
        gate.signed_block_above_tip(at(t, 31), 7);
        let err = gate.check(at(t, 32)).unwrap_err();
        assert!(err.contains("height 7"), "{err}");
        gate.block_applied(at(t, 33), 6);
        assert!(gate.check(at(t, 33)).is_err());
        gate.block_applied(at(t, 34), 7);
        assert_eq!(gate.check(at(t, 34)), Ok(()));
    }

    #[test]
    fn a_block_that_cannot_be_applied_leaves_it_stopped_with_an_alert() {
        let t = Instant::now();
        let gate = ProducerGate::waiting(Some(t));
        assert_eq!(gate.check(at(t, 31)), Ok(()));
        gate.signed_block_above_tip(at(t, 31), 4);
        gate.cannot_apply(at(t, 31), 4, "parent mismatch");
        gate.block_applied(at(t, 40), 9);
        let err = gate.check(at(t, 41)).unwrap_err();
        assert!(
            err.contains("ALERT") && err.contains("parent mismatch"),
            "{err}"
        );
    }
}
