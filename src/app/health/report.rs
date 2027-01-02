use super::resource_history::saved_view::{Initial, Inspection};
use super::*;
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    num::NonZeroU64,
    path::PathBuf,
};
use w11term::control::HealthRecordingResult;
pub(super) use w11term::ssh::health::Report;
use w11term::ssh::{
    ConnectionShare,
    health::{CpuUsage, Recording, ReportSample},
};

const SAVE: &str = "Save SSH Health snapshot…";
pub(super) const SAVE_HISTORY: &str = "Save SSH Health history…";
const COMPARE: &str = "Compare with saved SSH Health snapshot…";
const NO_HISTORY: &str = "Open SSH Health on the requested pane and wait for a sample";

pub(super) struct HistoryReport {
    host: String,
    user: String,
    port: u16,
    history: resource_history::Window,
    timestamp: chrono::DateTime<chrono::FixedOffset>,
    stale: bool,
}

pub struct RecordedHistory {
    report: HistoryReport,
    timed: Option<SampleCounts>,
}

struct SampleCounts {
    successful_samples: usize,
    missed_samples: usize,
}

impl RecordedHistory {
    pub(super) fn new(recording: Recording) -> anyhow::Result<Self> {
        let (history, timestamp) = resource_history::from_recording(&recording)
            .context("No SSH Health samples were collected")?;
        let successful_samples = recording.samples.iter().flatten().count();
        let missed_samples = recording.samples.len() - successful_samples;
        let report = HistoryReport {
            host: recording.host,
            user: recording.user,
            port: recording.port,
            history,
            timestamp,
            stale: recording.samples.last().is_some_and(Option::is_none),
        };
        Ok(Self {
            report,
            timed: Some(SampleCounts {
                successful_samples,
                missed_samples,
            }),
        })
    }

    pub(super) fn is_recent(&self) -> bool {
        self.timed.is_none()
    }

    pub(super) fn endpoint(&self) -> String {
        let (host, user, port) = self.endpoint_parts();
        diagnostics::ssh_endpoint(user, host, port)
    }

    pub(super) fn endpoint_parts(&self) -> (&str, &str, u16) {
        self.report.endpoint()
    }

    pub(super) fn chart(
        &self,
    ) -> (
        resource_history::Window,
        chrono::DateTime<chrono::FixedOffset>,
        bool,
    ) {
        (
            self.report.history.clone(),
            self.report.timestamp,
            self.report.stale,
        )
    }

    pub(super) fn sample_summary(&self) -> String {
        let Some(counts) = &self.timed else {
            return self.report.history.coverage();
        };
        format!(
            "{} of {} samples collected{}",
            counts.successful_samples,
            counts.successful_samples + counts.missed_samples,
            if self.report.stale {
                " · Final sample missed"
            } else {
                ""
            }
        )
    }

    pub(super) fn write(&self, output: impl Write) -> io::Result<()> {
        self.report.write(output)
    }

    fn control_result(
        &self,
        source: flame_graph::Connection,
        output_file: Option<PathBuf>,
        frozen_history: Option<&[u8]>,
    ) -> anyhow::Result<Value> {
        let mut receipt = self
            .report
            .control_result(source, output_file, frozen_history)?;
        if let Some(counts) = &self.timed {
            receipt["successful_samples"] = json!(counts.successful_samples);
            receipt["missed_samples"] = json!(counts.missed_samples);
        }
        Ok(receipt)
    }
}

impl HistoryReport {
    fn endpoint(&self) -> (&str, &str, u16) {
        (&self.host, &self.user, self.port)
    }

    pub(super) fn write(&self, file: impl Write) -> io::Result<()> {
        self.history
            .write_report(self.endpoint(), self.timestamp, self.stale, file)
    }

