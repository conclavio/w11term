use super::*;
use w11term::ssh::health::{JOURNAL_LINES, Service, ServiceUnit};

const PAGE: usize = 20;

pub enum Action {
    Open,
    Back,
    Refresh,
    Filter(String),
    Page(usize),
    Journal(ServiceUnit),
    Finished(Arc<()>, Result<Data, String>),
}

pub enum Data {
    List(Vec<Service>),
    Journal(String),
}

#[derive(Default)]
pub(super) struct Browser {
    query: String,
    page: usize,
    services: Vec<Service>,
    matches: Vec<usize>,
    journal_unit: Option<ServiceUnit>,
    journal_text: Option<String>,
    pending: Option<(Arc<()>, oneshot::Sender<()>)>,
    started: bool,
    error: Option<String>,
}

fn message(action: Action) -> Message {
    Message::Health(super::Action::Services(action))
}

impl Browser {
    fn update_matches(&mut self) {
        let terms: Vec<_> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.matches = self
            .services
            .iter()
            .enumerate()
            .filter(|(_, service)| {
                if terms.is_empty() {
                    return true;
                }
                let runtime = service.runtime.as_ref().map_or_else(String::new, |state| {
                    format!(
                        "{} {} {} {}",
                        state.load, state.active, state.sub, state.description
                    )
                });
                let haystack = format!(
                    "{} {} {runtime}",
                    service.unit.name(),
                    service.installed.as_deref().unwrap_or("")
                )
                .to_lowercase();
                terms.iter().all(|term| haystack.contains(term))
            })
            .map(|(index, _)| index)
            .collect();
    }

    pub(super) fn refresh_label(&self) -> &'static str {
        if self.journal_unit.is_some() {
            "Refresh service journal"
        } else {
            "Refresh systemd services"
        }
    }

    pub(super) fn listing(&self) -> bool {
        self.journal_unit.is_none()
    }

    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn view(&self, eligible: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let back = if self.journal_unit.is_some() {
            "Back to services"
        } else {
            "Back to Health"
        };
        let mut body = vec![KeyedView::new(
            "back",
            Button::new()
                .style(ButtonStyle::Subtle)
                .on_click(ctx.callback(|_| message(Action::Back)))
                .content(back),
        )];
        if !eligible {
            return body;
        }
        if let Some(unit) = &self.journal_unit {
            body.push(KeyedView::new(
                "unit",
                detail(
                    unit.name(),
                    &format!("Journal · up to {JOURNAL_LINES} recent entries"),
                ),
            ));
            if let Some(text) = &self.journal_text {
                body.push(KeyedView::new(
                    "journal",
                    TextBlock::new()
                        .automation_name("Service journal")
                        .is_text_selection_enabled(true)
                        .text_wrapping(TextWrapping::Wrap)
                        .text(text),
                ));
            }
        } else {
            body.push(KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name("Filter systemd services")
                    .automation_id(crate::input::SERVICE_FILTER_TAG)
                    .placeholder_text("Filter services")
                    .on_text_changed(ctx.callback(|query| message(Action::Filter(query))))
                    .text(&self.query),
            ));
            let matches = &self.matches;
            let pages = matches.len().div_ceil(PAGE).max(1);
            body.push(KeyedView::new(
                "count",
                caption(&format!(
                    "{} of {} services",
                    matches.len(),
                    self.services.len()
                )),
            ));
            if pages > 1 {
                let page_button = |name, enabled, page| {
                    Button::new()
                        .is_enabled(enabled)
                        .on_click(ctx.callback(move |_| message(Action::Page(page))))
                        .content(name)
                };
                body.push(KeyedView::new(
                    "pages",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            page_button(
                                "Previous services",
                                self.page > 0,
                                self.page.saturating_sub(1),
                            ),
                            caption(&format!("{} / {pages}", self.page + 1)),
                            page_button("Next services", self.page + 1 < pages, self.page + 1),
                        )),
                ));
            }
            body.extend(
                matches
                    .iter()
                    .skip(self.page * PAGE)
                    .take(PAGE)
                    .map(|&index| {
                        let service = &self.services[index];
                        let runtime = service.runtime.as_ref().map_or_else(
                            || "Not loaded".into(),
                            |state| format!("{} · {} ({})", state.active, state.sub, state.load),
                        );
                        let status = service
                            .installed
                            .as_ref()
                            .map_or(runtime.clone(), |installed| {
                                format!("{runtime} · {installed}")
                            });
                        let description = service
                            .runtime
                            .as_ref()
                            .filter(|runtime| !runtime.description.is_empty())
                            .map(|runtime| diagnostics::safe_text(&runtime.description));
                        let row = StackPanel::new().spacing(2.0).keyed_children(
                            std::iter::once(KeyedView::new(
                                "state",
                                detail(service.unit.name(), &diagnostics::safe_text(&status)),
                            ))
                            .chain(description.as_ref().map(
                                |description| KeyedView::new("description", caption(description)),
                            )),
                        );
                        let item = if service.unit.has_journal() {
                            let unit = service.unit.clone();
                            Button::new()
                                .automation_name(format!("Journal for {}", unit.name()))
                                .style(ButtonStyle::Subtle)
                                .horizontal_alignment(HorizontalAlignment::Stretch)
                                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                                .padding(Thickness::xy(5.0, 0.0))
                                .is_enabled(!self.pending())
                                .on_click(
                                    ctx.callback(move |_| message(Action::Journal(unit.clone()))),
                                )
                                .content(row)
                        } else {
                            row
                        };
                        KeyedView::new(service.unit.name(), item)
                    }),
            );
        }
        if self.pending() {
            let status = if self.journal_unit.is_some() {
                "Reading service journal…"
            } else {
                "Reading systemd services…"
            };
            body.push(KeyedView::new("pending", caption(status)));
        }
        if let Some(error) = &self.error {
            let prefix = if self.journal_text.is_some()
                || (!self.services.is_empty() && self.journal_unit.is_none())
            {
                "Previous result · "
            } else {
                ""
            };
            body.push(KeyedView::new(
                "error",
                caption(&format!("{prefix}{}", triage::display_output(error))),
            ));
        }
        body
    }
}

