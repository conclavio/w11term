//! A check covers the ordered reports, independently of the current list filter.
use super::*;
use std::io::Write;
use w11term::ssh::health::saved::Outcome as VerdictOutcome;
use w11term::triage_comparison::{Budget, VerdictRow};

const PAGE: usize = 4;

pub struct Verdict {
    settings: PathBuf,
    outcome: VerdictOutcome,
    rows: Vec<VerdictRow>,
    json: Vec<u8>,
}

impl Verdict {
    fn evaluate(model: &TriageComparison, settings: PathBuf) -> anyhow::Result<Self> {
        let budgets = Budget::load_settings(&settings)?;
        let report = model.check(&budgets);
        let mut json = Vec::new();
        report.write(&mut json)?;
        Ok(Self {
            settings,
            outcome: report.outcome,
            rows: model.verdict_rows(&report),
            json,
        })
    }
}

pub(super) struct Review {
    verdict: Arc<Verdict>,
    start: usize,
    original: Option<Position>,
}

// Keep the original model so going Back does not need a second parse of a
// large device or process list. The two peak intervals can be different.
struct Position {
    model: Arc<TriageComparison>,
    visit: Arc<()>,
    filter: Filter,
    selected: Option<usize>,
    interval: Option<usize>,
    intervals_expanded: bool,
    columns_expanded: bool,
}

impl Comparison {
    pub(in crate::app::triage) fn set_budgets(&mut self, verdict: Arc<Verdict>) {
        self.budgets = Some(Review {
            verdict,
            start: 0,
            original: None,
        });
    }

    pub(in crate::app::triage) fn inspecting_budget(&self) -> bool {
        self.budgets.as_ref().is_some_and(|r| r.original.is_some())
    }

    pub(in crate::app::triage) fn return_to_budgets(&mut self) -> bool {
        let Some(saved) = self.budgets.as_mut().and_then(|r| r.original.take()) else {
            return false;
        };
        self.model = saved.model;
        self.visit = saved.visit;
        self.filter = saved.filter;
        self.selected = saved.selected;
        self.selected_interval = saved.interval;
        self.intervals_expanded = saved.intervals_expanded;
        self.columns_expanded = saved.columns_expanded;
        self.column_feedback = None;
        self.refresh_visible();
        true
    }
}

pub enum Request {
    Check(Arc<TriageComparison>),
    Save(Arc<Verdict>),
    Show(Arc<Verdict>, usize),
    Inspect(Arc<Verdict>, usize),
    Dismiss(Arc<Verdict>),
}

fn send(request: Request) -> Message {
    message(Action::ComparisonBudget(request))
}

pub(super) fn check(model: Arc<TriageComparison>, ctx: &ViewContext<TerminalApp>) -> Callback<()> {
    ctx.callback(move |_| send(Request::Check(model.clone())))
}

impl Panel {
    pub(in crate::app::triage) fn budget_request(
        &mut self,
        request: Request,
        owner: usize,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(view) = &mut self.comparison else {
            return;
        };
        if let Request::Check(model) = request {
            if Arc::ptr_eq(&model, &view.model) {
                self.run_budget_picker(owner, model, None, ctx);
            }
            return;
        }
        let Some(review) = &mut view.budgets else {
            return;
        };
        if review.original.is_some() {
            return;
        }
        match request {
            Request::Save(result) if Arc::ptr_eq(&result, &review.verdict) => {
                let model = view.model.clone();
                self.run_budget_picker(owner, model, Some(result), ctx);
            }
            Request::Show(result, start)
                if Arc::ptr_eq(&result, &review.verdict)
                    && start < result.rows.len()
                    && start.is_multiple_of(PAGE) =>
            {
                review.start = start;
            }
            Request::Inspect(result, index)
                if Arc::ptr_eq(&result, &review.verdict)
                    && (review.start..review.start + PAGE).contains(&index) =>
            {
                if let Some((scope, row)) = result.rows.get(index).and_then(|r| r.target) {
                    review.original = Some(Position {
                        model: view.model.clone(),
                        visit: std::mem::take(&mut view.visit),
                        filter: view.filter.clone(),
                        selected: view.selected,
                        interval: view.selected_interval,
                        intervals_expanded: view.intervals_expanded,
                        columns_expanded: view.columns_expanded,
                    });
                    view.intervals_expanded = false;
                    view.column_feedback = None;
                    self.focus_change(scope, row, None, true);
                }
            }
            Request::Dismiss(result) if Arc::ptr_eq(&result, &review.verdict) => {
                view.budgets = None
            }
            _ => {}
        }
    }

