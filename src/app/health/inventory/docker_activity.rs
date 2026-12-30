use super::*;
use std::collections::VecDeque;
use w11term::ssh::health::{DockerActivityFilter, LogFollowSnapshot};

pub enum Edit {
    Window(ContainerEventsWindow),
    Filter(String),
    Page(usize),
    Inspect(DockerEventResource),
    Pause,
    ToggleWatch(Arc<()>),
}

struct Live {
    stream: log::Follow,
    first_snapshot: bool,
    watch_ticket: Arc<()>,
}

#[derive(Default)]
struct LiveTail {
    next: usize,
    shortened: bool,
    invalid_record: bool,
}

struct Snapshot {
    ticket: Arc<()>,
    window: ContainerEventsWindow,
    events: VecDeque<(usize, DockerEvent)>,
    tail: Option<LiveTail>,
}

impl Snapshot {
    fn live(window: ContainerEventsWindow) -> Self {
        Self {
            ticket: Arc::new(()),
            window,
            events: VecDeque::new(),
            tail: Some(LiveTail::default()),
        }
    }

    fn accept(&mut self, raw: LogFollowSnapshot, scope: Option<&ComposeActivityScope>) {
        let Some(tail) = &mut self.tail else {
            return;
        };
        tail.shortened |= raw.shortened;
        let end = raw.first + raw.lines.len();
        if end <= tail.next {
            return;
        }
        while self
            .events
            .back()
            .is_some_and(|(index, _)| *index < raw.first)
        {
            self.events.pop_back();
        }
        let offset = tail.next.saturating_sub(raw.first);
        for (index, line) in raw.lines.iter().enumerate().skip(offset) {
            if line.trim().is_empty() {
                continue;
            }
            match DockerEvent::from_scoped_activity_line(line, scope) {
                Ok(Some(event)) => self.events.push_front((raw.first + index, event)),
                Ok(None) => (),
                Err(_) => tail.invalid_record = true,
            }
        }
        tail.next = end;
    }
}

pub(super) struct History {
    visit: Arc<()>,
    scope: Option<ComposeActivityScope>,
    requested: bool,
    window: ContainerEventsWindow,
    snapshot: Option<Snapshot>,
    follow: Option<Live>,
    follow_status: Option<String>,
    error: Option<String>,
    filter: String,
    page: usize,
}

impl History {
    pub fn new(scope: Option<ComposeActivityScope>) -> Self {
        Self {
            visit: Arc::new(()),
            scope,
            requested: true,
            window: ContainerEventsWindow::default(),
            snapshot: None,
            follow: None,
            follow_status: None,
            error: None,
            filter: String::new(),
            page: 0,
        }
    }

    pub fn scope(&self) -> Option<&ComposeActivityScope> {
        self.scope.as_ref()
    }

    pub(super) fn active_follow(&self) -> Option<&LogFollow> {
        self.follow.as_ref().map(|live| live.stream.stream())
    }

    pub(super) fn prepare_for_sibling(&mut self) -> bool {
        if self.requested
            || self.error.is_some()
            || (self.snapshot.is_none() && self.follow.is_none())
        {
            return false;
        }
        self.visit = Arc::new(());
        true
    }