impl TerminalApp {
    pub(super) fn health_services_action(&mut self, action: Action) {
        if !self.health.open {
            return;
        }
        if matches!(action, Action::Open) && self.health.services.is_none() {
            self.health.pending = None;
            self.health.disk = None;
            self.health.services = Some(Browser::default());
            return;
        }
        let Some(browser) = self.health.services.as_mut() else {
            return;
        };
        match action {
            Action::Back if browser.journal_unit.is_some() => {
                browser.pending = None;
                browser.journal_unit = None;
                browser.journal_text = None;
                browser.error = None;
                browser.started = true;
            }
            Action::Back => {
                self.health.services = None;
                self.health.next_sample = None;
            }
            Action::Refresh if !browser.pending() => browser.started = false,
            Action::Filter(query) if browser.journal_unit.is_none() && browser.query != query => {
                browser.query = query;
                browser.page = 0;
                browser.update_matches();
            }
            Action::Page(page) if browser.journal_unit.is_none() => {
                browser.page = page.min(browser.matches.len().saturating_sub(1) / PAGE);
            }
            Action::Journal(unit)
                if browser.journal_unit.is_none()
                    && !browser.pending()
                    && unit.has_journal()
                    && browser.services.iter().any(|service| service.unit == unit) =>
            {
                browser.journal_unit = Some(unit);
                browser.started = false;
                browser.error = None;
            }
            Action::Finished(ticket, result)
                if browser
                    .pending
                    .as_ref()
                    .is_some_and(|(current, _)| Arc::ptr_eq(current, &ticket)) =>
            {
                browser.pending = None;
                match result {
                    Ok(Data::List(services)) => {
                        browser.services = services;
                        browser.update_matches();
                        browser.page = browser
                            .page
                            .min(browser.matches.len().saturating_sub(1) / PAGE);
                        browser.error = None;
                    }
                    Ok(Data::Journal(text)) => {
                        let text = triage::display_output(&text);
                        browser.journal_text = Some(if text.trim().is_empty() {
                            "No journal entries available for this service".into()
                        } else {
                            text
                        });
                        browser.error = None;
                    }
                    Err(error) => browser.error = Some(error),
                }
            }
            _ => {}
        }
    }

    pub(super) fn reconcile_services(
        &mut self,
        connection: Connection,
        ctx: &ComponentContext<Self>,
    ) {
        if self
            .health
            .services
            .as_ref()
            .is_none_or(|browser| browser.started)
        {
            return;
        }
        let target = self
            .triage_session()
            .context("The SSH pane is closed")
            .and_then(|session| session.health_target(connection.generation));
        let browser = self.health.services.as_mut().unwrap();
        browser.started = true;
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                browser.error = Some(error.to_string());
                return;
            }
        };
        let unit = browser.journal_unit.clone();
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        browser.pending = Some((ticket.clone(), cancel));
        browser.error = None;
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("SSH Services worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let response = if let Some(unit) = unit {
                    target
                        .service_journal_blocking(unit, canceled)
                        .map(Data::Journal)
                } else {
                    target.services_blocking(canceled).map(Data::List)
                };
                message(Action::Finished(
                    ticket,
                    response.map_err(|error| format!("{error:#}")),
                ))
            },
            rejected,
        );
    }
}