    fn run_budget_picker(
        &mut self,
        owner: usize,
        model: Arc<TriageComparison>,
        save: Option<Arc<Verdict>>,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let ticket = self.begin(if save.is_some() {
            "Saving budget verdict…"
        } else {
            "Checking comparison budgets…"
        });
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("Budget worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    let purpose = match &save {
                        Some(verdict) => {
                            file_picker::Purpose::SaveTriageBudget(verdict.settings.clone())
                        }
                        None => file_picker::Purpose::CheckTriageBudget(
                            model.after_path().map(PathBuf::from),
                        ),
                    };
                    let Some(file) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    if let Some(verdict) = save {
                        w11term::transcript::save_with(&file.path, false, |output| {
                            output.write_all(&verdict.json)
                        })?;
                        return Ok(Some(Outcome::SavedBudgetVerdict));
                    }
                    let verdict = Verdict::evaluate(&model, file.path)?;
                    Ok(Some(Outcome::CheckedBudgets(model, Arc::new(verdict))))
                })()
                .map_err(|error| format!("{error:#}"));
                message(Action::Finished(ticket, result))
            },
            rejected,
        );
    }
}

impl Review {
    pub(super) fn fields(&self, idle: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        if self.original.is_some() {
            return vec![];
        }
        let verdict = &self.verdict;
        let tool = |name: &str, glyph: &str, command: fn(Arc<Verdict>) -> Request| {
            let result = verdict.clone();
            title_tools::toolbar_button(
                name,
                glyph,
                idle,
                ctx.callback(move |_| send(command(result.clone()))),
            )
        };
        let mut fields = vec![
            KeyedView::new(
                "budget-verdict",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        TextBlock::new()
                            .text(format!("Budget verdict · {}", verdict.outcome.label()))
                            .text_wrapping(TextWrapping::Wrap)
                            .vertical_alignment(VerticalAlignment::Center),
                        StackPanel::new()
                            .grid_column(1)
                            .orientation(Orientation::Horizontal)
                            .children((
                                tool("Save budget verdict…", "\u{e74e}", Request::Save),
                                tool("Dismiss budget results", "\u{e711}", Request::Dismiss),
                            )),
                    )),
            ),
            detail(
                "budget-source",
                display_output(&format!("Budget settings · {}", verdict.settings.display())),
            ),
        ];
        let end = (self.start + PAGE).min(verdict.rows.len());
        for index in self.start..end {
            let row = &verdict.rows[index];
            let result = verdict.clone();
            let description = match row.observed {
                Some(n) => format!("{n} {} · limit {} {}", row.unit, row.maximum, row.unit),
                None => format!(
                    "{} · limit {} {}",
                    row.reason.unwrap_or("Evidence unavailable"),
                    row.maximum,
                    row.unit
                ),
            };
            let label = display_output(&format!(
                "{} · {}\n{description}",
                row.outcome.label(),
                row.label
            ));
            fields.push(KeyedView::new(
                format!("budget-{index}"),
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(6.)
                    .children((
                        TextBlock::new()
                            .text(label)
                            .text_wrapping(TextWrapping::Wrap),
                        title_tools::button(&format!("Inspect budget {}", index + 1))
                            .grid_column(1)
                            .is_enabled(idle && row.target.is_some())
                            .on_click(
                                ctx.callback(move |_| {
                                    send(Request::Inspect(result.clone(), index))
                                }),
                            )
                            .content(FontIcon::new().glyph("\u{e8a5}"))
                            .tooltip_with(title_tools::below(if row.target.is_some() {
                                "Inspect the source readings"
                            } else {
                                "No source reading was captured"
                            })),
                    )),
            ));
        }
        if verdict.rows.len() > PAGE {
            let page = |name: &str, glyph: &str, start: usize| {
                let result = verdict.clone();
                title_tools::toolbar_button(
                    name,
                    glyph,
                    idle && start != self.start && start < result.rows.len(),
                    ctx.callback(move |_| send(Request::Show(result.clone(), start))),
                )
            };
            fields.push(KeyedView::new(
                "budget-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.)
                    .children((
                        page(
                            "Previous budgets",
                            "\u{e76b}",
                            self.start.saturating_sub(PAGE),
                        ),
                        TextBlock::new()
                            .text(format!(
                                "{}–{end} of {} limits",
                                self.start + 1,
                                verdict.rows.len()
                            ))
                            .vertical_alignment(VerticalAlignment::Center),
                        page("Next budgets", "\u{e76c}", self.start + PAGE),
                    )),
            ));
        }
        fields
    }
}
