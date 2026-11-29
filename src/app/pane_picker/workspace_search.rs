use super::*;
use crate::app::{command_palette::Row, workspace_view::search};

const MODE: Mode = Mode::Commands(command_palette::Search::Workspaces);

#[derive(Default)]
pub(super) struct State {
    index: Option<search::Index>,
    error: Option<String>,
    switching: bool,
}

impl State {
    pub(super) fn rows(&self, catalog: &Profiles, query: &str) -> Vec<Row> {
        let Some(index) = &self.index else {
            return Vec::new();
        };
        search::matching_names(index, catalog, query)
            .into_iter()
            .map(|name| {
                let metadata = &index[name];
                let summary = metadata.summary();
                Row {
                    id: command_palette::CommandId::SwitchWorkspace(name.to_owned()),
                    label: name.to_owned(),
                    chord: if metadata.is_pinned(catalog) {
                        format!("Pinned · {summary}")
                    } else {
                        summary
                    },
                    enabled: !self.switching,
                }
            })
            .collect()
    }
}

pub struct Action {
    launch: Arc<()>,
    result: Update,
}

enum Update {
    Loaded(Result<search::Index, String>),
    Switched(Result<(), String>),
}

impl Picker {
    pub(in crate::app) fn workspace_status(&self) -> Option<&str> {
        if self.mode != MODE {
            return None;
        }
        if self.workspaces.switching {
            Some("Switching workspace…")
        } else {
            self.workspaces.error.as_deref().or_else(|| {
                self.workspaces
                    .index
                    .is_none()
                    .then_some("Loading saved workspaces…")
            })
        }
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_workspace_search(&mut self, ctx: &ComponentContext<Self>) {
        if self.picker.is_some() {
            return;
        }
        self.refresh_profiles();
        self.start_picker(MODE, ctx);
        let launch = self.picker.as_ref().unwrap().launch.clone();
        let rejected = Message::WorkspaceSearch(Action {
            launch: launch.clone(),
            result: Update::Loaded(Err("Workspace search worker unavailable".into())),
        });
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = search::load().map_err(|error| format!("{error:#}"));
                Message::WorkspaceSearch(Action {
                    launch,
                    result: Update::Loaded(result),
                })
            },
            rejected,
        );
    }

    pub(in crate::app) fn switch_workspace_from_picker(
        &mut self,
        name: String,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self
            .picker
            .as_mut()
            .filter(|picker| picker.mode == MODE && !picker.workspaces.switching)
        else {
            return;
        };
        let launch = picker.launch.clone();
        picker.workspaces.switching = true;
        picker.workspaces.error = None;
        self.refresh_open_commands();

        let profiles = self.store.path().to_owned();
        let caller = self.registry.window_id();
        let rejected = Message::WorkspaceSearch(Action {
            launch: launch.clone(),
            result: Update::Switched(Err("Workspace switch worker unavailable".into())),
        });
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = crate::workspace_window::switch(&name, &profiles, caller)
                    .map_err(|error| format!("{error:#}"));
                Message::WorkspaceSearch(Action {
                    launch,
                    result: Update::Switched(result),
                })
            },
            rejected,
        );
    }

    pub(in crate::app) fn workspace_search_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self
            .picker
            .as_mut()
            .filter(|picker| picker.mode == MODE && Arc::ptr_eq(&picker.launch, &action.launch))
        else {
            return;
        };
        match action.result {
            Update::Loaded(Ok(index)) => picker.workspaces.index = Some(index),
            Update::Loaded(Err(error)) => picker.workspaces.error = Some(error),
            Update::Switched(Ok(())) => return self.close_picker(ctx),
            Update::Switched(Err(error)) => {
                picker.workspaces.switching = false;
                picker.workspaces.error = Some(error);
            }
        }
        self.refresh_open_commands();
    }
}
