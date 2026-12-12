//! Browse open panes without losing the originating tab or profile search.
use super::*;
use command_palette::{CommandId, ProfileDestination};

enum Parent {
    Profile(ProfileDestination, String, Option<String>),
    Tab {
        window: u64,
        group: TabId,
        title: String,
    },
}

pub(super) struct Scope {
    parent: Parent,
    query: String,
    help: bool,
}

impl Scope {
    pub(super) fn placeholder(&self) -> String {
        match &self.parent {
            Parent::Profile(_, name, _) => format!("Search open panes for {name}"),
            Parent::Tab { title, .. } => format!("Search panes in {title}"),
        }
    }

    pub(super) fn back_label(&self) -> &'static str {
        match self.parent {
            Parent::Profile(..) => "Back to profile search",
            Parent::Tab { .. } => "Back to tab search",
        }
    }

    pub(super) fn empty_label(&self) -> &'static str {
        match self.parent {
            Parent::Profile(..) => {
                "No matching open panes for this profile. Press Escape to return."
            }
            Parent::Tab { .. } => "No matching panes in this tab. Press Escape to return.",
        }
    }

    fn includes(&self, choice: &Choice, local: u64) -> bool {
        match &self.parent {
            // A profile name can contain search operators. Match its identity
            // separately, including the SSH destination used at launch.
            Parent::Profile(_, name, endpoint) => {
                choice.profile_key() == Some((name.as_str(), endpoint.as_deref()))
            }
            Parent::Tab { window, group, .. } => {
                choice.window.unwrap_or(local) == *window && choice.group == *group
            }
        }
    }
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
    fn count_panes<K: Ord>(&self, key: impl Fn(u64, &Choice) -> Option<K>) -> BTreeMap<K, usize> {
        let local = self.pane_search_entries();
        let siblings = self.sibling_pane_search_entries();
        let mut counts = BTreeMap::new();
        for (window, entries) in std::iter::once((self.registry.window_id(), local.as_slice()))
            .chain(siblings.iter().map(|w| (w.window, w.entries.as_ref())))
        {
            for pane in entries {
                if let Some(key) = key(window, &pane.choice) {
                    *counts.entry(key).or_default() += 1;
                }
            }
        }
        counts
    }

    pub(in crate::app) fn profile_pane_counts(&self) -> BTreeMap<(String, Option<String>), usize> {
        self.count_panes(|_, choice| {
            let (name, endpoint) = choice.profile_key()?;
            Some((name.to_owned(), endpoint.map(str::to_owned)))
        })
    }

    pub(in crate::app) fn tab_pane_counts(&self, query: &str) -> BTreeMap<(u64, TabId), usize> {
        let login = if current_login_terms(query).is_some() {
            let Some(login) = self.picker_login() else {
                return BTreeMap::new();
            };
            Some(login)
        } else {
            None
        };
        self.count_panes(|window, choice| {
            login
                .as_ref()
                .is_none_or(|l| l.pane_ids.contains(&choice.pane))
                .then_some((window, choice.group))
        })
    }

    pub(super) fn filtered_pane_choices(&self, picker: &Picker, query: &str) -> Vec<Choice> {
        let mut choices = self.picker_choices(picker.mode, query);
        if let Some(scope) = &picker.open_panes {
            let local = self.registry.window_id();
            choices.retain(|choice| scope.includes(choice, local));
        }
        choices
    }

    pub(super) fn show_open_panes(
        &mut self,
        id: CommandId,
        label: &str,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &self.picker else { return };
        let parent = match id {
            CommandId::LaunchProfile(destination, name, endpoint) => {
                Parent::Profile(destination, name, endpoint)
            }
            CommandId::FocusTab(window, group) => {
                // Utility tabs and drafts have no terminal to preview.
                if !self
                    .tab_pane_counts(&picker.query)
                    .contains_key(&(window, group))
                {
                    self.focus_picker_input(0, ctx);
                    return;
                }
                Parent::Tab {
                    window,
                    group,
                    title: label.to_owned(),
                }
            }
            _ => return,
        };
        let login = PaneQuery::on_current_login(picker.mode, &picker.query).is_some();
        let picker = self.picker.as_mut().unwrap();
        picker.open_panes = Some(Scope {
            parent,
            query: std::mem::take(&mut picker.query),
            help: std::mem::take(&mut picker.palette_search_help),
        });
        if login {
            picker.query.push_str("ssh:here ");
        }
        picker.commands = CommandResults::default();
        picker.selected = 0;
        picker.mode = Mode::Focus;
        self.keyboard.set_picker(Some(PickerStage::PaneSearch));
        self.refresh_window_pane_search(ctx);
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn return_from_pane_search(&mut self, ctx: &ComponentContext<Self>) -> bool {
        let Some(scope) = self.picker.as_mut().and_then(|p| p.open_panes.take()) else {
            return false;
        };
        let (search, id, stage) = match scope.parent {
            Parent::Profile(destination, name, endpoint) => {
                self.refresh_profiles();
                (
                    Search::Profiles(destination),
                    CommandId::LaunchProfile(destination, name, endpoint),
                    PickerStage::Profiles,
                )
            }
            Parent::Tab { window, group, .. } => (
                Search::Tabs,
                CommandId::FocusTab(window, group),
                PickerStage::WindowsOrTabs,
            ),
        };
        let mode = Mode::Commands(search);
        let timer = self.watch_picker_login(mode, &scope.query, ctx);
        let commands = self.picker_command_rows(mode, &scope.query);
        let picker = self.picker.as_mut().unwrap();
        picker.mode = mode;
        picker.preview = None;
        picker._login_timer = timer;
        picker.matches.clear();
        picker.query = scope.query;
        picker.palette_search_help = scope.help;
        picker.selected = commands
            .rows
            .iter()
            .position(|row| row.id == id)
            .unwrap_or_default();
        picker.commands = commands;
        self.keyboard.set_picker(Some(stage));
        self.focus_picker_input(0, ctx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_scope_matches_window_and_group_even_after_reordering_or_renaming() {
        let scope = Scope {
            parent: Parent::Tab {
                window: 8,
                group: 3,
                title: "Tools !logs".into(),
            },
            query: "Window 8 tools".into(),
            help: true,
        };
        let mut choice = super::super::tests::row(3, "Tools !logs", "shell", "ops@host:22");
        assert!(!scope.includes(&choice, 1));
        assert!(scope.includes(&choice, 8));
        choice.window = Some(8);
        choice.tab_number = 5;
        choice.pane = 9;
        choice.title = "new title".into();
        assert!(scope.includes(&choice, 1));
        choice.group = 4;
        assert!(!scope.includes(&choice, 1));
        assert_eq!(scope.back_label(), "Back to tab search");
    }

    #[test]
    fn tab_search_allows_browsing_but_never_dispatches_a_profile_edit() {
        let tabs = Mode::Commands(Search::Tabs);
        assert!(tabs.supports_action(CommandAction::Browse));
        assert!(tabs.supports_action(CommandAction::Run));
        assert!(!tabs.supports_action(CommandAction::EditProfile));
        assert!(!Mode::Focus.supports_action(CommandAction::Browse));
        assert!(Mode::Commands(Search::Windows).supports_action(CommandAction::Browse));
        assert!(!Mode::Commands(Search::Workspaces).supports_action(CommandAction::Browse));
    }
}
