//! Actions on the captured working directory of a command search result.
use super::*;
use directory_split::Destination;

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
            .width(32.)
            .content(FontIcon::new().glyph("\u{e756}"))
            .tooltip_with(title_tools::below(format!(
                "{label} · {path}\nNew tab · Shift+F4"
            )))
            .menu(command_history::shell_menu(sender, move |destination| {
                Message::WindowHistory(Action::Shell(launch.clone(), target, destination))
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
        let Some((target, _)) = self.selected_window_command() else {
            return View::empty();
        };
        if target.window.is_some() || !app.history_result_available(target) {
            return View::empty();
        }
        let Some((_, directory)) = app.command_shell_target(target.pane, target.link) else {
            return View::empty();
        };
        let path = w11term::diagnostic_text::approval_text_preview(&directory.display(), 160);
        StackPanel::new()
            .grid_column(3)
            .orientation(Orientation::Horizontal)
            .children((View::component::<ShellMenu>(Input {
                launch: self.launch.clone(),
                target,
                path,
                sender: ctx.sender(),
            }),))
    }
}

impl TerminalApp {
    pub(in crate::app) fn new_tab_from_history_result(&mut self, ctx: &ComponentContext<Self>) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let Some((target, _)) = picker.selected_window_command() else {
            return;
        };
        if target.window.is_some() {
            picker.window_history.action_notice =
                Some((target, "Open the command’s folder from its own window."));
            return;
        }
        let launch = picker.launch.clone();
        self.open_history_result_shell(&launch, target, Destination::Tab, ctx);
    }

    pub(super) fn open_history_result_shell(
        &mut self,
        launch: &Arc<()>,
        target: Selection,
        destination: Destination,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &self.picker else { return };
        if picker.mode != Mode::Commands(command_palette::Search::CommandHistory)
            || !same_local_result(
                launch,
                &picker.launch,
                target,
                picker.selected_window_command().map(|(t, _)| t),
            )
            || self.incoming.is_some()
            || self.existing_destination_blocked()
        {
            return;
        }
        if !self.history_result_available(target) {
            self.search_window_history(None, ctx);
            return;
        }
        // Resolve the original connection and directory at dispatch. Successful
        // activation dismisses the picker. On failure keep the query intact.
        if let Err(error) = self.open_command_shell(target.pane, target.link, destination, ctx) {
            self.window_error = Some(error.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
