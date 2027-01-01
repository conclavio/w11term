use super::{Action, ProfileSide};
use crate::app::flame_graph::{Action as ViewerAction, message, report, text};
use crate::app::*;
use w11term::ssh::CpuProfileCaptureReport;

#[derive(Clone)]
pub(super) struct Context {
    pub(super) reports: [Option<report::Source>; 2],
    pub(super) expanded: bool,
}

impl Context {
    pub(super) fn new(reports: [Option<report::Source>; 2]) -> Self {
        let expanded = reports.iter().any(Option::is_some);
        Self { reports, expanded }
    }

    pub(super) fn write_review(&self, output: &mut String) {
        use std::fmt::Write as _;
        use w11term::{control::CpuCallGraph, ssh::CpuProfileReportTarget};
        let reports = self
            .reports
            .each_ref()
            .map(|source| source.as_ref().and_then(report::Source::details));
        output.push_str("\nSampling context\n");
        if reports.iter().all(Option::is_none) {
            output.push_str("No capture reports available. Sampling settings and workload comparability are unknown.\n");
            return;
        }
        for (side, report) in ["Before", "After"].into_iter().zip(reports) {
            let Some(report) = report else {
                let _ = writeln!(output, "{side} · Capture report unavailable");
                continue;
            };
            let sampling = report.sampling();
            let mode = match report.reviewed.target {
                CpuProfileReportTarget::Process { .. } if report.thread_only() => "Single thread",
                CpuProfileReportTarget::Process { .. } => "Process",
                CpuProfileReportTarget::Command { .. } => "Command",
            };
            let unwind = match sampling.call_graph {
                CpuCallGraph::Fp => "frame pointers",
                CpuCallGraph::Dwarf => "DWARF",
            };
            // A report may contain arbitrary strings. Even the event field
            // is untrusted. Only name the built-in sampler.
            let event = match sampling.event {
                "cpu-clock:u" => "cpu-clock:u",
                _ => "event name withheld",
            };
            let _ = write!(
                output,
                "{side} · {mode} · Requested {} s at {} Hz · {unwind} · {event} · {} unresolved frames",
                sampling.seconds, sampling.frequency, report.unresolved_frames
            );
            if let Some(outcome) = &report.workload {
                let _ = write!(output, " · {outcome}");
            } else if report.stopped_by_user {
                output.push_str(" · Stopped by request");
            }
            output.push('\n');
        }
        if let [Some(before), Some(after)] = reports {
            let _ = writeln!(output, "{}", compare_sampling(before, after));
        }
        output.push_str("Requested durations are not measured runtimes. Matching settings alone do not establish comparable workloads.\n");
    }

    pub(super) fn view(&self, idle: bool, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        let mut fields = Vec::new();
        let reports = self.reports.each_ref().map(Option::as_ref);
        if let [Some(before), Some(after)] =
            reports.map(|source| source.and_then(report::Source::details))
        {
            fields.push(text("sampling-comparison", compare_sampling(before, after)));
        }
        for (side, key, title, button) in [
            (
                ProfileSide::Before,
                "before",
                "Before capture",
                "Verify Before report…",
            ),
            (
                ProfileSide::After,
                "after",
                "After capture",
                "Verify After report…",
            ),
        ] {
            let mut details = vec![
                text("side", title),
                KeyedView::new(
                    "verify-report",
                    Button::new()
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| {
                            message(ViewerAction::Compare(Action::VerifyReport(side)))
                        }))
                        .content(button),
                ),
            ];
            if let Some(report::Source::Unavailable(warning)) = reports[side.index()] {
                details.push(text("report-warning", warning));
            } else if let Some(report) = reports[side.index()].and_then(report::Source::details) {
                details.push(KeyedView::new(
                    "capture-details",
                    ScrollViewer::new().max_height(146.0).content(
                        StackPanel::new()
                            .spacing(4.0)
                            .keyed_children(report::capture_fields(report)),
                    ),
                ));
            } else {
                details.push(text("no-report", "Capture report unavailable"));
            }
            fields.push(KeyedView::new(
                key,
                StackPanel::new().spacing(4.0).keyed_children(details),
            ));
        }
        KeyedView::new(
            "compare-capture-settings",
            Expander::new()
                .automation_name("CPU comparison capture settings")
                .is_expanded(self.expanded)
                .on_is_expanded_changed(ctx.callback(|expanded| {
                    message(ViewerAction::Compare(Action::CaptureSettingsExpanded(
                        expanded,
                    )))
                }))
                .slots([
                    SlotView::new(
                        ExpanderSlot::Header,
                        TextBlock::new().text("Capture settings"),
                    ),
                    SlotView::new(
                        ExpanderSlot::Content,
                        StackPanel::new().spacing(8.0).keyed_children(fields),
                    ),
                ]),
        )
    }
}

