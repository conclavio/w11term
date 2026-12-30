use super::*;
use w11term::control::SftpDeploymentFindings;

// A return visit can select the group tab, never an SSH session. The offer
// changes whenever the host, run or analysis destination changes.
pub(in crate::app) struct DeploymentVisit {
    tab: TabId,
    ticket: Arc<()>,
}

impl DeploymentVisit {
    pub(in crate::app) fn back_message(&self, app: &TerminalApp) -> Option<Message> {
        let Page::HostGroup(group) = &app.tabs.get(self.tab)?.page else {
            return None;
        };
        let review = group.deployment.review.as_ref()?;
        (review.result.is_some()
            && !review.busy()
            && Arc::ptr_eq(&self.ticket, &review.analysis.revision()))
        .then(|| message(self.tab, Action::ResumeAnalysis(self.ticket.clone())))
    }
}

fn analysis_text(status: Status, findings: &SftpDeploymentFindings) -> String {
    let count = findings.entries.len();
    let scope = if findings.has_more {
        format!("First {count} findings shown. Additional findings omitted.")
    } else if count == 1 {
        "1 finding shown.".into()
    } else {
        format!("{count} findings shown.")
    };
    let mut text = format!(
        "Deployment policy check for one SSH host · {}\n{}\n{scope} Paths are relative. The status applies to the full check.",
        status_label(&status),
        findings.summary
    );
    for finding in &findings.entries {
        text.push('\n');
        text.push_str(&finding.analysis_line());
    }
    text
}

impl TerminalApp {
    pub(super) fn analyze_deployment_check(
        &mut self,
        id: TabId,
        revision: u64,
        ticket: &Arc<()>,
        choice: analysis::ReviewChoice,
        ctx: &ComponentContext<Self>,
    ) {
        let target = self.file_question(None);
        let available = self.can_start_analysis();
        let Some(review) = self
            .host_group_mut(id)
            .and_then(|group| group.deployment.review_mut(revision))
            .filter(|review| !review.busy())
        else {
            return;
        };
        let Some(result) = &review.result else {
            return;
        };
        let Some((target, text)) =
            review
                .analysis
                .choose(ticket, choice, target, available, || {
                    match review.finding_pane {
                        None => Some(result.review_text()),
                        Some(pane) => {
                            let check = result.row(pane)?.check.as_ref()?;
                            Some(analysis_text(check.status, check.findings.as_ref()?))
                        }
                    }
                })
        else {
            return;
        };
        let visit = DeploymentVisit {
            tab: id,
            ticket: review.analysis.revision(),
        };
        if self.review_file_text(None, target, text, ctx)
            && let Some(active) = self.tabs.active_id()
            && let Some(Page::OpenRouter(page)) = self.tabs.get_mut(active).map(|tab| &mut tab.page)
        {
            page.file_return = Some(analysis::Return::Deployment(visit));
        }
    }
}

pub(super) fn view(
    id: TabId,
    revision: u64,
    policy: &str,
    member: &SftpRosterMember,
    row: &SftpDeploymentTarget,
    offer: &analysis::Offer,
    ctx: &ViewContext<TerminalApp>,
) -> Option<View> {
    let check = row.check.as_ref()?;
    let findings = check.findings.as_ref()?;
    let pane = row.pane;
    let lines = findings
        .entries
        .iter()
        .enumerate()
        .map(|(index, finding)| KeyedView::new(index.to_string(), text(finding.line())));
    Some(
        Grid::new()
            .margin(16.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new().font_size(24.0).text("Deployment findings"),
                    text(&member.label),
                    text(format!("{} · {policy}", status_label(&check.status))),
                    text(&findings.summary),
                    row.error.as_ref().map_or_else(View::empty, text),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .on_click(ctx.callback(move |_| {
                                    message(id, Action::BackToResults(revision))
                                }))
                                .content("Back to deployment results"),
                            row.report_path.as_ref().map_or_else(View::empty, |_| {
                                Button::new()
                                    .on_click(ctx.callback(move |_| {
                                        message(id, Action::OpenEvidence(revision, pane))
                                    }))
                                    .content("Open saved evidence")
                            }),
                        )),
                    offer.actions(
                        "Analyze findings…",
                        move |ticket, choice| {
                            message(id, Action::Analyze(revision, ticket, choice))
                        },
                        ctx,
                    ),
                    row.report_path.as_ref().map_or_else(View::empty, |path| {
                        text(format!("Evidence  {}", path.display()))
                    }),
                    if findings.has_more {
                        text(format!(
                            "Showing the first {} findings.",
                            findings.entries.len()
                        ))
                    } else {
                        View::empty()
                    },
                )),
                ScrollViewer::new()
                    .grid_row(1)
                    .content(if findings.entries.is_empty() {
                        text("No policy findings")
                    } else {
                        StackPanel::new().spacing(8.0).keyed_children(lines)
                    }),
            )),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::sftp::folder_check::Finding;

    #[test]
    fn review_keeps_relative_paths_and_reports_truncation_without_local_source_values() {
        let mut findings = SftpDeploymentFindings {
            summary: "103 paths observed · 1 changed · Limit 0".into(),
            entries: vec![
                Finding::Source {
                    subject: "Current SSH destination",
                    missing: false,
                    values: "Expected private-host · Recorded other-private-host".into(),
                },
                Finding::Path {
                    reason: "SHA-256 differs",
                    relative: "lib/a\nb".into(),
                },
            ],
            has_more: true,
        };
        let text = analysis_text(Status::Exceeded, &findings);
        assert!(text.contains("Policy exceeded") && text.contains(&findings.summary));
        assert!(text.contains("First 2 findings shown. Additional findings omitted."));
        assert!(text.contains("Current SSH destination differs from policy (values omitted)"));
        assert!(!text.contains("private-host"));
        assert!(text.contains(r#"SHA-256 differs · "lib/a\nb""#));
        findings.entries.clear();
        findings.has_more = false;
        let passed = analysis_text(Status::Passed, &findings);
        assert!(passed.contains("Passed") && passed.contains("0 findings shown."));
        assert!(!passed.contains("omitted"));
    }
}
