//! A check covers the ordered reports, independently of the current list filter.
use super::*;
use std::io::Write;
use w11term::ssh::health::saved::Outcome as VerdictOutcome;
use w11term::triage_comparison::{Budget, VerdictRow};

mod editor;
pub(super) use editor::Editor;

const PAGE: usize = 4;

pub struct Verdict {
    identity: Arc<()>,
    limits: Vec<Budget>,
    outcome: VerdictOutcome,
    rows: Vec<VerdictRow>,
    json: Vec<u8>,
}

impl Verdict {
    pub(in crate::app::triage) fn evaluate(
        model: &TriageComparison,
        budgets: Vec<Budget>,
    ) -> anyhow::Result<Self> {
        let report = model.check(&budgets);
        let mut json = Vec::new();
        report.write(&mut json)?;
        Ok(Self {
            identity: Arc::new(()),
            outcome: report.outcome,
            rows: model.verdict_rows(&report),
            json,
            limits: budgets,
        })
    }
}

pub(super) struct Review {
    verdict: Arc<Verdict>,
    settings: Settings,
    start: usize,
    original: Option<Position>,
}

pub(in crate::app::triage) enum Settings {
    Unsaved,
    File(PathBuf),
    Embedded,
}

impl From<Option<PathBuf>> for Settings {
    fn from(path: Option<PathBuf>) -> Self {
        path.map_or(Self::Unsaved, Self::File)
    }
}

impl Settings {
    fn path(&self) -> Option<PathBuf> {
        match self {
            Self::File(path) => Some(path.clone()),
            _ => None,
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Unsaved => "Unsaved budget settings · Save settings to reuse these limits".into(),
            Self::File(path) => display_output(&format!("Budget settings · {}", path.display())),
            Self::Embedded => "Budget settings · Included in bundle".into(),
        }
    }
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
    pub(in crate::app::triage) fn open_bundle(path: &std::path::Path) -> anyhow::Result<Self> {
        let (model, filter, limits) = TriageComparison::load_bundle_with_budgets(path)?;
        let mut view = Self::restore(model, filter);
        if let Some(limits) = limits {
            // A bundle contains inputs only. Always evaluate against the loaded pair.
            let verdict = Verdict::evaluate(&view.model, limits)?;
            view.set_budgets(Arc::new(verdict), Settings::Embedded);
        }
        Ok(view)
    }

    fn current_verdict(&self, verdict: &Arc<Verdict>) -> bool {
        self.budgets.as_ref().is_some_and(|review| {
            review.original.is_none() && Arc::ptr_eq(verdict, &review.verdict)
        })
    }

    pub(in crate::app::triage) fn bundle_limits(
        &self,
        verdict: &Arc<Verdict>,
    ) -> Option<Vec<Budget>> {
        self.current_verdict(verdict)
            .then(|| verdict.limits.clone())
    }

    pub(super) fn matches_budget(&self, source: &Source) -> bool {
        self.budgets
            .as_ref()
            .is_some_and(|review| source.matches(&review.verdict.identity, self.swapped))
    }

    pub(in crate::app::triage) fn budget_preview(
        &self,
        verdict: &Arc<Verdict>,
    ) -> Option<(String, Source)> {
        if !self.current_verdict(verdict) {
            return None;
        }
        let mut preview = format!(
            "Linux performance budget verdict · {}\n\
             {} limits in settings order, independent of the comparison filter.\n\
             Resource numbers are anonymous aliases within this review. A process group uses command and UID, with the peak of a single PID. Summary peaks can belong to different resources. Peaks need not coincide.\n\
             Limits are inclusive. Observed is the change in the checked direction, floored at zero. pp means percentage points. Inconclusive means the comparison could not be made.\n\n",
            verdict.outcome.label(),
            verdict.rows.len(),
        );
        let source = Source::budget(&verdict.identity, self.swapped, &mut preview, &verdict.rows);
        Some((preview, source))
    }

    pub(in crate::app::triage) fn set_budgets(
        &mut self,
        verdict: Arc<Verdict>,
        settings: Settings,
    ) {
        let index = self.editor.take().map_or(0, |edit| edit.index);
        self.budgets = Some(Review {
            start: index.min(verdict.rows.len().saturating_sub(1)) / PAGE * PAGE,
            verdict,
            settings,
            original: None,
        });
    }

