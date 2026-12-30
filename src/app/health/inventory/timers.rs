use super::*;
use chrono::{DateTime, Utc};

mod calendar;
mod details;

pub enum Action {
    Filter(String),
    Schedule(Schedule),
    Order(Order),
    Page(usize),
    Inspect(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Next,
    Last,
    Name,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Schedule {
    All,
    Scheduled,
    NoNext,
    NoLast,
    NotLoaded,
}

impl Schedule {
    fn matches(self, timer: &SystemdTimer) -> bool {
        match self {
            Self::All => true,
            Self::Scheduled => timer.listed_by_manager && timer.next.is_some(),
            Self::NoNext => timer.listed_by_manager && timer.next.is_none(),
            Self::NoLast => timer.listed_by_manager && timer.last.is_none(),
            Self::NotLoaded => !timer.listed_by_manager,
        }
    }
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
    schedule: Schedule,
    order: Order,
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
            schedule: Schedule::All,
            order: Order::Next,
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
        if !self.has_installed_list() && self.schedule == Schedule::NotLoaded {
            self.schedule = Schedule::All;
            self.page = 0;
        }
        self.error = None;
        self.set_page(self.page);
    }

    fn has_installed_list(&self) -> bool {
        self.service.is_none() && self.installed_complete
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
            Action::Order(order) if self.order != order => {
                self.order = order;
                self.page = 0;
            }
            Action::Schedule(schedule)
                if self.schedule != schedule
                    && (schedule != Schedule::NotLoaded || self.has_installed_list()) =>
            {
                self.schedule = schedule;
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
            Action::Filter(_) | Action::Inspect(_) | Action::Order(_) | Action::Schedule(_) => {}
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
    ) -> Option<(&'static str, Option<LogEvent>)> {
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
            let event = match trigger {
                Some(trigger)
                    if details.error.is_none()
                        && reading.timer.last == Some(trigger)
                        && self.service.as_ref().is_none_or(|service| service == unit) =>
                {
                    Some(LogEvent::new(trigger)?)
                }
                None if self.service.is_none() => None,
                _ => return None,
            };
            return Some(("Back to timer details", event));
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
        let mut rows: Vec<_> = self
            .rows
            .iter()
            .flatten()
            .filter(|timer| self.schedule.matches(timer) && query.matches_timer(timer))
            .collect();
        match self.order {
            // The SSH parser already puts the next trigger first, then loaded
            // timers without a date, followed by installed-only unit files.
            Order::Next => {}
            Order::Last => rows.sort_unstable_by_key(|t| {
                (!t.listed_by_manager, std::cmp::Reverse(t.last), &t.name)
            }),
            Order::Name => rows.sort_unstable_by_key(|t| &t.name),
        }
        rows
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
        body.push(self.list_options(ctx));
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

    fn list_options(&self, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        const SCHEDULES: &[(Schedule, &str)] = &[
            (Schedule::All, "All timers"),
            (Schedule::Scheduled, "Scheduled"),
            (Schedule::NoNext, "No next trigger"),
            (Schedule::NoLast, "No last trigger"),
            (Schedule::NotLoaded, "Not loaded"),
        ];
        const ORDERS: &[(Order, &str)] = &[
            (Order::Next, "Next scheduled"),
            (Order::Last, "Last triggered"),
            (Order::Name, "Name"),
        ];
        let schedules = if self.has_installed_list() {
            SCHEDULES
        } else {
            &SCHEDULES[..SCHEDULES.len() - 1]
        };
        let visit = self.visit.clone();
        let schedule = ComboBox::new()
            .automation_name("Schedule")
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .items_source(schedules.iter().map(|&(_, label)| label))
            .selected_index(schedules.iter().position(|&(s, _)| s == self.schedule))
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index.and_then(|i| schedules.get(i)).map_or(Message::ControlIdle, |&(s, _)| {
                    message(super::Action::TimerList(visit.clone(), Action::Schedule(s)))
                })
            }))
            .tooltip("Missing trigger times refer to loaded timers only. A missing last trigger does not establish whether a timer has run.");
        let visit = self.visit.clone();
        let order = ComboBox::new()
            .grid_column(1)
            .automation_name("Timer order")
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .items_source(ORDERS.iter().map(|&(_, label)| label))
            .selected_index(ORDERS.iter().position(|&(o, _)| o == self.order))
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index
                    .and_then(|i| ORDERS.get(i))
                    .map_or(Message::ControlIdle, |&(o, _)| {
                        message(super::Action::TimerList(visit.clone(), Action::Order(o)))
                    })
            }))
            .tooltip("Show upcoming triggers first, recent triggers first, or sort by timer name.");
        KeyedView::new(
            "timer-options",
            Grid::new()
                .columns([GridLength::STAR, GridLength::STAR])
                // WinUI extends each combo's focus bounds past its grid cell.
                .column_spacing(10.0)
                .children((schedule, order)),
        )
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
            .and_then(|inspection| inspection.service_unit(visit))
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
        let Some((label, event)) = browser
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
            event,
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
        event: Option<LogEvent>,
    ) {
        let mut journal = Browser::direct_journal(source, name, label, event);
        journal.return_browser = self.health.inventory.take().map(Box::new);
        self.health.inventory = Some(journal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timer(name: &str, next: Option<i64>, last: Option<i64>) -> SystemdTimer {
        let time = |seconds| DateTime::from_timestamp(seconds, 0);
        SystemdTimer {
            name: format!("{name}.timer"),
            listed_by_manager: true,
            installed: Some("enabled".into()),
            next: next.and_then(time),
            last: last.and_then(time),
            activates: vec![],
        }
    }

    fn names(picker: &Picker) -> Vec<&str> {
        picker
            .matches()
            .into_iter()
            .map(|t| t.name.as_str())
            .collect()
    }

    #[test]
    fn timer_sort_distinguishes_missing_trigger_times_from_unloaded_files() {
        let mut picker = Picker::new();
        let mut file = timer("a", None, None);
        file.listed_by_manager = false;
        picker.loaded(SystemdTimerList {
            rows: vec![
                timer("b", Some(10), None),
                timer("c", Some(20), Some(4)),
                timer("e", Some(30), Some(9)),
                timer("d", None, Some(9)),
                file,
            ],
            installed_complete: true,
        });
        assert_eq!(
            names(&picker),
            ["b.timer", "c.timer", "e.timer", "d.timer", "a.timer"]
        );
        picker.update(Action::Order(Order::Last), false);
        assert_eq!(
            names(&picker),
            ["d.timer", "e.timer", "c.timer", "b.timer", "a.timer"]
        );
        picker.update(Action::Schedule(Schedule::Scheduled), false);
        assert_eq!(names(&picker), ["e.timer", "c.timer", "b.timer"]);
        picker.update(Action::Filter("unit:c.timer".into()), false);
        assert_eq!(names(&picker), ["c.timer"]);
        picker.update(Action::Filter(String::new()), false);
        for (schedule, name) in [
            (Schedule::NoNext, "d.timer"),
            (Schedule::NoLast, "b.timer"),
            (Schedule::NotLoaded, "a.timer"),
        ] {
            picker.update(Action::Schedule(schedule), false);
            assert_eq!(names(&picker), [name]);
        }
        picker.update(Action::Schedule(Schedule::All), false);
        picker.update(Action::Order(Order::Name), false);
        assert_eq!(
            names(&picker),
            ["a.timer", "b.timer", "c.timer", "d.timer", "e.timer"]
        );
    }

    #[test]
    fn timer_options_apply_before_paging_and_handle_partial_refreshes() {
        let mut picker = Picker::new();
        let list = |n: usize, installed_complete| SystemdTimerList {
            rows: (0..n)
                .map(|i| timer(&i.to_string(), Some(i as i64), Some(i as i64)))
                .collect(),
            installed_complete,
        };
        picker.loaded(list(PAGE + 1, true));
        picker.update(Action::Page(1), false);
        assert_eq!(picker.page, 1);
        picker.update(Action::Order(Order::Last), false);
        assert_eq!(picker.page, 0);
        assert_eq!(names(&picker)[0], format!("{PAGE}.timer"));
        picker.update(Action::Page(1), false);
        picker.update(Action::Schedule(Schedule::Scheduled), false);
        assert_eq!(picker.page, 0);
        picker.update(Action::Page(1), false);
        picker.loaded(list(2, false));
        assert_eq!(picker.page, 0);
        assert_eq!(names(&picker), ["1.timer", "0.timer"]);
        assert!(picker.schedule == Schedule::Scheduled);
        picker.loaded(list(2, true));
        picker.update(Action::Schedule(Schedule::NotLoaded), false);
        assert!(names(&picker).is_empty());
        picker.loaded(list(2, false));
        picker.update(Action::Schedule(Schedule::NotLoaded), false);
        assert!(picker.schedule == Schedule::All);
        assert_eq!(names(&picker), ["1.timer", "0.timer"]);
    }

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
