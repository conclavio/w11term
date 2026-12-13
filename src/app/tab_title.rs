use super::*;
use std::{borrow::Cow, collections::BTreeSet};
use w11term::{
    diagnostic_text::{approval_text_preview, ssh_endpoint},
    tabs::{Tab, TabTitle},
};

pub(super) const RENAME_TAB: &str = "Rename tab…";
pub(super) const RENAME_PANE: &str = "Rename focused pane…";
pub(super) const RENAME_WINDOW: &str = "Rename window…";

pub enum Action {
    ShowWindow,
    ShowGroup(TabId),
    ShowPane(u64, TabId),
    SaveProfile(live_profile::Target),
    Edit(u64, String),
    Finish(u64, ContentDialogResult),
}

pub(super) fn show_pane(target: Option<(u64, TabId)>) -> Message {
    target.map_or(Message::ControlIdle, |(pane, group)| {
        Message::TabTitle(Action::ShowPane(pane, group))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Window,
    Group(TabId),
    Pane {
        pane: u64,
        group: TabId,
    },
    ListedPane {
        pane: u64,
        group: TabId,
        leaf: TabId,
    },
    Profile(live_profile::Target),
}

impl Target {
    // A shortcut follows focus and must still match the original session.
    // A sidebar row identifies a specific leaf even while its tab is inactive.
    fn entry(self, tabs: &Tabs<AppTab>) -> Option<TabId> {
        match self {
            Self::Group(group) => switcher_leaf(&tabs.headers(), group),
            Self::ListedPane { leaf, .. } => tabs.get(leaf).map(|_| leaf),
            _ => tabs.active_id(),
        }
    }

    fn matches_terminal(self, actual_pane: u64, actual_group: TabId) -> bool {
        match self {
            Self::Window => true,
            Self::Group(group) => group == actual_group,
            Self::Pane { pane, group } | Self::ListedPane { pane, group, .. } => {
                pane == actual_pane && group == actual_group
            }
            Self::Profile(target) => {
                target.origin.pane == actual_pane && target.origin.group == actual_group
            }
        }
    }

    fn apply(self, tabs: &mut Tabs<AppTab>, title: Option<TabTitle>) {
        match self {
            Self::Group(group) => tabs.set_group_title(group, title),
            Self::Pane { .. } | Self::ListedPane { .. } => {
                if let Some(leaf) = self.entry(tabs)
                    && let Some(group) = tabs.group_id(leaf)
                    && let Some(AppTab {
                        page: Page::Terminal(live),
                        ..
                    }) = tabs.get_mut(leaf)
                    && self.matches_terminal(live.session.pane_id, group)
                    && live.session.prompts.current().is_none()
                    && live.session.frames.load().prompt.is_none()
                {
                    live.pane_name = title;
                }
            }
            Self::Window | Self::Profile(_) => unreachable!("target is outside the tab layout"),
        }
    }
}

pub(super) struct Editor {
    target: Target,
    serial: u64,
    text: String,
    has_title: bool,
    reopen: Option<Target>,
    error: Option<String>,
}

impl Editor {
    pub(super) fn key(&self) -> String {
        format!("rename-title-{}", self.serial)
    }

    fn title(&self) -> Result<Option<TabTitle>, &'static str> {
        let value = self.text.trim();
        if value.is_empty() {
            return Ok(None);
        }
        TabTitle::try_from(value.to_owned()).map(Some)
    }

    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let serial = self.serial;
        let (heading, label, placeholder) = match self.target {
            Target::Window => (
                "Rename window",
                "Window name",
                "Use the default window title",
            ),
            Target::Group(_) => ("Rename tab", "Tab name", "Use the default tab title"),
            Target::Pane { .. } => (
                "Rename focused pane",
                "Pane name",
                "Use the default pane name",
            ),
            Target::ListedPane { .. } => ("Rename pane", "Pane name", "Use the default pane name"),
            Target::Profile(target) => (
                target.kind.label().trim_end_matches('…'),
                "Profile name",
                "Profile name",
            ),
        };
        let profile = matches!(self.target, Target::Profile(_));
        let title_error = if profile { None } else { self.title().err() };
        let can_save = title_error.is_none() && (!profile || !self.text.trim().is_empty());
        let mut fields = vec![KeyedView::new(
            "title",
            TextBox::new()
                .automation_name(label)
                .placeholder_text(placeholder)
                .text(&self.text)
                .on_text_changed(ctx.callback(move |s| Message::TabTitle(Action::Edit(serial, s)))),
        )];
        if let Some(error) = self.error.as_deref().or(title_error) {
            fields.push(KeyedView::new(
                "error",
                TextBlock::new()
                    .text(error)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        let dialog = ContentDialog::new()
            .title(heading)
            .primary_button_text(if profile { "Save profile" } else { "Save" })
            .is_primary_button_enabled(can_save)
            .close_button_text("Cancel")
            .is_open(true)
            .on_closed(ctx.callback(move |r| Message::TabTitle(Action::Finish(serial, r))));
        let dialog = if profile {
            dialog
        } else {
            dialog
                .secondary_button_text("Use default")
                .is_secondary_button_enabled(self.has_title)
        };
        dialog.content(
            StackPanel::new()
                .spacing(8.0)
                .min_width(300.0)
                .keyed_children(fields),
        )
    }
}

fn new_profile_title(draft: &ProfileDraft) -> Option<String> {
    if !matches!(draft.origin, DraftOrigin::New) {
        return None;
    }
    let name = draft.name.trim();
    if !name.is_empty() {
        return Some(format!("New · {}", approval_text_preview(name, 128)));
    }
    // Host accepts entire SSH commands for review. Never put that input, key
    // paths or a pasted URI in a window title.
    let host = draft.host.trim().trim_matches(['[', ']']);
    w11term::options::validate_ssh_host(host).ok()?;
    let label = approval_text_preview(host, 255);
    Some(match draft.port.trim().parse::<u16>() {
        Ok(port) if port != 0 && port != 22 && host.contains(':') => {
            format!("New · [{label}]:{port}")
        }
        Ok(port) if port != 0 && port != 22 => format!("New · {label}:{port}"),
        _ => format!("New · {label}"),
    })
}

fn display_label<'a>(
    renamed: Option<&'a TabTitle>,
    pane_name: Option<&'a TabTitle>,
    fallback: &'a str,
    follow_application: bool,
    application_title: impl FnOnce() -> Option<String>,
) -> Cow<'a, str> {
    if let Some(title) = renamed.or(pane_name) {
        return Cow::Borrowed(title.as_str());
    }
    if follow_application && let Some(title) = application_title() {
        return Cow::Owned(title);
    }
    Cow::Borrowed(fallback)
}

/// A hidden tab still follows its last focused pane. A sibling cannot change
/// its group's title, and explicitly named headers ignore title changes.
pub(super) fn followed_headers<T>(
    tabs: &Tabs<T>,
    enabled: bool,
    named: impl Fn(&T) -> bool,
) -> BTreeSet<TabId> {
    if !enabled {
        return BTreeSet::new();
    }
    tabs.headers()
        .into_iter()
        .filter(|entry| tabs.title_for(entry.id).is_none() && !named(&entry.value))
        .map(|entry| entry.id)
        .collect()
}

pub(super) fn switcher_leaf<T>(headers: &[&w11term::tabs::Tab<T>], group: TabId) -> Option<TabId> {
    Some(headers.iter().find(|tab| tab.group_id() == group)?.id)
}

/// Show the destination the pane was launched with, even after the profile
/// changes on disk. Never use the application's title to infer its identity.
pub(super) fn pane_destination(live: &LiveTab, title: &str, split: bool) -> Option<String> {
    let endpoint = match &live.source {
        Source::Ssh(ssh) => ssh_endpoint(&ssh.user, &ssh.host, ssh.port),
        Source::Local(_) => source_label(&live.source),
        Source::Demo if split => LAB.into(),
        _ if split => "Replay".into(),
        _ => return None,
    };
    let profile = live
        .profile_name
        .as_deref()
        .filter(|name| *name != endpoint && (split || *name != title));
    if !split && endpoint == title && profile.is_none() {
        return None;
    }
    let destination = approval_text_preview(&endpoint, 320);
    Some(match profile {
        Some(name) => format!("{} · {destination}", approval_text_preview(name, 64)),
        None => destination,
    })
}

fn folder_preview(pane: &LiveTab) -> Option<String> {
    let frame = pane.session.frames.load();
    let report = frame.reported_directory.as_deref()?;
    let directory = directory_split::Directory::reported(&pane.source, report)?;
    Some(w11term::diagnostic_text::path_preview(
        &directory.display(),
        240,
    ))
}

fn append_folder(tooltip: &mut String, pane: &LiveTab) {
    if let Some(folder) = folder_preview(pane) {
        tooltip.push_str("\nFolder · ");
        tooltip.push_str(&folder);
    }
}

/// Publish only the validated destination and a fixed label. Free-form commands,
/// key paths, SSH prompts and errors stay in the editor.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct DraftDestination {
    pub(super) address: String,
    pub(super) label: &'static str,
    pub(super) exact: bool,
}

