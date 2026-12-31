use super::*;
use std::collections::BTreeMap;

/// One exact command per pane, across every page of a running-command search.
/// Elapsed time, ranking and the currently highlighted row are presentation only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Job {
    command: RunningCommandTarget,
    watched: bool,
}

pub struct WatchBatch {
    launch: Arc<()>,
    query: String,
    fuzzy: bool,
    jobs: BTreeMap<u64, Job>,
}

impl WatchBatch {
    fn includes(&self, pane: u64, job: Job, arm: bool) -> bool {
        job.watched != arm && self.jobs.get(&pane) == Some(&job)
    }

    fn matches_picker(&self, picker: &Picker) -> bool {
        Arc::ptr_eq(&self.launch, &picker.launch)
            && picker.mode == Mode::Commands(Search::RunningCommands)
            && !picker.reviewing_running_interrupt()
            && self.query == picker.query
            && self.fuzzy == picker.fuzzy_search
    }
}

fn live_jobs<'a>(
    app: &'a TerminalApp,
    rows: &[Row],
) -> impl Iterator<Item = (u64, Job, &'a Session)> {
    let targets: BTreeMap<_, _> = rows
        .iter()
        .filter_map(|row| match row.id {
            CommandId::FocusRunningCommand(pane, command) if row.enabled => Some((pane, command)),
            _ => None,
        })
        .collect();
    app.tabs.entries().iter().filter_map(move |tab| {
        let Page::Terminal(live) = &tab.value.page else {
            return None;
        };
        let session: &Session = &live.session;
        let pane = session.pane_id;
        let &command = targets.get(&pane)?;
        let (generation, running) = session.running_command_snapshot()?;
        if RunningCommandTarget::new(generation, &running) != command {
            return None;
        }
        let watched = session.events.running_capture_watch(command)?;
        Some((pane, Job { command, watched }, session))
    })
}

impl Picker {
    pub(in crate::app) fn matching_watch_menu(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if self.commands.rows.len() < 2 {
            return View::empty();
        }
        let jobs: BTreeMap<_, _> = live_jobs(app, &self.commands.rows)
            .map(|(pane, job, _)| (pane, job))
            .collect();
        if jobs.len() < 2 {
            return View::empty();
        }
        View::component::<WatchMenu>(Input {
            batch: Arc::new(WatchBatch {
                launch: self.launch.clone(),
                query: self.query.clone(),
                fuzzy: self.fuzzy_search,
                jobs,
            }),
            sender: ctx.sender(),
        })
    }
}

// Keep the flyout mounted across timer ticks unless its actual targets change.
#[derive(Clone)]
struct Input {
    batch: Arc<WatchBatch>,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.batch.launch, &other.batch.launch)
            && self.batch.query == other.batch.query
            && self.batch.fuzzy == other.batch.fuzzy
            && self.batch.jobs == other.batch.jobs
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
        const LABEL: &str = "Matching command notifications";
        let batch = input.batch.clone();
        let watched = batch.jobs.values().filter(|job| job.watched).count();
        let unwatched = batch.jobs.len() - watched;
        let notify = if unwatched == 1 {
            "Notify when 1 command finishes".to_owned()
        } else {
            format!("Notify when {unwatched} commands finish")
        };
        let cancel = if watched == 1 {
            "Cancel 1 command notification".to_owned()
        } else {
            format!("Cancel {watched} command notifications")
        };
        let mut items = Vec::new();
        if unwatched > 0 {
            items.push(MenuItem::item("watch", notify.clone()));
        }
        if watched > 0 {
            items.push(MenuItem::item("cancel", cancel.clone()));
        }
        title_tools::button(LABEL)
            .width(28.0)
            .height(32.0)
            .content(TextBlock::new().text("▾").tooltip_with(title_tools::below(
                "Notifications for matching commands across all pages",
            )))
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    if unwatched > 0 && label == notify {
                        Message::WatchMatchingCommands(batch.clone(), true)
                    } else if watched > 0 && label == cancel {
                        Message::WatchMatchingCommands(batch.clone(), false)
                    } else {
                        Message::ControlIdle
                    }
                }),
            ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn watch_matching_commands(
        &mut self,
        batch: &WatchBatch,
        arm: bool,
        ctx: &ComponentContext<Self>,
    ) {
        if !self
            .picker
            .as_ref()
            .is_some_and(|picker| batch.matches_picker(picker))
        {
            return;
        }
        // Reapply the full search, including time thresholds and ssh:here. Never
        // arm a command that appeared after the user opened the menu.
        let current = self.running_command_rows(&batch.query, batch.fuzzy);
        for (pane, job, session) in live_jobs(self, &current) {
            if batch.includes(pane, job, arm) {
                let _ = session
                    .input
                    .send(Command::WatchRunningCommand(job.command, arm));
            }
        }
        self.focus_picker_input(0, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_watches_only_change_the_offered_jobs_in_the_original_state() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(Default::default(), tx);
        term.advance_bytes(b"\x1b]133;C\x07");
        let command = RunningCommandTarget::new(1, &term.running_command().unwrap());
        let unwatched = Job {
            command,
            watched: false,
        };
        let watched = Job {
            watched: true,
            ..unwatched
        };
        let batch = WatchBatch {
            launch: Arc::new(()),
            query: "test".into(),
            fuzzy: false,
            jobs: BTreeMap::from([(1, unwatched), (2, watched)]),
        };
        assert!(batch.includes(1, unwatched, true));
        assert!(batch.includes(2, watched, false));
        assert!(!batch.includes(1, unwatched, false));
        assert!(!batch.includes(2, watched, true));
        assert!(!batch.includes(2, unwatched, true));
        assert!(!batch.includes(1, watched, false));
        assert!(!batch.includes(3, unwatched, true));
        let mut changed = unwatched;
        changed.command.start_token += 1;
        assert!(!batch.includes(1, changed, true));
        let mut reconnect = watched;
        reconnect.command.generation += 1;
        assert!(!batch.includes(2, reconnect, false));
    }
}
