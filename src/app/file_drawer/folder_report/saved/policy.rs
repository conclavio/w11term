use super::*;
pub(super) use w11term::sftp::folder_check::DeploymentPolicy as Selection;
use w11term::sftp::folder_check::{Finding, Status, evaluate, open_policy};

const PAGE_SIZE: usize = 8;

#[derive(Clone)]
pub enum Action {
    Choose,
    Checked(Result<Option<Arc<Outcome>>, String>),
    ShowFindings(bool),
    Page(usize),
}

pub(super) fn select_policy(file: &Path) -> Result<Selection> {
    let criteria = open_policy(file)
        .with_context(|| format!("Opening folder check policy {}", file.display()))?;
    Ok(Selection::new(file, criteria))
}

pub struct Outcome {
    selection: Arc<Selection>,
    status: Status,
    summary: String,
    findings: Vec<Finding>,
}

impl Outcome {
    pub(super) fn evaluate(report: &FolderComparisonReport, selection: Arc<Selection>) -> Self {
        let check = evaluate(report, &selection.criteria);
        let summary = check.summary_line();
        let findings = check.findings().collect();
        Self {
            status: check.status,
            summary,
            findings,
            selection,
        }
    }

    fn status_label(&self) -> &'static str {
        match self.status {
            Status::Passed => "Policy passed",
            Status::Exceeded => "Policy exceeded",
            Status::Inconclusive => "Policy inconclusive",
        }
    }

    fn headline(&self) -> String {
        format!("{} · {}", self.status_label(), self.selection.name())
    }
}

#[derive(Default)]
pub(super) struct Checker {
    pending: bool,
    outcome: Option<Arc<Outcome>>,
    error: Option<String>,
    showing_findings: bool,
    page: usize,
    offer: analysis::Offer,
}

fn message(ticket: u64, action: Action) -> Message {
    Message::SavedFolderComparison(super::Action::Policy(ticket, action))
}

fn label(key: impl Into<String>, text: impl Into<String>) -> KeyedView {
    let key: String = key.into();
    KeyedView::new(
        key,
        TextBlock::new()
            .text(text.into())
            .text_wrapping(TextWrapping::Wrap),
    )
}

impl Checker {
    pub(super) fn ready(&self) -> bool {
        !self.pending
    }

    pub(super) fn selection(&self) -> Option<&Selection> {
        self.outcome
            .as_ref()
            .map(|outcome| outcome.selection.as_ref())
    }

    pub(super) fn apply_selection(
        &mut self,
        ticket: u64,
        report: &Arc<FolderComparisonReport>,
        selection: Arc<Selection>,
        context: &ComponentContext<TerminalApp>,
    ) {
        self.start(ticket, report, || Ok(Some(selection)), context);
    }

    fn start(
        &mut self,
        ticket: u64,
        report: &Arc<FolderComparisonReport>,
        select: impl FnOnce() -> Result<Option<Arc<Selection>>> + Send + 'static,
        context: &ComponentContext<TerminalApp>,
    ) {
        self.pending = true;
        self.error = None;
        let report = report.clone();
        let ready = move |result| message(ticket, Action::Checked(result));
        context.spawn_background_with_rejection(
            move |_| {
                let result = select().map(|selection| {
                    selection.map(|policy| Arc::new(Outcome::evaluate(&report, policy)))
                });
                ready(result.map_err(|error| format!("{error:#}")))
            },
            ready(Err("The policy checker is unavailable.".into())),
        );
    }

    pub(super) fn set_outcome(&mut self, outcome: Arc<Outcome>) {
        self.offer.reset();
        self.outcome = Some(outcome);
        self.showing_findings = false;
        self.page = 0;
    }

    pub(super) fn showing_findings(&self) -> bool {
        self.showing_findings
    }