impl std::fmt::Display for DraftDestination {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} · {}", self.label, self.address)
    }
}

pub(super) fn draft_destination(tab: &AppTab) -> Option<DraftDestination> {
    let ((host, user, port), label) = match &tab.page {
        Page::NewProfile(draft) => (
            parse_ssh_address(&draft.host, &draft.user, &draft.port).ok()?,
            draft.test.tab_status(),
        ),
        Page::QuickConnect(draft) => (draft.address()?, draft.test.tab_status()),
        _ => return None,
    };
    if user.contains(':') {
        return None;
    }
    let endpoint = ssh_endpoint(&user, &host, port);
    let address = approval_text_preview(&endpoint, 320);
    // Never match a displayed abbreviation or escaped string to a different
    // login. The pane picker also checks that its SSH source round-trips.
    let exact = address == endpoint
        && SshOptions::from_destination(&endpoint)
            .is_ok_and(|ssh| ssh.host == host && ssh.user == user && ssh.port == port);
    Some(DraftDestination {
        address,
        label,
        exact,
    })
}

pub(super) fn switcher_detail(tab: &AppTab, title: &str) -> Option<String> {
    let Page::Terminal(pane) = &tab.page else {
        return draft_destination(tab).map(|draft| draft.to_string());
    };
    let folder = folder_preview(pane).filter(|path| path != title);
    match (pane_destination(pane, title, false), folder) {
        (Some(target), Some(path)) => Some(format!("{target} · {path}")),
        (target, path) => target.or(path),
    }
}

