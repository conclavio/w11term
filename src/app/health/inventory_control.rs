use super::inventory::InventoryTarget;
use super::*;
use w11term::ssh::health::{ChangeOutcome, ControlAction, TimerAction, TimerControlTarget};

#[derive(Clone)]
pub enum Request {
    Inventory(InventoryTarget, ControlAction),
    Timer(TimerControlTarget, TimerAction),
}

impl Request {
    fn noun(&self) -> &'static str {
        match self {
            Self::Inventory(target, _) => target.noun(),
            Self::Timer(..) => "timer",
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Inventory(_, action) => action.label(),
            Self::Timer(_, action) => action.label(),
        }
    }
}

pub struct Review {
    visit: Arc<()>,
    connection: Connection,
    endpoint: String,
    request: Request,
    name: String,
}

#[derive(Default)]
pub(super) struct Operations {
    pending: Option<Arc<Review>>,
    outcome: Option<String>,
}

pub enum Action {
    Review(Arc<()>, Request),
    Cancel(Arc<Review>),
    Confirm(Arc<Review>),
    Finished(Arc<Review>, ChangeOutcome),
}

fn message(action: Action) -> Message {
    Message::Health(super::Action::Control(action))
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
            self.request.label(),
            self.name,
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
                "Outcome unconfirmed · {reason}. Check the {} state before trying again.",
                self.request.noun(),
            ),
        };
        triage::display_output(&format!("{title} · {outcome}"))
    }

    pub(super) fn view(self: &Arc<Self>, enabled: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let confirm = self.clone();
        let cancel = self.clone();
        let action = self.request.label();
        let noun = self.request.noun();
        let command = format!("Confirm {action}");
        let identity = match &self.request {
            Request::Inventory(target @ InventoryTarget::Container(_), _) => {
                caption(&format!("Reviewed ID {}", target.id()))
                    .is_text_selection_enabled(true)
                    .into()
            }
            Request::Timer(timer, _) if !timer.activates().is_empty() => caption(&format!(
                "Configured to activate {}",
                diagnostics::safe_text(&timer.activates().join(", "))
            ))
            .is_text_selection_enabled(true)
            .into(),
            _ => View::empty(),
        };
        let file_state = match &self.request {
            Request::Timer(_, TimerAction::Enable) => caption("Unit file state · disabled").into(),
            Request::Timer(_, TimerAction::Disable) => caption("Unit file state · enabled").into(),
            _ => View::empty(),
        };
        let impact = match &self.request {
            Request::Inventory(InventoryTarget::Service(_), ControlAction::Start) => {
                "Starting this service may also start its dependencies."
            }
            Request::Inventory(InventoryTarget::Service(_), ControlAction::Stop) => {
                "Stopping this service may interrupt clients and dependent services."
            }
            Request::Inventory(InventoryTarget::Service(_), ControlAction::Restart) => {
                "Restarting this service may interrupt clients and dependent services."
            }
            Request::Inventory(InventoryTarget::Container(_), ControlAction::Start) => {
                "This starts the container using its current configuration."
            }
            Request::Inventory(InventoryTarget::Container(_), ControlAction::Stop) => {
                "Stopping this container may interrupt connected clients."
            }
            Request::Inventory(InventoryTarget::Container(_), ControlAction::Restart) => {
                "Restarting this container may interrupt connected clients."
            }
            Request::Timer(
                _,
                TimerAction::Runtime(ControlAction::Start | ControlAction::Restart),
            ) => "An elapsed or missed trigger may activate the configured units immediately.",
            Request::Timer(_, TimerAction::Runtime(ControlAction::Stop)) => {
                "Stopping this timer stops its future triggers. Custom unit dependencies may also apply."
            }
            Request::Timer(_, TimerAction::Enable) => {
                "Enable this timer persistently using its install rules, which may also enable related units. Use Start to activate it now."
            }
            Request::Timer(_, TimerAction::Disable) => {
                "Remove the timer's persistent enablement links. Its install rules may also affect related units. Use Stop to end a running schedule."
            }
        };
        StackPanel::new().spacing(6.0).children((
            TextBlock::new()
                .text(format!("Review {action} {noun}"))
                .font_weight(FontWeight::SEMI_BOLD),
            caption(&format!("SSH {}", self.endpoint)).is_text_selection_enabled(true),
            caption(&format!("{} {}", action, self.name)).is_text_selection_enabled(true),
            identity,
            file_state,
            caption(impact),
            StackPanel::new()
                .spacing(6.0)
                .orientation(Orientation::Horizontal)
                .children((
                    Button::new()
                        .is_enabled(enabled)
                        .on_click(ctx.callback(move |_| message(Action::Confirm(confirm.clone()))))
                        .content(command),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .on_click(ctx.callback(move |_| message(Action::Cancel(cancel.clone()))))
                        .content("Cancel"),
                )),
        ))
    }
}

