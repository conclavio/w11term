use super::*;
use command_history::{CopyPart, HistoryTerms, OutputHit};
use command_history::{
    HistoryOrder, ORDER_OPTIONS, OutputCapture, STATUS_OPTIONS, WindowHistoryOptions,
};
use w11term::control::CommandStatus;
use w11term::events::CommandLink;
mod copy_menu;
mod directory;
pub use directory::DirectoryVisit;
mod edit;
mod export;
mod folder;
mod matches;
mod sibling;

use command_history::WindowTarget as Selection;

#[derive(Clone)]
pub(in crate::app) struct WindowHistoryReturn {
    origin: Option<TabId>,
    folder: Option<Arc<here::Folder>>,
    destination: Option<clipboard_paste::Origin>,
    pub(super) query: String,
    pub(super) options: WindowHistoryOptions,
    pub(super) selection: (Selection, Option<Box<OutputHit>>),
}

impl WindowHistoryReturn {
    pub(in crate::app) fn output_terms(&self, pane: u64, link: CommandLink) -> Option<&str> {
        (self.selection.0.pane == pane
            && self.selection.0.link == link
            && self.selection.1.is_some())
        .then(|| HistoryTerms::window(&self.query, false).text)
    }

    pub(in crate::app) fn remember_hit(&mut self, pane: u64, link: CommandLink, hit: &OutputHit) {
        if self.selection.0.pane == pane
            && self.selection.0.link == link
            && let Some(current) = &mut self.selection.1
        {
            **current = hit.clone();
        }
    }
}

pub enum Action {
    Folder(Arc<()>, folder::Change),
    Edit(Arc<()>, Edit),
    Ready(Arc<()>, Option<Report>),
    Save(Arc<()>),
    SaveOutput(Arc<()>, Selection),
    ReadOutput(Arc<()>, Selection),
    Directory(Arc<()>, Selection, directory::Request),
    BackFromFiles(Arc<DirectoryVisit>),
    Insert(Arc<()>, Selection),
    Compose(Arc<()>, Selection),
    ChangeDraft(Arc<()>, String),
    ConfirmDraft(Arc<()>),
    Copy(Arc<()>, Selection, CopyPart),
    Manual(Arc<()>, Selection),
    Compare(Arc<()>, Selection, Option<OutputCapture>),
    ClearReference(Arc<()>, OutputCapture),
    Step(Arc<()>, Selection, bool),
    Stepped(Arc<()>, Selection, Option<OutputHit>),
}

pub enum Edit {
    AllWindows(bool),
    Status(CommandStatus),
    Order(HistoryOrder),
    IncludeOutput(bool),
    Fuzzy(bool),
}

pub struct Report {
    rows: Vec<command_palette::Row>,
    selection: Option<(Selection, Option<Box<OutputHit>>)>,
}

#[derive(Default)]
pub(super) struct Search {
    editor: Option<edit::Editor>,
    folder: Option<Arc<here::Folder>>,
    restoring: Option<(Selection, Option<Box<OutputHit>>)>,
    pub(super) options: WindowHistoryOptions,
    destination: Option<clipboard_paste::Origin>,
    request: Option<Arc<()>>,
    task: Option<ComponentTask>,
    status: Option<&'static str>,
    action_notice: Option<(Selection, &'static str)>,
}

impl Search {
    pub(super) fn new(
        app: &TerminalApp,
        mode: Mode,
        previous: Option<&WindowHistoryReturn>,
    ) -> Self {
        let mut search = Self::default();
        if mode == Mode::Commands(command_palette::Search::CommandHistory) {
            // Returning from an output preview must not retarget a different
            // pane or a replacement connection, even if the old tab closed.
            search.destination =
                previous.map_or_else(|| app.paste_origin(), |saved| saved.destination);
            search.folder = previous.and_then(|saved| saved.folder.clone());
        }
        search
    }

