use super::*;
use command_history::DirectoryNavigation;
use directory_split::{Destination, Directory};

pub enum Action {
    Open(Arc<()>, u64, RunningCommandTarget),
    Shell(Arc<()>, u64, RunningCommandTarget, Destination),
    Back(Arc<Visit>),
}

/// Keep just the search inputs and identities. The search timer, captured
/// text and output receiver belong to the picker that opened Files.
pub struct Visit {
    origin: TabId,
    pane: u64,
    target: RunningCommandTarget,
    query: String,
    fuzzy: bool,
    preview: bool,
}

impl Picker {
    pub(in crate::app) fn running_directory_button(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some((pane, target)) = self.selected_running_command() else {
            return View::empty();
        };
        let launch = self.launch.clone();
        let Some((directory, navigation)) = app.running_directory(&launch, pane, target) else {
            return View::empty();
        };
        let label = match directory {
            directory_split::Directory::Ssh(_) => "Open running command directory in Files",
            _ => "Open running command directory in Explorer",
        };
        let path = w11term::diagnostic_text::approval_text_preview(&directory.display(), 160);
        let shell = if app.live_shell_folder(&launch, pane, target).is_some() {
            View::component::<ShellMenu>(ShellInput {
                launch: launch.clone(),
                pane,
                target,
                sender: ctx.sender(),
            })
        } else {
            View::empty()
        };
        let browse = title_tools::button(label)
            .height(32.0)
            .width(32.0)
            .is_enabled(navigation.is_some())
            .on_click(ctx.callback(move |_| {
                Message::RunningDirectory(Action::Open(launch.clone(), pane, target))
            }))
            .content(FontIcon::new().glyph("\u{e838}"))
            .tooltip_with(title_tools::below(format!("{label} · {path}")));
        StackPanel::new()
            .grid_column(3)
            .orientation(Orientation::Horizontal)
            .children((browse, shell))
    }
}

// Keep the menu alive when the elapsed-time label updates every second.
#[derive(Clone)]
struct ShellInput {
    launch: Arc<()>,
    pane: u64,
    target: RunningCommandTarget,
    sender: LocalSender<Message>,
}

impl PartialEq for ShellInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.launch, &other.launch)
            && self.pane == other.pane
            && self.target == other.target
    }
}

struct ShellMenu;

impl Component for ShellMenu {
    type Input = ShellInput;
    type Message = ();

    fn create(_: &ShellInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &ShellInput, _: &mut ViewContext<Self>) -> View {
        use command_history::SHELL_TARGETS;
        const LABEL: &str = "Open shell in running command directory";
        let ShellInput {
            launch,
            pane,
            target,
            sender,
        } = input.clone();
        title_tools::button(LABEL)
            .width(20.0)
            .height(32.0)
            .content(
                TextBlock::new()
                    .text("▾")
                    .tooltip_with(title_tools::below(LABEL)),
            )
            .menu(Menu::new(
                SHELL_TARGETS.map(|(key, label, _)| MenuItem::item(key, label)),
                sender.callback(move |label: String| {
                    SHELL_TARGETS
                        .into_iter()
                        .find(|(_, text, _)| *text == label)
                        .map_or(Message::ControlIdle, |(_, _, destination)| {
                            Message::RunningDirectory(Action::Shell(
                                launch.clone(),
                                pane,
                                target,
                                destination,
                            ))
                        })
                }),
            ))
    }
}

impl TerminalApp {
    fn live_shell_folder(
        &self,
        launch: &Arc<()>,
        pane: u64,
        target: RunningCommandTarget,
    ) -> Option<(TabId, Directory)> {
        let command = self.selected_running_snapshot(launch, pane, target)?;
        let tab = self.tab_for_pane(pane)?;
        let Page::Terminal(live) = &self.tabs.get(tab)?.page else {
            return None;
        };
        let directory =
            live.shell_at_report(target.generation, command.reported_directory.as_deref())?;
        Some((tab, directory))
    }

