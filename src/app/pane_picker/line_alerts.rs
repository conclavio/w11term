//! Stop line watches directly from an explicit watch search. Recheck the
//! filtered rows at dispatch and the watch revision again on each worker.
use super::*;
use w11term::events::MatchWatch;

#[derive(Clone, Copy)]
pub(super) struct Scope {
    once: bool,
    repeating: bool,
}

impl PaneFilters {
    pub(super) fn line_scope(&self, mode: Mode) -> Option<Scope> {
        let once = self.line_alerts || self.watched;
        let repeating = self.line_alerts || self.notifications.contains(&NotificationFilter::Match);
        (mode == Mode::Focus && (once || repeating)).then_some(Scope { once, repeating })
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
struct Target {
    pane: u64,
    group: TabId,
    window: Option<u64>,
    watch: MatchWatch,
}

impl Scope {
    fn target(self, row: &Choice) -> Option<Target> {
        let watch = row.line_watch?;
        let included = if watch.repeat().is_some() {
            self.repeating
        } else {
            self.once
        };
        (included && watch.armed()).then_some(Target {
            pane: row.pane,
            group: row.group,
            window: row.window,
            watch,
        })
    }
}

pub struct StopLineAlerts {
    launch: Arc<()>,
    filter: String,
    targets: Vec<Target>,
}

#[derive(Clone)]
struct Input {
    request: Arc<StopLineAlerts>,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.request.launch, &other.request.launch)
            && self.request.filter == other.request.filter
            && self.request.targets == other.request.targets
    }
}

struct StopMenu;

impl Component for StopMenu {
    type Input = Input;
    type Message = ();
    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let request = input.request.clone();
        let count = request.targets.len();
        let label = format!("Stop line alerts in {count} panes");
        title_tools::button("Manage filtered line alerts")
            .width(32.0)
            .height(32.0)
            .content(
                FontIcon::new()
                    .glyph("\u{e7ed}")
                    .tooltip_with(title_tools::below(format!(
                        "Stop matching line alerts across all pages · {count} panes"
                    ))),
            )
            .menu(Menu::new(
                [MenuItem::item("stop", label.clone())],
                input.sender.callback(move |clicked: String| {
                    if clicked == label {
                        Message::StopLineAlerts(request.clone())
                    } else {
                        Message::ControlIdle
                    }
                }),
            ))
    }
}

impl Picker {
    fn stop_request(&self, targets: Vec<Target>) -> Arc<StopLineAlerts> {
        Arc::new(StopLineAlerts {
            launch: self.launch.clone(),
            filter: self.query.clone(),
            targets,
        })
    }

    pub(super) fn stop_lines_menu(
        &self,
        scope: Option<Scope>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(scope) = scope else {
            return View::empty();
        };
        let targets: Vec<_> = self
            .matches
            .iter()
            .filter_map(|row| scope.target(row))
            .collect();
        if targets.len() < 2 {
            return View::empty();
        }
        View::component::<StopMenu>(Input {
            request: self.stop_request(targets),
            sender: ctx.sender(),
        })
    }

    pub(super) fn stop_line_button(
        &self,
        row: &Choice,
        scope: Option<Scope>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let target = scope?.target(row)?;
        let request = self.stop_request(vec![target]);
        let label = format!("Stop matching line alerts in pane {}", row.pane);
        Some(
            title_tools::button(&label)
                .grid_column(1)
                .width(32.0)
                .height(32.0)
                .on_click(ctx.callback(move |_| Message::StopLineAlerts(request.clone())))
                .content(FontIcon::new().glyph("\u{e7ed}"))
                .tooltip_with(title_tools::below(label)),
        )
    }
}

impl TerminalApp {
    pub(in crate::app) fn stop_line_alerts(
        &mut self,
        request: &StopLineAlerts,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref().filter(|p| {
            Arc::ptr_eq(&p.launch, &request.launch)
                && p.mode == Mode::Focus
                && p.query == request.filter
        }) else {
            return;
        };
        let Some(scope) = PaneFilters::parse(picker.mode, &picker.query)
            .0
            .line_scope(picker.mode)
        else {
            return;
        };
        let current = self
            .picker_choices(picker.mode, &picker.query)
            .iter()
            .filter_map(|row| scope.target(row))
            .map(|target| (target.pane, target))
            .collect::<std::collections::HashMap<_, _>>();
        for target in &request.targets {
            if current.get(&target.pane) == Some(target)
                && let Some(input) = self.registry.pane_input_in_window(
                    target.window.unwrap_or(self.registry.window_id()),
                    target.pane,
                )
            {
                let _ = input.send(Command::WatchFind(target.watch, None));
            }
        }
        self.focus_picker_input(0, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn find_line_actions_require_a_line_filter_and_never_show_while_moving_panes() {
        for query in ["is:line-watch", "notify:match", "is:watched"] {
            assert!(PaneQuery::new(Mode::Focus, query).unwrap().line_actions);
            assert!(
                !PaneQuery::new(Mode::Destination { source: 1 }, query)
                    .unwrap()
                    .line_actions
            );
        }
        for query in [
            "notify:long",
            "notify:any",
            "'is:line-watch",
            "is:unread",
            "logs",
        ] {
            assert!(!PaneQuery::new(Mode::Focus, query).unwrap().line_actions);
        }
    }
}