fn compare_sampling(before: &CpuProfileCaptureReport, after: &CpuProfileCaptureReport) -> String {
    let changed = before.sampling().differences(&after.sampling());
    if changed.is_empty() {
        "Sampling settings match".into()
    } else {
        let names: Vec<_> = changed.iter().map(ToString::to_string).collect();
        format!("Sampling settings differ · {}", names.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_thread_and_a_whole_process_are_different_sampling_scopes() {
        let process = serde_json::json!({
            "schema_version":1,"kind":"cpu-profile-capture","samples":5,"distinct_stacks":2,
            "unresolved_frames":0,"stopped_by_user":false,
            "folded":{"file_name":"a.folded","bytes":18,"sha256":"a".repeat(64)},
            "reviewed":{"host":"private","user":"private","port":22,"host_key_fingerprint":"private",
                "event":"cpu-clock:u", "raw_perf_data_requested":false,
                "target":{"mode":"process","process_name":"private","process_start_ticks":87,
                          "options":{"target_pid":8711,"seconds":3,"frequency":71,"call_graph":"fp"}}
            }
        });
        let mut thread = process.clone();
        thread["reviewed"]["target"]["options"]["target_tid"] = 8712.into();
        thread["reviewed"]["target"]["options"]["thread_start_ticks"] = 89.into();
        let before = serde_json::from_value(process).unwrap();
        let after = serde_json::from_value(thread).unwrap();
        assert_eq!(
            compare_sampling(&before, &after),
            "Sampling settings differ · thread scope"
        );
        let context = Context::new(
            [before, after].map(|report| Some(report::Source::Captured(Arc::new(report)))),
        );
        let mut text = String::new();
        context.write_review(&mut text);
        assert!(text.contains("After · Single thread"));
        assert!(!text.contains("private") && !text.contains("8712"));
    }

    #[test]
    fn one_sided_review_omits_untrusted_fields_and_reports_the_workload_result() {
        let report:CpuProfileCaptureReport = serde_json::from_value(serde_json::json!({
            "schema_version":1,"kind":"cpu-profile-capture","samples":5,"distinct_stacks":2,
            "unresolved_frames":14,"stopped_by_user":false,
            "folded":{"file_name":"private.folded","bytes":18,"sha256":"a".repeat(64)},
            "reviewed":{"host":"private-host","user":"private-user","port":22,"host_key_fingerprint":"private-fingerprint",
                "event":"private event\n[stack:99]", "raw_perf_data_requested":false,
                "target":{"mode":"command","program":"private-program","directory":"/private","options":{
                    "program":"private-program","arguments":["private-token"],"directory":"/private","seconds":3,"frequency":71,"call_graph":"dwarf"
                }}
            },
            "workload":{"status":"exited","code":17}
        })).unwrap();
        let context = Context::new([
            Some(report::Source::Unavailable("private path".into())),
            Some(report::Source::Captured(Arc::new(report))),
        ]);
        let mut text = String::new();
        context.write_review(&mut text);
        assert!(text.contains("Before · Capture report unavailable"));
        assert!(text.contains("After · Command · Requested 3 s at 71 Hz · DWARF"));
        assert!(text.contains("14 unresolved frames · Command exited with status 17"));
        assert!(!text.contains("private") && !text.contains("[stack:99]"));
        assert!(!text.contains("Sampling settings"));
    }
}