    fn cancel(&mut self) {
        self.request = None;
        self.restoring = None;
        self.status = None;
        self.action_notice = None;
        if let Some(task) = self.task.take() {
            task.cancel();
        }
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Picker {
    fn selected_window_command(&self) -> Option<(Selection, Option<Box<OutputHit>>)> {
        // A queued result action (including F3) must not start another
        // search worker while its completion would be ignored by the editor.
        if self.editing_history() {
            return None;
        }
        let row = self
            .commands
            .rows
            .get(self.selected)
            .filter(|row| row.enabled)?;
        match &row.id {
            command_palette::CommandId::OpenWindowCommand(target, hit) => {
                Some((*target, hit.clone()))
            }
            _ => None,
        }
    }

    fn set_window_history_rows(
        &mut self,
        rows: Vec<command_palette::Row>,
        selection: Option<Selection>,
    ) {
        self.selected = selection
            .and_then(|target| {
                rows.iter().position(|row| {
                    matches!(
                        row.id,
                        command_palette::CommandId::OpenWindowCommand(candidate, _)
                            if candidate == target
                    )
                })
            })
            .unwrap_or(0);
        self.commands = rows.into();
    }

    fn history_output_only(&self) -> bool {
        HistoryTerms::window(&self.query, self.window_history.options.fuzzy).output_only
    }

    pub(super) fn uses_history_worker(&self) -> bool {
        self.mode == Mode::Commands(command_palette::Search::CommandHistory)
            && (self.window_history.options.fuzzy
                || self.window_history.options.searches_output()
                || self.history_output_only())
            && !self.query.trim().is_empty()
    }

    pub(in crate::app) fn window_history_status(&self) -> Option<&'static str> {
        self.window_history.status.or_else(|| {
            if self.window_history.folder.is_some() && self.commands.rows.is_empty() {
                return Some("No matching commands in the selected folder");
            }
            (self.window_history.options.all_windows
                && self.commands.rows.is_empty()
                && !Here::command_query(&self.query, self.window_history.options.fuzzy)
                    .0
                    .active())
            .then_some("No matching commands in any window")
        })
    }

    pub(in crate::app) fn history_action_notice(&self) -> Option<&'static str> {
        let (target, notice) = self.window_history.action_notice?;
        (self.selected_window_command()?.0 == target).then_some(notice)
    }

    pub(in crate::app) fn history_copy_button(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let launch = self.launch.clone();
        let selected = self.selected_window_command();
        let offered = selected.as_ref().map(|(target, _)| *target);
        let entry = offered
            .filter(|_| !app.clipboard.is_open())
            .and_then(|target| app.history_result(target));
        let enabled = entry
            .as_ref()
            .is_some_and(|entry| CopyPart::Command.nonempty_text(entry).is_some());
        let output = entry
            .as_ref()
            .and_then(|entry| CopyPart::Output.nonempty_text(entry));
        let options = selected
            .zip(output.as_deref())
            .map(|((target, hit), text)| {
                let line = hit
                    .map(|hit| hit.range)
                    .filter(|range| command_history::navigation::single_line_hit(text, range));
                (target, line)
            });
        let copy = command_palette::copy_selection_button(
            "Copy selected command",
            if enabled {
                "Copy command · Ctrl+Shift+C"
            } else {
                "Choose a result with a recorded command"
            }
            .into(),
            enabled,
            ctx.callback(move |_| {
                offered.map_or(Message::ControlIdle, |target| {
                    Message::WindowHistory(Action::Copy(launch.clone(), target, CopyPart::Command))
                })
            }),
        );
        StackPanel::new()
            .grid_column(2)
            .orientation(Orientation::Horizontal)
            .children((
                copy,
                copy_menu::view(
                    self.launch.clone(),
                    options,
                    enabled,
                    app.export.pending.is_none(),
                    ctx.sender(),
                ),
                self.history_folder_filter_button(app, ctx),
            ))
    }

    pub(in crate::app) fn window_history_scope_visible(&self, app: &TerminalApp) -> bool {
        self.window_history.options.all_windows || app.has_sibling_panes()
    }

