//! Actions on the captured working directory of a command search result.
use super::*;
use command_history::DirectoryNavigation;
use directory_split::Destination;

pub enum Request {
    Shell(Destination),
    Browse(Option<Box<OutputHit>>),
}

impl Request {
    // A folder visit saves an exact return point. Ignore a stale click if
    // F3 moved within the same command or is still looking for a match.
    fn matches_output(&self, hit: Option<&OutputHit>, stepping: bool) -> bool {
        match self {
            Self::Shell(_) => true,
            Self::Browse(expected) => !stepping && expected.as_deref() == hit,
        }
    }
}

// The search keeps the exact output position, without retaining the output itself.
pub struct DirectoryVisit {
    window: u64,
    saved: WindowHistoryReturn,
}

#[derive(Clone)]
struct Input {
    launch: Arc<()>,
    target: Selection,
    path: String,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.launch, &other.launch)
            && self.target == other.target
            && self.path == other.path
    }
}

struct ShellMenu;

impl Component for ShellMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let Input {
            launch,
            target,
            path,
            sender,
        } = input.clone();
        let label = command_history::SHELL_MENU;
        title_tools::button(label)
            .height(32.)
            .width(20.)
            .content(TextBlock::new().text("▾"))
            .tooltip_with(title_tools::below(format!(
                "{label} · {path}\nNew tab · Shift+F4"
            )))
            .menu(command_history::shell_menu(sender, move |destination| {
                Message::WindowHistory(Action::Directory(
                    launch.clone(),
                    target,
                    Request::Shell(destination),
                ))
            }))
    }
}

// A sibling window only published a read-only snapshot. A later tab move
// must never make that result eligible to launch a shell in this window.
fn same_local_result(
    launch: &Arc<()>,
    current: &Arc<()>,
    target: Selection,
    selected: Option<Selection>,
) -> bool {
    Arc::ptr_eq(launch, current) && target.window.is_none() && selected == Some(target)
}

impl Picker {
    pub(in crate::app) fn history_directory_button(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some((target, hit)) = self.selected_window_command() else {
            return View::empty();
        };
        if target.window.is_some() {
            return View::empty();
        }
        let Some(entry) = app.history_result(target) else {
            return View::empty();
        };
        let Some((directory, navigation)) = app.command_directory(
            target.pane,
            target.link.generation,
            entry.reported_directory.as_deref(),
        ) else {
            return View::empty();
        };
        let path = w11term::diagnostic_text::approval_text_preview(&directory.display(), 160);
        let label = match directory {
            directory_split::Directory::Ssh(_) => "Open command directory in Files",
            _ => "Open command directory in Explorer",
        };
        let launch = self.launch.clone();
        let folder = title_tools::button(label)
            .height(32.)
            .width(32.)
            .is_enabled(navigation.is_some() && self.window_history.request.is_none())
            .on_click(ctx.callback(move |_| {
                Message::WindowHistory(Action::Directory(
                    launch.clone(),
                    target,
                    Request::Browse(hit.clone()),
                ))
            }))
            .content(FontIcon::new().glyph("\u{e838}"))
            .tooltip_with(title_tools::below(format!("{label} · F4\n{path}")));
        let shell = if app.command_shell_target(target.pane, target.link).is_some() {
            View::component::<ShellMenu>(Input {
                launch: self.launch.clone(),
                target,
                path,
                sender: ctx.sender(),
            })
        } else {
            View::empty()
        };
        StackPanel::new()
            .grid_column(3)
            .orientation(Orientation::Horizontal)
            .children((folder, shell))
    }
}

impl TerminalApp {
    pub(in crate::app) fn history_directory_shortcut(
        &mut self,
        shortcut: Shortcut,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let Some((target, hit)) = picker.selected_window_command() else {
            return;
        };
        if target.window.is_some() {
            picker.window_history.action_notice =
                Some((target, "Open the command’s folder from its own window."));
            return;
        }
        let requested = match shortcut {
            Shortcut::PickerHistoryShell => Request::Shell(Destination::Tab),
            Shortcut::PickerHistoryFolder => Request::Browse(hit),
            _ => return,
        };
        let launch = picker.launch.clone();
        self.open_history_directory(&launch, target, requested, ctx);
    }