pub(super) fn append_connections(
    tooltip: &mut String,
    tabs: &Tabs<AppTab>,
    header: &Tab<AppTab>,
    title: &str,
) {
    use std::fmt::Write as _;
    use w11term::pane_layout::Layout;
    const LIMIT: usize = 4;
    let Page::Terminal(focused) = &header.value.page else {
        if let Some(detail) = switcher_detail(&header.value, title) {
            let _ = write!(tooltip, "\n{detail}");
        }
        return;
    };
    let Some(layout @ Layout::Split { .. }) = tabs.group_layout(header.group_id()) else {
        if let Some(detail) = pane_destination(focused, title, false) {
            let _ = write!(tooltip, "\n{detail}");
        }
        append_folder(tooltip, focused);
        return;
    };
    // The header holds this tab's last focused leaf, even in a background
    // or zoomed tab. Keep it visible ahead of the remaining layout order.
    let leaves = layout.leaves();
    for id in std::iter::once(header.id)
        .chain(leaves.iter().copied().filter(|&id| id != header.id))
        .take(LIMIT)
    {
        if let Some(AppTab {
            page: Page::Terminal(pane),
            ..
        }) = tabs.get(id)
            && let Some(detail) = pane_destination(pane, title, true)
        {
            let prefix = if id == header.id {
                "Focused pane"
            } else {
                "Pane"
            };
            let _ = write!(tooltip, "\n{prefix} {} · {detail}", pane.session.pane_id);
            if id == header.id {
                append_folder(tooltip, pane);
            }
        }
    }
    if leaves.len() > LIMIT {
        let rest = leaves.len() - LIMIT;
        let noun = if rest == 1 { "pane" } else { "panes" };
        let _ = write!(tooltip, "\n+ {rest} more {noun}");
    }
}

impl TerminalApp {
    pub(super) fn control_rename_window(
        &mut self,
        name: Option<TabTitle>,
    ) -> anyhow::Result<serde_json::Value> {
        let changed = self.window_name != name;
        if changed {
            anyhow::ensure!(
                self.title_editor
                    .as_ref()
                    .is_none_or(|edit| edit.target != Target::Window),
                "Finish the open window name edit first"
            );
            self.rename_window(name);
        }
        Ok(serde_json::json!({
            "window_id": self.registry.window_id(), "name": self.window_name, "changed": changed,
        }))
    }

