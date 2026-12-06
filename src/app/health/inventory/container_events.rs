use super::*;
use chrono::Local;

pub(super) struct History {
    visit: Arc<()>,
    pub requested: bool,
    pub window: ContainerEventsWindow,
    snapshot: Option<(ContainerEventsWindow, Vec<ContainerEvent>)>,
    error: Option<String>,
}

impl History {
    pub fn new() -> Self {
        Self {
            visit: Arc::new(()),
            requested: true,
            window: ContainerEventsWindow::default(),
            snapshot: None,
            error: None,
        }
    }

    pub fn select(&mut self, visit: &Arc<()>, window: ContainerEventsWindow) {
        if Arc::ptr_eq(&self.visit, visit) && window != self.window {
            self.window = window;
            self.requested = true;
        }
    }

    pub fn finish(
        &mut self,
        window: ContainerEventsWindow,
        result: Result<Vec<ContainerEvent>, String>,
    ) {
        match result {
            Ok(events) => {
                self.snapshot = Some((window, events));
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let loading = self.requested || pending;
        let visit = self.visit.clone();
        let mut fields = vec![KeyedView::new(
            "events-window",
            ComboBox::new()
                .automation_name("Container event window")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_enabled(!loading)
                .items_source(ContainerEventsWindow::OPTIONS.map(ContainerEventsWindow::label))
                .selected_index(
                    ContainerEventsWindow::OPTIONS
                        .iter()
                        .position(|&window| window == self.window),
                )
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|index| ContainerEventsWindow::OPTIONS.get(index).copied())
                        .map_or(Message::ControlIdle, |window| {
                            message(Action::ContainerEventsWindow(visit.clone(), window))
                        })
                })),
        )];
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
        let Some((window, events)) = &self.snapshot else {
            return fields;
        };
        let summary = if events.is_empty() {
            format!("No retained events · {}", window.label())
        } else {
            format!("{} retained events · {}", events.len(), window.label())
        };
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

fn event_line(event: &ContainerEvent) -> String {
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