    pub(in crate::app) fn window_history_controls(
        &self,
        narrow: bool,
        show_scope: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let launch = self.launch.clone();
        let options = self.window_history.options;
        let output_only = self.history_output_only();
        let message = move |edit| Message::WindowHistory(Action::Edit(launch.clone(), edit));
        let order = message.clone();
        let status = message.clone();
        let fuzzy = message.clone();
        let scope = message.clone();
        let syntax = CheckBox::new()
            .min_width(0.0)
            .automation_name("Fuzzy command history search")
            .is_checked(options.fuzzy)
            .on_is_checked_changed(ctx.callback(move |checked| fuzzy(Edit::Fuzzy(checked))))
            .content("Fuzzy search")
            .tooltip_with(title_tools::below("Fuzzy search · F6"));
        let include = CheckBox::new()
            .grid_row(i32::from(narrow))
            .grid_column(i32::from(!narrow))
            .min_width(0.0)
            .is_enabled(!options.fuzzy && !output_only)
            .automation_name("Include retained command output")
            .is_checked(options.include_output || output_only)
            .on_is_checked_changed(
                ctx.callback(move |checked| message(Edit::IncludeOutput(checked))),
            )
            .content(if output_only {
                "Output only"
            } else {
                "Include command output"
            })
            .tooltip_with(title_tools::below(if output_only {
                "Remove out: to search command lines again"
            } else if options.fuzzy {
                "Switch to literal search to include command output"
            } else {
                "Include command output · F9"
            }));
        let windows = if show_scope {
            CheckBox::new()
                .grid_row(if narrow { 2 } else { 0 })
                .grid_column(if narrow { 0 } else { 2 })
                .min_width(0.0)
                .automation_name("Search command history in all windows")
                .is_checked(options.all_windows)
                .on_is_checked_changed(
                    ctx.callback(move |checked| scope(Edit::AllWindows(checked))),
                )
                .content("All windows")
                .tooltip_with(title_tools::below(
                    "Include other windows of this w11term instance · F5",
                ))
        } else {
            View::empty()
        };
        let checks = Grid::new()
            .grid_column_span(2)
            .columns(if narrow {
                vec![GridLength::STAR]
            } else if show_scope {
                vec![GridLength::Auto, GridLength::STAR, GridLength::Auto]
            } else {
                vec![GridLength::STAR; 2]
            })
            .rows(vec![
                GridLength::Auto;
                if narrow {
                    2 + usize::from(show_scope)
                } else {
                    1
                }
            ])
            .column_spacing(8.0)
            .row_spacing(4.0)
            .children((syntax, include, windows));
        let status = ComboBox::new()
            .grid_row(1)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .automation_name("Window command status")
            .items_source(STATUS_OPTIONS.map(|(_, label)| label))
            .selected_index(
                STATUS_OPTIONS
                    .iter()
                    .position(|(value, _)| *value == options.status),
            )
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index
                    .and_then(|index| STATUS_OPTIONS.get(index))
                    .map_or(Message::ControlIdle, |&(value, _)| {
                        status(Edit::Status(value))
                    })
            }))
            .tooltip_with(title_tools::below("Command status · F7"));
        let order = ComboBox::new()
            .grid_row(1)
            .grid_column(1)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .automation_name("Window command order")
            .items_source(ORDER_OPTIONS.map(|(_, label)| label))
            .selected_index(
                ORDER_OPTIONS
                    .iter()
                    .position(|(value, _)| *value == options.order),
            )
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index
                    .and_then(|index| ORDER_OPTIONS.get(index))
                    .map_or(Message::ControlIdle, |&(value, _)| {
                        order(Edit::Order(value))
                    })
            }))
            .tooltip_with(title_tools::below("Command order · F8"));
        Grid::new()
            .columns([GridLength::STAR; 2])
            .rows([GridLength::Auto; 2])
            .column_spacing(8.0)
            .row_spacing(4.0)
            .children((checks, status, order))
    }

    pub(in crate::app) fn window_history_actions(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let launch = self.launch.clone();
        let selected = self.selected_window_command().map(|(target, _)| target);
        let target = selected.filter(|&target| app.history_manual(target).is_some());
        let reference = app.history_reference;
        let retained = reference.and_then(|capture| app.capture_output(capture));
        let caption = reference.map_or_else(View::empty, |capture| {
            let heading = retained.as_ref().map_or_else(
                || "The reference capture is no longer retained.".into(),
                |entry| format!("Reference · {}", app.capture_heading(capture, entry)),
            );
            let launch = self.launch.clone();
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .text(&heading)
                        .text_trimming(TextTrimming::CharacterEllipsis)
                        .vertical_alignment(VerticalAlignment::Center)
                        .tooltip_with(title_tools::below(heading)),
                    title_tools::button("Clear reference")
                        .grid_column(1)
                        .on_click(ctx.callback(move |_| {
                            Message::WindowHistory(Action::ClearReference(launch.clone(), capture))
                        }))
                        .content(FontIcon::new().glyph("\u{e711}"))
                        .tooltip_with(title_tools::below("Clear reference")),
                ))
        });
        let label = if reference.is_some() {
            "Compare with reference"
        } else {
            "Use output as reference"
        };
        let available = selected.filter(|&Selection { pane, link, .. }| {
            let capture = OutputCapture { pane, link };
            Some(capture) != reference
                && (reference.is_none() || retained.is_some())
                && app.capture_output(capture).is_some()
        });
        let compare_launch = self.launch.clone();
        let insert_launch = self.launch.clone();
        let compose_launch = self.launch.clone();
        let compose = selected
            .ok_or("Choose a command first.")
            .and_then(|selection| app.history_draft_target(self, selection));
        let draft_tip = match &compose {
            Ok((origin, _)) => format!(
                "Compose from history · Edit locally for pane {}, even while busy",
                origin.pane
            ),
            Err(reason) => (*reason).to_owned(),
        };
        let insert = selected
            .ok_or("Choose a command first.")
            .and_then(|selection| app.history_recall_target(self, selection));
        let tip = match &insert {
            Ok((origin, _)) => format!(
                "Insert command into pane {} without Enter · Shift+Enter · F2 to edit first",
                origin.pane
            ),
            Err(reason) => (*reason).to_owned(),
        };
        let narrow = app.width < 520.0;
        let compare = if narrow {
            title_tools::button(label)
        } else {
            Button::new().style(ButtonStyle::Subtle)
        }
        .is_enabled(available.is_some())
        .on_click(ctx.callback(move |_| {
            available.map_or(Message::ControlIdle, |selection| {
                Message::WindowHistory(Action::Compare(
                    compare_launch.clone(),
                    selection,
                    reference,
                ))
            })
        }));
        let compare = if narrow {
            compare.content(FontIcon::new().glyph("\u{e8ab}"))
        } else {
            compare.content(label)
        };
        let tools = StackPanel::new()
            .grid_column(1)
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .horizontal_alignment(HorizontalAlignment::Right)
            .children((
                compare.tooltip_with(title_tools::below(format!("{label} · Ctrl+Enter"))),
                title_tools::button("Compose from history")
                    .is_enabled(compose.is_ok())
                    .on_click(ctx.callback(move |_| {
                        selected.map_or(Message::ControlIdle, |selection| {
                            Message::WindowHistory(Action::Compose(
                                compose_launch.clone(),
                                selection,
                            ))
                        })
                    }))
                    .content(FontIcon::new().glyph("\u{e70f}"))
                    .tooltip_with(title_tools::below(draft_tip)),
                title_tools::button("Insert command into current pane")
                    .is_enabled(insert.is_ok())
                    .on_click(ctx.callback(move |_| {
                        selected.map_or(Message::ControlIdle, |selection| {
                            Message::WindowHistory(Action::Insert(insert_launch.clone(), selection))
                        })
                    }))
                    .content(FontIcon::new().glyph("\u{e751}"))
                    .tooltip_with(title_tools::below(tip)),
                title_tools::button("Look up command manual")
                    .is_enabled(target.is_some())
                    .on_click(ctx.callback(move |_| {
                        target.map_or(Message::ControlIdle, |target| {
                            Message::WindowHistory(Action::Manual(launch.clone(), target))
                        })
                    }))
                    .content(FontIcon::new().glyph("\u{e82d}"))
                    .tooltip_with(title_tools::below("Look up command manual")),
                self.history_export_button(app, ctx),
            ));
        StackPanel::new().spacing(4.0).children((
            self.history_folder_caption(ctx),
            caption,
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((self.output_match_controls(ctx), tools)),
        ))
    }
}

