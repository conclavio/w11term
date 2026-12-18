use super::*;
use std::{
    cell::OnceCell,
    path::{Path, PathBuf},
};
use w11term::profiles::{LocalProfileRemoval, LocalProfileSnapshot};

impl AppTab {
    pub(super) fn local_profile_copy(
        base: LocalProfileSnapshot,
        name: String,
        shell: &LocalOptions,
    ) -> Self {
        let label = format!("Duplicate {}", base.name);
        let mut copy = Draft::from_options(name, shell);
        copy.origin = DraftOrigin::Copy(base);
        Self {
            label,
            page: Page::LocalProfile(copy),
        }
    }
}

pub(super) struct Draft {
    origin: DraftOrigin<LocalProfileSnapshot>,
    confirm_removal: bool,
    terminal_expanded: bool,
    name: String,
    executable: String,
    args: Vec<String>,
    cwd: String,
    picking: Option<(PathField, String)>,
    color_scheme: ColorScheme,
    font_size: String,
    tab_color: TabColor,
    command_notifications: CommandNotifications,
    long_command_seconds: String,
    scrollback_lines: String,
    powershell_integration: bool,
    error: String,
    actions: OnceCell<FormActions>,
}

struct FormActions {
    toggle_integration: Callback<bool>,
    save: Callback<()>,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            origin: DraftOrigin::New,
            confirm_removal: false,
            terminal_expanded: false,
            name: String::new(),
            executable: String::new(),
            args: Vec::new(),
            cwd: String::new(),
            picking: None,
            color_scheme: ColorScheme::default(),
            font_size: String::new(),
            tab_color: TabColor::default(),
            command_notifications: Default::default(),
            long_command_seconds: LongCommandSeconds::default().to_string(),
            scrollback_lines: ScrollbackLines::default().to_string(),
            powershell_integration: false,
            error: String::new(),
            actions: OnceCell::new(),
        }
    }
}

impl Draft {
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn has_changes(&self) -> bool {
        let baseline = match &self.origin {
            DraftOrigin::New => Self::default(),
            DraftOrigin::Copy(_) => return true,
            DraftOrigin::Edit(base) => Self::from_options(base.name.clone(), &base.options),
        };
        !self.same_fields(&baseline)
    }

    fn same_fields(&self, other: &Self) -> bool {
        // Compare the editable text directly. Parsing would drop incomplete
        // values and normalize whitespace in paths and command arguments.
        self.name == other.name
            && self.executable == other.executable
            && self.args == other.args
            && self.cwd == other.cwd
            && self.color_scheme == other.color_scheme
            && self.font_size == other.font_size
            && self.tab_color == other.tab_color
            && self.scrollback_lines == other.scrollback_lines
            && self.command_notifications == other.command_notifications
            && self.long_command_seconds == other.long_command_seconds
            && self.powershell_integration == other.powershell_integration
    }

    fn from_options(name: String, options: &LocalOptions) -> Self {
        Self {
            name,
            executable: options.executable.display().to_string(),
            cwd: options
                .cwd
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            args: options.args.clone(),
            color_scheme: options.color_scheme,
            font_size: options
                .font_size
                .map(|size| size.to_string())
                .unwrap_or_default(),
            tab_color: options.tab_color,
            command_notifications: options.command_notifications,
            long_command_seconds: options.long_command_seconds.to_string(),
            scrollback_lines: options.scrollback_lines.to_string(),
            powershell_integration: options.powershell_integration,
            ..Self::default()
        }
    }

    fn options(&self) -> anyhow::Result<LocalOptions> {
        Ok(LocalOptions {
            executable: self.executable.trim().into(),
            args: self.args.clone(),
            cwd: (!self.cwd.trim().is_empty()).then(|| self.cwd.trim().into()),
            color_scheme: self.color_scheme,
            font_size: profile_font_size(&self.font_size)?,
            tab_color: self.tab_color,
            command_notifications: self.command_notifications,
            long_command_seconds: profile_long_command_seconds(
                &self.long_command_seconds,
                self.command_notifications,
                false,
            )?,
            scrollback_lines: self.scrollback_lines.parse()?,
            powershell_integration: self.powershell_integration && self.supports_integration(),
        })
    }