    pub(super) fn control_rename_tab(
        &mut self,
        tab_id: TabId,
        name: Option<TabTitle>,
    ) -> anyhow::Result<serde_json::Value> {
        let window_id = self.registry.window_id();
        let entry = self
            .tabs
            .group_focus(tab_id)
            .with_context(|| format!("unknown tab {tab_id} in window {window_id}"))?;
        anyhow::ensure!(
            self.tabs.get(entry).and_then(AppTab::pane_id).is_some(),
            "Only terminal tabs can be renamed"
        );
        let changed = self.tabs.title_for(entry) != name.as_ref();
        if changed {
            self.tabs.set_group_title(tab_id, name.clone());
            self.terminal_titles_changed();
        }
        Ok(serde_json::json!({
            "window_id": window_id, "tab_id": tab_id, "name": name, "changed": changed,
        }))
    }

    pub(super) fn control_rename_pane(
        &mut self,
        pane: u64,
        name: Option<TabTitle>,
    ) -> anyhow::Result<serde_json::Value> {
        let entry = self
            .tab_for_pane(pane)
            .with_context(|| format!("unknown pane {pane}"))?;
        let tab_id = self.tabs.group_id(entry).context("The pane has no tab")?;
        let Some(Page::Terminal(live)) = self.tabs.get_mut(entry).map(|entry| &mut entry.page)
        else {
            anyhow::bail!("unknown pane {pane}");
        };
        let changed = live.pane_name != name;
        if changed {
            live.pane_name = name.clone();
            self.terminal_titles_changed();
        }
        Ok(serde_json::json!({
            "window_id": self.registry.window_id(), "tab_id": tab_id,
            "pane": pane, "name": name, "changed": changed,
        }))
    }

    fn terminal_titles_changed(&mut self) {
        self.header.borrow_mut().take();
        self.publish_panes();
        self.refresh_open_commands();
    }

