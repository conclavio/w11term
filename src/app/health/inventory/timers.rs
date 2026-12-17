use super::*;
use chrono::{DateTime, Utc};

mod calendar;
mod details;

pub enum Action {
    Filter(String),
    Page(usize),
    Inspect(String),
}

pub enum CalendarAction {
    Open,
    Select(usize),
}

pub(super) struct Picker {
    pub visit: Arc<()>,
    requested: bool,
    error: Option<String>,
    rows: Option<Vec<SystemdTimer>>,
    installed_complete: bool,
    query: String,
    page: usize,
    service: Option<ServiceUnit>,
    details: Option<details::Inspector>,
}

impl Picker {
    pub fn new() -> Self {
        Self {
            visit: Arc::new(()),
            requested: true,
            error: None,
            rows: None,
            installed_complete: false,
            query: String::new(),
            page: 0,
            service: None,
            details: None,
        }
    }

    pub fn for_service(service: ServiceUnit) -> Self {
        Self {
            service: Some(service),
            ..Self::new()
        }
    }

    pub(super) fn prepare_for_sibling(&mut self) -> bool {
        let Some(rows) = &self.rows else { return false };
        if self.service.is_some() || self.requested || self.error.is_some() {
            return false;
        }
        if let Some(details) = &mut self.details {
            if details.requested
                || details.error.is_some()
                || !rows
                    .iter()
                    .any(|row| row.name == details.name && row.can_inspect())
                || details
                    .reading
                    .as_ref()
                    .is_none_or(|reading| reading.timer.name != details.name)
            {
                return false;
            }
            if let Some(calendar) = &mut details.calendar
                && !calendar.prepare_for_sibling()
            {
                return false;
            }
            details.visit = Arc::new(());
        }
        self.visit = Arc::new(());
        true
    }

    fn loaded(
        &mut self,
        SystemdTimerList {
            mut rows,
            installed_complete,
        }: SystemdTimerList,
    ) {
        if let Some(service) = &self.service {
            rows.retain(|timer| timer.activates_service(service));
        }
        self.rows = Some(rows);
        self.installed_complete = installed_complete;
        self.error = None;
        self.set_page(self.page);
    }

    pub fn update(&mut self, action: Action, pending: bool) {
        if self.showing_details() {
            return;
        }
        match action {
            Action::Filter(text) if self.query != text => {
                self.query = text;
                self.page = 0;
            }
            Action::Page(page) => self.set_page(page),
            Action::Inspect(name)
                if !pending
                    && !self.requested
                    && self
                        .rows
                        .iter()
                        .flatten()
                        .any(|timer| timer.name == name && timer.can_inspect()) =>
            {
                self.details = Some(details::Inspector::new(name));
            }
            Action::Filter(_) | Action::Inspect(_) => {}
        }
    }

    pub fn showing_details(&self) -> bool {
        self.details.is_some()
    }

    pub fn showing_calendar(&self) -> bool {
        self.details
            .as_ref()
            .is_some_and(|details| details.calendar.is_some())
    }

