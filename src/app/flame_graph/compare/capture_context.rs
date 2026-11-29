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