impl TerminalApp {
    fn history_draft_target(
        &self,
        picker: &Picker,
        target: Selection,
    ) -> Result<(clipboard_paste::Origin, String), &'static str> {
        let origin = picker
            .window_history
            .destination
            .ok_or("Start command search from a terminal to compose.")?;
        self.empty_draft_pane(origin)?;
        // Re-read the exact retained command, including the source window and search scope.
        // A result can outlive a source login or remain visible after its command expires.
        let entry = self
            .history_result(target)
            .ok_or("The source command is no longer available.")?;
        let line = entry
            .command
            .as_deref()
            .ok_or("Choose a retained command with visible text.")?;
        if let Some(reason) = w11term::session::PendingPaste::edit_error(line) {
            return Err(reason);
        }
        Ok((origin, line.to_owned()))
    }

    fn history_recall_target(
        &self,
        picker: &Picker,
        target @ Selection { pane, link, window }: Selection,
    ) -> Result<(clipboard_paste::Origin, FrameStore), &'static str> {
        let Some(origin) = picker.window_history.destination else {
            return Err("Open command search from a terminal to insert here.");
        };
        if self.paste_origin() != Some(origin) {
            return Err("The original pane changed. Open command search again.");
        }
        if self.broadcast_typing.is_some() {
            return Err("Turn off broadcast typing before inserting a command.");
        }
        if self.saved_command_origin() != Some(origin)
            || self
                .history_frame(origin.pane)
                .and_then(|frame| self.history_insert_target(origin.pane, &frame))
                .is_none_or(|(_, current)| current != origin)
        {
            return Err("Insertion needs a writable, idle shell in the original pane.");
        }
        let frames = if window.is_some() {
            self.sibling_command(target)
                .ok_or("The source pane changed.")?
                .frames
        } else {
            let Some(Page::Terminal(source)) = self
                .tab_for_pane(pane)
                .and_then(|id| self.tabs.get(id))
                .map(|tab| &tab.page)
            else {
                return Err("The source pane closed.");
            };
            source.session.frames.clone()
        };
        if w11term::session::ClipboardPaste::recall_line(&frames.load(), link).is_none() {
            return Err("Choose a retained command with one visible line of up to 4096 bytes.");
        }
        Ok((origin, frames))
    }

    pub(in crate::app) fn insert_window_command(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = &self.picker
            && let Some((selection, _)) = picker.selected_window_command()
        {
            self.window_history_action(Action::Insert(picker.launch.clone(), selection), ctx);
        }
    }

    pub(in crate::app) fn copy_picker_command(&mut self, ctx: &ComponentContext<Self>) {
        let Some(picker) = &self.picker else { return };
        if let Some((pane, target)) = picker.selected_running_command() {
            self.copy_running_command(&picker.launch.clone(), pane, target, ctx);
        } else if let Some((selection, _)) = picker.selected_window_command() {
            self.window_history_action(
                Action::Copy(picker.launch.clone(), selection, CopyPart::Command),
                ctx,
            );
        }
    }

    pub(super) fn history_result_available(&self, target: Selection) -> bool {
        self.history_result(target).is_some()
    }

    fn history_result(&self, target: Selection) -> Option<Arc<wezterm_term::CompletedCommand>> {
        Some(self.history_entry_with_source(target)?.1)
    }

    fn history_entry_with_source(
        &self,
        target: Selection,
    ) -> Option<(
        directory_split::DirectorySource,
        Arc<wezterm_term::CompletedCommand>,
    )> {
        let picker = self.picker.as_ref()?;
        let filter = self.history_filter(&picker.query, picker.window_history.options)?;
        if !filter.includes_login(target.pane)
            || (target.window.is_some() && !picker.window_history.options.all_windows)
        {
            return None;
        }
        let (source, frame) = self.history_source_frame(target)?;
        let command = frame.command_for_link(target.link)?;
        filter
            .includes_directory(&source, command.reported_directory.as_deref())
            .then(|| (source, command.clone()))
    }

    fn history_source_frame(
        &self,
        target: Selection,
    ) -> Option<(directory_split::DirectorySource, Arc<Snapshot>)> {
        if let Some(window) = target.window {
            let capture = self.sibling_history_source(window, target.pane)?.capture;
            return Some((capture.source, capture.frame));
        }
        let Some(Page::Terminal(live)) = self
            .tab_for_pane(target.pane)
            .and_then(|id| self.tabs.get(id))
            .map(|tab| &tab.page)
        else {
            return None;
        };
        Some((
            directory_split::DirectorySource::from_source(&live.source)?,
            live.session.frames.load(),
        ))
    }

    pub(in crate::app) fn window_history_return(
        &self,
        selection: Selection,
        hit: Option<&OutputHit>,
    ) -> Option<WindowHistoryReturn> {
        let picker = self.picker.as_ref().filter(|picker| {
            picker.mode == Mode::Commands(command_palette::Search::CommandHistory)
        })?;
        Some(WindowHistoryReturn {
            origin: self.tabs.active_id(),
            folder: picker.window_history.folder.clone(),
            destination: picker.window_history.destination,
            query: picker.query.clone(),
            options: picker.window_history.options,
            // A pointer can open a different row from the keyboard highlight.
            selection: (selection, hit.cloned().map(Box::new)),
        })
    }

    pub(in crate::app) fn restore_window_history(
        &mut self,
        saved: WindowHistoryReturn,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        if let Some(origin) = saved.origin
            && self.tabs.select(origin)
        {
            self.sync_selection(ctx);
            self.activate(ctx);
        }
        self.start_picker_from(
            Mode::Commands(command_palette::Search::CommandHistory),
            Some(saved),
            None,
            "",
            ctx,
        );
    }

    pub(in crate::app) fn compare_window_command(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = &self.picker
            && let Some((selection, _)) = picker.selected_window_command()
        {
            self.window_history_action(
                Action::Compare(picker.launch.clone(), selection, self.history_reference),
                ctx,
            );
        }
    }

    pub(in crate::app) fn window_history_action(
        &mut self,
        mut action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if let Action::BackFromFiles(visit) = action {
            self.restore_search_from_files(visit, ctx);
            return;
        }
        if let Some(editor) = self
            .picker
            .as_mut()
            .and_then(|p| p.window_history.editor.as_mut())
        {
            match action {
                Action::ChangeDraft(token, text) if Arc::ptr_eq(&token, &editor.token) => {
                    editor.draft = text;
                    editor.error = None;
                }
                Action::ConfirmDraft(token) if Arc::ptr_eq(&token, &editor.token) => {
                    self.finish_command_edit(true, ctx);
                }
                _ => {}
            }
            return;
        }
        if let Action::Ready(request, Some(report)) = &mut action
            && let Some(picker) = &self.picker
            && picker
                .window_history
                .request
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, request))
        {
            self.validate_history_results(picker, report);
        }
        let Some(picker) = &mut self.picker else {
            return;
        };
        match action {
            Action::Folder(launch, change)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory) =>
            {
                self.change_history_folder(change, ctx);
            }
            Action::Edit(launch, edit)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory) =>
            {
                let previous = picker.window_history.options;
                let output_only = picker.history_output_only();
                let options = &mut picker.window_history.options;
                match edit {
                    Edit::AllWindows(all) => options.all_windows = all,
                    Edit::Status(status) => options.status = status,
                    Edit::Order(order) => options.order = order,
                    Edit::IncludeOutput(include) if !options.fuzzy && !output_only => {
                        options.include_output = include;
                    }
                    Edit::IncludeOutput(_) => {}
                    Edit::Fuzzy(fuzzy) => options.fuzzy = fuzzy,
                }
                if previous != *options {
                    self.search_window_history(None, ctx);
                }
            }
            Action::Ready(request, rows)
                if picker
                    .window_history
                    .request
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &request)) =>
            {
                picker.window_history.request = None;
                picker.window_history.task = None;
                picker.window_history.restoring = None;
                picker.window_history.status = rows
                    .is_none()
                    .then_some("Could not search command history. Edit the query to try again.");
                if let Some(report) = rows {
                    picker.set_window_history_rows(
                        report.rows,
                        report.selection.as_ref().map(|(selection, _)| *selection),
                    );
                    if let Some((selection, Some(hit))) = report.selection
                        && hit.position.is_some()
                    {
                        self.apply_history_hit(selection, *hit, ctx);
                    }
                }
            }
            Action::Step(launch, target, previous)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker
                        .selected_window_command()
                        .is_some_and(|(selection, _)| selection == target) =>
            {
                self.step_history_output(previous, ctx);
            }
            Action::Stepped(request, target, hit)
                if picker
                    .window_history
                    .request
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &request)) =>
            {
                picker.window_history.request = None;
                picker.window_history.task = None;
                if let Some(hit) = hit {
                    self.apply_history_hit(target, hit, ctx);
                }
            }
            Action::Copy(launch, target, part)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory)
                    && !self.clipboard.is_open()
                    && picker
                        .selected_window_command()
                        .is_some_and(|(selected, hit)| {
                            selected == target
                                && match part {
                                    CopyPart::MatchingLine { start, end } => {
                                        hit.is_some_and(|hit| hit.range == (start..end))
                                    }
                                    _ => true,
                                }
                        }) =>
            {
                let Some(command) = self.history_result(target) else {
                    self.search_window_history(None, ctx);
                    return;
                };
                let notice = match part.nonempty_text(&command) {
                    Some(text) if w11term::clipboard::write(&text).is_ok() => match part {
                        CopyPart::Command => "Copied command",
                        CopyPart::Output => "Copied output",
                        CopyPart::Markdown => "Copied Markdown",
                        CopyPart::MatchingLine { .. } => "Copied matching line",
                    },
                    Some(_) => "Could not copy selection",
                    None => "Nothing to copy for this result",
                };
                if let Some(picker) = &mut self.picker {
                    picker.window_history.action_notice = Some((target, notice));
                }
                self.focus_picker_input(0, ctx);
            }
            Action::ReadOutput(launch, target)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory)
                    && picker
                        .selected_window_command()
                        .is_some_and(|(selected, _)| selected == target) =>
            {
                let Some(entry) = self.history_result(target) else {
                    self.search_window_history(None, ctx);
                    return;
                };
                if !Self::open_command_reader(target.pane, &entry, ctx) {
                    self.window_error = Some("Could not open the command output reader.".into());
                }
            }
            Action::SaveOutput(launch, target)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory)
                    && self.export.pending.is_none()
                    && picker
                        .selected_window_command()
                        .is_some_and(|(selected, _)| selected == target) =>
            {
                let Some(command) = self.history_result(target) else {
                    self.search_window_history(None, ctx);
                    return;
                };
                if CopyPart::Output.nonempty_text(&command).is_some() {
                    self.export_command_output(target.pane, &command, ctx);
                }
            }
            Action::Directory(launch, target, requested) => {
                self.open_history_directory(&launch, target, requested, ctx);
            }
            Action::Compose(launch, target)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory)
                    && picker
                        .selected_window_command()
                        .is_some_and(|(selection, _)| selection == target) =>
            {
                match self.history_draft_target(self.picker.as_ref().unwrap(), target) {
                    Ok((origin, line)) => {
                        self.close_picker(ctx);
                        self.open_seeded_draft(origin, line, ctx);
                    }
                    Err(reason) => self.window_error = Some(reason.into()),
                }
            }
            Action::Insert(launch, target)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory)
                    && picker
                        .selected_window_command()
                        .is_some_and(|(selection, _)| selection == target) =>
            {
                if !self.history_result_available(target) {
                    self.search_window_history(None, ctx);
                    return;
                }
                match self.history_recall_target(self.picker.as_ref().unwrap(), target) {
                    Ok((origin, frames)) => {
                        self.close_picker(ctx);
                        self.recall_history_text(origin, frames, target.link, None, ctx);
                    }
                    Err(reason) => self.window_error = Some(reason.into()),
                }
            }
            Action::Save(launch)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory) =>
            {
                self.save_window_history(ctx);
            }
            Action::ClearReference(launch, reference)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory)
                    && self.history_reference == Some(reference) =>
            {
                self.history_reference = None;
            }
            Action::Compare(launch, target, expected)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory)
                    && self.history_reference == expected =>
            {
                let Some((selection @ Selection { pane, link, .. }, hit)) =
                    picker.selected_window_command()
                else {
                    return;
                };
                let selected = OutputCapture { pane, link };
                if selection != target || expected == Some(selected) {
                    return;
                }
                if !self.history_result_available(selection) {
                    self.search_window_history(None, ctx);
                    return;
                }
                if self.capture_output(selected).is_none() {
                    return;
                }
                let Some(reference) = expected else {
                    self.history_reference = Some(selected);
                    return;
                };
                if self.capture_output(reference).is_none() {
                    return;
                }
                let search = self.window_history_return(selection, hit.as_deref());
                self.close_picker(ctx);
                if self.open_command_history_preview(pane, Some(link), hit, search, ctx) {
                    self.handle_history(
                        command_history::Action::InPane(
                            pane,
                            command_history::HistoryAction::Compare(
                                command_history::CompareRequest::Show {
                                    reference,
                                    selected,
                                },
                            ),
                        ),
                        ctx,
                    );
                } else {
                    self.window_error =
                        Some("That command is no longer retained in its source pane.".into());
                }
            }
            Action::Manual(launch, target)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory) =>
            {
                let Some((selection @ Selection { pane, link, .. }, hit)) =
                    picker.selected_window_command()
                else {
                    return;
                };
                if selection != target {
                    return;
                }
                if !self.history_result_available(selection) {
                    self.search_window_history(None, ctx);
                    return;
                }
                let Some(lookup) = self.history_manual(selection) else {
                    return;
                };
                let search = self.window_history_return(selection, hit.as_deref());
                self.close_picker(ctx);
                if self.open_command_history_preview(pane, Some(link), hit, search, ctx) {
                    self.open_recorded_reference(lookup, ctx);
                } else {
                    self.window_error =
                        Some("That command is no longer retained in its source pane.".into());
                }
            }
            _ => {}
        }
    }

    pub(in crate::app) fn cycle_window_history(
        &mut self,
        choice: crate::input::HistoryPickerOption,
        ctx: &ComponentContext<Self>,
    ) {
        use crate::input::HistoryPickerOption;
        let Some(picker) = self.picker.as_ref() else {
            return;
        };
        let options = picker.window_history.options;
        let edit = match choice {
            HistoryPickerOption::Folder => {
                self.toggle_history_folder(ctx);
                return;
            }
            HistoryPickerOption::AllWindows if picker.window_history_scope_visible(self) => {
                Edit::AllWindows(!options.all_windows)
            }
            HistoryPickerOption::AllWindows => return,
            HistoryPickerOption::Status => {
                let index = STATUS_OPTIONS
                    .iter()
                    .position(|(value, _)| *value == options.status)
                    .unwrap_or(0);
                Edit::Status(STATUS_OPTIONS[(index + 1) % STATUS_OPTIONS.len()].0)
            }
            HistoryPickerOption::Order => Edit::Order(match options.order {
                HistoryOrder::Newest => HistoryOrder::Slowest,
                HistoryOrder::Slowest => HistoryOrder::Newest,
            }),
            HistoryPickerOption::Output => Edit::IncludeOutput(!options.include_output),
            HistoryPickerOption::Fuzzy => Edit::Fuzzy(!options.fuzzy),
        };
        self.window_history_action(Action::Edit(picker.launch.clone(), edit), ctx);
    }

    pub(in crate::app) fn refresh_sibling_history(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = &self.picker
            && picker.mode == Mode::Commands(command_palette::Search::CommandHistory)
            && picker.window_history.options.all_windows
        {
            // A sibling refresh may supersede the worker before the row
            // selected on Back has returned to the list.
            self.search_window_history(
                picker
                    .selected_window_command()
                    .or_else(|| picker.window_history.restoring.clone()),
                ctx,
            );
        }
    }

    pub(super) fn search_window_history(
        &mut self,
        selection: Option<(Selection, Option<Box<OutputHit>>)>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref() else {
            return;
        };
        if picker.editing_history() {
            return;
        }
        let use_worker = picker.uses_history_worker();
        let options = picker.window_history.options;
        let (_, terms) = Here::command_query(&picker.query, options.fuzzy);
        let query = terms.to_owned();
        let filter = self.history_filter(&picker.query, options);
        let candidates = filter
            .as_ref()
            .map(|filter| self.window_command_captures(filter, options.all_windows));
        let picker = self.picker.as_mut().unwrap();
        picker.window_history.cancel();
        picker.selected = 0;
        let (Some(filter), Some(candidates)) = (filter, candidates) else {
            picker.commands = CommandResults::default();
            return;
        };
        if !use_worker {
            let rows =
                command_history::window_history_rows(candidates, &query, options, &filter, || {
                    false
                });
            picker.set_window_history_rows(rows, selection.map(|(selection, _)| selection));
            return;
        }
        picker.commands = CommandResults::default();
        let request = Arc::new(());
        let rejected = Message::WindowHistory(Action::Ready(request.clone(), None));
        picker.window_history.request = Some(request.clone());
        picker.window_history.restoring = selection.clone();
        picker.window_history.status = Some(if options.fuzzy {
            "Searching command history…"
        } else {
            "Searching retained command output…"
        });
        picker.window_history.task = Some(ctx.spawn_background_with_rejection(
            move |cancel| {
                let rows = command_history::window_history_rows(
                    candidates,
                    &query,
                    options,
                    &filter,
                    || cancel.is_cancelled(),
                );
                Message::WindowHistory(Action::Ready(request, Some(Report { rows, selection })))
            },
            rejected,
        ));
    }
}