pub(super) fn inventory_buttons(
    visit: &Arc<()>,
    target: &InventoryTarget,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    runtime_buttons(visit, enabled, ctx, |action| {
        Request::Inventory(target.clone(), action)
    })
}

pub(super) fn timer_buttons(
    visit: &Arc<()>,
    target: &TimerControlTarget,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let runtime = runtime_buttons(visit, enabled, ctx, |action| {
        Request::Timer(target.clone(), TimerAction::Runtime(action))
    });
    let Some(action) = target.enablement_action() else {
        return runtime;
    };
    StackPanel::new().spacing(4.0).children((
        runtime,
        control_button(
            visit,
            Request::Timer(target.clone(), action),
            true,
            enabled,
            ctx,
        ),
    ))
}

fn runtime_buttons(
    visit: &Arc<()>,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
    request: impl Fn(ControlAction) -> Request,
) -> View {
    let buttons = ControlAction::ALL
        .map(|action| control_button(visit, request(action), false, enabled, ctx));
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(6.0)
        .children(buttons)
}

fn control_button(
    visit: &Arc<()>,
    request: Request,
    show_noun: bool,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let visit = visit.clone();
    let name = format!("{} {}", request.label(), request.noun());
    let label = if show_noun {
        name.clone()
    } else {
        request.label().to_owned()
    };
    Button::new()
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Left)
        .automation_name(name)
        .is_enabled(enabled)
        .on_click(ctx.callback(move |_| message(Action::Review(visit.clone(), request.clone()))))
        .content(label)
        .into()
}

impl TerminalApp {
    pub(super) fn control_connection(&self) -> Option<(Connection, &Session)> {
        if self.health.log_inspection.is_some() || self.health.saved.is_some() {
            return None;
        }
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

    pub(super) fn health_control_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Review(visit, request) => {
                if self.health.inventory_control.busy() {
                    return;
                }
                let Some((connection, session)) = self.control_connection() else {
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
                let name = match &request {
                    Request::Inventory(target, _) => browser.review_name(&visit, target),
                    Request::Timer(timer, action) => browser
                        .review_timer(&visit)
                        .filter(|current| current == timer && current.allows(*action))
                        .map(|_| timer.name()),
                };
                let Some(name) = name else {
                    return;
                };
                browser.show_review(Review {
                    visit,
                    connection,
                    endpoint,
                    name: diagnostics::safe_text(name),
                    request,
                });
            }
            Action::Cancel(review) => {
                if let Some(browser) = &mut self.health.inventory {
                    browser.take_action_review(&review);
                }
            }
            Action::Confirm(review) => {
                let Some(browser) = self.health.inventory.as_mut() else {
                    return;
                };
                if !browser.take_action_review(&review) {
                    return;
                }
                if let Request::Timer(timer, _) = &review.request
                    && browser.review_timer(&review.visit).as_ref() != Some(timer)
                {
                    self.health.inventory_control.outcome = Some(review.report(
                        ChangeOutcome::NotSent("The reviewed timer details changed".into()),
                    ));
                    return;
                }
                self.dispatch_inventory_change(review, ctx);
            }
            Action::Finished(review, result) => {
                let operations = &mut self.health.inventory_control;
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
                    match &review.request {
                        Request::Inventory(target, _) => {
                            browser.refresh_inventory_state(target.kind())
                        }
                        Request::Timer(timer, _) => {
                            browser.refresh_timer_after_change(timer.name())
                        }
                    }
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

    fn dispatch_inventory_change(&mut self, review: Arc<Review>, ctx: &ComponentContext<Self>) {
        if self.health.inventory_control.busy() {
            return;
        }
        let target = self
            .control_connection()
            .filter(|(connection, _)| *connection == review.connection)
            .context("The reviewed SSH connection changed before submission")
            .and_then(|(connection, session)| session.health_target(connection.generation));
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                self.health.inventory_control.outcome =
                    Some(review.report(ChangeOutcome::NotSent(error.to_string())));
                return;
            }
        };
        self.health.inventory_control.pending = Some(review.clone());
        let rejected = message(Action::Finished(
            review.clone(),
            ChangeOutcome::NotSent("SSH action worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = match &review.request {
                    Request::Inventory(InventoryTarget::Service(unit), action) => {
                        target.change_service_blocking(unit.clone(), *action)
                    }
                    Request::Inventory(InventoryTarget::Container(id), action) => {
                        target.change_container_blocking(id.clone(), *action)
                    }
                    Request::Timer(timer, action) => target.change_timer_blocking(timer, *action),
                };
                message(Action::Finished(review, result))
            },
            rejected,
        );
    }
}