    pub(in crate::app::triage) fn settings_saved(&mut self, result: &Arc<Verdict>, path: PathBuf) {
        if let Some(review) = &mut self.budgets
            && Arc::ptr_eq(&review.verdict, result)
        {
            review.settings = Settings::File(path);
        }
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
    SaveSettings(Arc<Verdict>),
    Edit(Arc<[usize]>, usize),
    Revise(Arc<Verdict>, usize),
    Type(Arc<()>, String),
    UseObserved(Arc<()>),
    Apply(Arc<()>),
    Remove(Arc<()>),
    Show(Arc<Verdict>, usize),
    Inspect(Arc<Verdict>, usize),
    Dismiss(Arc<Verdict>),
}

enum Task {
    Check,
    Apply(Vec<Budget>),
    SaveVerdict(Arc<Verdict>, Option<PathBuf>),
    SaveSettings(Arc<Verdict>, Option<PathBuf>),
}

fn send(request: Request) -> Message {
    message(Action::ComparisonBudget(request))
}

pub(super) fn check(model: Arc<TriageComparison>, ctx: &ViewContext<TerminalApp>) -> Callback<()> {
    ctx.callback(move |_| send(Request::Check(model.clone())))
}

impl Panel {
    // A citation can point to a different page or scope. Save the original
    // position only on the first jump so Back always returns to the verdict.
    pub(in crate::app) fn inspect_budget(&mut self, index: usize) {
        let Some(view) = &mut self.comparison else {
            return;
        };
        let Some(review) = &mut view.budgets else {
            return;
        };
        let Some((scope, row)) = review.verdict.rows.get(index).and_then(|r| r.target) else {
            return;
        };
        if review.original.is_none() {
            review.original = Some(Position {
                model: view.model.clone(),
                visit: std::mem::take(&mut view.visit),
                filter: view.filter.clone(),
                selected: view.selected,
                interval: view.selected_interval,
                intervals_expanded: view.intervals_expanded,
                columns_expanded: view.columns_expanded,
            });
        }
        view.intervals_expanded = false;
        view.column_feedback = None;
        self.focus_change(scope, row, None, true);
    }