    pub(super) fn controls(&self, ticket: u64, context: &ViewContext<TerminalApp>) -> View {
        let show_findings = self
            .outcome
            .as_ref()
            .is_some_and(|outcome| !outcome.findings.is_empty());
        let mut rows = vec![KeyedView::new(
            "policy-actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .is_enabled(!self.pending)
                        .on_click(context.callback(move |_| message(ticket, Action::Choose)))
                        .content("Check policy…"),
                    super::editor::open_button(
                        ticket,
                        !self.pending,
                        self.selection().is_some(),
                        context,
                    ),
                    if show_findings {
                        Button::new()
                            .is_enabled(!self.pending)
                            .on_click(
                                context
                                    .callback(move |_| message(ticket, Action::ShowFindings(true))),
                            )
                            .content("Show policy findings")
                    } else {
                        View::empty()
                    },
                )),
        )];
        if let Some(outcome) = &self.outcome {
            rows.push(label("policy-status", outcome.headline()));
            rows.push(label("policy-summary", &outcome.summary));
        }
        if self.pending {
            rows.push(label("policy-progress", "Checking folder policy…"));
        }
        if let Some(error) = &self.error {
            rows.push(label(
                "policy-error",
                format!("Could not check the folder policy. {error}"),
            ));
        }
        StackPanel::new().spacing(5.0).keyed_children(rows)
    }

    fn page_range(&self, outcome: &Outcome) -> std::ops::Range<usize> {
        let start = self
            .page
            .saturating_mul(PAGE_SIZE)
            .min(outcome.findings.len());
        start..start.saturating_add(PAGE_SIZE).min(outcome.findings.len())
    }

    fn analysis_text(&self) -> Option<String> {
        let outcome = self.outcome.as_ref()?;
        let page = self.page_range(outcome);
        if !self.showing_findings || self.pending || page.is_empty() {
            return None;
        }
        let range = if page.len() == 1 {
            (page.start + 1).to_string()
        } else {
            format!("{}–{}", page.start + 1, page.end)
        };
        let mut text = format!(
            "Deployment policy check · {}\n{}\nFindings {range} of {}. The status applies to the full check. Paths are relative.",
            outcome.status_label(),
            outcome.summary,
            outcome.findings.len(),
        );
        for finding in &outcome.findings[page] {
            text.push('\n');
            text.push_str(&finding.analysis_line());
        }
        Some(text)
    }

    pub(super) fn choose_analysis(
        &mut self,
        revision: &Arc<()>,
        choice: ReviewChoice,
        current: Option<openrouter_assistance::QuoteTarget>,
        available: bool,
    ) -> Option<(Option<openrouter_assistance::QuoteTarget>, String)> {
        let text = self.analysis_text()?;
        self.offer
            .choose(revision, choice, current, available, || Some(text))
    }

    pub(super) fn findings(
        &self,
        ticket: u64,
        analyze: bool,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(outcome) = &self.outcome else {
            return self.controls(ticket, context);
        };
        let page = self.page_range(outcome);
        let (start, end) = (page.start, page.end);
        let findings = outcome.findings[page]
            .iter()
            .enumerate()
            .map(|(index, finding)| label(format!("finding-{index}"), finding.line()))
            .collect::<Vec<_>>();
        let mut rows = vec![
            KeyedView::new(
                "back",
                Button::new()
                    .on_click(
                        context.callback(move |_| message(ticket, Action::ShowFindings(false))),
                    )
                    .content("Back to folder comparison"),
            ),
            label("policy-status", outcome.headline()),
            label("policy-summary", &outcome.summary),
            KeyedView::new(
                format!("findings-page-{}", self.page),
                ScrollViewer::new()
                    .automation_name("Policy findings")
                    .max_height(240.0)
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(StackPanel::new().spacing(6.0).keyed_children(findings)),
            ),
        ];
        if outcome.findings.len() > PAGE_SIZE {
            let previous = self.page.saturating_sub(1);
            let next = self.page + 1;
            rows.push(KeyedView::new(
                "findings-navigation",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .is_enabled(start != 0)
                            .on_click(
                                context.callback(move |_| message(ticket, Action::Page(previous))),
                            )
                            .content("Previous findings"),
                        TextBlock::new().text(format!(
                            "{}–{} of {}",
                            start + 1,
                            end,
                            outcome.findings.len()
                        )),
                        Button::new()
                            .is_enabled(end < outcome.findings.len())
                            .on_click(
                                context.callback(move |_| message(ticket, Action::Page(next))),
                            )
                            .content("Next findings"),
                    )),
            ));
        }
        if analyze {
            rows.push(KeyedView::new(
                "analyze-findings",
                self.offer.actions(
                    "Analyze findings…",
                    move |revision, choice| {
                        Message::SavedFolderComparison(super::Action::Analyze(
                            ticket, revision, choice,
                        ))
                    },
                    context,
                ),
            ));
        }
        StackPanel::new()
            .min_width(290.0)
            .spacing(8.0)
            .keyed_children(rows)
    }

    pub(super) fn update(
        &mut self,
        ticket: u64,
        report: &Arc<FolderComparisonReport>,
        action: Action,
        context: &ComponentContext<TerminalApp>,
    ) {
        match action {
            Action::Choose if !self.pending => {
                let Some(owner) = crate::input::window().map(|window| window.0 as usize) else {
                    self.error = Some("The window is unavailable.".into());
                    return;
                };
                self.start(
                    ticket,
                    report,
                    move || {
                        file_picker::pick(owner, file_picker::Purpose::OpenFolderCheckPolicy)?
                            .map(|file| select_policy(&file.path).map(Arc::new))
                            .transpose()
                    },
                    context,
                );
            }
            Action::Checked(result) if self.pending => {
                self.pending = false;
                match result {
                    Ok(Some(outcome)) => {
                        self.set_outcome(outcome);
                    }
                    Ok(None) => {}
                    Err(error) => self.error = Some(error),
                }
            }
            Action::ShowFindings(show) => {
                self.offer.reset();
                self.showing_findings = show
                    && self
                        .outcome
                        .as_ref()
                        .is_some_and(|outcome| !outcome.findings.is_empty());
            }
            Action::Page(page)
                if self.showing_findings
                    && self.outcome.as_ref().is_some_and(|outcome| {
                        page < outcome.findings.len().div_ceil(PAGE_SIZE)
                    }) =>
            {
                self.offer.reset();
                self.page = page;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analysis_copies_one_page_and_the_overall_result_without_the_policy_name() {
        let mut checker = Checker::default();
        checker.set_outcome(Arc::new(Outcome {
            status: Status::Inconclusive,
            selection: Arc::new(Selection::new(
                Path::new("private-policy.json"),
                Default::default(),
            )),
            summary: "19 paths observed · 9 changed · Limit 10".into(),
            findings: (0..=PAGE_SIZE)
                .map(|index| Finding::Path {
                    reason: "Changed path",
                    relative: format!("logs/{index}.txt"),
                })
                .collect(),
        }));
        assert!(checker.analysis_text().is_none());
        checker.showing_findings = true;
        let text = checker.analysis_text().unwrap();
        assert!(text.contains("Policy inconclusive") && text.contains("9 changed · Limit 10"));
        assert!(text.contains("Findings 1–8 of 9") && text.contains("logs/7.txt"));
        assert!(!text.contains("logs/8.txt") && !text.contains("private-policy"));
        checker.page = 1;
        let text = checker.analysis_text().unwrap();
        assert!(text.contains("logs/8.txt") && !text.contains("logs/7.txt"));
        checker.pending = true;
        assert!(checker.analysis_text().is_none());
        checker.pending = false;
        checker.page = 2;
        assert!(checker.analysis_text().is_none());
    }
}
