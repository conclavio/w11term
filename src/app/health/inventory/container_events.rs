use super::*;
use chrono::Local;

#[derive(Clone, Copy)]
pub(super) enum Query {
    Recent(ContainerEventsWindow),
    Historical(LogRange),
}

pub(super) struct History {
    visit: Arc<()>,
    pub requested: bool,
    pub query: Query,
    snapshot: Option<(Query, Vec<ContainerEvent>)>,
    error: Option<String>,
}

impl History {
    pub fn new() -> Self {
        Self {
            visit: Arc::new(()),
            requested: true,
            query: Query::Recent(ContainerEventsWindow::default()),
            snapshot: None,
            error: None,
        }
    }

    pub fn historical(range: LogRange) -> Self {
        Self {
            query: Query::Historical(range),
            ..Self::new()
        }
    }

    pub fn select(&mut self, visit: &Arc<()>, window: ContainerEventsWindow) {
        if Arc::ptr_eq(&self.visit, visit)
            && matches!(self.query, Query::Recent(current) if current != window)
        {
            self.query = Query::Recent(window);
            self.requested = true;
        }
    }

    pub fn finish(&mut self, query: Query, result: Result<Vec<ContainerEvent>, String>) {
        match result {
            Ok(events) => {
                self.snapshot = Some((query, events));
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let loading = self.requested || pending;
        let visit = self.visit.clone();
        let mut fields = vec![match self.query {
            Query::Recent(window) => window_field(
                "Container event window",
                window,
                loading,
                move |window| Action::ContainerEventsWindow(visit.clone(), window),
                ctx,
            ),
            Query::Historical(range) => {
                KeyedView::new("events-range", history::range_caption(range))
            }
        }];
        if loading {
            fields.push(KeyedView::new(
                "events-loading",
                caption("Reading Docker events…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = triage::display_output(error);
            let text = if self.snapshot.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            fields.push(KeyedView::new("events-error", caption(&text)));
        }
        let Some((query, events)) = &self.snapshot else {
            return fields;
        };
        let mut summary = if events.is_empty() {
            "No retained events".to_owned()
        } else {
            format!("{} retained events", events.len())
        };
        if let Query::Recent(window) = query {
            summary.push_str(" · ");
            summary.push_str(window.label());
        }
        fields.push(KeyedView::new("events-summary", caption(&summary)));
        if !events.is_empty() {
            fields.push(KeyedView::new(
                "event-document",
                crate::app::log_text::view(
                    "Docker event history",
                    "docker-container-events",
                    0,
                    events.iter().map(event_line),
                    None,
                )
                .text_wrapping(TextWrapping::Wrap),
            ));
        }
        fields
    }
}

pub(super) fn window_field(
    label: &str,
    selected: ContainerEventsWindow,
    loading: bool,
    action: impl Fn(ContainerEventsWindow) -> Action + 'static,
    ctx: &ViewContext<TerminalApp>,
) -> KeyedView {
    KeyedView::new(
        "events-window",
        ComboBox::new()
            .automation_name(label)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_enabled(!loading)
            .items_source(ContainerEventsWindow::OPTIONS.map(ContainerEventsWindow::label))
            .selected_index(
                ContainerEventsWindow::OPTIONS
                    .iter()
                    .position(|&window| window == selected),
            )
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index
                    .and_then(|index| ContainerEventsWindow::OPTIONS.get(index).copied())
                    .map_or(Message::ControlIdle, |window| message(action(window)))
            })),
    )
}

pub(super) fn event_line(event: &ContainerEvent) -> String {
    let time = event.time.map_or_else(
        || "Time unavailable".into(),
        |time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S%.f %:z")
                .to_string()
        },
    );
    let action = diagnostics::safe_text(&event.action);
    let mut line = format!("{time} · {action}");
    if let Some(code) = event.exit_code {
        line.push_str(&format!(" · Exit {code}"));
    }
    if let Some(signal) = &event.signal {
        line.push_str(&format!(" · Signal {}", diagnostics::safe_text(signal)));
    }
    line
}
