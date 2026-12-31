use super::*;
use command_history::filters::Filters;
pub(super) mod directory;
pub(super) mod watch_group;
use command_palette::{CommandId, Row, Search, query::Query};
use tokio::sync::oneshot::{self, error::TryRecvError};
use w11term::{
    events::RunningCommandTarget,
    session::{RunningCommandOutput, RunningCommandSample},
};

// Use the same predicates for displayed rows and for revalidating a
// selected action. A newer frame can retire a running command between ticks.
struct RunningTiming {
    elapsed: u64,
    watched: bool,
    over_median: Option<u64>,
}

impl RunningTiming {
    fn matching(
        session: &Session,
        generation: u64,
        command: &wezterm_term::RunningCommand,
        filters: Filters,
    ) -> Option<Self> {
        let elapsed = command.elapsed_ms();
        let target = RunningCommandTarget::new(generation, command);
        let watched = session.events.running_capture_watch(target);
        if !filters.matches_running(elapsed, || watched) {
            return None;
        }
        let over_median = if filters.needs_baseline() {
            let stats = session
                .live_snapshot()
                .running_command_baseline(generation, command)?;
            if !filters.matches_change(Some(elapsed), Some(stats)) {
                return None;
            }
            // Compare at full precision before formatting the live row.
            Some((stats.twice_delta_ms(elapsed) / 2) as u64)
        } else {
            None
        };
        Some(Self {
            elapsed,
            watched: watched == Some(true),
            over_median,
        })
    }

    fn label(&self) -> String {
        let prefix = if self.watched { "Watched · " } else { "" };
        let mut label = format!("{prefix}{} s", self.elapsed / 1000);
        if let Some(extra) = self.over_median {
            label.push_str(&format!(
                " · {} over median",
                command_history::elapsed_label(extra)
            ));
        }
        label
    }
}

pub(super) struct CopyNotice {
    selection: (u64, RunningCommandTarget),
    text: &'static str,
}

#[derive(Default)]
pub(super) struct OutputPreview {
    target: Option<(u64, RunningCommandTarget)>,
    pending: Option<oneshot::Receiver<Result<RunningCommandSample, &'static str>>>,
    output: Option<RunningCommandOutput>,
}

impl OutputPreview {
    fn sample(
        &mut self,
        target: (u64, RunningCommandTarget),
        input: &tokio::sync::mpsc::UnboundedSender<Command>,
        tick: bool,
    ) {
        if self.target != Some(target) {
            *self = Self {
                target: Some(target),
                ..Self::default()
            };
        } else if !tick {
            return;
        }
        if let Some(pending) = &mut self.pending {
            match pending.try_recv() {
                Ok(Ok(RunningCommandSample {
                    output: RunningCommandOutput::Updating,
                    ..
                })) if matches!(self.output, Some(RunningCommandOutput::Text { .. })) => {}
                Ok(Ok(reply)) => self.output = Some(reply.output),
                Ok(Err(_)) | Err(TryRecvError::Closed) => {
                    self.output = Some(RunningCommandOutput::Unavailable);
                }
                Err(TryRecvError::Empty) => return,
            }
        }
        let (reply, receiver) = oneshot::channel();
        if input
            .send(Command::ReadRunningOutput(target.1.start_token, reply))
            .is_ok()
        {
            self.pending = Some(receiver);
        } else {
            self.pending = None;
            self.output = Some(RunningCommandOutput::Unavailable);
        }
    }

    fn view(&self) -> View {
        use RunningCommandOutput::*;
        let status = match &self.output {
            None => "Reading command output…",
            Some(Unavailable) => "Command output is unavailable.",
            Some(Updating) => "Waiting for a synchronized update…",
            Some(AlternateScreen) => "This command is using the alternate screen.",
            Some(Text {
                text,
                earlier_omitted: true,
            }) if text.is_empty() => "Earlier command output is outside the preview.",
            Some(Text { text, .. }) if text.is_empty() => "No command output yet.",
            Some(Text {
                text,
                earlier_omitted,
            }) => {
                let heading = if *earlier_omitted {
                    "Recent command output · Earlier rows omitted"
                } else {
                    "Recent command output"
                };
                return StackPanel::new().spacing(4.0).children((
                    TextBlock::new().text(heading),
                    ScrollViewer::new()
                        .max_height(88.0)
                        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
                        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                        .content(
                            TextBlock::new()
                                .automation_id("recent-command-output")
                                .text(text)
                                .text_wrapping(TextWrapping::NoWrap)
                                .is_text_selection_enabled(true),
                        ),
                ));
            }
        };
        TextBlock::new().text(status).into()
    }
}