    pub fn title(&self) -> &'static str {
        if self.scope.is_some() {
            "Compose container activity"
        } else {
            "Docker activity"
        }
    }

    pub fn inspection_back_label(&self) -> &'static str {
        if self.scope.is_some() {
            "Back to Compose activity"
        } else {
            "Back to Docker activity"
        }
    }

    pub fn back_label(&self) -> &'static str {
        match self.scope() {
            Some(scope) if scope.service().is_some() => "Back to service containers",
            Some(_) => "Back to project containers",
            None => "Back to containers",
        }
    }

    pub fn refresh(&mut self) {
        self.pause_follow();
        self.requested = true;
    }

    pub fn next_request(&mut self) -> Option<Request> {
        std::mem::take(&mut self.requested)
            .then(|| Request::DockerActivity(self.window, self.scope.clone()))
    }

    pub fn finish(&mut self, request: &Request, result: Result<Data, String>) {
        let Request::DockerActivity(window, scope) = request else {
            return;
        };
        if self.scope != *scope {
            return;
        }
        match result {
            Ok(Data::DockerActivity(events)) => {
                self.snapshot = Some(Snapshot {
                    ticket: Arc::new(()),
                    window: *window,
                    events: events.into_iter().enumerate().collect(),
                    tail: None,
                });
                self.follow_status = None;
                self.error = None;
                self.set_page(self.page);
            }
            Err(error) => self.error = Some(error),
            _ => {}
        }
    }

    pub fn follow_window(&self, visit: &Arc<()>, pending: bool) -> Option<ContainerEventsWindow> {
        (Arc::ptr_eq(visit, &self.visit) && !pending && !self.requested && self.follow.is_none())
            .then_some(self.window)
    }

    pub fn start_follow(
        &mut self,
        result: anyhow::Result<LogFollow>,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        match result {
            Ok(stream) => {
                self.error = None;
                self.follow_status = Some("Starting Docker activity follow…".into());
                self.follow = Some(Live {
                    stream: log::Follow::new(stream, ctx),
                    first_snapshot: true,
                    watch_ticket: Arc::new(()),
                });
                self.page = 0;
            }
            Err(error) => self.follow_status = Some(triage::display_output(&format!("{error:#}"))),
        }
    }

    // Only consuming a new match should notify the active SSH generation.
    pub fn poll_follow(&mut self) -> bool {
        let Some(live) = &mut self.follow else {
            return false;
        };
        let update = live.stream.poll();
        // A burst can evict the hit from the latest update. Use the tail
        // captured at ingestion, including if the channel has since closed.
        if let Some((raw, _)) = live.stream.stream_mut().take_pause() {
            let mut snapshot = Snapshot::live(self.window);
            snapshot.accept(raw, self.scope.as_ref());
            self.snapshot = Some(snapshot);
            self.page = 0;
            self.follow = None;
            self.follow_status = Some("Paused on matching Docker event".into());
            return true;
        }
        let Some(update) = update else {
            return false;
        };
        if let Some(raw) = update.snapshot {
            if live.first_snapshot {
                live.first_snapshot = false;
                self.snapshot = Some(Snapshot::live(self.window));
            }
            if let Some(snapshot) = &mut self.snapshot {
                snapshot.accept(raw, self.scope.as_ref());
            }
            self.set_page(self.page);
        }
        self.follow_status = Some(match update.state {
            LogFollowState::Starting => "Starting Docker activity follow…".into(),
            LogFollowState::Following => "Following Docker activity".into(),
            LogFollowState::Ended => {
                self.follow = None;
                "Docker activity stream ended".into()
            }
            LogFollowState::Failed(error) => {
                self.follow = None;
                triage::display_output(&error)
            }
        });
        false
    }

    fn pause_follow(&mut self) {
        if let Some(live) = &mut self.follow {
            live.stream.stream_mut().cancel_pause();
        }
        self.poll_follow();
        self.freeze();
    }

    fn freeze(&mut self) {
        if self.follow.take().is_some() {
            self.follow_status = Some("Docker activity paused".into());
        }
    }

    fn can_open_log(&self, snapshot: &Snapshot) -> bool {
        !self.requested
            && self.error.is_none()
            && snapshot.window == self.window
            && !self.follow.as_ref().is_some_and(|live| live.first_snapshot)
    }

    pub(super) fn open_log(&mut self, row: &Row, scope: Option<HostJournal>) -> Option<Browser> {
        let snapshot = self.snapshot.as_ref()?;
        if !self.can_open_log(snapshot)
            || !Arc::ptr_eq(&row.visit, &self.visit)
            || !Arc::ptr_eq(&row.ticket, &snapshot.ticket)
        {
            return None;
        }
        // Re-resolve the original source index on the visible page. New
        // arrivals move a row but never retarget its menu to another object.
        let (_, entry) = self
            .matching()
            .skip(self.page * PAGE)
            .take(PAGE)
            .find(|(index, _)| *index == row.index)?;
        let event = LogEvent::new(entry.event.time?)?;
        let back = self.inspection_back_label();
        let log = match scope {
            None => Browser::historical_container_log(
                entry.container_id()?,
                object(entry).to_owned(),
                event,
                back,
            ),
            Some(scope) => {
                Browser::historical_host_journal(scope, event.range, back, JournalFilter::default())
                    .with_event(Some(event.at))
            }
        };
        // Preserve exactly the page the user clicked, without a final poll
        // that might evict the row or shift it to another page.
        self.freeze();
        Some(log)
    }

    pub fn edit(
        &mut self,
        visit: &Arc<()>,
        edit: Edit,
        pending: bool,
    ) -> Option<(DockerEventResource, String)> {
        if !Arc::ptr_eq(visit, &self.visit) {
            return None;
        }
        match edit {
            Edit::Window(window) if !pending && window != self.window => {
                self.refresh();
                self.window = window;
                self.page = 0;
            }
            Edit::Filter(filter) if self.filter != filter => {
                if let Some(live) = &mut self.follow {
                    live.watch_ticket = Arc::new(());
                    live.stream.stream_mut().cancel_pause();
                }
                self.filter = filter;
                self.page = 0;
            }
            Edit::ToggleWatch(ticket) if !pending && !self.requested => {
                if let Some(live) = &mut self.follow
                    && Arc::ptr_eq(&live.watch_ticket, &ticket)
                {
                    live.watch_ticket = Arc::new(());
                    let stream = live.stream.stream_mut();
                    if stream.pause_armed() {
                        stream.cancel_pause();
                    } else {
                        stream.pause_on_activity(
                            DockerActivityFilter::new(&self.filter),
                            self.scope.clone(),
                        );
                    }
                }
            }
            Edit::Page(page) => self.set_page(page),
            Edit::Pause => self.pause_follow(),
            Edit::Inspect(resource) if !pending && !self.requested && self.error.is_none() => {
                let row = self
                    .matching()
                    .skip(self.page * PAGE)
                    .take(PAGE)
                    .find(|(_, row)| row.resource().as_ref() == Some(&resource))?;
                let name = object(row.1).to_owned();
                self.pause_follow();
                return Some((resource, name));
            }
            _ => {}
        }
        None
    }

    fn matching(&self) -> impl Iterator<Item = (usize, &DockerEvent)> {
        let filter = DockerActivityFilter::new(&self.filter);
        self.snapshot
            .iter()
            .flat_map(|snapshot| snapshot.events.iter().map(|(index, row)| (*index, row)))
            .filter(move |(_, row)| filter.matches(row))
    }

    fn set_page(&mut self, page: usize) {
        self.page = page.min(self.matching().count().saturating_sub(1) / PAGE);
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let loading = pending || self.requested;
        let window_visit = self.visit.clone();
        let filter_visit = self.visit.clone();
        let follow_visit = self.visit.clone();
        let following = self.follow.is_some();
        let follow_label = if following {
            "Pause Docker activity"
        } else {
            "Follow Docker activity"
        };
        let watching = self.active_follow().is_some_and(LogFollow::pause_armed);
        let watch = if let Some(live) = &self.follow {
            let (label, glyph, tip) = if watching {
                (
                    "Cancel Docker activity watch",
                    "\u{e711}",
                    "Cancel waiting and keep following",
                )
            } else {
                (
                    "Pause on next matching Docker event",
                    "\u{e769}",
                    "Pause and notify on the next event matching this filter. Editing the filter cancels.",
                )
            };
            let ticket = live.watch_ticket.clone();
            let visit = self.visit.clone();
            title_tools::button(label)
                .is_enabled(!loading)
                .on_click(ctx.callback(move |_| {
                    message(Action::DockerActivity(
                        visit.clone(),
                        Edit::ToggleWatch(ticket.clone()),
                    ))
                }))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(tip)),
                )
        } else {
            View::empty()
        };
        let mut fields = vec![
            container_events::window_field(
                "Docker activity window",
                self.window,
                ContainerEventsWindow::OPTIONS.map(|w| (w, w.label())),
                loading,
                move |window| Action::DockerActivity(window_visit.clone(), Edit::Window(window)),
                ctx,
            ),
            KeyedView::new(
                "activity-filter",
                TextBox::new()
                    .automation_name("Filter Docker activity")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter activity, e.g. exit:137 or action:oom")
                    .text(&self.filter)
                    .on_text_changed(ctx.callback(move |query| {
                        message(Action::DockerActivity(
                            filter_visit.clone(),
                            Edit::Filter(query),
                        ))
                    }))
                    .tooltip_with(title_tools::below(
                        "Combine words and filters, e.g. service:web exit:nonzero\nMore filters include type:container, action:oom, health:unhealthy,\nsignal:9, project:edge, name:api, id:ab12 and scope:local",
                    )),
            ),
            KeyedView::new(
                "activity-follow",
                StackPanel::new().orientation(Orientation::Horizontal).spacing(4.0).children((Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .is_enabled(!loading)
                    .on_click(ctx.callback(move |_| {
                        if following {
                            message(Action::DockerActivity(follow_visit.clone(), Edit::Pause))
                        } else {
                            message(Action::FollowDockerActivity(follow_visit.clone()))
                        }
                    }))
                    .content(follow_label), watch)),
            ),
        ];
        if let Some(scope) = self.scope() {
            let project = diagnostics::safe_text(scope.project());
            let title = match scope.service() {
                Some(service) => format!("{project} / {}", diagnostics::safe_text(service)),
                None => project,
            };
            fields.insert(0, KeyedView::new("activity-compose-scope", caption(&title)));
        }
        if loading {
            fields.push(KeyedView::new(
                "activity-loading",
                caption("Reading Docker activity…"),
            ));
        }
        if let Some(error) = &self.error {
            let prefix = if self.snapshot.is_some() {
                "Previous result · "
            } else {
                ""
            };
            fields.push(KeyedView::new(
                "activity-error",
                caption(&format!("{prefix}{}", triage::display_output(error))),
            ));
        }
        if watching {
            fields.push(KeyedView::new(
                "activity-follow-status",
                caption("Waiting for matching Docker event…"),
            ));
        } else if let Some(status) = &self.follow_status {
            fields.push(KeyedView::new("activity-follow-status", caption(status)));
        }
        let Some(snapshot) = &self.snapshot else {
            return fields;
        };
        let rows = self.matching().collect::<Vec<_>>();
        let total = rows.len();
        let count = snapshot.events.len();
        let summary = if let Some(tail) = &snapshot.tail {
            if tail.shortened || tail.invalid_record {
                fields.push(KeyedView::new(
                    "activity-truncated",
                    caption("Some Docker events were dropped or could not be read."),
                ));
            }
            format!("{total} of {count} captured events")
        } else {
            format!(
                "{total} of {count} retained events · {}",
                snapshot.window.label()
            )
        };
        fields.push(KeyedView::new("activity-count", caption(&summary)));
        let pages = total.div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(Action::DockerActivity(visit.clone(), Edit::Page(page)))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "activity-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button("Newer events", self.page > 0, self.page.saturating_sub(1)),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        button("Older events", self.page + 1 < pages, self.page + 1),
                    )),
            ));
        }
        fields.extend(
            rows.into_iter()
                .skip(self.page * PAGE)
                .take(PAGE)
                .map(|(index, row)| {
                    let name = diagnostics::safe_text(object(row));
                    let kind = diagnostics::safe_text(&row.kind);
                    let title = if name.is_empty() {
                        kind
                    } else {
                        format!("{kind} · {name}")
                    };
                    let mut line = container_events::event_line(&row.event);
                    if let Some(scope) = &row.scope {
                        line.push_str(" · ");
                        line.push_str(&diagnostics::safe_text(scope));
                    }
                    if row.name.is_some() && !row.id.is_empty() && row.id != object(row) {
                        let id = row.id.get(..12).unwrap_or(&row.id);
                        line.push_str(" · ");
                        line.push_str(&diagnostics::safe_text(id));
                    }
                    let resource = row.resource();
                    if matches!(resource, Some(DockerEventResource::CurrentVolume(_))) {
                        line.push_str(" · Look up current volume");
                    }
                    let details = detail(&title, &line);
                    let (view_kind, content) = if let Some(resource) = resource {
                        let visit = self.visit.clone();
                        let label = match &resource {
                            DockerEventResource::Container(_) => {
                                format!("Inspect container {name}")
                            }
                            DockerEventResource::Network(_) => {
                                format!("Inspect Docker network {name}")
                            }
                            DockerEventResource::Image(_) => format!("Inspect Docker image {name}"),
                            DockerEventResource::CurrentVolume(_) => {
                                format!("Find current Docker volume {name}")
                            }
                        };
                        (
                            "link",
                            Button::new()
                                .style(ButtonStyle::Subtle)
                                .automation_name(label)
                                .horizontal_alignment(HorizontalAlignment::Stretch)
                                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                                .padding(Thickness::xy(5.0, 0.0))
                                .is_enabled(!loading && self.error.is_none())
                                .on_click(ctx.callback(move |_| {
                                    message(Action::DockerActivity(
                                        visit.clone(),
                                        Edit::Inspect(resource.clone()),
                                    ))
                                }))
                                .content(details),
                        )
                    } else {
                        ("text", details)
                    };
                    let tools = if !pending
                        && self.can_open_log(snapshot)
                        && row.event.time.and_then(LogEvent::new).is_some()
                    {
                        View::component::<LogMenu>(MenuInput {
                            row: Row {
                                visit: self.visit.clone(),
                                ticket: snapshot.ticket.clone(),
                                index,
                            },
                            label: format!(
                                "Logs around {title} · {}",
                                diagnostics::safe_text(&row.event.action)
                            ),
                            container: row.container_id().is_some(),
                            sender: ctx.sender(),
                        })
                    } else {
                        View::empty()
                    };
                    KeyedView::new(
                        format!("docker-event:{index}:{view_kind}"),
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .column_spacing(4.0)
                            .children((content, Border::new().grid_column(1).content(tools))),
                    )
                }),
        );
        fields
    }
}

