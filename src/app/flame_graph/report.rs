use super::{
    Action as ViewerAction, Loaded, Outcome as ViewerOutcome, Panel, Profile, ProfileSource,
    capture, message, text,
};
use crate::app::*;
use std::{path::Path, path::PathBuf};
use w11term::{
    control::CpuCallGraph,
    ssh::{
        CpuProfileCaptureReport, CpuProfileReportTarget, CpuProfileSampling,
        verify_cpu_profile_report,
    },
};

pub enum Action {
    Save,
    Verify,
    VerifyRaw,
    Expanded(bool),
}

pub enum Outcome {
    Saved(anyhow::Result<Verified>),
    Verified(Verified),
    RawVerified {
        report: Arc<CpuProfileCaptureReport>,
        path: PathBuf,
    },
}

#[derive(Clone)]
pub struct Verified {
    pub(super) path: PathBuf,
    pub(super) report: Arc<CpuProfileCaptureReport>,
    pub(super) remember_on_open: bool,
    raw_path: Option<PathBuf>,
    expanded: bool,
}

#[derive(Clone)]
pub(super) enum Source {
    Captured(Arc<CpuProfileCaptureReport>),
    Verified(Verified),
    Unavailable(String),
}

impl Source {
    pub(super) fn take_history_path(&mut self) -> Option<PathBuf> {
        let Self::Verified(verified) = self else {
            return None;
        };
        std::mem::take(&mut verified.remember_on_open).then(|| verified.path.clone())
    }

    pub(super) fn details(&self) -> Option<&Arc<CpuProfileCaptureReport>> {
        match self {
            Self::Captured(report) => Some(report),
            Self::Verified(verified) => Some(&verified.report),
            Self::Unavailable(_) => None,
        }
    }
}

impl Verified {
    pub(super) fn open(profile: &Profile, folded: &Path, path: PathBuf) -> anyhow::Result<Self> {
        let report = verify_cpu_profile_report(folded, &path, None)?;
        anyhow::ensure!(
            report.matches_profile(profile),
            "The folded profile changed after it was opened. Reopen it before verifying the report."
        );
        Ok(Self {
            path,
            report: Arc::new(report),
            remember_on_open: false,
            raw_path: None,
            expanded: true,
        })
    }
}

pub(super) fn save_companion(
    profile: &Profile,
    folded: &Path,
    report: Option<&CpuProfileCaptureReport>,
) -> Source {
    let Some(report) = report else {
        return Source::Unavailable("No CPU profile report was produced.".into());
    };
    let path = match file_picker::save_companion(folded, |path| report.save(path)) {
        Ok(path) => path,
        Err(error) => {
            return Source::Unavailable(format!(
                "Could not save the JSON report · {error:#}. Use Save capture report… to choose another location."
            ));
        }
    };
    match Verified::open(profile, folded, path.clone()) {
        Ok(verified) if report.matches_profile(profile) => Source::Verified(verified),
        Ok(_) => Source::Unavailable(format!(
            "The profile changed before the report could be verified · {}",
            display_path(&path)
        )),
        Err(error) => Source::Unavailable(format!(
            "Saved the report but could not verify it · {} · {error:#}",
            display_path(&path)
        )),
    }
}

enum Task {
    Save(Arc<CpuProfileCaptureReport>, ProfileSource),
    Verify(ProfileSource),
    VerifyRaw(Arc<CpuProfileCaptureReport>),
}

impl Task {
    fn run(self, path: PathBuf) -> anyhow::Result<Outcome> {
        match self {
            Self::Save(report, source) => {
                report.save(&path)?;
                Ok(Outcome::Saved(Verified::open(
                    &source.profile,
                    &source.path,
                    path,
                )))
            }
            Self::Verify(source) => Ok(Outcome::Verified(Verified::open(
                &source.profile,
                &source.path,
                path,
            )?)),
            Self::VerifyRaw(report) => {
                report.verify_raw_recording(&path)?;
                Ok(Outcome::RawVerified { report, path })
            }
        }
    }
}

