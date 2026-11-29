use super::*;
pub(super) use w11term::ssh::health::Report;
use w11term::ssh::{
    ConnectionShare,
    health::{CpuUsage, ReportSample},
};

const SAVE: &str = "Save SSH Health snapshot…";
const SAVE_HISTORY: &str = "Save SSH Health history…";
const COMPARE: &str = "Compare with saved SSH Health snapshot…";

pub(super) fn snapshot_buttons(
    health: &Panel,
    allowed: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let Some(Connection { pane, generation }) =
        health.connection.filter(|_| health.reading.is_some())
    else {
        return View::empty();
    };
    let source = flame_graph::Connection { pane, generation };
    let allowed = allowed && health.baseline_picker.is_none();
    let button = |label, glyph, action| {
        title_tools::button(label)
            .is_enabled(allowed)
            .on_click(action)
            .content(
                FontIcon::new()
                    .glyph(glyph)
                    .tooltip_with(title_tools::below(label)),
            )
    };
    StackPanel::new()
        .grid_column(1)
        .orientation(Orientation::Horizontal)
        .children((
            button(
                COMPARE,
                "\u{e8ab}",
                ctx.callback(move |_| Message::Health(Action::CompareLive(source))),
            ),
            button(
                SAVE,
                "\u{e74e}",
                ctx.callback(move |_| Message::Health(Action::SaveSnapshot(source))),
            ),
        ))
}

pub(super) fn history_button(
    health: &Panel,
    allowed: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let Some(Connection { pane, generation }) = health.connection else {
        return View::empty();
    };
    let source = flame_graph::Connection { pane, generation };
    title_tools::button(SAVE_HISTORY)
        .grid_column(1)
        .width(32.0)
        .height(28.0)
        .is_enabled(allowed && health.baseline_picker.is_none())
        .on_click(ctx.callback(move |_| Message::Health(Action::SaveHistory(source))))
        .content(
            FontIcon::new()
                .glyph("\u{e81c}")
                .tooltip_with(title_tools::below(SAVE_HISTORY)),
        )
}

impl TerminalApp {
    pub(super) fn save_health_snapshot(
        &mut self,
        source: flame_graph::Connection,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() || self.health.baseline_picker.is_some() {
            return;
        }
        let Some(report) = self.freeze_health_reading(source) else {
            return;
        };
        self.begin_text_export(
            text_export::Subject::SshHealthSnapshot,
            move |file| report.write(file),
            ctx,
        );
    }

    pub(super) fn save_health_history(
        &mut self,
        source: flame_graph::Connection,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() || self.health.baseline_picker.is_some() {
            return;
        }
        let Some((reading, link)) = self.health_report_source(source) else {
            return;
        };
        let (host, user, port, _) = link.verified_endpoint();
        let (host, user) = (host.to_owned(), user.to_owned());
        let history = reading.history.clone();
        let timestamp = reading.timestamp;
        let stale = self.health.error.is_some();
        self.begin_text_export(
            text_export::Subject::SshHealthHistory,
            move |file| {
                history.write_report((host.as_str(), user.as_str(), port), timestamp, stale, file)
            },
            ctx,
        );
    }

    pub(super) fn freeze_health_reading(&self, source: flame_graph::Connection) -> Option<Report> {
        let (reading, link) = self.health_report_source(source)?;
        let (host, user, port, _) = link.verified_endpoint();
        let current = ReportSample {
            snapshot: reading.snapshot.clone(),
            timestamp: reading.timestamp,
        };
        let previous = reading
            .previous_snapshot
            .as_ref()
            .zip(reading.previous_timestamp)
            .map(|(snapshot, timestamp)| ReportSample {
                snapshot: snapshot.clone(),
                timestamp,
            });
        let cpu = CpuUsage {
            total: reading.cpu,
            cores: reading.core_usage.clone(),
        };
        Some(Report::new(
            (host, user, port),
            current,
            previous,
            cpu,
            self.health.error.is_some(),
        ))
    }

    fn health_report_source(
        &self,
        source: flame_graph::Connection,
    ) -> Option<(&Reading, ConnectionShare)> {
        let health = &self.health;
        if !health.open
            || health.saved.is_some()
            || health.inventory.is_some()
            || health.connection
                != Some(Connection {
                    pane: source.pane,
                    generation: source.generation,
                })
        {
            return None;
        }
        let reading = health.reading.as_ref()?;
        let link = self
            .triage_session()
            .filter(|session| session.pane_id == source.pane)?
            .ssh_connection_at(source.generation)?;
        Some((reading, link))
    }
}
