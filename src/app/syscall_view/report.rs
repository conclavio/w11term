use super::capture::text;
use super::*;
use trace::{CaptureReportAttachment, CapturedThread};
use w11term::control::SyscallOptions;
use w11term::ssh::{SyscallCapture, SyscallCaptureReport};

pub enum Action {
    Expanded(TabId, bool),
    Save(TabId),
    Verify(TabId),
    Repeat(TabId),
    Finished(TabId, Arc<()>, Result<Option<Outcome>, String>),
}

pub enum Outcome {
    Saved(PathBuf),
    Verified(CaptureReportAttachment, Option<Vec<usize>>),
}

#[derive(Default)]
pub(super) struct ViewState {
    pub(super) capture: Option<Arc<SyscallCapture>>,
    pub(super) repeat_source: Option<Arc<Trace>>,
    expanded: bool,
}

impl TerminalApp {
    pub(super) fn syscall_report_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Expanded(id, expanded) => {
                if let Some(page) = self.syscall_page(id) {
                    page.report.expanded = expanded;
                }
            }
            Action::Save(id) => self.choose_syscall_report(id, true, ctx),
            Action::Verify(id) => self.choose_syscall_report(id, false, ctx),
            Action::Repeat(id) => {
                if self.tabs.active_id() != Some(id) {
                    return;
                }
                let source = self
                    .syscall_page(id)
                    .filter(|page| page.pending.is_none() && !page.capture.open)
                    .and_then(|page| {
                        let trace = page.loaded.clone()?;
                        let verified = trace.verified_capture_report();
                        let options = page.report.repeat_options(verified.as_ref())?.clone();
                        Some((trace, options))
                    });
                if let Some((original, options)) = source
                    && let Err(error) = self.repeat_syscall_capture(original, options, ctx)
                    && let Some(page) = self.syscall_page(id)
                {
                    page.status = Some(format!("{error:#}"));
                }
            }
            Action::Finished(id, ticket, result) => {
                let Some(page) = self.syscall_page(id) else {
                    return;
                };
                if !page.finish(&ticket) {
                    return;
                }
                match result {
                    Ok(Some(Outcome::Saved(path))) => {
                        page.status = Some(format!(
                            "Saved syscall capture report · {}",
                            safe_text(&path.display().to_string())
                        ));
                        if let Some(trace) = page.loaded.clone() {
                            self.remember_syscall_trace(&trace, Some(path), ctx);
                        }
                    }
                    Ok(Some(Outcome::Verified(report, visible))) => {
                        let (trace, bytes) = report.attach();
                        if let Some(visible) = visible {
                            // All indices, including a previously closed comparison,
                            // belong to the old grouping and task identities.
                            page.loaded = Some(trace.clone());
                            page.visible = visible;
                            page.descriptors = Default::default();
                            page.timing = Default::default();
                            page.comparison = Default::default();
                            page.evidence_event = None;
                            page.reset_position();
                        }
                        page.status = Some(format!(
                            "Trace file matches report · {bytes} bytes verified"
                        ));
                        self.remember_syscall_trace(&trace, None, ctx);
                    }
                    Ok(None) => {}
                    Err(error) => page.status = Some(error),
                }
            }
        }
    }

    fn choose_syscall_report(&mut self, id: TabId, save: bool, ctx: &ComponentContext<Self>) {
        if self.tabs.active_id() != Some(id) {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let Some(page) = self
            .syscall_page(id)
            .filter(|page| page.pending.is_none() && !page.capture.open)
        else {
            return;
        };
        let Some(trace) = page.loaded.as_ref().filter(|trace| trace.file_count() == 1) else {
            return;
        };
        let trace = trace.clone();
        let capture = if save {
            let Some(capture) = page.report.capture.as_ref() else {
                return;
            };
            Some(capture.clone())
        } else {
            None
        };
        let purpose = report_picker(&trace, save);
        let (filter, query) = page.applied_filter.clone();
        let ticket = page.begin("Choosing a syscall capture report file…");
        let rejected = send(super::Action::Report(Action::Finished(
            id,
            ticket.clone(),
            Err("Syscall capture report worker unavailable".into()),
        )));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    let Some(file) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    Ok(Some(if let Some(capture) = capture {
                        capture.save_report(&file.path)?;
                        Outcome::Saved(file.path)
                    } else {
                        let report = trace.prepare_capture_report(file.path)?;
                        let visible = (!Arc::ptr_eq(report.trace(), &trace))
                            .then(|| report.trace().filtered(filter, &query));
                        Outcome::Verified(report, visible)
                    }))
                })()
                .map_err(|error| format!("{error:#}"));
                send(super::Action::Report(Action::Finished(id, ticket, result)))
            },
            rejected,
        );
    }
}