    pub fn back_label(&self) -> &'static str {
        if self.showing_calendar() {
            "Back to timer details"
        } else if self.showing_details() {
            "Back to timers"
        } else if self.service.is_some() {
            "Back to service details"
        } else {
            "Back to services"
        }
    }

    pub fn close_details(&mut self) -> bool {
        if let Some(details) = &mut self.details
            && details.calendar.take().is_some()
        {
            return true;
        }
        if self.details.take().is_none() {
            return false;
        }
        self.visit = Arc::new(());
        true
    }

    pub fn refresh(&mut self) {
        if let Some(details) = &mut self.details {
            if let Some(preview) = &mut details.calendar {
                preview.requested = true;
            } else {
                details.requested = true;
            }
        } else {
            self.requested = true;
        }
    }

    pub fn refresh_after_change(&mut self, timer: &str) {
        self.requested = true;
        if let Some(details) = &mut self.details
            && details.name == timer
        {
            details.requested = true;
        }
    }

    fn ready_details(&self, visit: &Arc<()>) -> Option<&details::Inspector> {
        self.details.as_ref().filter(|details| {
            !details.requested && details.calendar.is_none() && Arc::ptr_eq(visit, &details.visit)
        })
    }

    pub fn update_calendar(&mut self, visit: &Arc<()>, action: CalendarAction) {
        let Some(details) = &mut self.details else {
            return;
        };
        match action {
            CalendarAction::Open
                if !details.requested
                    && details.error.is_none()
                    && details.calendar.is_none()
                    && Arc::ptr_eq(visit, &details.visit) =>
            {
                details.calendar = details.reading.as_deref().and_then(calendar::Preview::new);
            }
            CalendarAction::Select(index)
                if let Some(preview) = &mut details.calendar
                    && Arc::ptr_eq(visit, &preview.visit)
                    && !preview.requested =>
            {
                preview.select(index);
            }
            _ => {}
        }
    }

    pub fn control_target(&self, visit: &Arc<()>) -> Option<TimerControlTarget> {
        self.ready_details(visit)?.control_target()
    }

    pub fn next_request(&mut self) -> Option<Request> {
        if let Some(details) = &mut self.details {
            if let Some(preview) = &mut details.calendar {
                return std::mem::take(&mut preview.requested)
                    .then(|| Request::CalendarOccurrences(preview.expression().to_owned()));
            }
            return std::mem::take(&mut details.requested)
                .then(|| Request::InspectTimer(details.name.clone()));
        }
        std::mem::take(&mut self.requested).then_some(Request::Timers {
            include_installed: self.service.is_none(),
        })
    }

    pub fn clear_error(&mut self) {
        if let Some(details) = &mut self.details {
            if let Some(preview) = &mut details.calendar {
                preview.error = None;
            } else {
                details.error = None;
            }
        } else {
            self.error = None;
        }
    }

    pub fn finish(&mut self, request: &Request, result: Result<Data, String>) {
        match (request, &mut self.details) {
            (Request::CalendarOccurrences(expression), Some(details)) => {
                if let Some(preview) = &mut details.calendar
                    && preview.expression() == expression
                {
                    preview.finish(result);
                }
            }
            (Request::InspectTimer(name), Some(details)) if name == &details.name => match result {
                Ok(Data::TimerDetails(data)) => {
                    if let Some(service) = &self.service
                        && !data.timer.activates_service(service)
                    {
                        details.error = Some(format!(
                            "This timer no longer activates {}. Refresh the timer list.",
                            service.name()
                        ));
                    } else {
                        details.reading = Some(data);
                        details.error = None;
                    }
                }
                Err(error) => details.error = Some(error),
                _ => {}
            },
            (Request::Timers { .. }, None) => match result {
                Ok(Data::Timers(rows)) => self.loaded(rows),
                Err(error) => self.error = Some(error),
                _ => {}
            },
            _ => {}
        }
    }

    fn journal_selection(
        &self,
        visit: &Arc<()>,
        timer: &str,
        unit: &ServiceUnit,
        trigger: Option<DateTime<Utc>>,
    ) -> Option<(&'static str, Option<LogRange>)> {
        let activates = |row: &SystemdTimer| row.name == timer && row.activates_service(unit);
        if let Some(details) = &self.details {
            if details.requested
                || details.calendar.is_some()
                || !Arc::ptr_eq(visit, &details.visit)
            {
                return None;
            }
            let reading = details
                .reading
                .as_ref()
                .filter(|reading| activates(&reading.timer))?;
            let range = match trigger {
                Some(trigger)
                    if details.error.is_none()
                        && reading.timer.last == Some(trigger)
                        && self.service.as_ref().is_none_or(|service| service == unit) =>
                {
                    Some(LogRange::around_sample(trigger)?)
                }
                None if self.service.is_none() => None,
                _ => return None,
            };
            return Some(("Back to timer details", range));
        }
        (self.service.is_none()
            && trigger.is_none()
            && !self.requested
            && Arc::ptr_eq(visit, &self.visit)
            && self.rows.iter().flatten().any(activates))
        .then_some(("Back to timers", None))
    }

    fn set_page(&mut self, page: usize) {
        self.page = page.min(self.matches().len().saturating_sub(1) / PAGE);
    }

    fn matches(&self) -> Vec<&SystemdTimer> {
        let query = filter::Filter::new(Kind::Systemd, &self.query);
        self.rows
            .iter()
            .flatten()
            .filter(|timer| query.matches_timer(timer))
            .collect()
    }

    pub fn configuration_location<'a>(
        &self,
        visit: &Arc<()>,
        path: &'a str,
    ) -> Option<(&'a str, &'a str)> {
        self.ready_details(visit)?.configuration_location(path)
    }

    pub fn fields(
        &self,
        pending: bool,
        files_allowed: bool,
        change_allowed: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        if let Some(details) = &self.details {
            if let Some(preview) = &details.calendar {
                return preview.fields(&details.name, pending, ctx);
            }
            return details.fields(
                pending,
                files_allowed,
                change_allowed,
                self.service.as_ref(),
                ctx,
            );
        }
        let mut body = Vec::new();
        if let Some(service) = &self.service {
            body.push(KeyedView::new(
                "service",
                caption(&format!("Timers activating {}", service.name())),
            ));
        }
        let loading = self.requested || pending;
        let visit = self.visit.clone();
        let filter_hint = if self.service.is_some() {
            "Filter timers or activated units"
        } else {
            "Filter timers, activated units, or file state"
        };
        body.push(KeyedView::new(
            "filter",
            TextBox::new()
                .automation_name("Filter systemd timers")
                .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                .placeholder_text(filter_hint)
                .text(&self.query)
                .on_text_changed(ctx.callback(move |text| {
                    message(super::Action::TimerList(
                        visit.clone(),
                        Action::Filter(text),
                    ))
                }))
                .tooltip_with(title_tools::below(
                    "Combine words or use unit:backup.timer for an exact, case-sensitive timer name."
                )),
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
        if self.service.is_none() && !self.installed_complete {
            body.push(KeyedView::new(
                "installed-incomplete",
                caption("Installed timer files unavailable · Showing loaded timers"),
            ));
        }
        if rows.is_empty() {
            let empty = if self.service.is_some() {
                "No loaded timers activate this service"
            } else if self.installed_complete {
                "No installed or loaded system timers"
            } else {
                "No loaded system timers"
            };
            body.push(KeyedView::new("empty", caption(empty)));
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
        let [next, last] = timer_times(timer);
        let visit = self.visit.clone();
        let name = timer.name.clone();
        let mut fields = vec![KeyedView::new("next", detail(&timer.name, &next))];
        if timer.listed_by_manager {
            fields.push(KeyedView::new("last", caption(&last)));
        }
        if let Some(state) = &timer.installed {
            fields.push(KeyedView::new(
                "unit-file-state",
                caption(&format!("Unit file state · {state}")),
            ));
        }
        if timer.can_inspect() {
            fields.push(KeyedView::new(
                "inspect",
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .is_enabled(enabled)
                    .automation_name(format!("Inspect timer {name}"))
                    .on_click(ctx.callback(move |_| {
                        message(super::Action::TimerList(
                            visit.clone(),
                            Action::Inspect(name.clone()),
                        ))
                    }))
                    .content("Inspect schedule"),
            ));
        }
        StackPanel::new()
            .spacing(3.0)
            .margin(Thickness::xy(0.0, 4.0))
            .keyed_children(fields.into_iter().chain(activations(
                timer,
                &self.visit,
                self.service.is_none(),
                enabled,
                ctx,
            )))
    }
}

fn timer_times(timer: &SystemdTimer) -> [String; 2] {
    if !timer.listed_by_manager {
        return [
            "No loaded schedule".into(),
            "No last trigger reported".into(),
        ];
    }
    [
        timer.next.map_or_else(
            || "No next trigger reported".into(),
            |time| format!("Next scheduled · {}", inspection::local_time(time)),
        ),
        timer.last.map_or_else(
            || "No last trigger reported".into(),
            |time| format!("Last triggered · {}", inspection::local_time(time)),
        ),
    ]
}

fn activations<'a>(
    timer: &'a SystemdTimer,
    visit: &'a Arc<()>,
    offer_journal: bool,
    enabled: bool,
    ctx: &'a ViewContext<TerminalApp>,
) -> impl Iterator<Item = KeyedView> + 'a {
    timer.activates.iter().map(move |item| {
        let label = if timer.listed_by_manager {
            format!("Activates {}", item.name)
        } else {
            format!("Configured to activate {}", item.name)
        };
        let row = if let Some(service) = &item.service
            && offer_journal
        {
            let visit = visit.clone();
            let name = timer.name.clone();
            let service = service.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(enabled)
                .automation_name(format!("Journal for timer service {}", item.name))
                .on_click(ctx.callback(move |_| {
                    message(super::Action::OpenTimerJournal {
                        visit: visit.clone(),
                        timer: name.clone(),
                        unit: service.clone(),
                        trigger: None,
                    })
                }))
                .content(label)
        } else {
            caption(&label).into()
        };
        KeyedView::new(format!("target:{}", item.name), row)
    })
}

