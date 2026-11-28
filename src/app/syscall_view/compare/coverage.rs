use super::super::report::{coverage_label, report_picker};
use super::*;
use trace::CaptureReportAttachment;

const SIDES: [&str; 2] = ["Working", "Failing"];
const VERIFY: [&str; 2] = [
    "Verify working capture report…",
    "Verify failing capture report…",
];

pub enum Action {
    Expanded(TabId, bool),
    Verify(TabId, usize),
    Finished(
        TabId,
        usize,
        Arc<()>,
        Result<Option<CaptureReportAttachment>, String>,
    ),
}

fn event(action: Action) -> Message {
    message(super::Action::Coverage(action))
}

impl TerminalApp {
    pub(super) fn syscall_coverage_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Expanded(tab, expanded) => {
                if let Some(state) = self.comparison_input(tab) {
                    state.coverage_expanded = expanded;
                }
            }
            Action::Verify(tab, side) => self.verify_comparison_capture(tab, side, ctx),
            Action::Finished(tab, side, ticket, result) => {
                if let Some(page) = self.syscall_page(tab)
                    && page.finish(&ticket)
                {
                    match result {
                        Ok(Some(report)) => {
                            page.status = Some(format!(
                                "{} trace matches report · {} bytes verified",
                                SIDES[side],
                                report.attach()
                            ));
                            if let Some(trace) = page
                                .comparison
                                .compare
                                .as_ref()
                                .and_then(|compare| compare.traces().get(side))
                                .cloned()
                            {
                                self.remember_syscall_trace(&trace, None, ctx);
                            }
                        }
                        Ok(None) => {}
                        Err(error) => page.status = Some(error),
                    }
                }
            }
        }
    }

    fn verify_comparison_capture(&mut self, tab: TabId, side: usize, ctx: &ComponentContext<Self>) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let Some(page) = self.syscall_page(tab).filter(|page| {
            page.comparison.open && !page.comparison.aggregate.open && page.pending.is_none()
        }) else {
            return;
        };
        let Some(trace) = page
            .comparison
            .compare
            .as_ref()
            .and_then(|compare| compare.traces().get(side))
            .filter(|trace| trace.file_count() == 1)
            .cloned()
        else {
            return;
        };
        let purpose = report_picker(&trace, false);
        let ticket = page.begin("Choosing a syscall capture report file…");
        let rejected = event(Action::Finished(
            tab,
            side,
            ticket.clone(),
            Err("Syscall capture report worker unavailable".into()),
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
                    Ok(Some(trace.prepare_capture_report(file.path)?))
                })()
                .map_err(|error| format!("{} capture report · {error:#}", SIDES[side]));
                event(Action::Finished(tab, side, ticket, result))
            },
            rejected,
        );
    }
}

pub(super) fn notices(compare: &Comparison) -> Option<KeyedView> {
    let entries: Vec<_> = compare
        .traces()
        .iter()
        .enumerate()
        .filter_map(|(side, trace)| {
            let label = format!("{} capture", SIDES[side]);
            let text = coverage_label(trace, &label)?;
            Some(KeyedView::new(
                SIDES[side],
                TextBlock::new()
                    .grid_column(side as i32)
                    .text_wrapping(TextWrapping::Wrap)
                    .text(text),
            ))
        })
        .collect();
    (!entries.is_empty()).then(|| {
        KeyedView::new(
            "comparison-coverage",
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
                .column_spacing(8.0)
                .keyed_children(entries),
        )
    })
}

pub(super) fn preset_notice(compare: &Comparison) -> Option<String> {
    let mismatch = compare.capture_preset_mismatch()?;
    Some(format!(
        "Different capture presets · Working {} · Failing {}",
        mismatch.working.label(),
        mismatch.failing.label(),
    ))
}

impl ViewState {
    pub(super) fn capture_reports(
        &self,
        tab: TabId,
        compare: &Comparison,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let fields: Vec<_> = compare
            .traces()
            .iter()
            .enumerate()
            .filter(|(_, trace)| trace.file_count() == 1)
            .map(|(side, _)| {
                KeyedView::new(
                    SIDES[side],
                    Button::new()
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| event(Action::Verify(tab, side))))
                        .content(VERIFY[side]),
                )
            })
            .collect();
        (!fields.is_empty()).then(|| {
            KeyedView::new(
                "comparison-capture-reports",
                Expander::new()
                    .automation_name("Syscall comparison capture reports")
                    .is_expanded(self.coverage_expanded)
                    .on_is_expanded_changed(
                        ctx.callback(move |expanded| event(Action::Expanded(tab, expanded))),
                    )
                    .slots([
                        SlotView::new(
                            ExpanderSlot::Header,
                            TextBlock::new().text("Capture reports"),
                        ),
                        SlotView::new(
                            ExpanderSlot::Content,
                            StackPanel::new().spacing(6.0).keyed_children(fields),
                        ),
                    ]),
            )
        })
    }
}