impl ViewState {
    fn repeat_options<'a>(
        &'a self,
        verified: Option<&'a (PathBuf, Arc<SyscallCaptureReport>)>,
    ) -> Option<&'a SyscallOptions> {
        // Repeat clears process identities. Never silently turn a thread-only
        // recording into a draft for an entire process.
        let saved = verified.map(|(_, report)| &report.reviewed.options);
        if saved.is_some_and(|options| options.target_tid.is_some()) {
            return None;
        }
        self.capture
            .as_deref()
            .map(SyscallCapture::options)
            .or(saved)
            .filter(|options| options.target_tid.is_none())
    }

    pub(super) fn view(
        &self,
        id: TabId,
        trace: &Trace,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let verified = trace.verified_capture_report();
        let mut buttons = Vec::new();
        if self.capture.is_some() {
            buttons.push(KeyedView::new(
                "save",
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(move |_| send(super::Action::Report(Action::Save(id)))))
                    .content("Save capture report…"),
            ));
        }
        buttons.push(KeyedView::new(
            "verify",
            Button::new()
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| send(super::Action::Report(Action::Verify(id)))))
                .content("Verify capture report…"),
        ));
        let repeatable = self.repeat_options(verified.as_ref()).is_some();
        if repeatable {
            buttons.push(KeyedView::new(
                "repeat",
                Button::new()
                    .is_enabled(idle)
                    .on_click(
                        ctx.callback(move |_| send(super::Action::Report(Action::Repeat(id)))),
                    )
                    .content("Repeat capture…"),
            ));
        }
        let mut fields = vec![KeyedView::new(
            "actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .keyed_children(buttons),
        )];
        if !repeatable && (self.capture.is_some() || verified.is_some()) {
            fields.push(text(
                "thread-scope",
                "To trace one thread again, select its current PID and TID for a fresh review.",
            ));
        }
        if let Some((path, verified)) = &verified {
            fields.push(KeyedView::new(
                "details",
                ScrollViewer::new().max_height(176.0).content(
                    StackPanel::new()
                        .spacing(4.0)
                        .keyed_children(details(path, verified)),
                ),
            ));
        }
        KeyedView::new(
            "capture-report",
            Expander::new()
                .automation_name("Syscall capture report")
                .is_expanded(self.expanded)
                .on_is_expanded_changed(ctx.callback(move |expanded| {
                    send(super::Action::Report(Action::Expanded(id, expanded)))
                }))
                .slots([
                    SlotView::new(
                        ExpanderSlot::Header,
                        TextBlock::new().text("Capture report"),
                    ),
                    SlotView::new(
                        ExpanderSlot::Content,
                        StackPanel::new().spacing(6.0).keyed_children(fields),
                    ),
                ]),
        )
    }
}

pub(super) fn report_picker(trace: &Trace, save: bool) -> file_picker::Purpose {
    file_picker::Purpose::CaptureReport {
        capture: trace.first_path().to_owned(),
        kind: file_picker::CaptureReportKind::Syscall,
        save,
    }
}

