use super::*;
use std::io::Write;
use w11term::{
    ssh::{TriageFleetBudgetIssue, health::saved::Outcome as BudgetOutcome},
    triage_comparison::Budget,
};

const CHECK: &str = "Check budgets…";
const SAVE: &str = "Save verdict…";
const MENU: &str = "Batch budget actions";

pub struct Verdict {
    settings: PathBuf,
    limits: Vec<Budget>,
    outcome: BudgetOutcome,
    rows: Vec<Row>,
    json: Vec<u8>,
}

struct Row {
    outcome: BudgetOutcome,
    fingerprint: Option<[u8; 32]>,
    notes: Vec<String>,
}

impl Verdict {
    fn evaluate(model: &TriageBatchComparison, settings: PathBuf) -> anyhow::Result<Self> {
        let budgets = Budget::load_settings(&settings)?;
        let report = model.check_budgets(&budgets)?;
        let rows = report
            .rows()
            .iter()
            .map(|row| {
                let notes = row
                    .issues()
                    .iter()
                    .map(issue_text)
                    .chain(row.nonpassing_limits().iter().map(|limit| {
                        if let Some(observed) = limit.observed {
                            format!(
                                "{} · {observed} {}, limit {} {}",
                                limit.label, limit.unit, limit.maximum, limit.unit
                            )
                        } else {
                            format!(
                                "{} · {}",
                                limit.label,
                                limit.reason.unwrap_or("Evidence unavailable")
                            )
                        }
                    }))
                    .collect();
                Row {
                    outcome: row.outcome(),
                    fingerprint: row.report_fingerprint(),
                    notes,
                }
            })
            .collect();
        let mut json = Vec::new();
        report.write(&mut json)?;
        Ok(Self {
            settings,
            outcome: report.outcome,
            limits: budgets,
            rows,
            json,
        })
    }

    pub(super) fn apply_to_host(
        &self,
        index: usize,
        view: &mut compare::Comparison,
    ) -> anyhow::Result<()> {
        let expected = self.rows.get(index).and_then(|row| row.fingerprint);
        anyhow::ensure!(
            expected == Some(view.model.report_fingerprint()?),
            "Reports changed since the fleet budget check. Check budgets again to inspect the current reports."
        );
        let verdict = compare::budget::Verdict::evaluate(&view.model, self.limits.clone())?;
        view.set_budgets(
            Arc::new(verdict),
            compare::budget::Settings::File(self.settings.clone()),
        );
        Ok(())
    }

    pub(super) fn summary(&self) -> [KeyedView; 2] {
        [
            detail(
                "fleet-budget-verdict",
                format!("Fleet budget verdict · {}", self.outcome.label()),
            ),
            detail(
                "fleet-budget-policy",
                display_output(&format!("Budget settings · {}", self.settings.display())),
            ),
        ]
    }

    pub(super) fn row_view(&self, index: usize) -> View {
        let Some(row) = self.rows.get(index) else {
            return View::empty();
        };
        let more = row.notes.len().saturating_sub(2);
        StackPanel::new().spacing(2.0).keyed_children(
            std::iter::once(detail(
                "budget",
                format!("Budget · {}", row.outcome.label()),
            ))
            .chain(
                row.notes.iter().take(2).enumerate().map(|(index, note)| {
                    detail(format!("budget-note-{index}"), display_output(note))
                }),
            )
            .chain((more > 0).then(|| {
                detail(
                    "budget-more",
                    format!("More results in Compare reports · {more}"),
                )
            })),
        )
    }
}

fn issue_text(issue: &TriageFleetBudgetIssue<'_>) -> String {
    let side_label = |side| match side {
        "before" => "Before",
        _ => "After",
    };
    match issue {
        TriageFleetBudgetIssue::Absent { side } => {
            format!("No host in the {} batch", side_label(side))
        }
        TriageFleetBudgetIssue::CollectionFailed { side, reason } => {
            format!("{} collection failed · {reason}", side_label(side))
        }
        TriageFleetBudgetIssue::ReportPairUnavailable { reason } => reason.clone(),
    }
}

pub(super) fn menu(
    comparison: &Arc<TriageBatchComparison>,
    verdict: Option<&Arc<Verdict>>,
    idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<BudgetMenu>(MenuInput {
        comparison: comparison.clone(),
        verdict: verdict.cloned(),
        idle,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct MenuInput {
    comparison: Arc<TriageBatchComparison>,
    verdict: Option<Arc<Verdict>>,
    idle: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.idle == other.idle
            && Arc::ptr_eq(&self.comparison, &other.comparison)
            && match (&self.verdict, &other.verdict) {
                (Some(left), Some(right)) => Arc::ptr_eq(left, right),
                (None, None) => true,
                _ => false,
            }
    }
}

struct BudgetMenu(LocalSender<Message>);

impl Component for BudgetMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(input: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self(input.sender.clone())
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let comparison = input.comparison.clone();
        let verdict = input.verdict.clone();
        let save = if verdict.is_some() {
            MenuItem::item("save-verdict", SAVE)
        } else {
            MenuItem::disabled("save-verdict", SAVE)
        };
        title_tools::button(MENU)
            .is_enabled(input.idle)
            .content(
                FontIcon::new()
                    .glyph("\u{e712}")
                    .tooltip_with(title_tools::below(MENU)),
            )
            .menu(Menu::new(
                [MenuItem::item("check-budgets", CHECK), save],
                self.0.callback(move |label: String| match label.as_str() {
                    CHECK => message(Action::CheckBatchBudgets(comparison.clone())),
                    SAVE => verdict.as_ref().map_or(Message::ControlIdle, |verdict| {
                        message(Action::SaveBatchVerdict(
                            comparison.clone(),
                            verdict.clone(),
                        ))
                    }),
                    _ => Message::ControlIdle,
                }),
            ))
    }
}

impl Panel {
    pub(super) fn check_batch_budgets(
        &mut self,
        comparison: Arc<TriageBatchComparison>,
        owner: usize,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let ticket = self.begin("Checking fleet budgets…");
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("Fleet budget worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    let purpose = file_picker::Purpose::CheckTriageBudget(Some(
                        comparison.paths()[1].to_owned(),
                    ));
                    let Some(selected) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let verdict = Verdict::evaluate(&comparison, selected.path)?;
                    Ok(Some(Outcome::CheckedBatchBudgets(Arc::new(verdict))))
                })()
                .map_err(|error| format!("{error:#}"));
                message(Action::Finished(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn save_batch_verdict(
        &mut self,
        after: PathBuf,
        verdict: Arc<Verdict>,
        owner: usize,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let ticket = self.begin("Saving fleet budget verdict…");
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("Fleet budget export unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    let purpose = file_picker::Purpose::SaveTriageBatchBudget(after);
                    let Some(file) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    w11term::transcript::save_with(&file.path, false, |output| {
                        output.write_all(&verdict.json)
                    })?;
                    Ok(Some(Outcome::SavedBatchVerdict))
                })()
                .map_err(|error| format!("{error:#}"));
                message(Action::Finished(ticket, result))
            },
            rejected,
        );
    }
}
