use super::*;
use chrono::{DateTime, FixedOffset};
use w11term::ssh::health::{HostJournal, JournalBootId, OomIncrease};

#[derive(Clone)]
pub struct Request {
    source: Connection,
    increase: OomIncrease,
}

pub(super) fn observe(
    snapshot: &Snapshot,
    previous: Option<&Reading>,
    started_at: DateTime<FixedOffset>,
    at: DateTime<FixedOffset>,
) -> (Option<OomIncrease>, Option<OomIncrease>) {
    let Some(previous) = previous else {
        return (None, None);
    };
    let delta = snapshot.oom_kill_delta(&previous.snapshot);
    let current = OomIncrease::observe(
        delta,
        [previous.started_at, previous.timestamp],
        [started_at, at],
    );
    let latest = if delta == Some(0) {
        previous.oom_increase
    } else {
        current
    };
    (current, latest)
}

pub(super) fn view(
    reading: &Reading,
    connection: Option<Connection>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let snapshot = &reading.snapshot;
    let count = snapshot.oom_kills.map(|count| count.to_string());
    let delta = reading
        .previous_snapshot
        .as_deref()
        .and_then(|before| snapshot.oom_kill_delta(before))
        .map(|count| count.to_string());
    let journal = match (connection, &reading.oom_increase) {
        (Some(source), Some(increase)) => {
            let request = Request {
                source,
                increase: *increase,
            };
            StackPanel::new().children((
                detail(
                    "Last observed OOM increase",
                    &request.increase.kills.to_string(),
                ),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .on_click(ctx.callback(move |_| {
                        Message::Health(Action::OpenOomJournal(request.clone()))
                    }))
                    .content("Kernel journal for last OOM increase"),
            ))
        }
        _ => View::empty(),
    };
    StackPanel::new().children((
        detail(
            "Kernel OOM kills since boot",
            count.as_deref().unwrap_or("Unavailable"),
        ),
        detail(
            "Kernel OOM kills since previous sample",
            delta.as_deref().unwrap_or("Unavailable"),
        ),
        journal,
    ))
}

impl TerminalApp {
    pub(super) fn open_oom_journal(&mut self, Request { source, increase }: Request) {
        if !self.health.open
            || self.health.connection != Some(source)
            || self.health.saved.is_some()
            || self.health.inventory.is_some()
            || self
                .health
                .reading
                .as_ref()
                .and_then(|reading| reading.oom_increase.as_ref())
                != Some(&increase)
        {
            return;
        }
        let boot = self
            .health
            .reading
            .as_ref()
            .and_then(|reading| reading.snapshot.boot_id.as_deref())
            .and_then(JournalBootId::from_kernel_id);
        if let (Some(range), Some(boot)) = (increase.range(), boot) {
            self.open_health_inventory(LogDestination::Host(HostJournal::Kernel).browser(
                range,
                "Back to SSH Health",
                Some(boot),
            ));
        }
    }
}
