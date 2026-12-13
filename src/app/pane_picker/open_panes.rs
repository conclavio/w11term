//! Browse open panes without losing the originating tab or profile search.
use super::*;
use command_palette::{CommandId, ProfileDestination};

enum Parent {
    QuickConnect {
        address: String,
    },
    Recent {
        original: String,
        address: String,
    },
    Draft {
        window: u64,
        group: TabId,
        address: String,
    },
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
    pub(super) fn quick_connect(address: String) -> Self {
        Self {
            parent: Parent::QuickConnect { address },
            query: String::new(),
            help: false,
        }
    }

    pub(super) fn placeholder(&self) -> String {
        match &self.parent {
            Parent::QuickConnect { address }
            | Parent::Draft { address, .. }
            | Parent::Recent { address, .. } => format!(
                "Search open panes for {}",
                w11term::diagnostic_text::approval_text_preview(address, 320)
            ),
            Parent::Profile(_, name, _) => format!("Search open panes for {name}"),
            Parent::Tab { title, .. } => format!("Search panes in {title}"),
        }
    }

    pub(super) fn back_label(&self) -> &'static str {
        match self.parent {
            Parent::QuickConnect { .. } => "Back to Quick Connect",
            Parent::Recent { .. } => "Back to recent SSH addresses",
            Parent::Profile(..) => "Back to profile search",
            Parent::Tab { .. } | Parent::Draft { .. } => "Back to tab search",
        }
    }

    pub(super) fn empty_label(&self) -> &'static str {
        match self.parent {
            Parent::QuickConnect { .. } | Parent::Draft { .. } | Parent::Recent { .. } => {
                "No matching open panes for this address. Press Escape to return."
            }
            Parent::Profile(..) => {
                "No matching open panes for this profile. Press Escape to return."
            }
            Parent::Tab { .. } => "No matching panes in this tab. Press Escape to return.",
        }
    }

    fn includes(&self, choice: &Choice, local: u64) -> bool {
        match &self.parent {
            Parent::QuickConnect { address }
            | Parent::Draft { address, .. }
            | Parent::Recent { address, .. } => choice.matches_address(address),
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
    fn matches_address(&self, address: &str) -> bool {
        self.ssh && self.copyable_ssh && self.destination == address
    }

    pub(super) fn profile_key(&self) -> Option<(&str, Option<&str>)> {
        Some((
            self.profile.as_deref()?,
            self.ssh.then_some(self.destination.as_str()),
        ))
    }
}

impl SearchPane {
    pub(in crate::app) fn matches_address(&self, address: &str) -> bool {
        self.choice.matches_address(address)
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

    pub(super) fn filtered_pane_choices(
        &self,
        mode: Mode,
        query: &str,
        scope: Option<&Scope>,
    ) -> Vec<Choice> {
        let mut choices = self.picker_choices(mode, query);
        if let Some(scope) = scope {
            let local = self.registry.window_id();
            choices.retain(|choice| scope.includes(choice, local));
        }
        choices
    }

    pub(super) fn show_open_panes(
        &mut self,
        id: CommandId,
        label: &str,
        preview: Option<u64>,
        address: Option<&str>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &self.picker else { return };
        let parent = match id {
            CommandId::LaunchProfile(destination, name, endpoint) => {
                Parent::Profile(destination, name, endpoint)
            }
            CommandId::ReviewRecentAddress(original, endpoint) => {
                let Some(address) =
                    endpoint.filter(|address| self.open_ssh_pane_count(address) > 0)
                else {
                    self.focus_picker_input(0, ctx);
                    return;
                };
                Parent::Recent { original, address }
            }
            CommandId::FocusTab(window, group) if preview.is_some() => Parent::Tab {
                window,
                group,
                title: label.to_owned(),
            },
            CommandId::FocusTab(window, group) => {
                let Some(address) = address.filter(|address| self.open_ssh_pane_count(address) > 0)
                else {
                    self.focus_picker_input(0, ctx);
                    return;
                };
                Parent::Draft {
                    window,
                    group,
                    address: address.to_owned(),
                }
            }
            _ => return,
        };
        let (scope, _) = Here::parse(picker.mode, &picker.query);
        let picker = self.picker.as_mut().unwrap();
        picker.open_panes = Some(Scope {
            parent,
            query: std::mem::take(&mut picker.query),
            help: std::mem::take(&mut picker.palette_search_help),
        });
        if scope.login {
            picker.query.push_str("ssh:here ");
        }
        if scope.folder {
            picker.query.push_str("cwd:here ");
        }
        picker.commands = CommandResults::default();
        picker.selected = 0;
        picker.mode = Mode::Focus;
        self.keyboard.set_picker(Some(PickerStage::PaneSearch));
        self.load_window_panes(preview, ctx);
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn return_from_pane_search(&mut self, ctx: &ComponentContext<Self>) -> bool {
        let Some(scope) = self.picker.as_mut().and_then(|p| p.open_panes.take()) else {
            return false;
        };
        let (search, id, stage) = match scope.parent {
            // This search opened directly over the form, with no parent picker.
            Parent::QuickConnect { .. } => return false,
            Parent::Recent { original, address } => {
                self.reload_recent_addresses();
                (
                    Search::RecentAddresses,
                    CommandId::ReviewRecentAddress(original, Some(address)),
                    PickerStage::Profiles,
                )
            }
            Parent::Profile(destination, name, endpoint) => {
                self.refresh_profiles();
                (
                    Search::Profiles(destination),
                    CommandId::LaunchProfile(destination, name, endpoint),
                    PickerStage::Profiles,
                )
            }
            Parent::Tab { window, group, .. } | Parent::Draft { window, group, .. } => (
                Search::Tabs,
                CommandId::FocusTab(window, group),
                PickerStage::WindowsOrTabs,
            ),
        };
        let mode = Mode::Commands(search);
        let timer = self.watch_picker_scope(mode, &scope.query, ctx);
        let commands = self.picker_command_rows(mode, &scope.query);
        let picker = self.picker.as_mut().unwrap();
        picker.mode = mode;
        picker.preview = None;
        picker._scope_timer = timer;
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
    fn quick_connect_matches_an_exact_ssh_address_across_profiles_and_windows() {
        let endpoint = "ops+pilot@[2001:db8::1]:2222";
        let scope = Scope::quick_connect(endpoint.into());
        let mut pane = super::super::tests::row(4, endpoint, "Named shell", endpoint);
        pane.copyable_ssh = true;
        assert!(scope.includes(&pane, 1));
        pane.profile = None;
        pane.window = Some(2);
        assert!(scope.includes(&pane, 1));
        for different in [
            "ops+pilot@[2001:db8::1]:22",
            "ops@[2001:db8::1]:2222",
            "ops+pilot@[2001:db8::2]:2222",
        ] {
            pane.destination = different.into();
            assert!(!scope.includes(&pane, 1));
        }
        pane.destination = endpoint.into();
        pane.ssh = false;
        assert!(!scope.includes(&pane, 1));
        pane.ssh = true;
        pane.copyable_ssh = false;
        assert!(!scope.includes(&pane, 1));
    }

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
        let windows = Mode::Commands(Search::Windows);
        assert!(tabs.supports_action(CommandAction::FocusPaneMatch(43)));
        assert!(!windows.supports_action(CommandAction::FocusPaneMatch(43)));
        assert!(windows.supports_action(CommandAction::FocusTabMatch(43)));
        assert!(!tabs.supports_action(CommandAction::FocusTabMatch(43)));
        assert!(
            !Mode::Commands(Search::Profiles(ProfileDestination::Tab))
                .supports_action(CommandAction::FocusPaneMatch(43))
        );
        assert!(tabs.supports_action(CommandAction::Run));
        assert!(!tabs.supports_action(CommandAction::EditProfile));
        assert!(!Mode::Focus.supports_action(CommandAction::Browse));
        assert!(Mode::Commands(Search::Windows).supports_action(CommandAction::Browse));
        assert!(!Mode::Commands(Search::Workspaces).supports_action(CommandAction::Browse));
    }
}
