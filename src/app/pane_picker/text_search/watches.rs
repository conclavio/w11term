//! Watches are offered for the successful scan's original live panes, including
//! those with zero hits. Never widen the set while a flyout is open.
use super::*;
use std::collections::HashMap;
use w11term::events::{MatchInterval, MatchWatch};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Candidate {
    pub(super) pane: u64,
    window: u64,
    group: TabId,
    expected: MatchWatch,
}

impl Candidate {
    pub(super) fn capture(choice: &Choice, window: u64) -> Option<Self> {
        Some(Self {
            pane: choice.pane,
            window,
            group: choice.group,
            expected: choice.line_watch.filter(|watch| !watch.armed())?,
        })
    }
}

pub(super) struct Plan {
    query: Arc<PaneSearchQuery>,
    pub(super) panes: Vec<Candidate>,
}

impl Plan {
    pub(super) fn new(query: PaneSearchQuery) -> Self {
        Self {
            query: Arc::new(query),
            panes: Vec::new(),
        }
    }
}

#[derive(Clone)]
struct Input {
    epoch: u64,
    count: usize,
    scope: Scope,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        (self.epoch, self.count, self.scope) == (other.epoch, other.count, other.scope)
    }
}

struct WatchMenu;
impl Component for WatchMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let epoch = input.epoch;
        let count = input.count;
        let scope = SCOPES.iter().find(|(s, _)| *s == input.scope).unwrap().1;
        let panes = if count == 1 {
            "1 pane".to_owned()
        } else {
            format!("{count} panes")
        };
        let once = format!("Notify once in each of {count} panes");
        let once = if count == 1 {
            "Notify once in this pane".to_owned()
        } else {
            once
        };
        let tip = if count == 0 {
            "Search for a pattern in live panes without existing line alerts. F5 refreshes the scope.".to_owned()
        } else {
            format!(
                "Watch new lines in {panes} · {scope}\nIncludes panes with no matches yet. Existing watches are skipped."
            )
        };
        title_tools::button("Watch matching lines in search scope")
            .width(32.0)
            .height(32.0)
            .is_enabled(count > 0)
            .content(
                FontIcon::new()
                    .glyph("\u{e7e7}")
                    .tooltip_with(title_tools::below(tip)),
            )
            .menu(Menu::new(
                [
                    MenuItem::disabled(
                        "scope",
                        format!("{scope} · {panes} · Includes panes with no hits"),
                    ),
                    MenuItem::item("once", once.clone()),
                    MenuItem::submenu(
                        "repeat",
                        format!("Repeat in {panes}"),
                        find_alert::INTERVALS
                            .map(|(label, i)| MenuItem::item(find_alert::short(i), label)),
                    ),
                ],
                input.sender.callback(move |label: String| {
                    let interval = find_alert::INTERVALS
                        .into_iter()
                        .find(|(name, _)| *name == label)
                        .map(|(_, i)| i);
                    if label != once && interval.is_none() {
                        return Message::ControlIdle;
                    }
                    Message::PaneText(Action::Watch(epoch, interval))
                }),
            ))
    }
}

impl Results {
    fn watch_available(&self) -> bool {
        !self.revealing
            && self.task.is_none()
            && (self.list.is_none() || self.scope == Scope::Pane)
            && self.context_from.is_none()
    }

    pub(super) fn watch_menu(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let count = self
            .watch
            .as_ref()
            .filter(|_| self.watch_available())
            .map_or(0, |plan| plan.panes.len());
        View::component::<WatchMenu>(Input {
            epoch: self.epoch,
            count,
            scope: self.scope,
            sender: ctx.sender(),
        })
    }
}

impl TerminalApp {
    pub(super) fn watch_pane_search(
        &mut self,
        interval: Option<MatchInterval>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self
            .picker
            .as_mut()
            .filter(|p| p.mode == Mode::Text && p.text.watch_available())
        else {
            return;
        };
        let Some(range) = picker.text.range.clone() else {
            return;
        };
        let Some(plan) = picker.text.watch.take() else {
            return;
        };
        let epoch = picker.text.epoch;
        let offered = plan.panes.len();
        picker.text.result_notice = Some("Setting line alerts…".into());
        let here = self.registry.window_id();
        let current: HashMap<_, _> = self
            .picker_choices(Mode::Text, "")
            .into_iter()
            .filter(|row| {
                range.includes(row.pane, row.window.is_none(), row.group, row.profile_key())
            })
            .filter_map(|row| {
                Candidate::capture(&row, row.window.unwrap_or(here)).map(|p| (p.pane, p))
            })
            .collect();
        let mut replies = Vec::new();
        for pane in plan.panes {
            if current.get(&pane.pane) != Some(&pane) {
                continue;
            }
            let Some(input) = self.registry.pane_input_in_window(pane.window, pane.pane) else {
                continue;
            };
            let (reply, result) = oneshot::channel();
            if input
                .send(Command::WatchPaneSearch {
                    expected: pane.expected,
                    query: plan.query.clone(),
                    repeat: interval,
                    reply,
                })
                .is_ok()
            {
                replies.push(result);
            }
        }
        let rejected = || {
            Message::PaneText(Action::WatchResult(
                epoch,
                "Check line alerts in Find Pane".into(),
            ))
        };
        ctx.spawn_background_with_rejection(
            move |_| {
                let message = wait_for_query(collect(replies, offered), None)
                    .unwrap_or_else(|| "Check line alerts in Find Pane".into());
                Message::PaneText(Action::WatchResult(epoch, message))
            },
            rejected(),
        );
        self.focus_picker_input(0, ctx);
    }
}

async fn collect(replies: Vec<oneshot::Receiver<bool>>, offered: usize) -> String {
    // A stalled pane cannot extend the deadline for the other workers.
    let deadline = tokio::time::Instant::now() + PANE_TIMEOUT;
    let mut armed = 0;
    for reply in replies {
        if let Ok(Ok(true)) = tokio::time::timeout_at(deadline, reply).await {
            armed += 1;
        }
    }
    let mut summary = format!(
        "Line alerts set in {armed} {}",
        if armed == 1 { "pane" } else { "panes" }
    );
    if armed < offered {
        summary.push_str(&format!(
            " · {} unconfirmed · F5 to refresh",
            offered - armed
        ));
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn pane_search_alerts_count_only_confirmed_watches_with_one_shared_deadline() {
        let (slow, a) = oneshot::channel();
        let (ready, b) = oneshot::channel();
        let (stale, c) = oneshot::channel();
        let (slow2, d) = oneshot::channel();
        ready.send(true).unwrap();
        stale.send(false).unwrap();
        let start = tokio::time::Instant::now();
        let result = collect(vec![a, b, c, d], 5).await;
        assert!(result.starts_with("Line alerts set in 1 pane · 4 unconfirmed"));
        assert!(slow.is_closed() && slow2.is_closed());
        assert!(start.elapsed() < PANE_TIMEOUT + Duration::from_secs(1));
    }
}