impl TerminalApp {
    pub(super) fn open_service_timers(&mut self, visit: &Arc<()>) {
        let Some(service) = self
            .health
            .inventory
            .as_ref()
            .filter(|browser| !browser.pending())
            .and_then(|browser| browser.inspection.as_ref())
            .and_then(|inspection| inspection.timer_service(visit))
        else {
            return;
        };
        let mut browser = Browser::new(Kind::Systemd);
        browser.timers = Some(Picker::for_service(service));
        browser.return_browser = self.health.inventory.take().map(Box::new);
        self.health.inventory = Some(browser);
    }

    pub(super) fn open_timer_journal(
        &mut self,
        visit: &Arc<()>,
        timer: &str,
        unit: ServiceUnit,
        trigger: Option<DateTime<Utc>>,
    ) {
        let Some(browser) = self.health.inventory.as_ref() else {
            return;
        };
        if browser.pending() || browser.action_review.is_some() {
            return;
        }
        let Some((label, range)) = browser
            .timers
            .as_ref()
            .and_then(|picker| picker.journal_selection(visit, timer, &unit, trigger))
        else {
            return;
        };
        let name = unit.name().to_owned();
        self.open_timer_log(
            LogSource::Target(InventoryTarget::Service(unit), JournalFilter::default()),
            name,
            label,
            range,
        );
    }

