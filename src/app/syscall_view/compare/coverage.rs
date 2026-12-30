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
    Finished(TabId, usize, Arc<()>, Result<Option<VerifiedSide>, String>),
}

pub struct VerifiedSide {
    report: CaptureReportAttachment,
    rebuilt: Option<Box<RebuiltComparison>>,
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
                        Ok(Some(VerifiedSide { report, rebuilt })) => {
                            let (trace, bytes) = report.attach();
                            let mut status = format!(
                                "{} trace matches report · {bytes} bytes verified",
                                SIDES[side]
                            );
                            if let Some(rebuilt) = rebuilt {
                                let state = &mut page.comparison;
                                let mut pids = state.process_filter.applied();
                                if rebuilt.compare.validate_pids(pids).is_err() {
                                    pids[side] = None;
                                    state.process_filter.restore(pids);
                                    status.push_str(&format!(
                                        " · {} PID filter no longer matches and was cleared",
                                        SIDES[side]
                                    ));
                                }
                                if state.anchor.is_some() && rebuilt.anchor.is_none() {
                                    status
                                        .push_str(" · The timing reference is no longer available");
                                    if state.scope().time_window().is_some() {
                                        state.time_window_input.restore(None);
                                        status.push_str(" · Cleared the relative time window");
                                    }
                                }
                                state.compare = Some(rebuilt.compare);
                                state.aggregate = Default::default();
                                state.timing_picker = Default::default();
                                state.applied = rebuilt.applied;
                                state.anchor = rebuilt.anchor;
                                state.select(None);
                                state.filter(true);
                            }
                            page.status = Some(status);
                            self.remember_syscall_trace(&trace, None, ctx);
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
        let Some(compare) = page.comparison.compare.clone() else {
            return;
        };
        let Some(trace) = compare
            .traces()
            .get(side)
            .filter(|trace| trace.file_count() == 1)
            .cloned()
        else {
            return;
        };
        let purpose = report_picker(&trace, false);
        let filter = page
            .comparison
            .applied
            .as_ref()
            .map(|filter| filter.spec.clone());
        let reference = page.comparison.anchor_sources();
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
                    let report = trace.prepare_capture_report(file.path)?;
                    // A newly attributed thread can change pairing and row indices.
                    // Do the expensive work here before publishing either change.
                    let rebuilt = (!Arc::ptr_eq(report.trace(), &trace)).then(|| {
                        let mut traces = compare.traces().clone();
                        traces[side] = report.trace().clone();
                        let [working, failing] = traces;
                        let compare = Arc::new(Comparison::build_with_timing(
                            working,
                            failing,
                            compare.timing_thresholds(),
                        ));
                        let anchor = reference
                            .and_then(|sources| compare.timing_anchor_for_sources(sources));
                        let applied = filter.and_then(|mut filter| {
                            // Do not silently reinterpret an anchored interval as
                            // elapsed time since trace start after re-pairing.
                            if reference.is_some() && anchor.is_none() {
                                filter.window = None;
                            }
                            (!filter.is_empty()).then(|| filter.search(&compare, anchor))
                        });
                        Box::new(RebuiltComparison {
                            compare,
                            applied,
                            anchor,
                            selection: None,
                            swapped: false,
                        })
                    });
                    Ok(Some(VerifiedSide { report, rebuilt }))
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
