use super::*;
use std::collections::VecDeque;
use w11term::ssh::health::LogFollowSnapshot;

pub enum Edit {
    Window(ContainerEventsWindow),
    Filter(String),
    Page(usize),
    Inspect(DockerEventResource),
    Pause,
}

struct Live {
    stream: log::Follow,
    first_snapshot: bool,
}

#[derive(Default)]
struct LiveTail {
    next: usize,
    shortened: bool,
    invalid_record: bool,
}

struct Snapshot {
    window: ContainerEventsWindow,
    events: VecDeque<(usize, DockerEvent)>,
    tail: Option<LiveTail>,
}

impl Snapshot {
    fn live(window: ContainerEventsWindow) -> Self {
        Self {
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
                });
                self.page = 0;
            }
            Err(error) => self.follow_status = Some(triage::display_output(&format!("{error:#}"))),
        }
    }

    pub fn poll_follow(&mut self) {
        let Some(live) = &mut self.follow else {
            return;
        };
        let Some(update) = live.stream.poll() else {
            return;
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
    }

    fn pause_follow(&mut self) {
        self.poll_follow();
        if self.follow.take().is_some() {
            self.follow_status = Some("Docker activity paused".into());
        }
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
                self.filter = filter;
                self.page = 0;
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
        let filter = self.filter.to_lowercase();
        self.snapshot
            .iter()
            .flat_map(|snapshot| snapshot.events.iter().map(|(index, row)| (*index, row)))
            .filter(move |(_, row)| {
                let haystack = format!(
                    "{} {} {} {} {} {} {}",
                    row.kind,
                    row.event.action,
                    row.name.as_deref().unwrap_or_default(),
                    row.id,
                    row.scope.as_deref().unwrap_or_default(),
                    row.compose_project.as_deref().unwrap_or_default(),
                    row.compose_service.as_deref().unwrap_or_default(),
                )
                .to_lowercase();
                filter
                    .split_whitespace()
                    .all(|term| haystack.contains(term))
            })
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
                    .placeholder_text("Filter by type, action, object, ID, or scope")
                    .text(&self.filter)
                    .on_text_changed(ctx.callback(move |query| {
                        message(Action::DockerActivity(
                            filter_visit.clone(),
                            Edit::Filter(query),
                        ))
                    })),
            ),
            KeyedView::new(
                "activity-follow",
                Button::new()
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
                    .content(follow_label),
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
        if let Some(status) = &self.follow_status {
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
                    KeyedView::new(format!("docker-event:{index}:{view_kind}"), content)
                }),
        );
        fields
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