    pub(in crate::app::triage) fn budget_request(
        &mut self,
        request: Request,
        owner: usize,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(view) = &mut self.comparison else {
            return;
        };
        if let Some(edit) = &mut view.editor {
            match request {
                Request::Type(token, text) if Arc::ptr_eq(&token, &edit.token) => edit.text = text,
                Request::UseObserved(token) if Arc::ptr_eq(&token, &edit.token) => {
                    edit.use_observed()
                }
                Request::Apply(token) if Arc::ptr_eq(&token, &edit.token) => {
                    if let Ok(limits) = edit.updated() {
                        let model = view.model.clone();
                        self.run_budget_task(owner, model, Task::Apply(limits), ctx);
                    }
                }
                Request::Remove(token) if Arc::ptr_eq(&token, &edit.token) => {
                    if let Some(remaining) = edit.without_limit() {
                        if remaining.is_empty() {
                            view.editor = None;
                            view.budgets = None;
                        } else {
                            let model = view.model.clone();
                            self.run_budget_task(owner, model, Task::Apply(remaining), ctx);
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        match request {
            Request::Check(model) if Arc::ptr_eq(&model, &view.model) => {
                self.run_budget_task(owner, model, Task::Check, ctx);
                return;
            }
            Request::Edit(page, index) => {
                view.start_edit(&page, index, ctx);
                return;
            }
            _ => {}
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
                let task = Task::SaveVerdict(result, review.settings.path());
                self.run_budget_task(owner, model, task, ctx);
            }
            Request::SaveSettings(result) if Arc::ptr_eq(&result, &review.verdict) => {
                let model = view.model.clone();
                let task = Task::SaveSettings(result, review.settings.path());
                self.run_budget_task(owner, model, task, ctx);
            }
            Request::Show(result, start)
                if Arc::ptr_eq(&result, &review.verdict)
                    && start < result.rows.len()
                    && start.is_multiple_of(PAGE) =>
            {
                review.start = start;
            }
            Request::Revise(result, index)
                if Arc::ptr_eq(&result, &review.verdict)
                    && (review.start..review.start + PAGE).contains(&index) =>
            {
                view.editor = Editor::from_verdict(result, index);
            }
            Request::Inspect(result, index)
                if Arc::ptr_eq(&result, &review.verdict)
                    && (review.start..review.start + PAGE).contains(&index) =>
            {
                self.inspect_budget(index);
            }
            Request::Dismiss(result) if Arc::ptr_eq(&result, &review.verdict) => {
                view.budgets = None
            }
            _ => {}
        }
    }

    fn run_budget_task(
        &mut self,
        owner: usize,
        model: Arc<TriageComparison>,
        task: Task,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let ticket = self.begin(match task {
            Task::SaveVerdict(..) => "Saving budget verdict…",
            Task::SaveSettings(..) => "Saving budget settings…",
            _ => "Checking comparison budgets…",
        });
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("Budget worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    let after = || model.after_path().map(PathBuf::from);
                    let pick = |purpose| -> anyhow::Result<_> {
                        Ok(file_picker::pick(owner, purpose)?.filter(|_| !scope.is_cancelled()))
                    };
                    let (limits, settings) = match task {
                        Task::Apply(limits) => (limits, None),
                        Task::Check => {
                            let Some(file) =
                                pick(file_picker::Purpose::CheckTriageBudget(after()))?
                            else {
                                return Ok(None);
                            };
                            (Budget::load_settings(&file.path)?, Some(file.path))
                        }
                        Task::SaveVerdict(result, path) => {
                            let Some(file) =
                                pick(file_picker::Purpose::SaveTriageBudget(path.or_else(after)))?
                            else {
                                return Ok(None);
                            };
                            w11term::transcript::save_with(&file.path, false, |output| {
                                output.write_all(&result.json)
                            })?;
                            return Ok(Some(Outcome::SavedBudgetVerdict));
                        }
                        Task::SaveSettings(result, path) => {
                            let json = Budget::settings_json(&result.limits)?;
                            let Some(file) = pick(file_picker::Purpose::SaveTriageBudgetSettings(
                                path.or_else(after),
                            ))?
                            else {
                                return Ok(None);
                            };
                            w11term::transcript::save_with(&file.path, false, |output| {
                                output.write_all(json.as_bytes())
                            })?;
                            return Ok(Some(Outcome::SavedBudgetSettings(result, file.path)));
                        }
                    };
                    let verdict = Verdict::evaluate(&model, limits)?;
                    Ok(Some(Outcome::CheckedBudgets(
                        model,
                        Arc::new(verdict),
                        settings,
                    )))
                })()
                .map_err(|error| format!("{error:#}"));
                message(Action::Finished(ticket, result))
            },
            rejected,
        );
    }
}

impl Review {
    pub(super) fn fields(
        &self,
        idle: bool,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        if self.original.is_some() {
            return vec![];
        }
        let verdict = &self.verdict;
        let reviewed = verdict.clone();
        let included = verdict.clone();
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
                                title_tools::toolbar_button(
                                    "Review budget verdict with OpenRouter…",
                                    "\u{e8f2}",
                                    idle,
                                    ctx.callback(move |_| {
                                        message(Action::ReviewBudget(reviewed.clone()))
                                    }),
                                ),
                                tool("Save budget settings…", "\u{e792}", Request::SaveSettings),
                                title_tools::toolbar_button(
                                    "Save bundle with limits…",
                                    "\u{e7b8}",
                                    idle && export_idle,
                                    ctx.callback(move |_| {
                                        message(Action::SaveComparisonBundle(Some(
                                            included.clone(),
                                        )))
                                    }),
                                ),
                                tool("Save budget verdict…", "\u{e74e}", Request::Save),
                                tool("Dismiss budget results", "\u{e711}", Request::Dismiss),
                            )),
                    )),
            ),
            detail("budget-source", self.settings.label()),
        ];
        let end = (self.start + PAGE).min(verdict.rows.len());
        for index in self.start..end {
            let row = &verdict.rows[index];
            let result = verdict.clone();
            let revise = verdict.clone();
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
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(6.)
                    .children((
                        TextBlock::new()
                            .text(label)
                            .text_wrapping(TextWrapping::Wrap),
                        title_tools::button(&format!("Edit budget {}", index + 1))
                            .grid_column(1)
                            .is_enabled(idle)
                            .on_click(
                                ctx.callback(move |_| send(Request::Revise(revise.clone(), index))),
                            )
                            .content(FontIcon::new().glyph("\u{e70f}"))
                            .tooltip_with(title_tools::below("Edit or remove this limit")),
                        title_tools::button(&format!("Inspect budget {}", index + 1))
                            .grid_column(2)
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