impl TerminalApp {
    pub(super) fn cpu_report_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let panel = &mut self.flame_graph;
        if !panel.open || panel.visible_graph().is_none() || panel.inspection.is_some() {
            return;
        }
        let Some(loaded) = &mut panel.loaded else {
            return;
        };
        if let Action::Expanded(expanded) = action {
            if let Some(Source::Verified(verified)) = &mut loaded.report {
                verified.expanded = expanded;
            }
            return;
        }
        if panel.pending.is_some() {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let report_picker = |save| file_picker::Purpose::CaptureReport {
            capture: loaded.path.clone(),
            kind: file_picker::CaptureReportKind::CpuProfile,
            save,
        };
        let (purpose, task, status) = match action {
            Action::Save => {
                let Some(report) = capture_report(loaded) else {
                    return;
                };
                (
                    report_picker(true),
                    Task::Save(report.clone(), loaded.source()),
                    "Choosing where to save the CPU profile report…",
                )
            }
            Action::Verify => (
                report_picker(false),
                Task::Verify(loaded.source()),
                "Choosing a CPU profile report to verify…",
            ),
            Action::VerifyRaw => {
                let Some(Source::Verified(verified)) = &loaded.report else {
                    return;
                };
                if verified.report.raw_perf_data.is_none() {
                    return;
                }
                (
                    file_picker::Purpose::VerifyRawPerfData(verified.path.clone()),
                    Task::VerifyRaw(verified.report.clone()),
                    "Choosing a raw perf recording to verify…",
                )
            }
            Action::Expanded(_) => return,
        };
        let ticket = panel.begin(status);
        let rejected = message(ViewerAction::Finished(
            ticket.clone(),
            Err("CPU profile report worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    let Some(file) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    Ok(Some(ViewerOutcome::Report(task.run(file.path)?)))
                })()
                .map_err(|error| format!("{error:#}"));
                message(ViewerAction::Finished(ticket, result))
            },
            rejected,
        );
    }
}

pub(super) fn finish(panel: &mut Panel, result: Outcome) -> Option<(PathBuf, PathBuf)> {
    let loaded = panel.loaded.as_mut()?;
    let mut association = None;
    panel.status = Some(match result {
        Outcome::Saved(Ok(verified)) => {
            association = Some((loaded.path.clone(), verified.path.clone()));
            loaded.report = Some(Source::Verified(verified));
            "Saved CPU profile report".into()
        }
        Outcome::Saved(Err(error)) => {
            format!(
                "Saved CPU profile report · Could not verify it against the profile · {error:#}"
            )
        }
        Outcome::Verified(verified) => {
            let bytes = verified.report.folded.bytes;
            association = Some((loaded.path.clone(), verified.path.clone()));
            loaded.report = Some(Source::Verified(verified));
            format!("Folded profile matches report · {bytes} bytes verified")
        }
        Outcome::RawVerified { report, path } => {
            let Some(Source::Verified(verified)) = &mut loaded.report else {
                return None;
            };
            if !Arc::ptr_eq(&verified.report, &report) {
                return None;
            }
            verified.raw_path = Some(path);
            "Raw perf recording matches report".into()
        }
    });
    association
}

pub(super) fn capture_report(loaded: &Loaded) -> Option<&Arc<CpuProfileCaptureReport>> {
    loaded.capture.as_ref()?.summary.capture_report.as_ref()
}

fn send(action: Action) -> Message {
    message(ViewerAction::Report(action))
}

pub(super) fn fields(
    loaded: &Loaded,
    idle: bool,
    ctx: &ViewContext<TerminalApp>,
    fields: &mut Vec<KeyedView>,
) {
    if capture_report(loaded).is_some() {
        fields.push(KeyedView::new(
            "save-capture-report",
            Button::new()
                .is_enabled(idle)
                .on_click(ctx.callback(|_| send(Action::Save)))
                .content("Save capture report…"),
        ));
    }
    fields.push(KeyedView::new(
        "verify-capture-report",
        Button::new()
            .is_enabled(idle)
            .on_click(ctx.callback(|_| send(Action::Verify)))
            .content("Verify capture report…"),
    ));
    if let Some(Source::Unavailable(warning)) = &loaded.report {
        fields.push(text("capture-report-warning", warning));
    }
    if let Some(Source::Verified(verified)) = &loaded.report {
        let mut content = vec![
            KeyedView::new(
                "repeat-from-report",
                Button::new()
                    .is_enabled(idle && !verified.report.thread_only())
                    .on_click(ctx.callback(|_| {
                        message(ViewerAction::Capture(capture::Action::RepeatReport))
                    }))
                    .content("Repeat from report…"),
            ),
            KeyedView::new(
                "save-report-settings",
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(|_| {
                        message(ViewerAction::Capture(capture::Action::Settings(
                            capture::settings::Choice::SaveReport,
                        )))
                    }))
                    .content("Save settings…"),
            ),
        ];
        if verified.report.thread_only() {
            content.push(text(
                "thread-repeat",
                "To profile one thread again, select a current thread in SSH Health.",
            ));
        }
        if verified.report.raw_perf_data.is_some() {
            content.push(KeyedView::new(
                "verify-raw",
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(|_| send(Action::VerifyRaw)))
                    .content("Verify raw perf recording…"),
            ));
        }
        content.push(KeyedView::new(
            "details",
            ScrollViewer::new().max_height(176.0).content(
                StackPanel::new()
                    .spacing(4.0)
                    .keyed_children(verified.details()),
            ),
        ));
        fields.push(KeyedView::new(
            "capture-report",
            Expander::new()
                .automation_name("CPU profile capture report")
                .is_expanded(verified.expanded)
                .on_is_expanded_changed(ctx.callback(|expanded| send(Action::Expanded(expanded))))
                .slots([
                    SlotView::new(
                        ExpanderSlot::Header,
                        TextBlock::new().text("Capture report"),
                    ),
                    SlotView::new(
                        ExpanderSlot::Content,
                        StackPanel::new().spacing(6.0).keyed_children(content),
                    ),
                ]),
        ));
    }
}

