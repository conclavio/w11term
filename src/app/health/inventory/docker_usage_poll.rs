use std::time::Instant;
use w11term::ssh::health::HISTORY_INTERVAL;

#[derive(Default)]
pub(super) struct Poll {
    next: Option<Instant>,
}

impl Poll {
    pub fn enabled(&self) -> bool {
        self.next.is_some()
    }

    pub fn set_enabled(&mut self, enabled: bool, now: Instant) {
        if enabled != self.enabled() {
            self.next = enabled.then_some(now);
        }
    }

    pub fn due(&self, now: Instant) -> bool {
        self.next.is_some_and(|next| now >= next)
    }

    pub fn finished(&mut self, now: Instant) {
        if self.enabled() {
            self.next = Some(now + HISTORY_INTERVAL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn backs_off_after_completion_and_stays_paused_after_a_late_completion() {
        let start = Instant::now();
        let mut poll = Poll::default();
        assert!(!poll.due(start));
        poll.set_enabled(true, start);
        assert!(poll.due(start));

        let finish = start + Duration::from_secs(2);
        poll.finished(finish);
        // An extra click on an old Start button doesn't start a second read early.
        poll.set_enabled(true, finish);
        assert!(!poll.due(finish + HISTORY_INTERVAL - Duration::from_millis(1)));
        assert!(poll.due(finish + HISTORY_INTERVAL));

        poll.set_enabled(false, finish);
        poll.finished(finish + Duration::from_secs(1));
        assert!(!poll.due(finish + HISTORY_INTERVAL * 10));
        poll.set_enabled(true, finish);
        assert!(poll.due(finish));
    }
}
