use super::*;
use chrono::{DateTime, FixedOffset};
use std::{fs::File, io};
use w11term::ssh::health::{
    HostJournal, JournalBootId, LogRange, OomIncrease,
    saved::history::{ComparisonArchive, Side, oom_bundle},
};

#[derive(Clone)]
pub struct Request {
    source: Connection,
    increase: OomIncrease,
}

#[derive(Clone)]
pub(super) enum EvidenceHistory {
    File(Arc<[u8]>),
    Recording(Arc<report::RecordedHistory>),
    Live(Arc<report::HistoryReport>),
    Comparison(Arc<ComparisonArchive>, Side),
}

#[derive(Clone)]
pub(super) struct Evidence {
    pub(super) history: EvidenceHistory,
    pub(super) age: u64,
    pub(super) boot: JournalBootId,
    pub(super) range: LogRange,
}

impl Evidence {
    pub(super) fn write(&self, file: &mut File, journal: &mut File) -> io::Result<()> {
        let mut generated = Vec::new();
        let bytes = match &self.history {
            EvidenceHistory::File(bytes) => bytes,
            EvidenceHistory::Comparison(archive, side) => archive.history_bytes(*side),
            EvidenceHistory::Recording(recording) => {
                recording.write(&mut generated)?;
                &generated
            }
            EvidenceHistory::Live(history) => {
                history.write(&mut generated)?;
                &generated
            }
        };
        oom_bundle::write(file, bytes, journal, self.age)
            .map_err(|error| io::Error::other(format!("{error:#}")))
    }
}

pub(super) fn limit_label(limit: &oom_bundle::cgroup::Limit) -> String {
    format!(
        "{} usage {} / {} · Kernel failcnt {}",
        limit.resource.label(),
        bytes(limit.usage_bytes),
        bytes(limit.limit_bytes),
        limit.failcnt,
    )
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

pub(super) fn memory_header(header: View, kills: u128) -> View {
    let message = match kills {
        0 => return header,
        1 => "1 OOM kill in history".to_owned(),
        _ => format!("{kills} OOM kills in history"),
    };
    StackPanel::new().children((
        header,
        TextBlock::new()
            .text(message)
            .font_size(12.0)
            .foreground(Color::rgb(255, 193, 105)),
    ))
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
            let evidence = self
                .health
                .reading
                .as_ref()
                .and_then(|reading| reading.history.oom_age(increase))
                .and_then(|age| {
                    let source = flame_graph::Connection {
                        pane: source.pane,
                        generation: source.generation,
                    };
                    let history = self.freeze_health_history(source)?;
                    Some(Evidence {
                        history: EvidenceHistory::Live(Arc::new(history)),
                        age,
                        boot: boot.clone(),
                        range,
                    })
                });
            let browser = LogDestination::Host(HostJournal::Kernel)
                .browser(range, "Back to SSH Health", Some(boot))
                .with_oom_evidence(evidence);
            self.open_health_inventory(browser);
        }
    }
}
