//! A reversible detour from a profile launch to its already open panes.
use super::*;
use command_palette::{CommandId, ProfileDestination};

pub(super) struct Scope {
    pub(super) name: String,
    endpoint: Option<String>,
    destination: ProfileDestination,
    query: String,
    help: bool,
}

impl Choice {
    pub(super) fn profile_key(&self) -> Option<(&str, Option<&str>)> {
        Some((
            self.profile.as_deref()?,
            self.ssh.then_some(self.destination.as_str()),
        ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn profile_pane_counts(&self) -> BTreeMap<(String, Option<String>), usize> {
        let local = self.pane_search_entries();
        let siblings = self.sibling_pane_search_entries();
        let mut counts = BTreeMap::new();
        for pane in local
            .iter()
            .chain(siblings.iter().flat_map(|w| w.entries.iter()))
        {
            if let Some((name, endpoint)) = pane.choice.profile_key() {
                *counts
                    .entry((name.to_owned(), endpoint.map(str::to_owned)))
                    .or_default() += 1;
            }
        }
        counts
    }

    pub(super) fn filtered_pane_choices(&self, picker: &Picker, query: &str) -> Vec<Choice> {
        let mut choices = self.picker_choices(picker.mode, query);
        if let Some(scope) = &picker.profile_panes {
            // A profile name can contain search operators. Match its identity
            // separately, including the SSH destination used at launch.
            let key = (scope.name.as_str(), scope.endpoint.as_deref());
            choices.retain(|choice| choice.profile_key() == Some(key));
        }
        choices
    }

    pub(super) fn show_profile_panes(
        &mut self,
        destination: ProfileDestination,
        name: String,
        endpoint: Option<String>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        picker.profile_panes = Some(Scope {
            name,
            endpoint,
            destination,
            query: std::mem::take(&mut picker.query),
            help: std::mem::take(&mut picker.palette_search_help),
        });
        picker.commands = CommandResults::default();
        picker.selected = 0;
        picker.mode = Mode::Focus;
        self.keyboard.set_picker(Some(PickerStage::PaneSearch));
        self.refresh_window_pane_search(ctx);
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn return_to_profile_search(
        &mut self,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        let Some(scope) = self.picker.as_mut().and_then(|p| p.profile_panes.take()) else {
            return false;
        };
        self.refresh_profiles();
        let mode = Mode::Commands(Search::Profiles(scope.destination));
        let commands = self.picker_command_rows(mode, &scope.query);
        let id = CommandId::LaunchProfile(scope.destination, scope.name, scope.endpoint);
        let picker = self.picker.as_mut().unwrap();
        picker.mode = mode;
        picker.preview = None;
        picker._login_timer = None;
        picker.matches.clear();
        picker.query = scope.query;
        picker.palette_search_help = scope.help;
        picker.selected = commands
            .rows
            .iter()
            .position(|row| row.id == id)
            .unwrap_or_default();
        picker.commands = commands;
        self.keyboard.set_picker(Some(PickerStage::Profiles));
        self.focus_picker_input(0, ctx);
        true
    }
}