    fn supports_integration(&self) -> bool {
        LocalOptions::supports_powershell_integration(Path::new(self.executable.trim()), &self.args)
    }

    fn save_blocker(&self) -> Option<&'static str> {
        if self.picking.is_some() {
            Some("Finish choosing a path or cancel the dialog.")
        } else if self.name.trim().is_empty() {
            Some("Enter a profile name.")
        } else if self.executable.trim().is_empty() {
            Some("Enter the executable for this profile.")
        } else {
            None
        }
    }

    fn path(&self, field: PathField) -> &str {
        match field {
            PathField::Executable => &self.executable,
            PathField::Cwd => &self.cwd,
        }
    }

    fn update_field(&mut self, field: Field, value: String) {
        let target = match field {
            Field::Name => &mut self.name,
            Field::Path(PathField::Executable) => &mut self.executable,
            Field::Path(PathField::Cwd) => &mut self.cwd,
            Field::ScrollbackLines => &mut self.scrollback_lines,
            Field::LongCommandSeconds => &mut self.long_command_seconds,
            Field::FontSize => &mut self.font_size,
            Field::Argument(index) => {
                let Some(slot) = self.args.get_mut(index) else {
                    return;
                };
                slot
            }
        };
        if *target != value {
            *target = value;
            self.error.clear();
        }
    }

    fn finish_pick(&mut self, result: Result<Option<String>, String>) {
        let Some((field, original)) = self.picking.take() else {
            return;
        };
        if self.path(field) != original {
            return;
        }
        match result {
            Ok(Some(value)) => self.update_field(Field::Path(field), value),
            Ok(None) => {}
            Err(error) => self.error = error,
        }
    }

    pub(super) fn set_color_scheme(&mut self, scheme: ColorScheme) {
        if self.color_scheme != scheme {
            self.color_scheme = scheme;
            self.error.clear();
        }
    }

    pub(super) fn set_command_notifications(&mut self, mode: CommandNotifications) {
        if self.command_notifications != mode {
            self.command_notifications = mode;
            self.error.clear();
        }
    }

    pub(super) fn set_tab_color(&mut self, color: TabColor) {
        if self.tab_color != color {
            self.tab_color = color;
            self.error.clear();
        }
    }
}

#[derive(Clone, Copy)]
pub enum PathField {
    Executable,
    Cwd,
}

impl PathField {
    fn initial_folder(self, value: &str, catalog: &Path) -> Option<PathBuf> {
        let current = value.trim();
        if current.is_empty() {
            return None;
        }
        let path = Path::new(current);
        let folder = match self {
            Self::Executable => path.parent().filter(|p| !p.as_os_str().is_empty())?,
            Self::Cwd => path,
        };
        Some(catalog.parent()?.join(folder))
    }
}

#[derive(Clone, Copy)]
pub enum Field {
    Name,
    Path(PathField),
    ScrollbackLines,
    LongCommandSeconds,
    FontSize,
    Argument(usize),
}
pub enum Action {
    Open(Option<String>),
    Browse(TabId, PathField),
    Picked(TabId, Result<Option<String>, String>),
    Field(TabId, Field, String),
    AddArgument(TabId),
    RemoveArgument(TabId, usize),
    PowerShellIntegration(TabId, bool),
    TerminalSection(TabId, bool),
    Save(TabId),
    Duplicate(TabId),
    RequestRemoval(TabId),
    ConfirmRemoval(TabId, bool),
}

