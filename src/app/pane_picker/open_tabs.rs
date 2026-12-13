//! Go from a window result to its tabs without activating that window.
use super::*;
use command_palette::CommandId;

pub(super) struct Scope {
    window: u64,
    query: String,
    help: bool,
}

impl Picker {
    pub(in crate::app) fn tab_window(&self) -> Option<u64> {
        self.open_tabs.as_ref().map(|scope| scope.window)
    }
}

impl TerminalApp {
    pub(super) fn show_window_tabs(
        &mut self,
        window: u64,
        preview: Option<TabId>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((_, active)) = self.window_tabs(window) else {
            self.refresh_open_commands();
            self.focus_picker_input(0, ctx);
            return;
        };
        let Some(picker) = &mut self.picker else {
            return;
        };
        picker.open_tabs = Some(Scope {
            window,
            query: std::mem::take(&mut picker.query),
            help: std::mem::take(&mut picker.palette_search_help),
        });
        picker.mode = Mode::Commands(Search::Tabs);
        self.load_navigation_rows(
            preview
                .or(active)
                .map(|group| CommandId::FocusTab(window, group)),
            ctx,
        );
    }

    pub(in crate::app) fn return_from_tab_search(&mut self, ctx: &ComponentContext<Self>) -> bool {
        let Some(picker) = &mut self.picker else {
            return false;
        };
        let Some(scope) = picker.open_tabs.take() else {
            return false;
        };
        picker.mode = Mode::Commands(Search::Windows);
        picker.query = scope.query;
        picker.palette_search_help = scope.help;
        picker._scope_timer = None;
        self.load_navigation_rows(Some(CommandId::FocusWindow(scope.window)), ctx);
        true
    }

    pub(super) fn load_navigation_rows(
        &mut self,
        selected: Option<CommandId>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &self.picker else { return };
        let commands = self.picker_command_rows(picker.mode, &picker.query);
        let picker = self.picker.as_mut().unwrap();
        picker.selected = selected
            .and_then(|id| commands.rows.iter().position(|row| row.id == id))
            .unwrap_or_default();
        picker.commands = commands;
        self.focus_picker_input(0, ctx);
    }
}
