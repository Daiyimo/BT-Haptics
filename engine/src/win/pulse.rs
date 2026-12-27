// SPDX-License-Identifier: GPL-3.0-only
//! Independent rolling limits at each end of the DS feedback mapping.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub const BUDGET: Duration = Duration::from_millis(650);
const WINDOW: Duration = Duration::from_secs(1);
const QUIET: Duration = Duration::from_millis(150);

pub fn enabled(value: Option<&str>) -> bool {
    !matches!(
        value.map(str::to_ascii_lowercase).as_deref(),
        Some("0" | "off" | "false")
    )
}

#[derive(Default)]
pub struct PulseBudget {
    history: VecDeque<(Instant, Instant)>,
    active: Option<Instant>,
    // Skip the rest of a rejected press, even if capacity returns mid-press.
    blocked: bool,
    resume_at: Option<Instant>,
    pub deadline: Option<Instant>,
}

impl PulseBudget {
    // Settle the whole previous interval, including scheduler stalls. Merge
    // adjacent spans so a continuous pulse costs only one history entry.
    fn settle(&mut self, now: Instant) -> Duration {
        if let Some(from) = self.active.take()
            && from < now
        {
            if let Some((_, end)) = self.history.back_mut()
                && *end == from
            {
                *end = now;
            } else {
                self.history.push_back((from, now));
            }
        }
        self.deadline = None;
        let start = now.checked_sub(WINDOW);
        while self
            .history
            .front()
            .is_some_and(|&(_, end)| Some(end) <= start)
        {
            self.history.pop_front();
        }
        self.occupied_since(start)
    }

    fn occupied_since(&self, start: Option<Instant>) -> Duration {
        self.history
            .iter()
            .map(|&(a, b)| b.saturating_duration_since(start.map_or(a, |s| s.max(a))))
            .sum()
    }

    pub fn allow(&mut self, now: Instant, requested: bool, margin: Duration) -> bool {
        let was_active = self.active.is_some();
        let used = self.settle(now);
        if !requested {
            self.blocked = false;
            if was_active && used >= BUDGET {
                self.resume_at = Some(now + QUIET);
            }
            return false;
        }
        if self.blocked {
            return false;
        }
        // Allow for the history that will expire during the scheduling margin.
        if used + margin > BUDGET
            && self.occupied_since((now + margin).checked_sub(WINDOW)) + margin > BUDGET
        {
            // Silence starts at the last output. Rejected taps produce no
            // vibration and must not restart the timer on every shot.
            self.resume_at = self.history.back().map(|&(_, end)| end + QUIET);
            self.blocked = true;
        } else if self.resume_at.is_some_and(|end| now < end) {
            self.blocked = true;
        }
        if self.blocked {
            return false;
        }
        self.active = Some(now);
        self.deadline = Some(now + BUDGET.saturating_sub(used).max(margin));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_tap_after_release_is_dropped_without_blocking_future_taps() {
        let t = Instant::now();
        for ms in [28, 48] {
            let margin = Duration::from_millis(ms);
            let mut b = PulseBudget::default();
            let mut tick = |m, on| b.allow(t + Duration::from_millis(m), on, margin);
            for m in (0..700).step_by(4) {
                tick(m, true);
            }
            assert!(!tick(700, false));
            assert!(!tick(852, true));
            assert!(!tick(1200, true), "a skipped tap must not play late");
            assert!(!tick(1204, false));
            assert!(
                tick(1240, true),
                "the earlier 152 ms release was sufficient"
            );
        }
    }

    #[test]
    fn last_interval_can_exhaust_budget_on_a_release_tick() {
        let t = Instant::now();
        let mut b = PulseBudget::default();
        let mut tick =
            |ms, on| b.allow(t + Duration::from_millis(ms), on, Duration::from_millis(48));
        for ms in (0..604).step_by(4) {
            assert!(tick(ms, true));
        }
        // A delayed zero arrives just at the hard limit.
        tick(650, false);
        for ms in (690..1000).step_by(80) {
            assert!(!tick(ms, true));
            tick(ms + 40, false);
        }
        assert!(tick(1010, true), "rejected taps must not prolong silence");
    }

    #[test]
    fn stale_interval_is_not_a_permanent_reservation() {
        let now = Instant::now();
        let mut b = PulseBudget::default();
        let margin = Duration::from_millis(48);
        assert!(b.allow(now, true, margin));
        assert!(!b.allow(now + Duration::from_millis(700), true, margin));
        b.allow(now + Duration::from_millis(704), false, margin);
        assert!(b.allow(now + Duration::from_secs(2), true, margin));
    }
}
