//! Limit a history search to the folder a command started in. Only the
//! decoded endpoint and path survive filtering, never a live shell handle.
use super::*;
use directory_split::DirectorySource;
use here::Folder;
use w11term::diagnostic_text::{approval_text_preview, ssh_endpoint};

pub struct Change(Choice);

enum Choice {
    Pin(Selection),
    Clear(Arc<Folder>),
}

fn label(folder: &Folder) -> String {
    let source = match &folder.source {
        DirectorySource::Local => "Windows".to_owned(),
        DirectorySource::Wsl(name) => format!("WSL · {}", approval_text_preview(name, 48)),
        DirectorySource::Ssh { user, host, port } => ssh_endpoint(
            &approval_text_preview(user, 32),
            &approval_text_preview(host, 80),
            *port,
        ),
    };
    let path = approval_text_preview(&folder.path.display(), 200);
    format!("{source} · {path}")
}

impl Picker {
    pub(in crate::app) fn has_history_folder_filter(&self) -> bool {
        self.window_history.folder.is_some()
    }

    pub(super) fn history_folder_filter_button(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if self.has_history_folder_filter() {
            return View::empty();
        }
        let Some((target, _)) = self.selected_window_command() else {
            return View::empty();
        };
        let Some(folder) = app.folder_at_command(target) else {
            return View::empty();
        };
        let launch = self.launch.clone();
        title_tools::button("Filter to command folder")
            .width(32.)
            .height(32.)
            .on_click(ctx.callback(move |_| {
                Message::WindowHistory(Action::Folder(launch.clone(), Change(Choice::Pin(target))))
            }))
            .content(FontIcon::new().glyph("\u{e71c}"))
            .tooltip_with(title_tools::below(format!(
                "Only commands in this folder · F10\n{}",
                label(&folder)
            )))
    }

    pub(super) fn history_folder_caption(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let Some(folder) = self.window_history.folder.clone() else {
            return View::empty();
        };
        let launch = self.launch.clone();
        let description = label(&folder);
        Grid::new()
            .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .column_spacing(8.)
            .children((
                FontIcon::new().glyph("\u{e71c}"),
                TextBlock::new()
                    .grid_column(1)
                    .text(&description)
                    .text_trimming(TextTrimming::CharacterEllipsis)
                    .vertical_alignment(VerticalAlignment::Center)
                    .tooltip_with(title_tools::below(description)),
                title_tools::button("Clear command folder filter")
                    .grid_column(2)
                    .width(32.)
                    .height(32.)
                    .on_click(ctx.callback(move |_| {
                        Message::WindowHistory(Action::Folder(
                            launch.clone(),
                            Change(Choice::Clear(folder.clone())),
                        ))
                    }))
                    .content(FontIcon::new().glyph("\u{e711}"))
                    .tooltip_with(title_tools::below("Clear folder filter · F10")),
            ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn history_filter(
        &self,
        query: &str,
        options: WindowHistoryOptions,
    ) -> Option<PaneFilter> {
        let pin = self
            .picker
            .as_ref()
            .filter(|picker| picker.mode == Mode::Commands(command_palette::Search::CommandHistory))
            .and_then(|picker| picker.window_history.folder.as_deref());
        Here::command_query(query, options.fuzzy)
            .0
            .filter(self)?
            .restrict_folder(pin)
    }

    fn folder_at_command(&self, target: Selection) -> Option<Folder> {
        let (source, entry) = self.history_entry_with_source(target)?;
        let path = source.decode(entry.reported_directory.as_deref()?)?;
        Some(Folder { source, path })
    }

    pub(super) fn toggle_history_folder(&mut self, ctx: &ComponentContext<Self>) {
        let Some(picker) = &self.picker else { return };
        let choice = if let Some(folder) = &picker.window_history.folder {
            Choice::Clear(folder.clone())
        } else if let Some((target, _)) = picker.selected_window_command() {
            Choice::Pin(target)
        } else {
            return;
        };
        self.window_history_action(Action::Folder(picker.launch.clone(), Change(choice)), ctx);
    }

    pub(super) fn change_history_folder(&mut self, change: Change, ctx: &ComponentContext<Self>) {
        let Some(picker) = &self.picker else { return };
        let current = picker.window_history.folder.as_ref();
        let selection = picker.selected_window_command();
        let folder = match (change.0, current) {
            (Choice::Pin(target), None)
                if selection.as_ref().is_some_and(|(s, _)| *s == target) =>
            {
                let Some(folder) = self.folder_at_command(target) else {
                    if let Some(picker) = &mut self.picker {
                        picker.window_history.action_notice =
                            Some((target, "No usable working directory for this command."));
                    }
                    return;
                };
                Some(Arc::new(folder))
            }
            (Choice::Clear(expected), Some(active)) if Arc::ptr_eq(&expected, active) => None,
            _ => return,
        };
        let selection = selection.or_else(|| picker.window_history.restoring.clone());
        self.picker.as_mut().unwrap().window_history.folder = folder;
        self.search_window_history(selection, ctx);
        self.focus_picker_input(0, ctx);
    }
}