    pub(super) fn open_history_directory(
        &mut self,
        launch: &Arc<()>,
        target: Selection,
        requested: Request,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &self.picker else { return };
        let Some((selected, hit)) = picker.selected_window_command() else {
            return;
        };
        if picker.mode != Mode::Commands(command_palette::Search::CommandHistory)
            || !same_local_result(launch, &picker.launch, target, Some(selected))
            || !requested.matches_output(hit.as_deref(), picker.window_history.request.is_some())
            || self.incoming.is_some()
            || self.existing_destination_blocked()
        {
            return;
        }
        let Some(entry) = self.history_result(target) else {
            self.search_window_history(None, ctx);
            return;
        };
        if let Request::Shell(destination) = requested {
            if let Err(error) = self.open_command_shell(target.pane, target.link, destination, ctx)
            {
                self.window_error = Some(error.to_string());
            }
            return;
        }
        let pane = target.pane;
        let generation = target.link.generation;
        let navigation =
            self.command_directory(pane, generation, entry.reported_directory.as_deref());
        match navigation {
            Some((_, Some(DirectoryNavigation::Explorer(location)))) => {
                explorer::open_location(location, ctx)
            }
            Some((_, Some(DirectoryNavigation::Sftp(tab, path)))) => {
                let Some(saved) = self.window_history_return(target, hit.as_deref()) else {
                    return;
                };
                let visit = Arc::new(DirectoryVisit {
                    window: self.registry.window_id(),
                    saved,
                });
                self.reveal_picker_directory(
                    pane,
                    generation,
                    tab,
                    path,
                    file_drawer::CommandVisit::Search(visit),
                    ctx,
                );
            }
            unavailable => {
                let message = if unavailable.is_some() {
                    "The folder is currently unavailable."
                } else {
                    "No usable working directory for this command."
                };
                if let Some(picker) = self.picker.as_mut() {
                    picker.window_history.action_notice = Some((target, message));
                }
            }
        }
    }

    pub(in crate::app) fn history_search_from_files<'a>(
        &self,
        live: &'a LiveTab,
    ) -> Option<&'a Arc<DirectoryVisit>> {
        let visit = live.files.history_search_visit()?;
        let target = visit.saved.selection.0;
        (self.registry.window_id() == visit.window
            && visit
                .saved
                .origin
                .is_some_and(|origin| self.tabs.get(origin).is_some())
            && live.session.pane_id == target.pane
            && live.session.ssh_connection_generation() == Some(target.link.generation)
            && live.session.frames.load().has_command(target.link))
        .then_some(visit)
    }

    pub(super) fn restore_search_from_files(
        &mut self,
        visit: Arc<DirectoryVisit>,
        ctx: &ComponentContext<Self>,
    ) {
        if !matches!(self.toolbar_back(),
            Some(Message::WindowHistory(Action::BackFromFiles(current))) if Arc::ptr_eq(&visit, &current))
        {
            return;
        }
        let pane = visit.saved.selection.0.pane;
        self.file_action(FileAction::Close(pane), ctx);
        if matches!(self.tabs.active().map(|tab| &tab.page),
            Some(Page::Terminal(live)) if live.session.pane_id == pane && !live.files.open)
        {
            self.restore_window_history(visit.saved.clone(), ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_visit_rejects_another_occurrence_or_an_unfinished_step() {
        let first = OutputHit {
            range: 0..3,
            position: Some((1, 2)),
        };
        let second = OutputHit {
            range: 4..7,
            position: Some((2, 2)),
        };
        let request = Request::Browse(Some(Box::new(first.clone())));
        assert!(request.matches_output(Some(&first), false));
        assert!(!request.matches_output(Some(&first), true));
        assert!(!request.matches_output(Some(&second), false));
        assert!(!request.matches_output(None, false));
        assert!(Request::Browse(None).matches_output(None, false));
        assert!(Request::Shell(Destination::Tab).matches_output(Some(&second), true));
    }

    #[test]
    fn a_menu_is_bound_to_its_search_and_the_exact_local_capture() {
        let launch = Arc::new(());
        let link = CommandLink {
            generation: 7,
            id: 2,
        };
        let target = Selection {
            pane: 5,
            link,
            window: None,
        };
        let sibling = Selection {
            window: Some(9),
            ..target
        };
        assert!(same_local_result(
            &launch,
            &launch.clone(),
            target,
            Some(target)
        ));
        assert!(!same_local_result(
            &launch,
            &Arc::new(()),
            target,
            Some(target)
        ));
        assert!(!same_local_result(&launch, &launch, sibling, Some(sibling)));
        for stale in [
            None,
            Some(sibling),
            Some(Selection { pane: 6, ..target }),
            Some(Selection {
                link: CommandLink {
                    generation: 8,
                    ..link
                },
                ..target
            }),
            Some(Selection {
                link: CommandLink { id: 3, ..link },
                ..target
            }),
        ] {
            assert!(!same_local_result(&launch, &launch, target, stale));
        }
    }
}