    fn running_directory(
        &self,
        launch: &Arc<()>,
        pane: u64,
        target: RunningCommandTarget,
    ) -> Option<(directory_split::Directory, Option<DirectoryNavigation>)> {
        let command = self.selected_running_snapshot(launch, pane, target)?;
        self.command_directory(
            pane,
            target.generation,
            command.reported_directory.as_deref(),
        )
    }

    pub(in crate::app) fn running_from_files<'a>(
        &self,
        live: &'a LiveTab,
    ) -> Option<&'a Arc<Visit>> {
        let visit = live.files.running_visit()?;
        // The command may have finished. The visit still belongs to the
        // original SSH connection, and Back will rebuild the live list.
        (live.session.pane_id == visit.pane
            && live.session.ssh_connection_generation() == Some(visit.target.generation)
            && self.tabs.get(visit.origin).is_some())
        .then_some(visit)
    }

    pub(in crate::app) fn running_directory_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let (launch, pane, target) = match action {
            Action::Open(launch, pane, target) => (launch, pane, target),
            Action::Back(visit) => return self.restore_running_search(visit, ctx),
            Action::Shell(launch, pane, target, destination) => {
                if let Some(folder) = self.live_shell_folder(&launch, pane, target)
                    && let Err(error) =
                        self.launch_command_shell(pane, target.generation, folder, destination, ctx)
                {
                    self.window_error = Some(error.to_string());
                }
                return;
            }
        };
        let Some((_, Some(navigation))) = self.running_directory(&launch, pane, target) else {
            return;
        };
        match navigation {
            DirectoryNavigation::Explorer(location) => explorer::open_location(location, ctx),
            DirectoryNavigation::Sftp(tab, path) => {
                let (Some(picker), Some(origin)) = (&self.picker, self.tabs.active_id()) else {
                    return;
                };
                let visit = Arc::new(Visit {
                    origin,
                    pane,
                    target,
                    query: picker.query.clone(),
                    fuzzy: picker.fuzzy_search,
                    preview: picker.running_output_open(),
                });
                self.close_picker(ctx);
                if !self.tabs.select(tab) {
                    return;
                }
                if self.files_from_health(pane, Some(target.generation)) {
                    self.close_health();
                }
                self.file_action(FileAction::Reveal(pane, target.generation, path, None), ctx);
                if let Some(Page::Terminal(live)) = self.tabs.get_mut(tab).map(|tab| &mut tab.page)
                    && live.files.open
                    && live.session.ssh_connection_generation() == Some(target.generation)
                {
                    live.files.begin_running_visit(visit);
                }
                self.sync_selection(ctx);
                self.activate(ctx);
            }
        }
    }

    fn restore_running_search(&mut self, visit: Arc<Visit>, ctx: &ComponentContext<Self>) {
        if !matches!(self.toolbar_back(), Some(Message::RunningDirectory(Action::Back(current)))
            if Arc::ptr_eq(&current, &visit))
        {
            return;
        }
        self.file_action(FileAction::Close(visit.pane), ctx);
        if !matches!(self.tabs.active().map(|tab| &tab.page),
            Some(Page::Terminal(live)) if live.session.pane_id == visit.pane && !live.files.open)
            || !self.tabs.select(visit.origin)
        {
            return;
        }
        self.sync_selection(ctx);
        self.activate(ctx);
        self.open_running_commands(ctx);
        let Some(picker) = &mut self.picker else {
            return;
        };
        picker.fuzzy_search = visit.fuzzy;
        self.filter_picker(visit.query.clone(), ctx);
        let picker = self.picker.as_mut().unwrap();
        // Never auto-preview a replacement that reused a row or history ID.
        if let Some(index) = picker
            .commands
            .rows
            .iter()
            .position(|row| row.id == CommandId::FocusRunningCommand(visit.pane, visit.target))
        {
            picker.selected = index;
            if visit.preview {
                self.toggle_running_command_output();
            }
        }
    }
}