impl TerminalApp {
    fn browse_local_path(&mut self, id: TabId, field: PathField, ctx: &ComponentContext<Self>) {
        if self.tabs.active_id() != Some(id) || !self.can_open_window_dialog() {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let Some(AppTab {
            page: Page::LocalProfile(draft),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        if draft.picking.is_some() {
            return;
        }
        let original = draft.path(field).to_owned();
        let initial = field.initial_folder(&original, self.store.path());
        draft.picking = Some((field, original));
        let purpose = match field {
            PathField::Executable => file_picker::Purpose::LocalProfileExecutable,
            PathField::Cwd => file_picker::Purpose::LocalProfileFolder,
        };
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = file_picker::pick_paths_from_folder(owner, purpose, initial).and_then(
                    |mut paths| {
                        paths
                            .pop()
                            .map(|path| {
                                path.into_os_string().into_string().map_err(|_| {
                                    anyhow::anyhow!(
                                        "The selected path cannot be represented as text."
                                    )
                                })
                            })
                            .transpose()
                    },
                );
                Message::LocalProfile(Action::Picked(
                    id,
                    result.map_err(|error| format!("{error:#}")),
                ))
            },
            Message::LocalProfile(Action::Picked(
                id,
                Err("The path picker is unavailable.".into()),
            )),
        );
    }

    pub(super) fn local_profile_action(
        &mut self,
        action: Action,
        context: &ComponentContext<Self>,
    ) {
        let id = match action {
            Action::Browse(id, field) => return self.browse_local_path(id, field, context),
            Action::Open(name) => {
                let draft = if let Some(name) = name {
                    if let Some(id) = self.tabs.entries().iter().find_map(|entry| {
                        matches!(&entry.value.page, Page::LocalProfile(draft)
                            if draft.origin.editing().is_some_and(|base| base.name == name))
                        .then_some(entry.id)
                    }) {
                        self.tabs.select(id);
                        self.activate(context);
                        return;
                    }
                    match self.store.inspect_local(&name) {
                        Ok(base) => {
                            let mut draft = Draft::from_options(name, &base.options);
                            draft.origin = DraftOrigin::Edit(base);
                            draft
                        }
                        Err(error) => {
                            self.profile_error = Some(format!("{error:#}"));
                            self.show_settings(context);
                            return;
                        }
                    }
                } else {
                    Draft::default()
                };
                self.tabs.insert(AppTab {
                    label: "Local shell profile".into(),
                    page: Page::LocalProfile(draft),
                });
                self.sync_selection(context);
                self.activate(context);
                return;
            }
            Action::Save(id)
            | Action::Picked(id, _)
            | Action::Duplicate(id)
            | Action::RequestRemoval(id)
            | Action::ConfirmRemoval(id, _)
            | Action::Field(id, ..)
            | Action::AddArgument(id)
            | Action::PowerShellIntegration(id, _)
            | Action::TerminalSection(id, _)
            | Action::RemoveArgument(id, _) => id,
        };
        let Some(AppTab {
            page: Page::LocalProfile(draft),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        match action {
            Action::Field(_, field, value) => draft.update_field(field, value),
            Action::Picked(_, result) => draft.finish_pick(result),
            Action::AddArgument(_) => draft.args.push(String::new()),
            Action::PowerShellIntegration(_, enabled) => draft.powershell_integration = enabled,
            Action::TerminalSection(_, expanded) => draft.terminal_expanded = expanded,
            Action::RemoveArgument(_, index) => {
                if index < draft.args.len() {
                    draft.args.remove(index);
                }
            }
            Action::Duplicate(_) => {
                let Some(base) = draft.origin.editing() else {
                    return;
                };
                let name = self.catalog.copy_name(&base.name);
                let copy = AppTab::local_profile_copy(base.clone(), name, &base.options);
                self.tabs.insert(copy);
                self.sync_selection(context);
                self.activate(context);
            }
            Action::RequestRemoval(_) => {
                draft.confirm_removal = draft
                    .origin
                    .editing()
                    .and_then(LocalProfileSnapshot::removal)
                    .is_some();
            }
            Action::ConfirmRemoval(_, accept) => {
                if !std::mem::take(&mut draft.confirm_removal) || !accept {
                    return;
                }
                let Some(base) = draft.origin.editing() else {
                    return;
                };
                let name = base.name.clone();
                match self.store.remove_local(base) {
                    Ok(catalog) => self.catalog = catalog,
                    Err(error) => {
                        draft.error = format!("{error:#}");
                        return;
                    }
                }
                let fallback = self.catalog.local.get(&name);
                if self.default_profile.as_ref() == Some(&name)
                    && matches!(self.default_source, Source::Local(_))
                {
                    if let Some(shell) = fallback {
                        self.default_source = Source::Local(shell.clone());
                    } else {
                        self.default_profile = None;
                        self.default_source = Source::Demo;
                        self.default_label = LAB.into();
                    }
                }
                if fallback.is_none() {
                    let linked: Vec<_> = self
                        .tabs
                        .entries()
                        .iter()
                        .filter(|entry| entry.value.profile_name() == Some(&name))
                        .map(|entry| entry.id)
                        .collect();
                    for linked in linked {
                        if let Some(AppTab {
                            page: Page::Terminal(pane),
                            ..
                        }) = self.tabs.get_mut(linked)
                            && matches!(pane.source, Source::Local(_))
                        {
                            pane.profile_name = None;
                        }
                    }
                }
                self.profile_error = None;
                self.show_settings(context);
                self.close_tab(id, context);
            }
            Action::Save(_) => {
                if draft.save_blocker().is_some() {
                    return;
                }
                let shell = match draft.options() {
                    Ok(options) => options,
                    Err(error) => {
                        draft.terminal_expanded = true;
                        draft.error = format!("Terminal and appearance · {error:#}");
                        return;
                    }
                };
                let result = {
                    let name = draft.name.trim();
                    match &draft.origin {
                        DraftOrigin::Copy(source) => {
                            self.store.duplicate_local(source, name, &shell)
                        }
                        origin => self.store.save_local(origin.editing(), name, &shell),
                    }
                };
                match result {
                    Ok(catalog) => {
                        let original = draft.origin.editing().map(|base| base.name.clone());
                        let name = draft.name.trim().to_owned();
                        let Some(saved) = catalog.local.get(&name).cloned() else {
                            draft.error =
                                "The saved local profile is unavailable. Reopen the profile list."
                                    .into();
                            return;
                        };
                        self.catalog = catalog;
                        if let Some(old) = original {
                            if self.default_profile.as_ref() == Some(&old)
                                && matches!(self.default_source, Source::Local(_))
                            {
                                self.default_profile = Some(name.clone());
                                self.default_label = name.clone();
                                self.default_source = Source::Local(saved);
                            }
                            let live: Vec<_> = self
                                .tabs
                                .entries()
                                .iter()
                                .filter(|entry| entry.value.profile_name() == Some(&old))
                                .map(|entry| entry.id)
                                .collect();
                            for id in live {
                                if let Some(AppTab {
                                    label,
                                    page: Page::Terminal(pane),
                                }) = self.tabs.get_mut(id)
                                    && matches!(pane.source, Source::Local(_))
                                {
                                    *label = name.clone();
                                    pane.profile_name = Some(name.clone());
                                }
                            }
                        }
                        self.profile_error = None;
                        self.show_settings(context);
                        self.close_tab(id, context);
                    }
                    Err(error) => draft.error = format!("{error:#}"),
                }
            }
            Action::Open(_) | Action::Browse(..) => unreachable!(),
        }
    }

    pub(super) fn local_profile_view(
        &self,
        id: TabId,
        draft: &Draft,
        context: &ViewContext<Self>,
    ) -> View {
        // Background terminal updates can republish this editor while a native
        // toggle or click is queued. Keep their subscriptions for this draft.
        let actions = draft.actions.get_or_init(|| FormActions {
            toggle_integration: context.callback(move |enabled| {
                Message::LocalProfile(Action::PowerShellIntegration(id, enabled))
            }),
            save: context.callback(move |_| Message::LocalProfile(Action::Save(id))),
        });
        let edit =
            |field, label: &str, value: &str| {
                TextBox::new()
                    .automation_name(label)
                    .placeholder_text(label)
                    .text(value)
                    .on_text_changed(context.callback(move |value| {
                        Message::LocalProfile(Action::Field(id, field, value))
                    }))
            };
        let path_field = |kind: PathField, label: &str, button: &'static str| {
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    edit(Field::Path(kind), label, draft.path(kind)),
                    title_tools::button(button)
                        .grid_column(1)
                        .is_enabled(draft.picking.is_none())
                        .on_click(
                            context
                                .callback(move |_| Message::LocalProfile(Action::Browse(id, kind))),
                        )
                        .content(FontIcon::new().glyph("\u{e8b7}"))
                        .tooltip_with(title_tools::below(button)),
                ))
        };
        let mut fields = vec![
            TextBlock::new()
                .text("Local shell profile")
                .font_size(26.0)
                .into(),
            TextBlock::new().text("Profile name").into(),
            edit(Field::Name, "Profile name", &draft.name).into(),
            TextBlock::new().text("Executable").into(),
            path_field(PathField::Executable, "Executable", "Browse for executable"),
            TextBlock::new()
                .text("Starting directory (optional)")
                .into(),
            path_field(
                PathField::Cwd,
                "Starting directory",
                "Browse for starting directory",
            ),
            TextBlock::new().text("Arguments").into(),
        ];
        for (index, arg) in draft.args.iter().enumerate() {
            fields.push(
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(6.0)
                    .children((
                        edit(
                            Field::Argument(index),
                            &format!("Argument {}", index + 1),
                            arg,
                        ),
                        title_tools::button(&format!("Remove argument {}", index + 1))
                            .grid_column(1)
                            .on_click(context.callback(move |_| {
                                Message::LocalProfile(Action::RemoveArgument(id, index))
                            }))
                            .content(FontIcon::new().glyph("\u{e711}"))
                            .tooltip_with(title_tools::below("Remove argument")),
                    )),
            );
        }
        fields.push(
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(context.callback(move |_| Message::LocalProfile(Action::AddArgument(id))))
                .content("Add argument"),
        );
        if draft.supports_integration() {
            fields.push(
                CheckBox::new()
                    .automation_name("Enable PowerShell integration")
                    .is_checked(draft.powershell_integration)
                    .on_is_checked_changed(actions.toggle_integration.clone())
                    .content("Enable PowerShell integration"),
            );
            fields.push(
                TextBlock::new()
                    .text("Split in the current folder, keep command history and receive completion alerts.")
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
            );
        }
        let section = "Terminal and appearance";
        let terminal = StackPanel::new().spacing(10.0).children((
            scrollback_editor(
                TextBox::new(),
                &draft.scrollback_lines,
                context.callback(move |value| {
                    Message::LocalProfile(Action::Field(id, Field::ScrollbackLines, value))
                }),
            ),
            color_scheme_editor(id, draft.color_scheme, context),
            profile_font_size_editor(
                TextBox::new(),
                &draft.font_size,
                context.callback(move |value| {
                    Message::LocalProfile(Action::Field(id, Field::FontSize, value))
                }),
            ),
            tab_color_editor(id, draft.tab_color, context),
            command_notification_editor(id, draft.command_notifications, false, context, || {
                long_command_editor(
                    TextBox::new(),
                    &draft.long_command_seconds,
                    context.callback(move |value| {
                        Message::LocalProfile(Action::Field(id, Field::LongCommandSeconds, value))
                    }),
                )
            }),
        ));
        fields.push(
            Expander::new()
                .automation_name(section)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_expanded(draft.terminal_expanded)
                .on_is_expanded_changed(context.callback(move |expanded| {
                    Message::LocalProfile(Action::TerminalSection(id, expanded))
                }))
                .slots([
                    SlotView::new(ExpanderSlot::Header, TextBlock::new().text(section)),
                    SlotView::new(ExpanderSlot::Content, terminal),
                ]),
        );
        if let Some(base) = draft.origin.editing() {
            if draft.confirm_removal
                && let Some(action) = base.removal()
            {
                let (message, confirm) = match action {
                    LocalProfileRemoval::Delete => (
                        format!(
                            "Delete saved profile “{}”? Open shells keep running.",
                            base.name
                        ),
                        "Delete saved profile",
                    ),
                    LocalProfileRemoval::RestoreDefaults => (
                        format!(
                            "Restore the installed settings for “{}”? Open shells keep running.",
                            base.name
                        ),
                        "Restore defaults",
                    ),
                };
                fields.push(
                    TextBlock::new()
                        .text(message)
                        .text_wrapping(TextWrapping::Wrap)
                        .into(),
                );
                fields.push(
                    Button::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .on_click(context.callback(move |_| {
                            Message::LocalProfile(Action::ConfirmRemoval(id, false))
                        }))
                        .content("Keep profile"),
                );
                fields.push(
                    Button::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .automation_name(format!("{confirm} {}", base.name))
                        .on_click(context.callback(move |_| {
                            Message::LocalProfile(Action::ConfirmRemoval(id, true))
                        }))
                        .content(confirm),
                );
            } else {
                fields.push(
                    Button::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .on_click(
                            context.callback(move |_| Message::LocalProfile(Action::Duplicate(id))),
                        )
                        .content("Duplicate saved profile…"),
                );
                if let Some(action) = base.removal() {
                    fields.push(
                        Button::new()
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .on_click(context.callback(move |_| {
                                Message::LocalProfile(Action::RequestRemoval(id))
                            }))
                            .content(match action {
                                LocalProfileRemoval::Delete => "Delete profile…",
                                LocalProfileRemoval::RestoreDefaults => "Restore defaults…",
                            }),
                    );
                }
            }
        }
        let blocker = draft.save_blocker();
        let feedback = if !draft.error.is_empty() && draft.picking.is_none() {
            &draft.error
        } else {
            blocker.unwrap_or_default()
        };
        let body = StackPanel::new().spacing(8.0).keyed_children(
            fields
                .into_iter()
                .enumerate()
                .map(|(index, field)| KeyedView::new(index.to_string(), field)),
        );
        let save_label = if matches!(draft.origin, DraftOrigin::Copy(_)) {
            "Save copy"
        } else {
            "Save profile"
        };
        let buttons = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                Button::new()
                    .style(ButtonStyle::Accent)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .is_enabled(blocker.is_none())
                    .on_click(actions.save.clone())
                    .content(save_label),
                Button::new()
                    .grid_column(1)
                    .on_click(context.callback(move |_| Message::CancelConnectionForm(id)))
                    .content("Cancel"),
            ));
        let mut footer = Vec::new();
        if !feedback.is_empty() {
            footer.push(KeyedView::new(
                "feedback",
                ScrollViewer::new().max_height(88.0).content(
                    TextBlock::new()
                        .text(feedback)
                        .text_wrapping(TextWrapping::Wrap),
                ),
            ));
        }
        footer.push(KeyedView::new("buttons", buttons));
        Grid::new()
            .max_width(640.0)
            .margin(16.0)
            .rows([GridLength::STAR, GridLength::Auto])
            .row_spacing(12.0)
            .keyed_children([
                KeyedView::new(
                    format!("local-profile-{id}"),
                    ScrollViewer::new().content(body),
                ),
                KeyedView::new(
                    "actions",
                    StackPanel::new()
                        .grid_row(1)
                        .spacing(8.0)
                        .keyed_children(footer),
                ),
            ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_pickers_resolve_relative_paths_beside_the_catalog_and_preserve_newer_edits() {
        let catalog = Path::new(r"C:\Config\profiles.json");
        assert_eq!(
            PathField::Executable.initial_folder("pwsh.exe", catalog),
            None
        );
        assert_eq!(
            PathField::Executable
                .initial_folder(r"bin\app.exe", catalog)
                .unwrap(),
            Path::new(r"C:\Config\bin")
        );
        assert_eq!(
            PathField::Cwd.initial_folder(r"D:\work", catalog).unwrap(),
            Path::new(r"D:\work")
        );
        assert_eq!(
            PathField::Cwd.initial_folder("team", catalog).unwrap(),
            Path::new(r"C:\Config\team")
        );
        let mut draft = Draft {
            picking: Some((PathField::Cwd, "old".into())),
            cwd: "new".into(),
            ..Default::default()
        };
        draft.finish_pick(Ok(Some("stale".into())));
        assert_eq!(draft.cwd, "new");
        assert!(draft.picking.is_none());
        draft.picking = Some((PathField::Cwd, draft.cwd.clone()));
        draft.finish_pick(Ok(None));
        assert_eq!(draft.cwd, "new");
        draft.finish_pick(Ok(Some("late reply".into())));
        assert_eq!(draft.cwd, "new");
    }

    #[test]
    fn required_launch_fields_explain_disabled_save_without_counting_expansion_as_an_edit() {
        let mut draft = Draft {
            terminal_expanded: true,
            ..Default::default()
        };
        assert!(!draft.has_changes());
        assert_eq!(draft.save_blocker(), Some("Enter a profile name."));
        draft.name = "Dev".into();
        draft.executable = "  ".into();
        assert_eq!(
            draft.save_blocker(),
            Some("Enter the executable for this profile.")
        );
        draft.executable = "pwsh.exe".into();
        assert_eq!(draft.save_blocker(), None);
    }

    #[test]
    fn closing_local_profiles_distinguishes_reverted_fields_from_invalid_or_incomplete_edits() {
        let mut draft = Draft {
            error: "old validation feedback".into(),
            ..Default::default()
        };
        assert!(!draft.has_changes());
        draft.args.push(String::new());
        assert!(draft.has_changes());
        draft.args.clear();
        assert!(!draft.has_changes());
        draft.executable = "powershell.exe".into();
        let saved = Draft::from_options(String::new(), &draft.options().unwrap());
        assert!(draft.same_fields(&saved));
        draft.scrollback_lines.clear();
        assert!(!draft.same_fields(&saved));
        draft.scrollback_lines = saved.scrollback_lines.clone();
        draft.powershell_integration = true;
        assert!(!draft.same_fields(&saved));
        draft.powershell_integration = false;
        assert!(draft.same_fields(&saved));
    }

    #[test]
    fn local_scheme_edits_round_trip_without_changing_the_launch() {
        let mut draft = Draft {
            executable: "powershell.exe".into(),
            args: vec!["-NoLogo".into()],
            cwd: r"C:\work".into(),
            ..Default::default()
        };
        let original = draft.options().unwrap();
        assert_eq!(original.color_scheme, ColorScheme::Default);
        for scheme in ColorScheme::ALL {
            draft.set_color_scheme(scheme);
            let saved = draft.options().unwrap();
            assert_eq!(
                saved,
                LocalOptions {
                    color_scheme: scheme,
                    ..original.clone()
                }
            );
            let reopened = Draft::from_options("PowerShell".into(), &saved);
            assert_eq!(reopened.options().unwrap(), saved);
        }
    }

    #[test]
    fn local_scrollback_editor_preserves_limits_and_rejects_invalid_changes() {
        let mut draft = Draft::default();
        assert_eq!(draft.scrollback_lines, "10000");
        assert_eq!(
            draft.options().unwrap().scrollback_lines,
            ScrollbackLines::default()
        );
        for limit in ["0", "32767"] {
            draft.scrollback_lines = limit.into();
            let saved = draft.options().unwrap();
            let reopened = Draft::from_options("PowerShell".into(), &saved);
            assert_eq!(reopened.scrollback_lines, limit);
            assert_eq!(
                reopened.options().unwrap().scrollback_lines,
                saved.scrollback_lines
            );
        }
        for invalid in ["", "-1", "2.5", "32768"] {
            draft.scrollback_lines = invalid.into();
            assert!(draft.options().is_err());
        }
    }
}
