use super::*;
use command_history::{HistoryOrder, ORDER_OPTIONS, STATUS_OPTIONS, WindowHistoryOptions};
use std::ops::Range;
use w11term::control::CommandStatus;
use w11term::events::CommandLink;
mod export;

type Selection = (u64, CommandLink);

#[derive(Clone)]
pub(in crate::app) struct WindowHistoryReturn {
    origin: Option<TabId>,
    pub(super) query: String,
    pub(super) options: WindowHistoryOptions,
    pub(super) selection: Selection,
}

pub enum Action {
    Edit(Arc<()>, Edit),
    Ready(Arc<()>, Option<Report>),
    Save(Arc<()>),
    Manual(Arc<()>, Selection),
}

pub enum Edit {
    Status(CommandStatus),
    Order(HistoryOrder),
    IncludeOutput(bool),
    Fuzzy(bool),
}

pub struct Report {
    rows: Vec<command_palette::Row>,
    selection: Option<Selection>,
}

#[derive(Default)]
pub(super) struct Search {
    pub(super) options: WindowHistoryOptions,
    request: Option<Arc<()>>,
    task: Option<ComponentTask>,
    status: Option<&'static str>,
}

impl Search {
    fn cancel(&mut self) {
        self.request = None;
        self.status = None;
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
    fn selected_window_command(&self) -> Option<(Selection, Option<Range<usize>>)> {
        let row = self
            .commands
            .rows
            .get(self.selected)
            .filter(|row| row.enabled)?;
        match &row.id {
            command_palette::CommandId::OpenWindowCommand(pane, link, hit) => {
                Some(((*pane, *link), hit.clone()))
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
            .and_then(|(pane, link)| {
                rows.iter().position(|row| {
                    matches!(
                        row.id,
                        command_palette::CommandId::OpenWindowCommand(candidate_pane, candidate, _)
                            if candidate_pane == pane && candidate == link
                    )
                })
            })
            .unwrap_or(0);
        self.commands = rows.into();
    }

    pub(super) fn uses_history_worker(&self) -> bool {
        self.mode == Mode::Commands(command_palette::Search::CommandHistory)
            && (self.window_history.options.fuzzy || self.window_history.options.searches_output())
            && !self.query.trim().is_empty()
    }

    pub(in crate::app) fn window_history_status(&self) -> Option<&'static str> {
        self.window_history.status
    }

    pub(in crate::app) fn window_history_controls(
        &self,
        narrow: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let launch = self.launch.clone();
        let options = self.window_history.options;
        let message = move |edit| Message::WindowHistory(Action::Edit(launch.clone(), edit));
        let order = message.clone();
        let status = message.clone();
        let fuzzy = message.clone();
        let syntax = CheckBox::new()
            .grid_column_span(if narrow { 2 } else { 1 })
            .min_width(0.0)
            .automation_name("Fuzzy command history search")
            .is_checked(options.fuzzy)
            .on_is_checked_changed(ctx.callback(move |checked| fuzzy(Edit::Fuzzy(checked))))
            .content("Fuzzy search")
            .tooltip_with(title_tools::below("Fuzzy search · F6"));
        let include = CheckBox::new()
            .grid_row(i32::from(narrow))
            .grid_column(i32::from(!narrow))
            .grid_column_span(if narrow { 2 } else { 1 })
            .min_width(0.0)
            .is_enabled(!options.fuzzy)
            .automation_name("Include retained command output")
            .is_checked(options.include_output)
            .on_is_checked_changed(
                ctx.callback(move |checked| message(Edit::IncludeOutput(checked))),
            )
            .content("Include command output")
            .tooltip_with(title_tools::below(if options.fuzzy {
                "Switch to literal search to include command output"
            } else {
                "Include command output · F9"
            }));
        let filter_row = 1 + i32::from(narrow);
        let status = ComboBox::new()
            .grid_row(filter_row)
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
            .grid_row(filter_row)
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
            .rows(vec![GridLength::Auto; 2 + usize::from(narrow)])
            .column_spacing(8.0)
            .row_spacing(4.0)
            .children((syntax, include, status, order))
    }

    pub(in crate::app) fn window_history_actions(
        &self,
        narrow: bool,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let launch = self.launch.clone();
        let target = self
            .selected_window_command()
            .map(|(target, _)| target)
            .filter(|&(pane, link)| app.captured_reference_query(pane, link).is_some());
        StackPanel::new()
            .orientation(if narrow {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            })
            .spacing(4.0)
            .horizontal_alignment(HorizontalAlignment::Right)
            .children((
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .is_enabled(target.is_some())
                    .on_click(ctx.callback(move |_| {
                        target.map_or(Message::ControlIdle, |target| {
                            Message::WindowHistory(Action::Manual(launch.clone(), target))
                        })
                    }))
                    .content("Look up command manual"),
                self.history_export_button(app, ctx),
            ))
    }
}

impl TerminalApp {
    pub(super) fn history_result_available(&self, pane: u64, link: CommandLink) -> bool {
        let Some(picker) = &self.picker else {
            return false;
        };
        let (scope, _) = Here::history(&picker.query, picker.window_history.options.fuzzy);
        let Some(filter) = scope.filter(self) else {
            return false;
        };
        if !filter.includes_login(pane) {
            return false;
        }
        let Some(Page::Terminal(live)) = self
            .tab_for_pane(pane)
            .and_then(|id| self.tabs.get(id))
            .map(|tab| &tab.page)
        else {
            return false;
        };
        let frame = live.session.frames.load();
        let Some(command) = frame.command_for_link(link) else {
            return false;
        };
        !scope.folder
            || directory_split::DirectorySource::from_source(&live.source).is_some_and(|source| {
                filter.includes_directory(&source, command.reported_directory.as_deref())
            })
    }

    pub(in crate::app) fn window_history_return(
        &self,
        selection: Selection,
    ) -> Option<WindowHistoryReturn> {
        let picker = self.picker.as_ref().filter(|picker| {
            picker.mode == Mode::Commands(command_palette::Search::CommandHistory)
        })?;
        Some(WindowHistoryReturn {
            origin: self.tabs.active_id(),
            query: picker.query.clone(),
            options: picker.window_history.options,
            selection,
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

    pub(in crate::app) fn window_history_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        match action {
            Action::Edit(launch, edit)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory) =>
            {
                let previous = picker.window_history.options;
                let options = &mut picker.window_history.options;
                match edit {
                    Edit::Status(status) => options.status = status,
                    Edit::Order(order) => options.order = order,
                    Edit::IncludeOutput(include) if !options.fuzzy => {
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
                picker.window_history.status = rows
                    .is_none()
                    .then_some("Could not search command history. Edit the query to try again.");
                if let Some(report) = rows {
                    picker.set_window_history_rows(report.rows, report.selection);
                }
            }
            Action::Save(launch)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory) =>
            {
                self.save_window_history(ctx);
            }
            Action::Manual(launch, target)
                if Arc::ptr_eq(&launch, &picker.launch)
                    && picker.mode == Mode::Commands(command_palette::Search::CommandHistory) =>
            {
                let Some((selection @ (pane, link), hit)) = picker.selected_window_command() else {
                    return;
                };
                if selection != target {
                    return;
                }
                if !self.history_result_available(pane, link) {
                    self.search_window_history(None, ctx);
                    return;
                }
                let Some(lookup) = self.captured_reference_query(pane, link) else {
                    return;
                };
                let search = self.window_history_return(selection);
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

    pub(super) fn search_window_history(
        &mut self,
        selection: Option<Selection>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref() else {
            return;
        };
        let use_worker = picker.uses_history_worker();
        let options = picker.window_history.options;
        let (scope, terms) = Here::history(&picker.query, options.fuzzy);
        let query = terms.to_owned();
        let filter = scope.filter(self);
        let candidates = filter
            .as_ref()
            .map(|filter| self.window_command_captures(filter));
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
            picker.set_window_history_rows(rows, selection);
            return;
        }
        picker.commands = CommandResults::default();
        let request = Arc::new(());
        let rejected = Message::WindowHistory(Action::Ready(request.clone(), None));
        picker.window_history.request = Some(request.clone());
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
