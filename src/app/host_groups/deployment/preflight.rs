use super::*;
use w11term::{diagnostic_text::safe_text, sftp::DeploymentSettingsVerification};

const MAX_VISIBLE_MISSING: usize = 12;
type Verification = Result<Box<DeploymentSettingsVerification>, String>;

pub enum Action {
    Verify,
    Verified(Arc<()>, Verification),
    Cancel,
    Expand(bool),
}

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Running(Job),
    Finished {
        result: Verification,
        expanded: bool,
    },
}

pub(super) struct Job {
    ticket: Arc<()>,
    cancel: TransferCancel,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl State {
    pub(super) fn running(&self) -> bool {
        matches!(self, Self::Running(_))
    }

    fn start(&mut self) -> (Arc<()>, TransferCancel) {
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        *self = Self::Running(Job {
            ticket: ticket.clone(),
            cancel: cancel.clone(),
        });
        (ticket, cancel)
    }

    fn finish(&mut self, ticket: &Arc<()>, result: Verification) {
        if matches!(self, Self::Running(job) if Arc::ptr_eq(&job.ticket, ticket)) {
            *self = Self::Finished {
                result,
                expanded: false,
            };
        }
    }

    fn cancel(&mut self) {
        if self.running() {
            *self = Self::Idle;
        }
    }

    pub(super) fn view(&self, id: TabId, revision: u64, ctx: &ViewContext<TerminalApp>) -> View {
        match self {
            Self::Idle => View::empty(),
            Self::Running(_) => StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    text("Verifying local inputs…"),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .on_click(ctx.callback(move |_| dispatch(id, revision, Action::Cancel)))
                        .content("Cancel input verification"),
                )),
            Self::Finished { result, expanded } => {
                let caption = match result {
                    Ok(report) if report.ready => "Local inputs verified",
                    Ok(_) => "Local inputs need attention",
                    Err(_) => "Could not verify local inputs",
                };
                let details = match result {
                    Ok(report) => verification_details(report),
                    Err(error) => text(safe_text(error)),
                };
                Expander::new()
                    .automation_name(caption)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .is_expanded(*expanded)
                    .on_is_expanded_changed(
                        ctx.callback(move |open| dispatch(id, revision, Action::Expand(open))),
                    )
                    .slots([
                        SlotView::new(ExpanderSlot::Header, text(caption)),
                        SlotView::new(
                            ExpanderSlot::Content,
                            ScrollViewer::new()
                                .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                                .max_height(140.0)
                                .content(details),
                        ),
                    ])
            }
        }
    }
}

fn dispatch(id: TabId, revision: u64, action: Action) -> Message {
    message(id, super::Action::Preflight(revision, action))
}

fn verification_details(report: &DeploymentSettingsVerification) -> View {
    let baseline = &report.baseline;
    let location = match baseline.ssh_destination.as_deref() {
        Some(destination) => format!("{} · {}", safe_text(destination), safe_text(&baseline.path)),
        None => safe_text(&baseline.path),
    };
    let mut rows = vec![KeyedView::new(
        "baseline",
        text(format!("Baseline folder  {location}")),
    )];
    if let Some(earlier) = &report.earlier_comparison {
        rows.extend([
            KeyedView::new(
                "comparison",
                text(format!(
                    "Earlier baseline archive  {} · Policy criteria  {}",
                    earlier.baseline_match.label(),
                    earlier.policy_match.label()
                )),
            ),
            KeyedView::new(
                "coverage",
                text(if earlier.eligible_reports > 0 {
                    format!("Eligible earlier reports  {}", earlier.eligible_reports)
                } else {
                    "No eligible earlier reports for this folder and policy".to_owned()
                }),
            ),
        ]);
    }
    rows.extend(
        report
            .source_issues
            .iter()
            .enumerate()
            .map(|(index, issue)| {
                let label = match (issue.side, issue.field) {
                    ("reference", "path") => "Baseline folder",
                    ("reference", "ssh_destination") => "Baseline SSH destination",
                    ("current", "path") => "Remote folder",
                    _ => issue.field,
                };
                KeyedView::new(
                    format!("source-{index}"),
                    text(format!(
                        "{label}  Expected {} · Recorded {}",
                        safe_text(&issue.expected),
                        issue
                            .recorded
                            .as_deref()
                            .map_or_else(|| "Unavailable".into(), safe_text)
                    )),
                )
            }),
    );
    let missing = &report.missing_baseline_sha256;
    rows.extend(
        missing
            .iter()
            .take(MAX_VISIBLE_MISSING)
            .enumerate()
            .map(|(index, path)| {
                KeyedView::new(
                    format!("digest-{index}"),
                    text(format!("Missing baseline SHA-256  {}", safe_text(path))),
                )
            }),
    );
    if missing.len() > MAX_VISIBLE_MISSING {
        rows.push(KeyedView::new(
            "more",
            text(format!(
                "{} more missing baseline digests",
                missing.len() - MAX_VISIBLE_MISSING
            )),
        ));
    }
    StackPanel::new().spacing(4.0).keyed_children(rows)
}

impl TerminalApp {
    pub(super) fn handle_deployment_preflight(
        &mut self,
        id: TabId,
        revision: u64,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Verify => {
                let Some(review) = self.editable_deployment_review(id, revision) else {
                    return;
                };
                let Some(settings) = review.settings() else {
                    return;
                };
                let (ticket, cancel) = review.preflight.start();
                let finished =
                    move |result| dispatch(id, revision, Action::Verified(ticket.clone(), result));
                let rejected = finished(Err(
                    "The deployment verification worker is unavailable.".into()
                ));
                ctx.spawn_background_with_rejection(
                    move |_| {
                        finished(
                            settings
                                .verify(&cancel)
                                .map(Box::new)
                                .map_err(|error| format!("{error:#}")),
                        )
                    },
                    rejected,
                );
            }
            Action::Verified(ticket, result) => {
                if let Some(review) = self.deployment_review(id, revision) {
                    review.preflight.finish(&ticket, result);
                }
            }
            Action::Cancel => {
                if let Some(review) = self.deployment_review(id, revision) {
                    review.preflight.cancel();
                }
            }
            Action::Expand(open) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && let State::Finished { expanded, .. } = &mut review.preflight
                {
                    *expanded = open;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_stops_the_worker_and_a_late_result_cannot_replace_a_new_verification() {
        let mut state = State::default();
        let (previous, cancel) = state.start();
        state.cancel();
        assert!(cancel.is_cancelled());
        let (current, _) = state.start();
        state.finish(&previous, Err("obsolete".into()));
        assert!(state.running());
        state.finish(&current, Err("current failure".into()));
        assert!(
            matches!(state, State::Finished { result: Err(error), expanded: false } if error == "current failure")
        );
    }
}
