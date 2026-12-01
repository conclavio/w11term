use super::*;
use chrono::{DateTime, FixedOffset};
use w11term::ssh::health::{HostJournal, JournalBootId, LogRange};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Increase {
    kills: u64,
    range: LogRange,
    boot: JournalBootId,
}

#[derive(Clone)]
pub struct Request {
    source: Connection,
    increase: Increase,
}

pub(super) fn observe(
    snapshot: &Snapshot,
    previous: Option<&Reading>,
    started_at: DateTime<FixedOffset>,
    at: DateTime<FixedOffset>,
) -> Option<Increase> {
    let previous = previous?;
    let kills = snapshot.oom_kill_delta(&previous.snapshot)?;
    if kills == 0 {
        return previous.oom_increase.clone();
    }
    if started_at < previous.timestamp || at < started_at {
        return None;
    }
    // The remote counter is read sometime after the probe is sent.
    let from = DateTime::from_timestamp(previous.started_at.timestamp(), 0)?;
    let before = DateTime::from_timestamp(at.timestamp().checked_add(1)?, 0)?;
    Some(Increase {
        kills,
        range: LogRange::new(from, before).ok()?,
        boot: JournalBootId::from_kernel_id(snapshot.boot_id.as_deref()?)?,
    })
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
                increase: increase.clone(),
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
        self.open_health_inventory(LogDestination::Host(HostJournal::Kernel).browser(
            increase.range,
            "Back to SSH Health",
            Some(increase.boot),
        ));
    }
}