    pub(super) fn open_timer_unit_journal(&mut self, visit: &Arc<()>) {
        let Some(unit) = self
            .health
            .inventory
            .as_ref()
            .filter(|browser| !browser.pending() && browser.action_review.is_none())
            .and_then(|browser| browser.timers.as_ref())
            .and_then(|picker| picker.ready_details(visit))
            .and_then(details::Inspector::journal_unit)
        else {
            return;
        };
        let name = unit.name().to_owned();
        self.open_timer_log(
            LogSource::Timer(unit, JournalFilter::default()),
            name,
            "Back to timer details",
            None,
        );
    }

    fn open_timer_log(
        &mut self,
        source: LogSource,
        name: String,
        label: &'static str,
        range: Option<LogRange>,
    ) {
        let mut journal = Browser::new(Kind::Systemd);
        journal.direct = true;
        journal.return_label = label;
        journal.start_range = range;
        journal.select_log(source, name);
        journal.return_browser = self.health.inventory.take().map(Box::new);
        self.health.inventory = Some(journal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_completed_standalone_timer_list_changes_shells() {
        let mut picker = Picker::new();
        let old = picker.visit.clone();
        picker.update(Action::Filter("cache".into()), false);
        assert!(!picker.prepare_for_sibling());
        let request = picker.next_request().unwrap();
        assert!(!picker.prepare_for_sibling());
        picker.finish(
            &request,
            Ok(Data::Timers(SystemdTimerList {
                installed_complete: true,
                rows: vec![SystemdTimer {
                    name: "cache.timer".into(),
                    listed_by_manager: true,
                    installed: Some("enabled".into()),
                    next: None,
                    last: None,
                    activates: vec![],
                }],
            })),
        );
        assert!(picker.prepare_for_sibling());
        assert!(!Arc::ptr_eq(&old, &picker.visit));
        assert!(picker.next_request().is_none());
        assert_eq!(picker.query, "cache");
        picker.update(Action::Inspect("cache.timer".into()), false);
        assert!(!picker.prepare_for_sibling());
        let details = picker.next_request().unwrap();
        assert!(!picker.prepare_for_sibling());
        picker.finish(&details, Err("read failed".into()));
        assert!(!picker.prepare_for_sibling());
        assert!(picker.close_details());
        picker.refresh();
        assert!(!picker.prepare_for_sibling());
        let refresh = picker.next_request().unwrap();
        picker.finish(&refresh, Err("refresh failed".into()));
        assert!(!picker.prepare_for_sibling());
        picker.clear_error();
        picker.service = Some(ServiceUnit::parse_instance("cache.service").unwrap());
        assert!(!picker.prepare_for_sibling());
    }
}
