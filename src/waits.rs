//! When the waits answer: an input command's settle, `wait-idle`,
//! `wait-for` and `wait-gone`. Pure decisions on what the host saw; the
//! host's loops only look and sleep.

use std::time::{Duration, Instant};

use crate::geometry::Rect;
use crate::reply::Reply;
use crate::target::{self, Node, Target};

/// How often `settle` looks.
pub(crate) const SETTLE_POLL: Duration = Duration::from_millis(5);
/// How often `wait-idle` looks.
pub(crate) const IDLE_POLL: Duration = Duration::from_millis(10);
/// How often `wait-for` and `wait-gone` look at the interface.
pub(crate) const TARGET_POLL: Duration = Duration::from_millis(50);

/// How long an input command waits for the app to go quiet before it
/// replies, so the next command cannot overtake what the input started.
const SETTLE: Duration = Duration::from_millis(10);
/// The most an input command waits for that quiet.
const SETTLE_MAX: Duration = Duration::from_millis(250);
/// How long only frames may keep `wait-idle` busy before it answers
/// `ok animating`.
const ANIMATING_AFTER: Duration = Duration::from_secs(1);

/// What the host saw at one instant, as the idle waits read it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Seen {
    pub(crate) now: Instant,
    /// When the app last did something.
    pub(crate) last: Instant,
    /// A counted background task runs.
    pub(crate) busy: bool,
    pub(crate) frame_pending: bool,
}

/// Whether an input command started at `start` may reply: the app has been
/// quiet for `SETTLE` and no frame is pending, or `SETTLE_MAX` has passed.
pub(crate) fn settled(start: Instant, seen: Seen) -> bool {
    seen.now >= start + SETTLE_MAX
        || (seen.now.saturating_duration_since(seen.last.max(start)) >= SETTLE
            && !seen.frame_pending)
}

/// A `wait-idle` started at `since`: its reply at `seen`, `None` while it
/// waits. `ok idle` once nothing but heartbeats happened for `quiet`, no
/// frame is pending and no background task runs; `ok animating` when only
/// frames kept it busy for another second; `err timeout` once `timeout` has
/// passed on top of the quiet time.
pub(crate) fn idle(
    since: Instant,
    quiet: Duration,
    timeout: Duration,
    seen: Seen,
) -> Option<Reply> {
    let quiet_at = seen.last.max(since) + quiet;
    if seen.now >= quiet_at && !seen.frame_pending && !seen.busy {
        Some(Reply::ok_with("idle"))
    } else if seen.now >= quiet_at + ANIMATING_AFTER && !seen.busy {
        Some(Reply::ok_with("animating"))
    } else if seen.now >= since + quiet + timeout {
        Some(Reply::err("timeout"))
    } else {
        None
    }
}

/// What a target wait answers when its window closes: whatever it waited
/// to vanish is gone, whatever it waited for never comes.
pub(crate) fn window_closed(appear: bool) -> Reply {
    if appear {
        Reply::err("window closed")
    } else {
        Reply::ok()
    }
}

/// The reply a target wait gives now, `None` while it keeps waiting.
pub(crate) fn target_state(nodes: &[Node], target: &Target, appear: bool) -> Option<Reply> {
    let first: Option<Rect> = nodes
        .iter()
        .filter(|n| target.matches(n))
        .find_map(|n| n.visible);
    match (appear, first) {
        (true, Some(visible)) => Some(Reply::ok_with(target::rect_words(visible))),
        (false, None) => Some(Reply::ok()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::{Kind, test_node};

    const MS: Duration = Duration::from_millis(1);

    fn seen(now: Instant, last: Instant, busy: bool, frame_pending: bool) -> Seen {
        Seen {
            now,
            last,
            busy,
            frame_pending,
        }
    }

    #[test]
    fn idle_answers_once_quiet() {
        let t = Instant::now();
        let (quiet, timeout) = (200 * MS, 1000 * MS);
        assert_eq!(
            idle(t, quiet, timeout, seen(t + 199 * MS, t, false, false)),
            None
        );
        assert_eq!(
            idle(t, quiet, timeout, seen(t + 200 * MS, t, false, false)),
            Some(Reply::ok_with("idle"))
        );
    }

    #[test]
    fn frames_alone_end_in_animating() {
        let t = Instant::now();
        let (quiet, timeout) = (200 * MS, 10_000 * MS);
        assert_eq!(
            idle(t, quiet, timeout, seen(t + 1199 * MS, t, false, true)),
            None
        );
        assert_eq!(
            idle(t, quiet, timeout, seen(t + 1200 * MS, t, false, true)),
            Some(Reply::ok_with("animating"))
        );
    }

    #[test]
    fn a_busy_task_holds_off_everything_but_the_timeout() {
        let t = Instant::now();
        let (quiet, timeout) = (200 * MS, 3000 * MS);
        for at in [200, 1200, 3199] {
            assert_eq!(
                idle(t, quiet, timeout, seen(t + at * MS, t, true, true)),
                None
            );
            assert_eq!(
                idle(t, quiet, timeout, seen(t + at * MS, t, true, false)),
                None
            );
        }
        assert_eq!(
            idle(t, quiet, timeout, seen(t + 3200 * MS, t, true, false)),
            Some(Reply::err("timeout"))
        );
    }

    #[test]
    fn activity_moves_the_quiet_time() {
        let t = Instant::now();
        let (quiet, timeout) = (200 * MS, 1000 * MS);
        let last = t + 50 * MS;
        assert_eq!(
            idle(t, quiet, timeout, seen(t + 200 * MS, last, false, false)),
            None
        );
        assert_eq!(
            idle(t, quiet, timeout, seen(t + 250 * MS, last, false, false)),
            Some(Reply::ok_with("idle"))
        );
    }

    #[test]
    fn settled_waits_for_quiet_and_frames_at_most_250_ms() {
        let t = Instant::now();
        let last = t + 20 * MS;
        assert!(!settled(t, seen(last + 5 * MS, last, false, false)));
        assert!(settled(t, seen(last + 10 * MS, last, false, false)));
        assert!(!settled(t, seen(last + 10 * MS, last, false, true)));
        assert!(settled(t, seen(t + 250 * MS, t + 249 * MS, true, true)));
    }

    #[test]
    fn target_waits_read_the_visible_matches() {
        let save = test_node(Kind::Text, None, (10.0, 20.0, 40.0, 20.0), Some("Save"));
        let target = Target::parse("Save");
        assert_eq!(
            target_state(std::slice::from_ref(&save), &target, true),
            Some(Reply::ok_with(target::rect_words(save.bounds)))
        );
        assert_eq!(target_state(&[], &target, true), None);
        let hidden = Node {
            visible: None,
            ..save
        };
        assert_eq!(target_state(&[hidden], &target, false), Some(Reply::ok()));
    }

    #[test]
    fn a_closed_window_ends_target_waits() {
        assert_eq!(window_closed(true), Reply::err("window closed"));
        assert_eq!(window_closed(false), Reply::ok());
    }
}