impl Verified {
    fn details(&self) -> Vec<KeyedView> {
        let report = &self.report;
        let mut fields = vec![text(
            "report",
            format!("Report · {}", display_path(&self.path)),
        )];
        fields.extend(capture_fields(report));
        fields.extend([
            text(
                "totals",
                format!(
                    "{} · {} distinct stacks · {} unresolved frames",
                    super::sample_count(report.samples),
                    report.distinct_stacks,
                    report.unresolved_frames
                ),
            ),
            text(
                "folded-hash",
                format!("Folded SHA-256 {}", report.folded.sha256),
            ),
        ]);
        if let Some(raw) = &report.raw_perf_data {
            fields.push(text(
                "raw",
                if let Some(path) = &self.raw_path {
                    format!("Verified raw recording · {}", display_path(path))
                } else {
                    format!("Recorded raw file · {}", preview(&raw.file_name, 512))
                },
            ));
            fields.push(text(
                "raw-hash",
                format!("Raw SHA-256 {}", preview(&raw.sha256, 64)),
            ));
        } else if report.reviewed.raw_perf_data_requested {
            fields.push(text("raw", "Raw recording was requested"));
        }
        fields
    }
}

fn sampling_label(sampling: CpuProfileSampling<'_>) -> String {
    let unwind = match sampling.call_graph {
        CpuCallGraph::Fp => "Frame pointers",
        CpuCallGraph::Dwarf => "DWARF",
    };
    format!(
        "{} seconds · {} Hz · {unwind} · {}",
        sampling.seconds,
        sampling.frequency,
        preview(sampling.event, 64),
    )
}

pub(super) fn capture_fields(report: &CpuProfileCaptureReport) -> Vec<KeyedView> {
    let reviewed = &report.reviewed;
    let mut fields = vec![
        text(
            "endpoint",
            format!(
                "Recorded SSH {}@{}:{}",
                preview(&reviewed.user, 256),
                preview(&reviewed.host, 256),
                reviewed.port
            ),
        ),
        text(
            "host-key",
            format!("Host key {}", preview(&reviewed.host_key_fingerprint, 256)),
        ),
    ];
    match &reviewed.target {
        CpuProfileReportTarget::Process {
            process_name,
            process_start_ticks,
            options,
        } => {
            fields.push(text(
                "process",
                format!(
                    "PID {} · {} · start ticks {process_start_ticks}",
                    options.target_pid,
                    preview(process_name, 256)
                ),
            ));
            if let (Some(tid), Some(ticks)) = (options.target_tid, options.thread_start_ticks) {
                fields.push(text(
                    "thread",
                    format!("TID {tid} only · start ticks {ticks}"),
                ));
            }
        }
        CpuProfileReportTarget::Command {
            program,
            directory,
            options,
        } => {
            let arguments = serde_json::to_string(&options.arguments).unwrap_or_default();
            fields.extend([
                text(
                    "executable",
                    format!("Executable {}", preview(program, 512)),
                ),
                text(
                    "directory",
                    format!("Working directory {}", preview(directory, 512)),
                ),
                text(
                    "arguments",
                    format!("Arguments {}", preview(&arguments, 4096)),
                ),
            ]);
        }
    }
    fields.push(text("sampling", sampling_label(report.sampling())));
    if let Some(workload) = &report.workload {
        fields.push(text("outcome", workload.to_string()));
    } else if report.stopped_by_user {
        fields.push(text("outcome", "Stopped by request"));
    }
    fields
}

fn display_path(path: &Path) -> String {
    preview(&path.to_string_lossy(), 512)
}

fn preview(value: &str, limit: usize) -> String {
    let mut chars = value.chars();
    let mut shown = diagnostics::safe_text(&chars.by_ref().take(limit).collect::<String>());
    if chars.next().is_some() {
        shown.push('…');
    }
    shown
}