pub(super) fn coverage_label(trace: &Trace, label: &str) -> Option<String> {
    let Some(outcome) = trace.capture_outcome() else {
        return trace.capture_report_warning().map(|warning| {
            format!(
                "{label} · Saved capture report could not be verified · {}",
                preview(&warning, 512)
            )
        });
    };
    let coverage = if outcome.command_exit_status.is_some() {
        "Complete"
    } else {
        "Partial"
    };
    let reason = capture::outcome_label(&outcome.stop_reason, outcome.command_exit_status);
    let mut summary = format!("{label} · {coverage} · {reason}");
    if let Some(thread) = outcome.thread_only {
        summary.push_str(&format!(" · {}", thread_label(thread)));
    }
    Some(summary)
}

fn thread_label(thread: CapturedThread) -> String {
    format!("PID {} · TID {} only", thread.pid, thread.tid)
}

fn details(path: &Path, report: &SyscallCaptureReport) -> Vec<KeyedView> {
    let reviewed = &report.reviewed;
    let options = &reviewed.options;
    let args = serde_json::to_string(&reviewed.strace_arguments).unwrap_or_default();
    vec![
        text(
            "report",
            format!("Report · {}", preview(&path.display().to_string(), 512)),
        ),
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
        text(
            "program",
            match (CapturedThread::from_report(report), options.target_pid) {
                (Some(thread), _) => format!(
                    "{} · {}\nStart ticks · Process {} · Thread {}",
                    thread_label(thread),
                    preview(&reviewed.program, 512),
                    thread.process_start_ticks,
                    thread.thread_start_ticks,
                ),
                (_, Some(pid)) => format!("PID {pid} · {}", preview(&reviewed.program, 512)),
                (_, None) => format!("Executable {}", preview(&reviewed.program, 512)),
            },
        ),
        text(
            "directory",
            format!("Working directory {}", preview(&reviewed.directory, 512)),
        ),
        text(
            "limits",
            format!(
                "{} seconds · {} MiB · {} bytes per string",
                options.seconds, options.max_mib, options.string_size
            ),
        ),
        text(
            "preset",
            format!("Capture preset {}", options.filter.label()),
        ),
        text(
            "outcome",
            capture::outcome_label(&report.stop_reason, report.command_exit_status),
        ),
        text("hash", format!("SHA-256 {}", report.sha256)),
        text("arguments", format!("strace {}", preview(&args, 4096))),
    ]
}

fn preview(value: &str, limit: usize) -> String {
    let mut chars = value.chars();
    let mut text = safe_text(&chars.by_ref().take(limit).collect::<String>());
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reopened_thread_report_cannot_repeat_as_a_whole_process() {
        let report: SyscallCaptureReport = serde_json::from_value(serde_json::json!({
            "schema_version": 1, "kind": "syscall-capture", "file_name": "trace.strace",
            "bytes": 42, "sha256": "a".repeat(64), "stop_reason": "detached",
            "reviewed": {
                "host": "example.test", "user": "test", "port": 22, "host_key_fingerprint": "fixture",
                "program": "/bin/worker", "directory": "/tmp", "strace_arguments": ["-p", "43"],
                "process_start_ticks": 700, "thread_start_ticks": 710,
                "options": {"target_pid": 42, "target_tid": 43, "seconds": 15,
                            "max_mib": 1, "string_size": 128, "filter": "all"}
            }
        }))
        .unwrap();
        let thread = CapturedThread::from_report(&report).unwrap();
        assert_eq!(thread_label(thread), "PID 42 · TID 43 only");
        let state = ViewState::default();
        let mut saved = (PathBuf::from("trace.json"), Arc::new(report));
        assert!(state.repeat_options(Some(&saved)).is_none());
        let review = &mut Arc::get_mut(&mut saved.1).unwrap().reviewed;
        review.options.target_tid = None;
        review.process_start_ticks = None;
        review.thread_start_ticks = None;
        assert!(state.repeat_options(Some(&saved)).is_some());
    }
}
