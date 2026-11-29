use super::*;
use w11term::ssh::health::{ChangeOutcome, ServiceAction, ServiceUnit};

pub struct Review {
    connection: Connection,
    endpoint: String,
    pub(super) unit: ServiceUnit,
    action: ServiceAction,
}

#[derive(Default)]
pub(super) struct Operations {
    pending: Option<Arc<Review>>,
    outcome: Option<String>,
}

pub enum Action {
    Review(Arc<()>, ServiceUnit, ServiceAction),
    Cancel(Arc<Review>),
    Confirm(Arc<Review>),
    Finished(Arc<Review>, ChangeOutcome),
}

fn message(action: Action) -> Message {
    Message::Health(super::Action::Service(action))
}

impl Operations {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn status(&self) -> Option<String> {
        self.pending.as_ref().map_or_else(
            || self.outcome.clone(),
            |review| Some(format!("Running {}…", review.description())),
        )
    }
}

impl Review {
    fn description(&self) -> String {
        format!(
            "{} {} on {}",
            self.action.label(),
            self.unit.name(),
            self.endpoint
        )
    }

    fn report(&self, result: ChangeOutcome) -> String {
        let title = self.description();
        let outcome = match result {
            ChangeOutcome::Completed => "Completed".to_owned(),
            ChangeOutcome::NotSent(reason) => format!("Request declined · {reason}"),
            ChangeOutcome::Failed {
                exit_status,
                detail,
            } if detail.is_empty() => {
                format!("Failed (exit {exit_status})")
            }
            ChangeOutcome::Failed {
                exit_status,
                detail,
            } => {
                format!("Failed (exit {exit_status}) · {detail}")
            }
            ChangeOutcome::Unconfirmed(reason) => format!(
                "Outcome unconfirmed · {reason}. Check the service state before trying again."
            ),
        };
        triage::display_output(&format!("{title} · {outcome}"))
    }

    pub(super) fn view(self: &Arc<Self>, enabled: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let confirm = self.clone();
        let cancel = self.clone();
        let action = self.action.label();
        let command = format!("Confirm {action}");
        StackPanel::new()
            .spacing(6.0)
            .children((
                TextBlock::new()
                    .text(format!("Review {action} service"))
                    .font_weight(FontWeight::SEMI_BOLD),
                caption(&format!("SSH {}", self.endpoint)).is_text_selection_enabled(true),
                caption(&format!("{} {}", action, self.unit.name()))
                    .is_text_selection_enabled(true),
                caption(match self.action {
                    ServiceAction::Start => {
                        "Starting this service may also start its dependencies."
                    }
                    ServiceAction::Stop => {
                        "Stopping this service may interrupt clients and dependent services."
                    }
                    ServiceAction::Restart => {
                        "Restarting this service may interrupt clients and dependent services."
                    }
                }),
                StackPanel::new()
                    .spacing(6.0)
                    .orientation(Orientation::Horizontal)
                    .children((
                        Button::new()
                            .is_enabled(enabled)
                            .on_click(
                                ctx.callback(move |_| message(Action::Confirm(confirm.clone()))),
                            )
                            .content(command),
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .on_click(
                                ctx.callback(move |_| message(Action::Cancel(cancel.clone()))),
                            )
                            .content("Cancel"),
                    )),
            ))
            .into()
    }
}

pub(super) fn buttons(
    visit: &Arc<()>,
    unit: &ServiceUnit,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let buttons = ServiceAction::ALL.map(|action| {
        let visit = visit.clone();
        let unit = unit.clone();
        let label = action.label();
        Button::new()
            .style(ButtonStyle::Subtle)
            .automation_name(format!("{label} service"))
            .is_enabled(enabled)
            .on_click(
                ctx.callback(move |_| message(Action::Review(visit.clone(), unit.clone(), action))),
            )
            .content(label)
    });
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(6.0)
        .children(buttons)
        .into()
}

impl TerminalApp {
    pub(super) fn service_connection(&self) -> Option<(Connection, &Session)> {
        let connection = self.health.connection.filter(|_| self.health.open)?;
        let Page::Terminal(live) = &self.tabs.active()?.page else {
            return None;
        };
        (!live.read_only.get()
            && live.session.pane_id == connection.pane
            && live.session.health_connection_generation() == Some(connection.generation)
            && live.session.prompts.current().is_none()
            && live.session.frames.load().prompt.is_none())
        .then_some((connection, &live.session))
    }

    pub(super) fn health_service_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Review(visit, unit, action) => {
                if self.health.service_control.busy() {
                    return;
                }
                let Some((connection, session)) = self.service_connection() else {
                    return;
                };
                let Some(link) = session.ssh_connection_at(connection.generation) else {
                    return;
                };
                let (host, user, port, _) = link.verified_endpoint();
                let endpoint = diagnostics::safe_text(&diagnostics::ssh_endpoint(user, host, port));
                let Some(browser) = self.health.inventory.as_mut() else {
                    return;
                };
                browser.review_service(
                    &visit,
                    Arc::new(Review {
                        connection,
                        endpoint,
                        unit,
                        action,
                    }),
                );
            }
            Action::Cancel(review) => {
                if let Some(browser) = &mut self.health.inventory {
                    browser.take_service_review(&review);
                }
            }
            Action::Confirm(review) => {
                if !self
                    .health
                    .inventory
                    .as_mut()
                    .is_some_and(|browser| browser.take_service_review(&review))
                {
                    return;
                }
                self.dispatch_service_change(review, ctx);
            }
            Action::Finished(review, result) => {
                let operations = &mut self.health.service_control;
                if operations
                    .pending
                    .take_if(|running| Arc::ptr_eq(running, &review))
                    .is_none()
                {
                    return;
                }
                let accepted = !matches!(result, ChangeOutcome::NotSent(_));
                let needs_attention = matches!(result, ChangeOutcome::Unconfirmed(_));
                let report = review.report(result);
                if accepted
                    && self.health.connection == Some(review.connection)
                    && let Some(browser) = &mut self.health.inventory
                {
                    browser.refresh_service_inventory();
                }
                if needs_attention
                    && (!self.health.open || self.health.connection != Some(review.connection))
                {
                    self.window_error = Some(report.clone());
                }
                operations.outcome = Some(report);
            }
        }
    }

    fn dispatch_service_change(&mut self, review: Arc<Review>, ctx: &ComponentContext<Self>) {
        if self.health.service_control.busy() {
            return;
        }
        let target = self
            .service_connection()
            .filter(|(connection, _)| *connection == review.connection)
            .context("The reviewed SSH connection changed before submission")
            .and_then(|(connection, session)| session.health_target(connection.generation));
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                self.health.service_control.outcome =
                    Some(review.report(ChangeOutcome::NotSent(error.to_string())));
                return;
            }
        };
        self.health.service_control.pending = Some(review.clone());
        let rejected = message(Action::Finished(
            review.clone(),
            ChangeOutcome::NotSent("SSH action worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = target.change_service_blocking(review.unit.clone(), review.action);
                message(Action::Finished(review, result))
            },
            rejected,
        );
    }
}
