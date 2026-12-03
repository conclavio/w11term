use super::*;
use w11term::sftp::folder_check::{Criteria, RequiredSha256, Status, evaluate, open_policy};

const PAGE_SIZE: usize = 8;

#[derive(Clone)]
pub enum Action {
    Choose,
    Checked(Result<Option<Arc<Outcome>>, String>),
    ShowFindings(bool),
    Page(usize),
}

pub struct Selection {
    pub(super) file: PathBuf,
    pub(super) criteria: Criteria,
}

impl Selection {
    pub(super) fn open(file: PathBuf) -> Result<Self> {
        let criteria = open_policy(&file)
            .with_context(|| format!("Opening folder check policy {}", file.display()))?;
        Ok(Self { file, criteria })
    }

    pub(super) fn name(&self) -> std::borrow::Cow<'_, str> {
        self.file
            .file_name()
            .unwrap_or(self.file.as_os_str())
            .to_string_lossy()
    }
}

pub struct Outcome {
    selection: Arc<Selection>,
    status: Status,
    summary: String,
    findings: Vec<String>,
}

impl Outcome {
    pub(super) fn evaluate(report: &FolderComparisonReport, selection: Arc<Selection>) -> Self {
        let criteria = &selection.criteria;
        let check = evaluate(report, criteria);
        let mut findings = Vec::new();
        if !check.scope_covered {
            findings.push("The policy extends beyond the saved report’s scope.".into());
        }
        for issue in check.source_issues {
            let source = match issue.side {
                "reference" => "Reference",
                _ => "Current",
            };
            let field = if issue.field == "path" {
                "folder"
            } else {
                "SSH destination"
            };
            let recorded = issue.recorded.as_deref().unwrap_or("missing");
            findings.push(format!(
                "{source} {field} · Expected {} · Recorded {recorded}",
                issue.expected
            ));
        }
        for (path, result) in &check.required_sha256 {
            let outcome = match result {
                RequiredSha256::Mismatch => "SHA-256 differs",
                RequiredSha256::Unavailable => "A regular file is missing",
                RequiredSha256::Missing => "No recorded SHA-256 check",
                RequiredSha256::Match => continue,
            };
            findings.push(format!("{outcome} · {path}"));
        }
        findings.extend(
            check
                .unobserved_path_prefixes
                .iter()
                .map(|path| format!("No recorded paths under · {path}")),
        );
        findings.extend(
            check
                .needs_inspection_paths
                .iter()
                .map(|path| format!("Needs inspection · {path}")),
        );
        findings.extend(
            check
                .changed_paths
                .iter()
                .map(|change| format!("Changed path · {}", change.path)),
        );
        findings.extend(
            check
                .required_sha256
                .iter()
                .filter(|(_, result)| **result == RequiredSha256::Match)
                .map(|(path, _)| format!("SHA-256 matches · {path}")),
        );
        Self {
            status: check.status,
            summary: format!(
                "{} paths observed · {} changed · Limit {}",
                check.observed_paths, check.changed_path_count, criteria.max_changed_paths
            ),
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

    pub(super) fn findings(&self, ticket: u64, context: &ViewContext<TerminalApp>) -> View {
        let Some(outcome) = &self.outcome else {
            return self.controls(ticket, context);
        };
        let start = self.page * PAGE_SIZE;
        let end = (start + PAGE_SIZE).min(outcome.findings.len());
        let findings = outcome.findings[start..end]
            .iter()
            .enumerate()
            .map(|(index, finding)| label(format!("finding-{index}"), finding))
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
                            .map(|file| Selection::open(file.path).map(Arc::new))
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
                self.page = page;
            }
            _ => {}
        }
    }
}
