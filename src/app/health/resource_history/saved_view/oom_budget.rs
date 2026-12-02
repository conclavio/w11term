use super::*;
use w11term::ssh::health::saved::{Outcome, history::format_sample_time};

const TITLE: &str = "OOM kill budget";
const LIMIT: &str = "Maximum OOM kills";
const SAVE: &str = "Save OOM budget report…";

pub enum BudgetAction {
    Expanded(bool),
    Limit(String),
    Save,
}

pub(in crate::app::health) struct Draft {
    expanded: bool,
    limit: String,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            expanded: false,
            limit: "0".into(),
        }
    }
}

impl Draft {
    pub(super) fn view(
        &self,
        evidence: &oom::Evidence,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let expand = visit.clone();
        let body =
            if self.expanded {
                let edit = visit.clone();
                StackPanel::new().spacing(5.0).children((
                    caption(LIMIT),
                    TextBox::new()
                        .automation_name(LIMIT)
                        .text(&self.limit)
                        .on_text_changed(ctx.callback(move |limit| {
                            message(edit.clone(), BudgetAction::Limit(limit))
                        })),
                    self.result(evidence, visit, export_idle, ctx),
                ))
            } else {
                View::empty()
            };
        Expander::new()
            .automation_name(TITLE)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(ctx.callback(move |expanded| {
                message(expand.clone(), BudgetAction::Expanded(expanded))
            }))
            .slots([
                SlotView::new(ExpanderSlot::Header, caption(TITLE)),
                SlotView::new(ExpanderSlot::Content, body),
            ])
    }

    fn limit(&self) -> Option<u64> {
        self.limit.trim().parse().ok()
    }

    fn result(
        &self,
        evidence: &oom::Evidence,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(limit) = self.limit() else {
            return caption("Enter a nonnegative whole number of OOM kills.").into();
        };
        let report = evidence.check(limit);
        let status = match report.outcome {
            Outcome::Passed => "OOM budget passed",
            Outcome::Exceeded => "OOM budget exceeded",
            Outcome::Inconclusive => "OOM budget inconclusive",
        };
        let details = match (report.observed_kills, report.reason) {
            (Some(kills), _) => format!("Observed OOM kills {kills} · Limit {limit}"),
            (_, Some(reason)) => reason.explanation().into(),
            _ => String::new(),
        };
        let span = evidence.span().map_or_else(View::empty, |[first, last]| {
            caption(&format!(
                "First sample {} · Last sample {}",
                format_sample_time(first),
                format_sample_time(last)
            ))
            .into()
        });
        let save = visit.clone();
        StackPanel::new().spacing(4.0).children((
            caption(status),
            caption(&details),
            span,
            Button::new()
                .automation_name(SAVE)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(export_idle)
                .on_click(ctx.callback(move |_| message(save.clone(), BudgetAction::Save)))
                .content(SAVE),
        ))
    }
}

fn message(visit: Arc<()>, action: BudgetAction) -> Message {
    Message::Health(Action::SavedHistoryOomBudget(visit, action))
}

impl TerminalApp {
    pub(in crate::app::health) fn saved_history_oom_budget(
        &mut self,
        visit: &Arc<()>,
        action: BudgetAction,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(saved::ViewState::History(State::Ready {
            visit: current,
            loaded,
            oom_budget,
            baseline_picker,
            ..
        })) = &mut self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(visit, current) {
            return;
        }
        match action {
            BudgetAction::Expanded(open) => oom_budget.expanded = open,
            BudgetAction::Limit(limit) => oom_budget.limit = limit,
            BudgetAction::Save => {
                if baseline_picker.is_none()
                    && let Some(limit) = oom_budget.limit()
                {
                    let report = loaded.oom.check(limit);
                    self.begin_text_export(
                        text_export::Subject::SshHealthOomBudget,
                        move |file| report.write(file),
                        ctx,
                    );
                }
            }
        }
    }
}