    pub(super) fn tab_label(&self, entry: TabId, follow_application: bool) -> Cow<'_, str> {
        let Some(tab) = self.tabs.get(entry) else {
            return Cow::Borrowed("Terminal");
        };
        if let Page::NewProfile(draft) = &tab.page
            && let Some(title) = new_profile_title(draft)
        {
            return Cow::Owned(title);
        }
        display_label(
            self.tabs.title_for(entry),
            tab.pane_name(),
            &tab.label,
            follow_application,
            || {
                let Page::Terminal(pane) = &tab.page else {
                    return None;
                };
                pane.session
                    .frames
                    .load()
                    .application_title()
                    .map(str::to_owned)
            },
        )
    }

    pub(super) fn rename_listed_pane(&mut self, group: TabId, leaf: TabId, pane: u64) {
        self.show_title_editor(Target::ListedPane { pane, group, leaf });
    }

    fn show_title_editor(&mut self, target: Target) {
        let blocked = |live: &LiveTab| {
            live.session.frames.load().prompt.is_some()
                || live.session.prompts.current().is_some()
                || live.files.entry_dialog_open()
        };
        if self.clipboard.is_open()
            || self.close_review.is_some()
            || self.offline_copies.is_some()
            || matches!(self.tabs.active().map(|tab| &tab.page), Some(Page::Terminal(active)) if blocked(active))
        {
            return;
        }
        if target == Target::Window {
            self.present_title_editor(target, self.window_name.clone());
            return;
        }
        let Some(id) = target.entry(&self.tabs) else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(live),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        let group = self.tabs.group_id(id).expect("pane has a tab");
        if !target.matches_terminal(live.session.pane_id, group)
            || matches!(target, Target::Profile(profile) if self.saveable_profile_origin(profile.kind) != Some(profile.origin))
            || blocked(live)
        {
            return;
        }
        let title = match target {
            Target::Pane { .. } | Target::ListedPane { .. } => live.pane_name.as_ref(),
            Target::Group(_) => self.tabs.title_for(id),
            Target::Window | Target::Profile(_) => None,
        };
        self.present_title_editor(target, title.cloned());
    }

    fn present_title_editor(&mut self, target: Target, title: Option<TabTitle>) {
        if let Some(editor) = &mut self.title_editor {
            // WinUI can accept another menu click after hiding the dialog but
            // before delivering Closed. Finish the original edit first.
            editor.reopen = Some(target);
            return;
        }
        self.name_edit_serial = self.name_edit_serial.wrapping_add(1);
        self.title_editor = Some(Editor {
            target,
            serial: self.name_edit_serial,
            text: title
                .as_ref()
                .map_or_else(String::new, |t| t.as_str().to_owned()),
            has_title: title.is_some(),
            reopen: None,
            error: None,
        });
        self.keyboard.set_modal(true);
    }

    pub(super) fn edit_tab_title(&mut self, action: Action, context: &ComponentContext<Self>) {
        match action {
            Action::ShowWindow => self.show_title_editor(Target::Window),
            Action::ShowGroup(group) => self.show_title_editor(Target::Group(group)),
            Action::ShowPane(pane, group) => self.show_title_editor(Target::Pane { pane, group }),
            Action::SaveProfile(profile) => self.show_title_editor(Target::Profile(profile)),
            Action::Edit(serial, text) => {
                if let Some(editor) = &mut self.title_editor
                    && editor.serial == serial
                    && editor.text != text
                {
                    editor.text = text;
                    editor.error = None;
                }
            }
            Action::Finish(serial, result) => {
                let Some(mut editor) = self.title_editor.take_if(|e| e.serial == serial) else {
                    return;
                };
                if let Target::Profile(profile) = editor.target {
                    if result == ContentDialogResult::Primary {
                        match self.save_live_profile(profile, editor.text.trim(), context) {
                            Ok(()) => return,
                            Err(error)
                                if self.saveable_profile_origin(profile.kind)
                                    == Some(profile.origin) =>
                            {
                                self.name_edit_serial = self.name_edit_serial.wrapping_add(1);
                                editor.serial = self.name_edit_serial;
                                editor.error = Some(format!("{error:#}"));
                                self.title_editor = Some(editor);
                                return;
                            }
                            Err(error) => self.window_error = Some(format!("{error:#}")),
                        }
                    }
                } else if let Some(title) = match result {
                    ContentDialogResult::Primary => editor.title().ok(),
                    ContentDialogResult::Secondary => Some(None),
                    _ => None,
                } {
                    if editor.target == Target::Window {
                        self.rename_window(title);
                    } else {
                        editor.target.apply(&mut self.tabs, title);
                        self.terminal_titles_changed();
                    }
                }
                self.keyboard.set_modal(false);
                if let Some(id) = self.tabs.active_id() {
                    self.connection_ui(id);
                }
                if let Some(target) = editor.reopen {
                    self.show_title_editor(target);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_titles_follow_the_name_or_valid_host_and_never_the_paste_preview() {
        let mut draft = ProfileDraft::default();
        assert_eq!(new_profile_title(&draft), None);
        for text in [
            "ssh -i C:\\private.key ops@host",
            "ssh://user@host",
            "ops@host:2222",
            "bad\nhost",
        ] {
            draft.host = text.into();
            assert_eq!(new_profile_title(&draft), None);
        }
        draft.host = "conclav.dev".into();
        assert_eq!(new_profile_title(&draft).unwrap(), "New · conclav.dev");
        draft.port = "2222".into();
        assert_eq!(new_profile_title(&draft).unwrap(), "New · conclav.dev:2222");
        draft.host = "[::1]".into();
        assert_eq!(new_profile_title(&draft).unwrap(), "New · [::1]:2222");
        draft.name = "  Build farm  ".into();
        assert_eq!(new_profile_title(&draft).unwrap(), "New · Build farm");
        draft.name = format!("First\n{}", "x".repeat(256));
        let label = new_profile_title(&draft).unwrap();
        assert!(!label.contains('\n'));
        assert!(label.ends_with('…'));
    }

    fn fixture_pane(profile: &str, source: Source) -> AppTab {
        // Attach fixture metadata to an inert demo session without launching
        // a shell or connecting to any of the displayed addresses.
        let mut tab =
            live_tab(profile.into(), Source::Demo, false).with_profile(Some(profile.into()));
        let Page::Terminal(pane) = &mut tab.page else {
            unreachable!()
        };
        pane.source = source;
        tab
    }

    fn ssh_fixture(host: &str) -> Source {
        Source::Ssh(
            serde_json::from_value(serde_json::json!({
                "host":host, "user":"play", "port":6792,
                "auth":"identity", "identity":"private-key-filename"
            }))
            .unwrap(),
        )
    }

    fn with_report(mut tab: AppTab, report: &str) -> AppTab {
        let Page::Terminal(pane) = &mut tab.page else {
            unreachable!()
        };
        let mut snapshot = (*pane.session.frames.load()).clone();
        snapshot.reported_directory = Some(report.into());
        pane.session.frames = w11term::terminal::FrameStore::new(snapshot);
        tab
    }

    #[test]
    fn tab_hover_only_shows_a_bounded_folder_from_its_own_host() {
        let hover = |report: &str| {
            let mut tabs = Tabs::default();
            tabs.insert(with_report(
                fixture_pane("Game", ssh_fixture("conclav.dev")),
                report,
            ));
            let mut label = String::from("Game");
            append_connections(&mut label, &tabs, tabs.headers()[0], "Game");
            label
        };
        let expected = "Game\nplay@conclav.dev:6792";
        assert_eq!(hover("file://conclav.io/srv/private"), expected);
        assert_eq!(hover("file:///wrong%0aFolder"), expected);
        assert_eq!(
            hover("file://conclav.dev/log%20files/%E2%80%AE"),
            format!("{expected}\nFolder · /log files/\\u{{202e}}"),
        );
        let long = hover(&format!("file:///{}", "雪".repeat(400)));
        assert!(long.ends_with('…'));
        assert_eq!(
            long.lines()
                .last()
                .unwrap()
                .strip_prefix("Folder · ")
                .unwrap()
                .chars()
                .count(),
            240
        );
    }

    #[test]
    fn draft_hover_and_switcher_share_only_the_validated_address() {
        let mut tabs = Tabs::default();
        let id = tabs.insert(AppTab {
            label: "New Profile".into(),
            page: Page::NewProfile(Box::new(ProfileDraft {
                name: "Build farm".into(),
                host: "[2001:db8::1]".into(),
                user: "ops".into(),
                port: "2222".into(),
                identity: "private-key-filename".into(),
                remote_starting_directory: "/private".into(),
                ..Default::default()
            })),
        });
        let title = "New · Build farm";
        let detail = "Draft · ops@[2001:db8::1]:2222";
        let mut text = title.to_owned();
        append_connections(&mut text, &tabs, tabs.headers()[0], title);
        assert_eq!(text, format!("{title}\n{detail}"));
        assert_eq!(
            switcher_detail(tabs.get(id).unwrap(), title).as_deref(),
            Some(detail)
        );
        assert!(draft_destination(tabs.get(id).unwrap()).unwrap().exact);
        for user in ["o".repeat(330), "ops\u{202e}name".into()] {
            tabs.get_mut(id).unwrap().page = Page::NewProfile(Box::new(ProfileDraft {
                host: "host.test".into(),
                user,
                ..Default::default()
            }));
            assert!(!draft_destination(tabs.get(id).unwrap()).unwrap().exact);
        }
        for (field, value) in [
            (Field::User, "ops:password"),
            (Field::Host, "ssh -i key ops@server"),
            (Field::Port, "65536"),
        ] {
            let mut draft = ProfileDraft {
                host: "host.test".into(),
                user: "ops".into(),
                ..Default::default()
            };
            draft.edit(field, value.into());
            tabs.get_mut(id).unwrap().page = Page::NewProfile(Box::new(draft));
            assert!(draft_destination(tabs.get(id).unwrap()).is_none());
        }
    }

    #[test]
    fn tab_hover_keeps_the_real_destination_under_a_custom_title_and_progress() {
        let mut tabs = Tabs::default();
        tabs.insert(fixture_pane("Game", ssh_fixture("2001:db8::1")));
        let mut text = "20% · Building\n2 unread alerts".to_owned();
        append_connections(&mut text, &tabs, tabs.headers()[0], "Building");
        assert_eq!(
            text,
            "20% · Building\n2 unread alerts\nGame · play@[2001:db8::1]:6792"
        );
        let mut text = String::from("Game");
        append_connections(&mut text, &tabs, tabs.headers()[0], "Game");
        assert_eq!(text, "Game\nplay@[2001:db8::1]:6792");
    }

    #[test]
    fn tab_hover_follows_focus_in_a_background_zoomed_tab_without_exposing_shell_arguments() {
        let mut tabs = Tabs::default();
        let left = tabs.insert(with_report(
            fixture_pane("Build", ssh_fixture("build.example")),
            "file:///srv/build",
        ));
        let shell = Source::Local(LocalOptions {
            executable: r"C:\Tools\pwsh.exe".into(),
            args: vec!["-NoLogo".into(), "sensitive-argument".into()],
            cwd: None,
            powershell_integration: false,
            scrollback_lines: Default::default(),
            color_scheme: Default::default(),
            font_size: None,
            tab_color: Default::default(),
        });
        let right = tabs
            .split(
                left,
                with_report(
                    fixture_pane("PowerShell", shell),
                    "file:///C:/Local%20files",
                ),
                Axis::Columns,
            )
            .unwrap();
        let ssh_id = tabs.get(left).unwrap().pane_id().unwrap();
        let local_id = tabs.get(right).unwrap().pane_id().unwrap();
        let summary = |tabs: &Tabs<AppTab>| {
            let mut text = String::from("Workspace");
            append_connections(&mut text, tabs, tabs.headers()[0], "Workspace");
            text
        };
        let ssh = format!("{ssh_id} · Build · play@build.example:6792");
        let local = format!("{local_id} · PowerShell · pwsh.exe");
        assert_eq!(
            switcher_detail(tabs.get(right).unwrap(), "Workspace").as_deref(),
            Some(r"PowerShell · pwsh.exe · C:\Local files")
        );
        assert_eq!(
            switcher_detail(tabs.get(left).unwrap(), "Build").as_deref(),
            Some("play@build.example:6792 · /srv/build")
        );
        assert_eq!(
            summary(&tabs),
            format!("Workspace\nFocused pane {local}\nFolder · C:\\Local files\nPane {ssh}")
        );
        tabs.select(left);
        assert!(tabs.toggle_zoom());
        tabs.insert(fixture_pane("Other", ssh_fixture("other.example")));
        assert_eq!(
            summary(&tabs),
            format!("Workspace\nFocused pane {ssh}\nFolder · /srv/build\nPane {local}")
        );
    }

    #[test]
    fn tab_hover_bounds_a_large_layout_and_escapes_display_controls() {
        let mut tabs = Tabs::default();
        let mut last = tabs.insert(fixture_pane("First\nline", ssh_fixture("first.example")));
        for host in ["second", "third", "fourth", "fifth", "last"] {
            last = tabs
                .split(last, fixture_pane(host, ssh_fixture(host)), Axis::Rows)
                .unwrap();
        }
        let mut text = "Operations".to_string();
        append_connections(&mut text, &tabs, tabs.headers()[0], "Operations");
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 6);
        assert!(lines[1].ends_with("play@last:6792"));
        assert!(lines[2].contains("First\\nline"));
        assert!(lines[4].ends_with("play@third:6792"));
        assert_eq!(lines[5], "+ 2 more panes");
    }

    #[test]
    fn application_tab_title_obeys_opt_in_and_custom_name_precedence() {
        let renamed = TabTitle::try_from("Incident response".to_owned()).unwrap();
        let pane_name = TabTitle::try_from("Tail logs".to_owned()).unwrap();
        let no_read = || -> Option<String> { panic!("unused frames should not be read") };
        assert_eq!(display_label(None, None, "Game", false, no_read), "Game");
        assert_eq!(
            display_label(Some(&renamed), Some(&pane_name), "Game", true, no_read),
            "Incident response"
        );
        assert_eq!(
            display_label(None, None, "Game", true, || Some("Cockpit".to_owned())),
            "Cockpit"
        );
        assert_eq!(
            display_label(None, None, "Settings", true, || None),
            "Settings"
        );
        for application_titles in [false, true] {
            assert_eq!(
                display_label(None, Some(&pane_name), "Game", application_titles, no_read),
                "Tail logs"
            );
        }
    }

    #[test]
    fn application_tab_title_watches_remember_focused_leaves_and_skip_named_tabs() {
        let mut tabs = Tabs::default();
        let ssh = tabs.insert("SSH");
        let shell = tabs.split(ssh, "PowerShell", Axis::Columns).unwrap();
        let log = tabs.insert("Log");
        assert_eq!(followed_headers(&tabs, false, |_| false), BTreeSet::new());
        assert_eq!(
            followed_headers(&tabs, true, |_| false),
            BTreeSet::from([shell, log])
        );
        tabs.select(ssh);
        tabs.select(log);
        assert_eq!(
            followed_headers(&tabs, true, |_| false),
            BTreeSet::from([ssh, log])
        );
        assert_eq!(
            followed_headers(&tabs, true, |label| *label == "SSH"),
            BTreeSet::from([log])
        );
        tabs.set_group_title(ssh, Some("Operations".to_owned().try_into().unwrap()));
        assert_eq!(
            followed_headers(&tabs, true, |_| false),
            BTreeSet::from([log])
        );
        tabs.set_group_title(ssh, None);
        assert_eq!(
            followed_headers(&tabs, true, |_| false),
            BTreeSet::from([ssh, log])
        );
    }

    #[test]
    fn pane_editor_requires_the_same_session_and_group_and_validates_only_the_name() {
        let target = Target::Pane { pane: 11, group: 7 };
        assert!(!target.matches_terminal(12, 7), "focus moved to a sibling");
        assert!(!target.matches_terminal(11, 8), "the original pane moved");
        assert!(
            !target.matches_terminal(22, 7),
            "a replacement reused a layout position"
        );
        assert!(target.matches_terminal(11, 7));
        let mut editor = Editor {
            target,
            serial: 4,
            text: "   ".into(),
            has_title: true,
            reopen: None,
            error: None,
        };
        assert_eq!(editor.title().unwrap(), None);
        editor.text = "  Build 雪  ".into();
        assert_eq!(editor.title().unwrap().unwrap().as_str(), "Build 雪");
        editor.text = "a\nb".into();
        assert!(editor.title().is_err());
        editor.text = "z".repeat(129);
        assert!(editor.title().is_err());
    }

    #[test]
    fn listed_pane_rename_keeps_focus_and_rejects_a_moved_or_replaced_session() {
        let mut tabs = Tabs::default();
        let shell = || live_tab("shell".into(), Source::Demo, false);
        let group = tabs.insert(shell());
        let leaf = tabs.split(group, shell(), Axis::Columns).unwrap();
        let pane = tabs.get(leaf).unwrap().pane_id().unwrap();
        let target = Target::ListedPane { pane, group, leaf };
        tabs.select(group);
        tabs.set_zoom(group, true);
        let other = tabs.insert(shell());
        let name = TabTitle::try_from("Database".to_owned()).unwrap();
        target.apply(&mut tabs, Some(name.clone()));
        assert_eq!(tabs.get(leaf).unwrap().pane_name(), Some(&name));
        assert_eq!(tabs.active_id(), Some(other));
        assert_eq!(tabs.group_focus(group), Some(group));
        assert!(tabs.group_zoomed(group));
        assert!(tabs.get(group).unwrap().pane_name().is_none());
        assert!(tabs.get(other).unwrap().pane_name().is_none());
        target.apply(&mut tabs, None);
        assert!(tabs.get(leaf).unwrap().pane_name().is_none());
        *tabs.get_mut(leaf).unwrap() = shell();
        target.apply(&mut tabs, Some(name.clone()));
        assert!(tabs.get(leaf).unwrap().pane_name().is_none());
        let pane = tabs.get(leaf).unwrap().pane_id().unwrap();
        let updated = Target::ListedPane { pane, group, leaf };
        tabs.select(leaf);
        assert!(tabs.move_active_to_new_tab());
        updated.apply(&mut tabs, Some(name));
        assert!(tabs.get(leaf).unwrap().pane_name().is_none());
    }

    #[test]
    fn pane_rename_survives_moves_and_ignores_a_finish_for_a_different_focus_or_group() {
        let mut tabs = Tabs::default();
        let first = live_tab("shell".into(), Source::Demo, false);
        let pane = first.pane_id().unwrap();
        let first = tabs.insert(first);
        let other = tabs
            .split(
                first,
                live_tab("shell".into(), Source::Demo, false),
                Axis::Rows,
            )
            .unwrap();
        let target = Target::Pane { pane, group: first };
        let name = TabTitle::try_from("Build".to_owned()).unwrap();

        target.apply(&mut tabs, Some(name.clone()));
        assert!(tabs.get(other).unwrap().pane_name().is_none());
        tabs.select(first);
        target.apply(&mut tabs, Some(name.clone()));
        assert_eq!(tabs.get(first).unwrap().pane_name(), Some(&name));
        assert!(tabs.title_for(first).is_none());
        assert!(tabs.move_active_to_new_tab());
        target.apply(&mut tabs, None);
        assert_eq!(tabs.get(first).unwrap().pane_name(), Some(&name));
        let group = tabs.active_group_id().unwrap();
        Target::Pane { pane, group }.apply(&mut tabs, None);
        assert!(tabs.get(first).unwrap().pane_name().is_none());
        assert_eq!(tabs.get(first).unwrap().label, "shell");
    }

    #[test]
    fn application_tab_title_switcher_keeps_group_if_original_pane_moves_while_open() {
        let mut tabs = Tabs::default();
        let ssh = tabs.insert("SSH");
        let shell = tabs.split(ssh, "PowerShell", Axis::Columns).unwrap();
        tabs.select(ssh);
        let other = tabs.insert("Editor");
        assert_eq!(switcher_leaf(&tabs.headers(), ssh), Some(ssh));
        assert!(tabs.move_to_existing_tab(ssh, other, w11term::pane_layout::Direction::Left));
        assert_eq!(switcher_leaf(&tabs.headers(), ssh), Some(shell));
        assert_eq!(switcher_leaf(&tabs.headers(), other), Some(ssh));
        tabs.remove_group(shell);
        assert_eq!(switcher_leaf(&tabs.headers(), ssh), None);
    }
}