    fn control_result(
        &self,
        source: flame_graph::Connection,
        output_file: Option<PathBuf>,
        frozen_history: Option<&[u8]>,
    ) -> anyhow::Result<Value> {
        let mut receipt = json!({
            "pane": source.pane,
            "connection_generation": source.generation,
            "sampled_at": self.timestamp.to_rfc3339_opts(chrono::SecondsFormat::Millis, false),
            "stale": self.stale
        });
        if let Some(path) = output_file {
            w11term::transcript::save_with(&path, false, |file| match frozen_history {
                Some(bytes) => file.write_all(bytes),
                None => self.write(file),
            })?;
            receipt["history_path"] = json!(path);
        } else {
            receipt["history"] =
                self.history
                    .report_document(self.endpoint(), self.timestamp, self.stale)?;
        }
        Ok(receipt)
    }
}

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

    pub(super) fn inspect_recent_health(
        &mut self,
        source: flame_graph::Connection,
        peak: Option<resource_history::Peak>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.health.section() != Some(Section::Overview)
            || self.health.baseline_picker.is_some()
            || self.export.pending.is_some()
        {
            return;
        }
        // A refresh can shift the marked column before a click arrives.
        if let Some(expected) = &peak
            && !expected.current(&self.health, source)
        {
            return;
        }
        // Keep the exact rolling window, including gaps. This is independent
        // of any timed recording in progress or waiting for the user to save.
        if let Some(report) = self.freeze_health_history(source) {
            self.open_recorded_health_history(
                Arc::new(RecordedHistory {
                    report,
                    timed: None,
                }),
                peak.map(Initial::Peak),
                ctx,
            );
        }
    }

    pub(super) fn inspect_spike_intervals(
        &mut self,
        source: flame_graph::Connection,
        ctx: &ComponentContext<Self>,
    ) {
        if self.health.section() != Some(Section::Overview)
            || self.health.baseline_picker.is_some()
            || self.export.pending.is_some()
        {
            return;
        }
        let Some((reading, link)) = self.health_report_source(source) else {
            return;
        };
        let Some((history, timestamp)) = reading.after_spike() else {
            return;
        };
        let Some(comparison) = Inspection::after_spike(&reading.history, history) else {
            return;
        };
        // Only this review uses the follow-up window. The live drawer and
        // its snapshot, journal and history commands stay on the trigger.
        let (host, user, port, _) = link.verified_endpoint();
        let report = HistoryReport {
            host: host.to_owned(),
            user: user.to_owned(),
            port,
            history: history.clone(),
            timestamp,
            stale: self.health.error.is_some(),
        };
        self.open_recorded_health_history(
            Arc::new(RecordedHistory {
                report,
                timed: None,
            }),
            Some(Initial::Spike(comparison)),
            ctx,
        );
    }

    pub(super) fn save_health_history(
        &mut self,
        source: flame_graph::Connection,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some()
            || self.health.baseline_picker.is_some()
            || self.health.inventory.is_some()
        {
            return;
        }
        let Some(report) = self.freeze_health_history(source) else {
            return;
        };
        self.begin_text_export(
            text_export::Subject::SshHealthHistory,
            move |file| report.write(file),
            ctx,
        );
    }

    pub(in crate::app) fn control_ssh_health_history(
        &self,
        pane: u64,
        expected: Option<NonZeroU64>,
        output_file: Option<PathBuf>,
        reply: oneshot::Sender<Result<Value, String>>,
        ctx: &ComponentContext<Self>,
    ) {
        if reply.is_closed() {
            return;
        }
        let Some(connection) = self
            .health
            .connection
            .filter(|connection| connection.pane == pane)
        else {
            let _ = reply.send(Err(NO_HISTORY.into()));
            return;
        };
        if expected.is_some_and(|expected| expected.get() != connection.generation) {
            let _ = reply.send(Err(
                "SSH Health history belongs to a different connection generation".into(),
            ));
            return;
        }
        let source = flame_graph::Connection {
            pane,
            generation: connection.generation,
        };
        let Some(report) = self.freeze_health_history(source) else {
            let _ = reply.send(Err(NO_HISTORY.into()));
            return;
        };
        ctx.spawn_background_with_rejection(
            move |cancel| {
                if !cancel.is_cancelled() && !reply.is_closed() {
                    let result = report
                        .control_result(source, output_file, None)
                        .map_err(|error| format!("{error:#}"));
                    let _ = reply.send(result);
                }
                Message::ControlIdle
            },
            Message::ControlIdle,
        );
    }

    pub(in crate::app) fn control_ssh_health_recording(
        &self,
        source: flame_graph::Connection,
        recording: Recording,
        output_file: Option<PathBuf>,
        freeze_history: bool,
        reply: oneshot::Sender<Result<HealthRecordingResult, String>>,
        ctx: &ComponentContext<Self>,
    ) {
        if reply.is_closed() {
            return;
        }
        ctx.spawn_background_with_rejection(
            move |cancel| {
                let result = || -> anyhow::Result<HealthRecordingResult> {
                    let report = RecordedHistory::new(recording)?;
                    let frozen_history = if freeze_history {
                        let mut bytes = Vec::new();
                        report.write(&mut bytes)?;
                        Some(bytes)
                    } else {
                        None
                    };
                    anyhow::ensure!(
                        !cancel.is_cancelled() && !reply.is_closed(),
                        "SSH Health recording was canceled"
                    );
                    let receipt =
                        report.control_result(source, output_file, frozen_history.as_deref())?;
                    Ok(HealthRecordingResult {
                        receipt,
                        frozen_history,
                    })
                }();
                let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                Message::ControlIdle
            },
            Message::ControlIdle,
        );
    }

    pub(super) fn freeze_health_history(
        &self,
        source: flame_graph::Connection,
    ) -> Option<HistoryReport> {
        let (reading, link) = self.health_report_source(source)?;
        let (host, user, port, _) = link.verified_endpoint();
        Some(HistoryReport {
            host: host.to_owned(),
            user: user.to_owned(),
            port,
            history: reading.history.clone(),
            timestamp: reading.timestamp,
            stale: self.health.error.is_some(),
        })
    }

    pub(super) fn freeze_health_reading(&self, source: flame_graph::Connection) -> Option<Report> {
        if self.health.inventory.is_some() {
            return None;
        }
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