impl Picker {
    pub(super) fn selected_running_command(&self) -> Option<(u64, RunningCommandTarget)> {
        if self.mode != Mode::Commands(Search::RunningCommands) {
            return None;
        }
        match self.commands.rows.get(self.selected)?.id {
            CommandId::FocusRunningCommand(pane, target) => Some((pane, target)),
            _ => None,
        }
    }

    pub(in crate::app) fn running_copy_notice(&self) -> Option<&'static str> {
        let notice = self.running_copy.as_ref()?;
        (self.selected_running_command()? == notice.selection
            && !self.reviewing_running_interrupt())
        .then_some(notice.text)
    }

    pub(in crate::app) fn running_copy_button(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if self.reviewing_running_interrupt() {
            return View::empty();
        }
        let launch = self.launch.clone();
        let offered = self
            .selected_running_command()
            .filter(|&(pane, target)| app.running_command_text(&launch, pane, target).is_some());
        command_palette::copy_selection_button(
            "Copy selected running command",
            if offered.is_some() {
                "Copy original command · Ctrl+Shift+C"
            } else {
                "Choose a running command with a recorded command line"
            }
            .into(),
            offered.is_some(),
            ctx.callback(move |_| {
                offered.map_or(Message::ControlIdle, |(pane, target)| {
                    Message::CopyRunningCommand(launch.clone(), pane, target)
                })
            }),
        )
    }

    fn running_command_watch_action(
        &self,
        app: &TerminalApp,
    ) -> Option<(u64, RunningCommandTarget, bool)> {
        let (pane, target) = self.selected_running_command()?;
        let (_, session) = app.running_command_session(pane, target)?;
        let watching = session.events.running_capture_watch(target)?;
        Some((pane, target, !watching))
    }

    pub(in crate::app) fn running_command_watch_button(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some((pane, target, arm)) = self.running_command_watch_action(app) else {
            return View::empty();
        };
        let launch = Arc::clone(&self.launch);
        let label = if arm {
            "Notify when selected command finishes"
        } else {
            "Cancel selected command notification"
        };
        Button::new()
            .automation_name(label)
            .on_click(ctx.callback(move |_| {
                Message::WatchRunningCommand(Arc::clone(&launch), pane, target, arm)
            }))
            .content(format!("{label}  (F8)"))
    }

    pub(in crate::app) fn running_output_open(&self) -> bool {
        self.running_output.is_some()
    }

    pub(in crate::app) fn running_output_view(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let target = self
            .selected_running_command()
            .filter(|&(pane, capture)| app.running_command_session(pane, capture).is_some());
        let output = self.running_output.as_ref();
        if target.is_none() && output.is_none() {
            return View::empty();
        }
        let label = if output.is_some() {
            "Hide recent command output"
        } else {
            "Show recent command output"
        };
        StackPanel::new().spacing(4.0).children((
            Button::new()
                .automation_name(label)
                .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerRunningOutput)))
                .content(format!("{label}  (F9)")),
            output
                .filter(|output| target.is_some() && output.target == target)
                .map_or_else(View::empty, OutputPreview::view),
        ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_running_commands(&mut self, ctx: &ComponentContext<Self>) {
        self.start_picker(Mode::Commands(Search::RunningCommands), ctx);
    }

    pub(in crate::app) fn refresh_running_commands(&mut self, launch: &Arc<()>) {
        if self.picker.as_ref().is_some_and(|picker| {
            picker.mode == Mode::Commands(Search::RunningCommands)
                && Arc::ptr_eq(&picker.launch, launch)
        }) {
            self.refresh_open_commands();
            self.refresh_running_command_output(true);
            self.poll_interrupt_completion();
        }
    }

    pub(in crate::app) fn toggle_running_command_output(&mut self) {
        if let Some(picker) = &mut self.picker
            && picker.mode == Mode::Commands(Search::RunningCommands)
        {
            picker.running_output = if picker.running_output.is_some() {
                None
            } else if picker.selected_running_command().is_some() {
                Some(OutputPreview::default())
            } else {
                return;
            };
            self.refresh_running_command_output(false);
        }
    }

    pub(in crate::app) fn refresh_running_command_output(&mut self, tick: bool) {
        if let Some(picker) = &mut self.picker
            && (!tick || picker.running_copy_notice().is_none())
        {
            picker.running_copy = None;
        }
        let Some(picker) = self.picker.as_ref().filter(|p| p.running_output_open()) else {
            return;
        };
        let target = picker.selected_running_command();
        let request = target.and_then(|(pane, capture)| {
            let (_, session) = self.running_command_session(pane, capture)?;
            Some(((pane, capture), session.input.clone()))
        });
        let output = self
            .picker
            .as_mut()
            .unwrap()
            .running_output
            .as_mut()
            .unwrap();
        if let Some((target, input)) = request {
            output.sample(target, &input, tick);
        } else {
            *output = OutputPreview::default();
        }
    }

    pub(super) fn running_command_rows(&self, query: &str, fuzzy: bool) -> Vec<Row> {
        let (scope, query) = Here::command_query(query, fuzzy);
        let (filters, query) = Filters::running(query, fuzzy);
        let Some(filter) = scope.filter(self) else {
            return Vec::new();
        };
        let needle = query.to_lowercase();
        let pattern = fuzzy.then(|| Query::names_and_details(query));
        let mut rows = Vec::new();
        for tab in self.tabs.entries().iter().map(|entry| &entry.value) {
            let Page::Terminal(live) = &tab.page else {
                continue;
            };
            let Some((generation, running)) = live.session.running_command_snapshot() else {
                continue;
            };
            let pane = live.session.pane_id;
            let target = RunningCommandTarget::new(generation, &running);
            if !filter.includes_command(pane, &live.source, running.reported_directory.as_deref()) {
                continue;
            }
            let Some(timing) =
                RunningTiming::matching(&live.session, generation, &running, filters)
            else {
                continue;
            };
            let name = tab
                .pane_name()
                .map_or(tab.label.as_str(), |name| name.as_str());
            let endpoint = match &live.source {
                Source::Ssh(ssh) => Some(format!("{}@{}:{}", ssh.user, ssh.host, ssh.port)),
                _ => None,
            };
            let pane_label = format!("Pane {pane}");
            let source = if let Some(endpoint) = &endpoint {
                format!("{name} · {endpoint} · {pane_label}")
            } else {
                format!("{name} · {pane_label}")
            };
            let rank = if needle.is_empty() {
                Default::default()
            } else {
                let profile = tab.profile_name().unwrap_or_default();
                let command = running.command.as_deref().unwrap_or_default();
                let directory = running.reported_directory.as_deref().and_then(|directory| {
                    directory_split::Directory::reported(&live.source, directory)
                });
                let directory = directory.as_ref().map(|d| d.display()).unwrap_or_default();
                if let Some(pattern) = &pattern {
                    let Some(rank) = pattern.rank_text_fields(
                        [
                            (command, true),
                            (name, true),
                            (profile, true),
                            (endpoint.as_deref().unwrap_or_default(), false),
                            (&pane_label, false),
                            (&directory, false),
                        ]
                        .into_iter(),
                    ) else {
                        continue;
                    };
                    rank
                } else if [source.as_str(), profile, command, &directory]
                    .iter()
                    .any(|field| field.to_lowercase().contains(&needle))
                {
                    Default::default()
                } else {
                    continue;
                }
            };
            let started = running.started_at();
            let command = running.command.as_deref().map_or_else(
                || "Command line unavailable".into(),
                |command| w11term::diagnostic_text::approval_text_preview(command, 160),
            );
            let origin = command_history::command_picker_origin(pane, &live.source, name);
            rows.push((
                (rank, started, pane),
                Row {
                    id: CommandId::FocusRunningCommand(pane, target),
                    label: format!("{origin} · {command}"),
                    chord: timing.label(),
                    enabled: true,
                },
            ));
        }
        rows.sort_unstable_by_key(|(order, _)| *order);
        rows.into_iter().map(|(_, row)| row).collect()
    }

    pub(super) fn running_command_session(
        &self,
        pane: u64,
        target: RunningCommandTarget,
    ) -> Option<(TabId, &Session)> {
        self.running_command_details(pane, target)
            .map(|(id, session, _)| (id, session))
    }

    fn running_command_details(
        &self,
        pane: u64,
        target: RunningCommandTarget,
    ) -> Option<(TabId, &Session, wezterm_term::RunningCommand)> {
        let id = self.tab_for_pane(pane)?;
        let Page::Terminal(live) = &self.tabs.get(id)?.page else {
            return None;
        };
        let (generation, running) = live.session.running_command_snapshot()?;
        if RunningCommandTarget::new(generation, &running) != target {
            return None;
        }
        // A watch change, duration ceiling or folder report can invalidate a selection
        // between ticks, even with an interrupt confirmation open.
        if let Some(picker) = self
            .picker
            .as_ref()
            .filter(|picker| picker.mode == Mode::Commands(Search::RunningCommands))
        {
            let (scope, query) = Here::command_query(&picker.query, picker.fuzzy_search);
            let (filters, _) = Filters::running(query, picker.fuzzy_search);
            RunningTiming::matching(&live.session, generation, &running, filters)?;
            if !scope.filter(self)?.includes_command(
                pane,
                &live.source,
                running.reported_directory.as_deref(),
            ) {
                return None;
            }
        }
        Some((id, &live.session, running))
    }

    fn selected_running_snapshot(
        &self,
        launch: &Arc<()>,
        pane: u64,
        target: RunningCommandTarget,
    ) -> Option<wezterm_term::RunningCommand> {
        let picker = self.picker.as_ref()?;
        if !Arc::ptr_eq(&picker.launch, launch)
            || picker.reviewing_running_interrupt()
            || picker.selected_running_command()? != (pane, target)
            || self.clipboard.is_open()
        {
            return None;
        }
        let (_, session, running) = self.running_command_details(pane, target)?;
        session.prompts.current().is_none().then_some(running)
    }

    fn running_command_text(
        &self,
        launch: &Arc<()>,
        pane: u64,
        target: RunningCommandTarget,
    ) -> Option<Arc<str>> {
        // Use the same snapshot that passed the generation and capture checks.
        // The row label escapes controls and shortens long commands.
        self.selected_running_snapshot(launch, pane, target)?
            .command
            .filter(|text| !text.is_empty() && !text.contains('\0'))
    }

    pub(in crate::app) fn copy_running_command(
        &mut self,
        launch: &Arc<()>,
        pane: u64,
        target: RunningCommandTarget,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(command) = self.running_command_text(launch, pane, target) else {
            return;
        };
        let text = if w11term::clipboard::write(&command).is_ok() {
            "Copied command"
        } else {
            "Could not copy command"
        };
        if let Some(picker) = &mut self.picker {
            picker.running_copy = Some(CopyNotice {
                selection: (pane, target),
                text,
            });
        }
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn watch_selected_running_command(
        &self,
        launch: &Arc<()>,
        pane: u64,
        target: RunningCommandTarget,
        armed: bool,
    ) {
        if self.picker.as_ref().is_some_and(|picker| {
            Arc::ptr_eq(&picker.launch, launch)
                && picker.selected_running_command() == Some((pane, target))
        }) && let Some((_, session)) = self.running_command_session(pane, target)
        {
            let _ = session
                .input
                .send(Command::WatchRunningCommand(target, armed));
        }
    }

    pub(in crate::app) fn toggle_selected_running_command_watch(&self) {
        if let Some(picker) = &self.picker
            && let Some((pane, target, arm)) = picker.running_command_watch_action(self)
        {
            self.watch_selected_running_command(&picker.launch, pane, target, arm);
        }
    }

    pub(in crate::app) fn focus_running_command(
        &mut self,
        pane: u64,
        target: RunningCommandTarget,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((id, _)) = self.running_command_session(pane, target) else {
            self.refresh_open_commands();
            self.refresh_running_command_output(false);
            return;
        };
        self.close_picker(ctx);
        if self.tabs.select(id) {
            self.sync_selection(ctx);
            self.activate(ctx);
        }
    }
}
