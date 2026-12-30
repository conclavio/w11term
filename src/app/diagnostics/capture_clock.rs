//! The clock lives inside the visible control, so its one-second updates don't
//! refresh the terminal, poll the host or occupy a background worker.
use super::*;
use crate::ui_timer::RetryTimer;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Timing {
    started: Instant,
    limit: u8,
}

impl Timing {
    pub(super) fn start(limit: u8) -> Self {
        Self {
            started: Instant::now(),
            limit,
        }
    }

    fn label(self, now: Instant) -> String {
        // This measures the whole operation from confirmation to verification.
        // Remote sampling may start later or end early. Never infer completion.
        let seconds = now.saturating_duration_since(self.started).as_secs();
        format!(
            "Elapsed {}:{:02} · Capture limit {} s",
            seconds / 60,
            seconds % 60,
            self.limit
        )
    }
}

struct Clock {
    _timer: Option<RetryTimer>,
}

impl Component for Clock {
    type Input = Timing;
    type Message = ();

    fn create(_: &Timing, context: &ComponentContext<Self>) -> Self {
        let sender = context.sender();
        let timer = RetryTimer::with_next_delay(1000, move || {
            sender.send(());
            1000
        })
        .ok();
        Self { _timer: timer }
    }

    fn view(&self, timing: &Timing, _: &mut ViewContext<Self>) -> View {
        overview_caption(&timing.label(Instant::now()))
            .automation_id("w11term-capture-elapsed")
            .text_wrapping(TextWrapping::Wrap)
            .into()
    }
}

impl Activity {
    pub(super) fn clock(&self) -> View {
        match &self.state {
            ActivityState::Running {
                timing: Some(timing),
                ..
            } => View::component::<Clock>(*timing),
            _ => View::empty(),
        }
    }
}

pub(in crate::app) fn progress(label: &str, activity: Option<&Activity>) -> View {
    let bar = ProgressBar::new()
        .automation_name(label)
        .is_indeterminate(true);
    if let Some(activity) = activity {
        StackPanel::new()
            .spacing(2.0)
            .children((activity.clock(), bar))
    } else {
        bar.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_time_includes_transfer_and_never_implies_completion_at_the_limit() {
        let timing = Timing::start(10);
        assert_eq!(
            timing.label(timing.started),
            "Elapsed 0:00 · Capture limit 10 s"
        );
        assert_eq!(
            timing.label(timing.started + Duration::from_millis(9999)),
            "Elapsed 0:09 · Capture limit 10 s"
        );
        assert_eq!(
            timing.label(timing.started + Duration::from_secs(62)),
            "Elapsed 1:02 · Capture limit 10 s"
        );
    }
}
