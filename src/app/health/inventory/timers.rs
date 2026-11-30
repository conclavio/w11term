use super::*;

pub enum Action {
    Filter(String),
    Page(usize),
}

pub(super) struct Picker {
    pub visit: Arc<()>,
    pub requested: bool,
    pub error: Option<String>,
    rows: Option<Vec<SystemdTimer>>,
    query: String,
    page: usize,
}

impl Picker {
    pub fn new() -> Self {
        Self {
            visit: Arc::new(()),
            requested: true,
            error: None,
            rows: None,
            query: String::new(),
            page: 0,
        }
    }

    pub fn loaded(&mut self, rows: Vec<SystemdTimer>) {
        self.rows = Some(rows);
        self.error = None;
        self.set_page(self.page);
    }

    pub fn update(&mut self, action: Action) {
        match action {
            Action::Filter(text) if self.query != text => {
                self.query = text;
                self.page = 0;
            }
            Action::Page(page) => self.set_page(page),
            Action::Filter(_) => {}
        }
    }

    pub fn has_activation(&self, timer: &str, unit: &ServiceUnit) -> bool {
        !self.requested
            && self.rows.iter().flatten().any(|row| {
                row.name == timer
                    && row
                        .activates
                        .iter()
                        .any(|item| item.service.as_ref() == Some(unit))
            })
    }

    fn set_page(&mut self, page: usize) {
        self.page = page.min(self.matches().len().saturating_sub(1) / PAGE);
    }

    fn matches(&self) -> Vec<&SystemdTimer> {
        let query = self.query.trim().to_ascii_lowercase();
        self.rows
            .iter()
            .flatten()
            .filter(|timer| {
                query.is_empty()
                    || timer.name.to_ascii_lowercase().contains(&query)
                    || timer
                        .activates
                        .iter()
                        .any(|item| item.name.to_ascii_lowercase().contains(&query))
            })
            .collect()
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let mut body = Vec::new();
        let loading = self.requested || pending;
        let visit = self.visit.clone();
        body.push(KeyedView::new(
            "filter",
            TextBox::new()
                .automation_name("Filter systemd timers")
                .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                .placeholder_text("Filter timers or activated units")
                .text(&self.query)
                .on_text_changed(ctx.callback(move |text| {
                    message(super::Action::TimerList(
                        visit.clone(),
                        Action::Filter(text),
                    ))
                })),
        ));
        if loading {
            body.push(KeyedView::new(
                "loading",
                caption("Reading systemd timers…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = triage::display_output(error);
            let label = if self.rows.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            body.push(KeyedView::new("error", caption(&label)));
        }
        let Some(rows) = &self.rows else { return body };
        if rows.is_empty() {
            body.push(KeyedView::new("empty", caption("No loaded system timers")));
            return body;
        }
        let matches = self.matches();
        body.push(KeyedView::new(
            "count",
            caption(&format!("{} of {} timers", matches.len(), rows.len())),
        ));
        let pages = matches.len().div_ceil(PAGE);
        if pages > 1 {
            body.push(self.page_controls(pages, ctx));
        }
        body.extend(
            matches
                .into_iter()
                .skip(self.page * PAGE)
                .take(PAGE)
                .map(|timer| {
                    KeyedView::new(
                        format!("timer:{}", timer.name),
                        self.row(timer, !loading, ctx),
                    )
                }),
        );
        body
    }

    fn page_controls(&self, pages: usize, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        let button = |label, enabled, page| {
            let visit = self.visit.clone();
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| {
                    message(super::Action::TimerList(visit.clone(), Action::Page(page)))
                }))
                .content(label)
        };
        KeyedView::new(
            "pages",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    button("Previous", self.page > 0, self.page.saturating_sub(1)),
                    caption(&format!("{} / {pages}", self.page + 1)),
                    button("Next", self.page + 1 < pages, self.page + 1),
                )),
        )
    }

    fn row(&self, timer: &SystemdTimer, enabled: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let next = timer.next.map_or_else(
            || "No next trigger reported".into(),
            |time| format!("Next scheduled · {}", inspection::local_time(time)),
        );
        let last = timer.last.map_or_else(
            || "No last trigger reported".into(),
            |time| format!("Last triggered · {}", inspection::local_time(time)),
        );
        let times = [
            KeyedView::new("next", detail(&timer.name, &next)),
            KeyedView::new("last", caption(&last)),
        ];
        let targets = timer.activates.iter().map(|item| {
            let label = format!("Activates {}", item.name);
            let row = if let Some(service) = &item.service {
                let visit = self.visit.clone();
                let name = timer.name.clone();
                let service = service.clone();
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .is_enabled(enabled)
                    .automation_name(format!("Journal for timer service {}", item.name))
                    .on_click(ctx.callback(move |_| {
                        message(super::Action::OpenTimerJournal(
                            visit.clone(),
                            name.clone(),
                            service.clone(),
                        ))
                    }))
                    .content(label)
            } else {
                caption(&label).into()
            };
            KeyedView::new(format!("target:{}", item.name), row)
        });
        StackPanel::new()
            .spacing(3.0)
            .margin(Thickness::xy(0.0, 4.0))
            .keyed_children(times.into_iter().chain(targets))
            .into()
    }
}

impl TerminalApp {
    pub(super) fn open_timer_journal(&mut self, visit: &Arc<()>, timer: &str, unit: ServiceUnit) {
        let Some(browser) = self.health.inventory.as_ref() else {
            return;
        };
        if browser.pending()
            || !browser.timers.as_ref().is_some_and(|picker| {
                Arc::ptr_eq(&picker.visit, visit) && picker.has_activation(timer, &unit)
            })
        {
            return;
        }
        let mut journal = Browser::new(Kind::Systemd);
        journal.direct = true;
        journal.return_label = "Back to timers";
        let name = unit.name().to_owned();
        journal.select_log(LogSource::Target(InventoryTarget::Service(unit)), name);
        journal.return_browser = self.health.inventory.take().map(Box::new);
        self.health.inventory = Some(journal);
    }
}