#[derive(Clone)]
pub struct Row {
    visit: Arc<()>,
    ticket: Arc<()>,
    index: usize,
}

#[derive(Clone)]
struct MenuInput {
    row: Row,
    label: String,
    container: bool,
    sender: LocalSender<Message>,
}

// Health redraws should not dismiss a menu for a retained event.
impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.row.visit, &other.row.visit)
            && Arc::ptr_eq(&self.row.ticket, &other.row.ticket)
            && self.row.index == other.row.index
    }
}

struct LogMenu;

impl Component for LogMenu {
    type Input = MenuInput;
    type Message = ();
    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }
    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let row = input.row.clone();
        container_events::log_button(
            title_tools::button(&input.label),
            input.container,
            &input.sender,
            move |scope| Action::OpenActivityLog(row.clone(), scope),
        )
    }
}

fn object(row: &DockerEvent) -> &str {
    row.name.as_deref().unwrap_or(&row.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(first: usize, lines: &[&str], shortened: bool) -> LogFollowSnapshot {
        LogFollowSnapshot {
            first,
            lines: lines.iter().map(|&line| Arc::<str>::from(line)).collect(),
            shortened,
        }
    }

    #[test]
    fn activity_log_checks_snapshot_visit_page_and_exact_container_identity() {
        let scope = ComposeActivityScope::new("edge", Some("web")).unwrap();
        let mut history = History::new(Some(scope));
        let request = history.next_request().unwrap();
        let id = "d".repeat(64);
        let record = |name: &str, action: &str, id: &str| {
            DockerEvent::from_activity_line(
                &serde_json::json!({
                    "kind": "container", "name": name, "action": action, "id": id,
                    "time": 1782864300, "time_nano": 1782864300250000000i64,
                    "compose_project": "edge", "compose_service": "web"
                })
                .to_string(),
            )
            .unwrap()
        };
        let events = || {
            Data::DockerActivity(
                (0..PAGE)
                    .map(|_| record("other", "die", &"e".repeat(64)))
                    .chain([
                        record("app", "die", &id),
                        record("app", "destroy", &id),
                        record("app", "die", "short"),
                    ])
                    .collect(),
            )
        };
        history.finish(&request, Ok(events()));
        let mut row = Row {
            visit: history.visit.clone(),
            ticket: history.snapshot.as_ref().unwrap().ticket.clone(),
            index: PAGE,
        };
        assert!(history.open_log(&row, None).is_none());
        history.set_page(1);
        let log = history.open_log(&row, None).unwrap();
        assert_eq!(log.return_label, "Back to Compose activity");
        assert_eq!(log.history.event.unwrap().timestamp_millis(), 1782864300250);
        assert!(
            matches!(log.selected, Some((LogSource::Target(InventoryTarget::Container(actual), _), name))
            if actual.full() == id && name == "app")
        );
        for index in [PAGE + 1, PAGE + 2] {
            row.index = index;
            assert!(history.open_log(&row, None).is_none());
            assert!(history.open_log(&row, Some(HostJournal::Kernel)).is_some());
        }
        row.index = PAGE;
        history.filter = "other".into();
        assert!(history.open_log(&row, Some(HostJournal::System)).is_none());
        history.filter.clear();
        history.finish(&request, Ok(events()));
        assert!(history.open_log(&row, None).is_none());
        row.ticket = history.snapshot.as_ref().unwrap().ticket.clone();
        assert!(history.open_log(&row, None).is_some());
        assert!(history.prepare_for_sibling());
        assert!(history.open_log(&row, None).is_none());
        row.visit = history.visit.clone();
        history.refresh();
        assert!(history.open_log(&row, None).is_none());
    }

    #[test]
    fn live_log_action_cannot_follow_an_evicted_row_or_reused_index() {
        let event =
            r#"{"id":"net","kind":"network","action":"connect","time_nano":1234567890,"time":1}"#;
        let mut history = History::new(None);
        history.requested = false;
        let mut stream = Snapshot::live(history.window);
        stream.accept(update(0, &[event], false), None);
        let row = Row {
            visit: history.visit.clone(),
            ticket: stream.ticket.clone(),
            index: 0,
        };
        history.snapshot = Some(stream);
        assert!(history.open_log(&row, None).is_none());
        assert!(history.open_log(&row, Some(HostJournal::Kernel)).is_some());
        history
            .snapshot
            .as_mut()
            .unwrap()
            .accept(update(1, &[event], true), None);
        assert!(history.open_log(&row, Some(HostJournal::Kernel)).is_none());
        history.snapshot = Some(Snapshot::live(history.window));
        history
            .snapshot
            .as_mut()
            .unwrap()
            .accept(update(0, &[event], false), None);
        assert!(history.open_log(&row, Some(HostJournal::Kernel)).is_none());
    }

    #[test]
    fn sibling_activity_keeps_the_project_location_but_reloads_the_listing_on_back() {
        let mut browser = Browser::new(Kind::Docker);
        let mut projects = compose_projects::Projects::default();
        projects.select("edge-prod".into(), "state:running".into(), 1);
        browser.compose_projects = Some(projects);
        browser.query = "name:web".into();
        browser.page = 2;
        browser.list_loaded = true;
        browser.started = true;
        let scope = ComposeActivityScope::new("edge-prod", None).unwrap();
        let mut history = History::new(Some(scope.clone()));
        let request = history.next_request().unwrap();
        history.finish(&request, Ok(Data::DockerActivity(vec![])));
        let visit = history.visit.clone();
        history.edit(&visit, Edit::Filter("restart".into()), false);
        browser.docker_activity = Some(history);
        for _ in 0..2 {
            let view = browser.take_shared_view().unwrap();
            browser.reset(Some(&Preferences::default()));
            browser.restore_shared_view(view);
            assert!(browser.next_request().is_none());
            let activity = browser.docker_activity.as_mut().unwrap();
            assert_eq!(activity.scope(), Some(&scope));
            activity.edit(&visit, Edit::Filter("stale".into()), false);
            assert_eq!(activity.filter, "restart");
        }
        browser.docker_activity = None;
        assert_eq!(browser.compose_project(), Some("edge-prod"));
        assert_eq!(browser.query, "name:web");
        assert_eq!(browser.page, 2);
        assert!(matches!(
            browser.next_request(),
            Some(Request::Inventory(Kind::Docker))
        ));
        browser.set_rows(vec![]);
        assert_eq!(browser.page, 0);
        browser.leave_compose_view();
        assert_eq!(browser.query, "state:running");
    }

    #[test]
    fn pending_and_mismatched_activity_cannot_move_between_shells() {
        let mut browser = Browser::new(Kind::Docker);
        let mut history = History::new(None);
        history.snapshot = Some(Snapshot::live(ContainerEventsWindow::Hour));
        browser.docker_activity = Some(history);
        assert!(browser.take_shared_view().is_none());
        let activity = browser.docker_activity.as_mut().unwrap();
        activity.requested = false;
        activity.scope = ComposeActivityScope::new("other-project", None);
        assert!(browser.take_shared_view().is_none());
        assert!(browser.docker_activity.is_some());
    }

    #[test]
    fn replayed_follow_updates_do_not_duplicate_rows_and_evicted_source_lines_are_removed() {
        let a = r#"{"id":"a","kind":"volume","action":"create","time_nano":1,"time":0}"#;
        let b = r#"{"id":"b","kind":"network","action":"connect","time_nano":2,"time":0}"#;
        let c = r#"{"id":"c","kind":"container","action":"die","time_nano":3,"time":0}"#;
        let mut snapshot = Snapshot::live(ContainerEventsWindow::Hour);
        snapshot.accept(update(0, &[a, b, "invalid"], false), None);
        snapshot.accept(update(0, &[a, b, "invalid"], false), None);
        assert_eq!(snapshot.events.len(), 2);
        snapshot.accept(update(1, &[b, "invalid", c], true), None);
        let ids = snapshot
            .events
            .iter()
            .map(|(_, event)| event.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["c", "b"]);
        let tail = snapshot.tail.unwrap();
        assert_eq!(tail.next, 4);
        assert!(tail.shortened && tail.invalid_record);
    }
}
