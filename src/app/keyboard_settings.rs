use super::*;
mod customized;
mod lookup;
mod review;
pub(super) mod transfer;
use settings_search::Query;
use w11term::shortcuts::{Action, BINDINGS, Chord, Shortcuts};

pub(super) const SUMMON_SETUP: &str = "Set global shortcut to summon this window…";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Shortcut(Action),
    Summon,
}

impl Target {
    fn all() -> impl Iterator<Item = Self> {
        std::iter::once(Self::Summon).chain(BINDINGS.iter().map(|b| Self::Shortcut(b.action)))
    }

    fn label(self) -> &'static str {
        match self {
            Self::Shortcut(action) => action.binding().label,
            Self::Summon => "Summon this window",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Shortcut(action) => action.binding().id,
            Self::Summon => "summon_window",
        }
    }

    fn chord(self, shortcuts: &Shortcuts, summon: Option<Chord>) -> Option<Chord> {
        match self {
            Self::Shortcut(action) => shortcuts.get(action.binding()),
            Self::Summon => summon,
        }
    }

    fn caption(self, shortcuts: &Shortcuts, summon: Option<Chord>) -> String {
        self.chord(shortcuts, summon)
            .map_or_else(|| "Unassigned".to_owned(), String::from)
    }

    fn matches(self, query: &Query, caption: &str) -> bool {
        let keywords = match self {
            Self::Summon => "global hotkey system-wide minimize restore",
            Self::Shortcut(_) => "",
        };
        query.shortcut(self.label(), caption, keywords)
    }
}

fn conflict(chord: Chord, label: &str) -> anyhow::Error {
    anyhow::anyhow!("{chord} is already assigned to {label}. Clear or change that shortcut first.")
}

fn check_conflict(
    shortcuts: &Shortcuts,
    summon: Option<Chord>,
    editing: Target,
) -> anyhow::Result<()> {
    if let Some(chord) = summon
        && let Some(other) = shortcuts.owner(chord)
    {
        let label = if editing == Target::Summon {
            other.binding().label
        } else {
            Target::Summon.label()
        };
        return Err(conflict(chord, label));
    }
    Ok(())
}

/// The exact change offered by the editor, including both affected actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Assignment {
    target: Target,
    chord: Chord,
    previous: Option<Chord>,
    owner: Option<Action>,
}

impl Assignment {
    fn preview(
        target: Target,
        input: &str,
        shortcuts: &Shortcuts,
        summon: Option<Chord>,
    ) -> anyhow::Result<Option<Self>> {
        if input.trim().is_empty() {
            return Ok(None);
        }
        let chord: Chord = input.parse()?;
        let previous = target.chord(shortcuts, summon);
        if Some(chord) == previous {
            return Ok(None);
        }
        let owner = match target {
            Target::Summon => {
                chord.validate_summon()?;
                check_conflict(shortcuts, Some(chord), target)?;
                None
            }
            Target::Shortcut(_) if Some(chord) == summon => {
                return Err(conflict(chord, Target::Summon.label()));
            }
            Target::Shortcut(_) => shortcuts.owner(chord),
        };
        Ok(Some(Self {
            target,
            chord,
            previous,
            owner,
        }))
    }

    fn notice(self) -> Option<String> {
        let label = self.owner?.binding().label;
        let target = self.target.label();
        let change = match self.previous {
            Some(key) => format!("{target} will change from {key} to {}.", self.chord),
            None => format!("{target} will use {}.", self.chord),
        };
        Some(format!("{label} will become unassigned. {change}"))
    }

    fn confirm(
        self,
        input: &str,
        shortcuts: &Shortcuts,
        summon: Option<Chord>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            Self::preview(self.target, input, shortcuts, summon)? == Some(self),
            "The shortcut changed. Review the current assignment and try again."
        );
        Ok(())
    }
}

struct PaletteReturn {
    origin: TabId,
    action: Action,
    query: String,
    previous: PreviousSettings,
}

enum PreviousSettings {
    Closed,
    Home,
    Keyboard,
}

#[derive(Default)]
pub(super) struct KeyboardPage {
    palette_return: Option<Box<PaletteReturn>>,
    filter: String,
    customized_only: bool,
    review: Option<Arc<review::Review>>,
    file_ticket: Option<Arc<()>>,
    file_status: Option<String>,
    lookup: Option<lookup::Lookup>,
    draft: Option<(Target, String)>,
    recording: Option<Rc<crate::input::ShortcutRecording>>,
    error: Option<String>,
}

impl KeyboardPage {
    pub(super) fn deactivate(&mut self) {
        self.recording = None;
        // Switching tabs deliberately leaves a normal Settings draft behind.
        self.palette_return = None;
    }

    fn apply_recording(&mut self) {
        use crate::input::Recorded;

        let Some(result) = self.recording.as_ref().and_then(|editor| editor.take()) else {
            return;
        };
        self.recording = None;
        let Some((_, text)) = &mut self.draft else {
            if let Recorded::Key(label) = result {
                self.lookup = Some(lookup::Lookup::new(label));
                self.error = None;
            }
            return;
        };
        match result {
            Recorded::Cancel => {}
            Recorded::Key(Ok(label)) => {
                *text = label;
                self.error = None;
            }
            Recorded::Key(Err(error)) => {
                self.error = Some(format!("{error} The field is unchanged."))
            }
        }
    }
}

pub enum Edit {
    Show,
    Back,
    Filter(Option<Chord>, String),
    CustomizedOnly(bool),
    ReviewReset,
    ConfirmShortcuts(Arc<review::Review>),
    ReloadShortcuts(Arc<review::Review>),
    ResetLookup,
    Assign(Target, Chord),
    Select(Target),
    Text(Target, String),
    Record(Option<Target>),
    StopRecording,
    Recorded,
    Save(Assignment),
    Clear(Target),
    Default(Target),
    Cancel,
}

impl KeyboardPage {
    fn can_select(&self, target: Target) -> bool {
        self.review.is_none()
            && self.file_ticket.is_none()
            && self.recording.is_none()
            && self
                .draft
                .as_ref()
                .is_none_or(|(current, _)| *current == target)
    }
}

impl TerminalApp {
    pub(super) fn can_edit_binding(&self, target: Target) -> bool {
        self.tabs.entries().iter().all(|tab| match &tab.value.page {
            Page::Settings(Some(SettingsEditor::Keyboard(page))) => page.can_select(target),
            Page::Settings(Some(_)) => false,
            _ => true,
        })
    }

    pub(super) fn can_edit_summon(&self) -> bool {
        self.can_edit_binding(Target::Summon)
    }

    pub(super) fn edit_summon(&mut self, context: &ComponentContext<Self>) {
        self.open_binding_editor(Target::Summon, context);
    }

    pub(super) fn open_binding_editor(&mut self, target: Target, context: &ComponentContext<Self>) {
        if !self.can_edit_binding(target) {
            return;
        }
        self.refresh_profiles();
        self.show_settings(context);
        self.edit_keyboard(Edit::Select(target));
    }

    pub(super) fn edit_binding_from_palette(
        &mut self,
        action: Action,
        query: String,
        ctx: &ComponentContext<Self>,
    ) {
        let target = Target::Shortcut(action);
        let Some(origin) = self.tabs.active_id() else {
            return;
        };
        if !self.can_edit_binding(target) {
            return;
        }
        let previous = self
            .tabs
            .entries()
            .iter()
            .find_map(|tab| match &tab.value.page {
                Page::Settings(None) => Some(PreviousSettings::Home),
                Page::Settings(Some(SettingsEditor::Keyboard(_))) => {
                    Some(PreviousSettings::Keyboard)
                }
                _ => None,
            })
            .unwrap_or(PreviousSettings::Closed);
        self.open_binding_editor(target, ctx);
        if let Some(AppTab {
            page: Page::Settings(Some(SettingsEditor::Keyboard(page))),
            ..
        }) = self.tabs.active_id().and_then(|id| self.tabs.get_mut(id))
            && page
                .draft
                .as_ref()
                .is_some_and(|(current, _)| *current == target)
        {
            page.palette_return = Some(Box::new(PaletteReturn {
                origin,
                action,
                query,
                previous,
            }));
        }
    }

    pub(super) fn update_keyboard(&mut self, edit: Edit, ctx: &ComponentContext<Self>) {
        self.edit_keyboard(edit);
        let Some(settings) = self.tabs.active_id() else {
            return;
        };
        let Some(AppTab {
            page: Page::Settings(editor),
            ..
        }) = self.tabs.get_mut(settings)
        else {
            return;
        };
        let Some(SettingsEditor::Keyboard(page)) = editor else {
            return;
        };
        // A conflict, failed save, or ongoing recording keeps the draft and return path.
        if page.draft.is_some() {
            return;
        }
        let Some(back) = page.palette_return.take() else {
            return;
        };
        if !matches!(back.previous, PreviousSettings::Keyboard) {
            *editor = None;
        }
        if self.picker.is_some()
            || self.switcher.is_some()
            || !self.can_open_window_dialog()
            || !self.tabs.select(back.origin)
        {
            return;
        }
        self.activate(ctx);
        if matches!(back.previous, PreviousSettings::Closed) && !self.tabs.group_is_pinned(settings)
        {
            self.close_tab(settings, ctx);
        }
        if self.can_open_window_dialog() {
            self.resume_shortcut_search(back.query, back.action, ctx);
        }
    }

    pub(super) fn apply_launch_shortcut(&mut self) {
        let Some(chord) = self.window_launch.summon_key.take() else {
            return;
        };
        let result = check_conflict(
            &self.appearance.read().unwrap().shortcuts,
            Some(chord),
            Target::Summon,
        )
        .and_then(|()| self.keyboard.set_summon_chord(Some(chord)));
        if let Err(error) = result {
            // An unavailable key should never prevent the shell from opening.
            self.launch_warning(format!("Window shortcut unavailable. {error}"));
        }
    }

    pub(super) fn edit_keyboard(&mut self, edit: Edit) {
        let Some(AppTab {
            page: Page::Settings(page),
            ..
        }) = self.tabs.active_id().and_then(|id| self.tabs.get_mut(id))
        else {
            return;
        };
        if matches!(page, Some(SettingsEditor::Keyboard(keys)) if keys.file_ticket.is_some()) {
            return;
        }
        match edit {
            // Direct palette entry must not carry an unrelated Settings
            // search into a newly opened keyboard list.
            Edit::Select(_) if page.is_none() => {
                *page = Some(SettingsEditor::Keyboard(KeyboardPage::default()));
            }
            Edit::Show if page.is_none() => {
                let query = Query::new(&self.settings_filter);
                let filter = if query.opens_unfiltered_keyboard() {
                    String::new()
                } else {
                    self.settings_filter.clone()
                };
                *page = Some(SettingsEditor::Keyboard(KeyboardPage {
                    filter,
                    ..KeyboardPage::default()
                }));
                return;
            }
            Edit::Show => return,
            Edit::Back => {
                *page = None;
                return;
            }
            _ => {}
        }
        let Some(SettingsEditor::Keyboard(page)) = page.as_mut() else {
            return;
        };
        if page.recording.is_some()
            && !matches!(edit, Edit::Recorded | Edit::StopRecording | Edit::Cancel)
        {
            return;
        }
        if page.review.is_some() {
            let result = page.review_action(edit, self.keyboard.summon_chord());
            match result {
                Ok(Some((keys, keymap))) => {
                    self.keyboard.set_shortcuts(keymap);
                    self.appearance.write().unwrap().shortcuts = keys;
                    self.appearance_error = None;
                    page.review = None;
                    page.error = None;
                }
                Ok(None) => {}
                Err(error) => page.error = Some(format!("{error:#}")),
            }
            return;
        }
        if let Edit::Filter(chord, filter) = edit {
            page.filter_list(chord, filter);
            return;
        }
        let mut appearance = self.appearance.read().unwrap().clone();
        let action = match edit {
            Edit::ReviewReset => {
                if page.draft.is_none()
                    && page.lookup.is_none()
                    && !customized::changes(&appearance.shortcuts).is_empty()
                {
                    page.review = Some(Arc::new(review::Review::defaults(appearance.shortcuts)));
                    page.file_status = None;
                    page.error = None;
                }
                return;
            }
            Edit::ConfirmShortcuts(_) | Edit::ReloadShortcuts(_) => return,
            Edit::CustomizedOnly(checked) => {
                if page.draft.is_none() && page.lookup.is_none() {
                    page.customized_only = checked;
                }
                return;
            }
            Edit::ResetLookup => {
                if page.draft.is_none() {
                    page.lookup = None;
                    page.error = None;
                }
                return;
            }
            Edit::Assign(action, chord) => {
                page.choose_action(
                    action,
                    chord,
                    &appearance.shortcuts,
                    self.keyboard.summon_chord(),
                );
                return;
            }
            Edit::Select(action) => {
                // Reopening the editor from the palette resumes the existing
                // draft, including an invalid key and its validation message.
                if page.draft.is_some() {
                    return;
                }
                page.draft = Some((
                    action,
                    action
                        .chord(&appearance.shortcuts, self.keyboard.summon_chord())
                        .map_or_else(String::new, String::from),
                ));
                page.error = None;
                return;
            }
            Edit::Record(target) => {
                if page.draft.as_ref().map(|(action, _)| *action) == target {
                    page.recording = self.keyboard.record_shortcut();
                    if page.recording.is_none() {
                        page.error = Some(
                            "Close the open dialog or menu before recording a shortcut.".into(),
                        );
                    }
                }
                return;
            }
            Edit::StopRecording => {
                page.recording = None;
                return;
            }
            Edit::Recorded => {
                page.apply_recording();
                return;
            }
            Edit::Text(action, value) => {
                if let Some((current, text)) = &mut page.draft
                    && *current == action
                {
                    *text = value;
                    page.error = None;
                }
                return;
            }
            Edit::Cancel => {
                page.recording = None;
                page.draft = None;
                page.error = None;
                return;
            }
            Edit::Save(assignment) => assignment.target,
            Edit::Clear(action) | Edit::Default(action) => action,
            Edit::Show | Edit::Back | Edit::Filter(..) => unreachable!(),
        };
        let Some((current, input)) = &page.draft else {
            return;
        };
        if *current != action {
            return;
        }
        let summon = self.keyboard.summon_chord();
        if let Edit::Default(Target::Shortcut(local)) = edit
            && let Some(chord) = local.binding().default_chord()
            && (summon == Some(chord)
                || appearance
                    .shortcuts
                    .owner(chord)
                    .is_some_and(|owner| owner != local))
        {
            // Restoring a taken default must go through the same explicit confirmation.
            page.draft = Some((action, chord.to_string()));
            page.error = None;
            return;
        }
        let previous = appearance.clone();
        let result = (|| -> anyhow::Result<_> {
            let desired = match edit {
                Edit::Save(assignment) => {
                    assignment.confirm(input, &appearance.shortcuts, summon)?;
                    Some(assignment.chord)
                }
                Edit::Clear(_) | Edit::Default(_) => None,
                _ => unreachable!(),
            };
            let Target::Shortcut(local) = action else {
                check_conflict(&appearance.shortcuts, desired, action)?;
                self.keyboard.set_summon_chord(desired)?;
                return Ok(None);
            };
            match edit {
                Edit::Default(_) => appearance.shortcuts.restore(local)?,
                Edit::Save(Assignment {
                    chord,
                    owner: Some(from),
                    ..
                }) => {
                    appearance.shortcuts.reassign(chord, from, local)?;
                }
                _ => appearance.shortcuts.set(local, desired)?,
            }
            check_conflict(&appearance.shortcuts, summon, action)?;
            let keymap = appearance.shortcuts.keymap()?;
            previous.save_changes(&Appearance::path()?, &appearance)?;
            Ok(Some(keymap))
        })();
        match result {
            Ok(keymap) => {
                if let Some(keymap) = keymap {
                    self.keyboard.set_shortcuts(keymap);
                    *self.appearance.write().unwrap() = appearance;
                    self.appearance_error = None;
                }
                page.draft = None;
                page.error = None;
            }
            Err(e) => page.error = Some(format!("{e:#}")),
        }
    }
}

pub(super) fn matches_any(query: &Query, shortcuts: &Shortcuts, summon: Option<Chord>) -> bool {
    Target::all().any(|target| target.matches(query, &target.caption(shortcuts, summon)))
}

pub(super) fn keyboard_view(
    page: &KeyboardPage,
    shortcuts: &Shortcuts,
    summon: Option<Chord>,
    show_search_help: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    if let Some(review) = &page.review {
        return review::view(review, summon, page.error.as_deref(), ctx);
    }
    let back_to_commands = page.palette_return.is_some();
    let back_to_search = page.lookup.is_some() && page.draft.is_none() && page.recording.is_none();
    let mut rows = vec![
        KeyedView::new(
            "back",
            Button::new()
                .on_click(ctx.callback(move |_| {
                    Message::Keyboard(if back_to_commands {
                        Edit::Cancel
                    } else if back_to_search {
                        Edit::ResetLookup
                    } else {
                        Edit::Back
                    })
                }))
                .content(if back_to_commands {
                    "Back to commands"
                } else if back_to_search {
                    "Back to search"
                } else {
                    "Back to settings"
                }),
        ),
        page.heading(ctx),
    ];
    if let Some((action, input)) = &page.draft {
        let action = *action;
        let label = action.label();
        let recording = page.recording.is_some();
        let preview = Assignment::preview(action, input, shortcuts, summon);
        let assignment = preview
            .as_ref()
            .ok()
            .copied()
            .flatten()
            .filter(|_| !recording);
        let save = match assignment {
            Some(change) => {
                let (key, caption) = if change.owner.is_some() {
                    ("reassign", format!("Reassign {}", change.chord))
                } else {
                    ("save", "Save shortcut".to_owned())
                };
                KeyedView::new(
                    key,
                    Button::new()
                        .on_click(ctx.callback(move |_| Message::Keyboard(Edit::Save(change))))
                        .content(caption),
                )
            }
            None => KeyedView::new(
                "save",
                Button::new().is_enabled(false).content("Save shortcut"),
            ),
        };
        rows.extend([
            KeyedView::new("action", TextBlock::new().text(label).font_size(20.0)),
            KeyedView::new(
                "guide",
                TextBlock::new()
                    .text(if recording {
                        "Press a shortcut now. Esc cancels recording and keeps the current entry."
                    } else {
                        match action {
                        Target::Summon => "Choose a system-wide shortcut such as Ctrl+Alt+F8. Press it to bring this window forward or minimize it. The shortcut expires when this window closes.",
                        Target::Shortcut(_) => "Enter a shortcut such as Ctrl+Alt+Right or F8.",
                        }
                    })
                    .text_wrapping(TextWrapping::Wrap),
            ),
            KeyedView::new(
                "input",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        TextBox::new()
                            .automation_name(format!("Shortcut for {label}"))
                            .is_enabled(!recording)
                            .text(input)
                            .on_text_changed(
                                ctx.callback(move |text| Message::Keyboard(Edit::Text(action, text))),
                            ),
                        Button::new()
                            .grid_column(1)
                            .on_click(ctx.callback(move |_| Message::Keyboard(if recording {
                                Edit::StopRecording
                            } else {
                                Edit::Record(Some(action))
                            })))
                            .content(if recording { "Stop recording" } else { "Record shortcut" }),
                    )),
            ),
            KeyedView::new(
                "buttons",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .keyed_children({
                        let mut buttons = vec![
                            save,
                            KeyedView::new("clear", Button::new()
                                .is_enabled(!recording)
                                .on_click(ctx.callback(move |_| Message::Keyboard(Edit::Clear(action))))
                                .content("Clear shortcut")),
                        ];
                        if action != Target::Summon {
                            buttons.push(KeyedView::new("default", Button::new()
                                .is_enabled(!recording)
                                .on_click(ctx.callback(move |_| Message::Keyboard(Edit::Default(action))))
                                .content("Restore default")));
                        }
                        buttons.push(KeyedView::new("cancel", Button::new()
                            .on_click(ctx.callback(|_| Message::Keyboard(Edit::Cancel)))
                            .content("Cancel")));
                        buttons
                    }),
            ),
        ]);
        if let Some(notice) = assignment
            .and_then(|change| change.notice().or_else(|| page.replacement_notice(change)))
        {
            rows.push(KeyedView::new(
                "reassignment",
                TextBlock::new()
                    .text(notice)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if !recording
            && let Some(error) = page
                .error
                .clone()
                .or_else(|| preview.err().map(|e| e.to_string()))
        {
            rows.push(KeyedView::new(
                "error",
                TextBlock::new()
                    .text(error)
                    .text_wrapping(TextWrapping::Wrap)
                    .foreground(Color::rgb(255, 150, 130)),
            ));
        }
    } else {
        page.list_shortcuts(&mut rows, shortcuts, summon, show_search_help, ctx);
    }
    ScrollViewer::new().content(
        StackPanel::new()
            .margin(32.0)
            .max_width(660.0)
            .spacing(10.0)
            .keyed_children(rows),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_recognizes_aliases_and_rejects_invalid_or_global_keys_before_saving() {
        let keys = Shortcuts::default();
        let local = Target::Shortcut(Action::FocusRight);
        for input in ["", "  ", "alt + control + right"] {
            assert_eq!(
                Assignment::preview(local, input, &keys, None).unwrap(),
                None
            );
        }
        for invalid in ["F25", "Ctrl+V", "A", "Alt+F4", "Ctrl+Ctrl+F7"] {
            assert!(Assignment::preview(local, invalid, &keys, None).is_err());
        }
        let global = Some("Ctrl+Alt+F20".parse().unwrap());
        assert!(
            Assignment::preview(local, "Ctrl+Alt+F20", &keys, global)
                .unwrap_err()
                .to_string()
                .contains("Summon this window")
        );
        for blocked in ["F7", "Ctrl+Alt+F12", "Ctrl+Alt+Right"] {
            assert!(Assignment::preview(Target::Summon, blocked, &keys, None).is_err());
        }
        let free = Assignment::preview(local, "F7", &keys, global)
            .unwrap()
            .unwrap();
        assert_eq!(free.owner, None);
        assert!(free.notice().is_none());
        free.confirm("f7", &keys, global).unwrap();
    }

    #[test]
    fn direct_entry_resumes_only_the_same_draft_and_respects_pending_reviews() {
        let target = Target::Shortcut(Action::RenameTab);
        let mut page = KeyboardPage::default();
        assert!(page.can_select(target));
        page.draft = Some((target, "Ctrl+".into()));
        assert!(page.can_select(target));
        assert!(!page.can_select(Target::Shortcut(Action::RenamePane)));
        assert!(!page.can_select(Target::Summon));
        page.draft = None;
        page.file_ticket = Some(Arc::new(()));
        assert!(!page.can_select(target));
        page.file_ticket = None;
        page.review = Some(Arc::new(review::Review::defaults(Shortcuts::default())));
        assert!(!page.can_select(target));
    }

    #[test]
    fn transferring_a_default_can_be_reversed_after_restart() {
        let mut keys = Shortcuts::default();
        let target = Target::Shortcut(Action::FocusRight);
        let proposed = Assignment::preview(target, "Ctrl+Alt+Left", &keys, None)
            .unwrap()
            .unwrap();
        assert_eq!(proposed.owner, Some(Action::FocusLeft));
        let notice = proposed.notice().unwrap();
        assert!(notice.contains("Focus left") && notice.contains("Ctrl+Alt+Right"));
        proposed.confirm("control+alt+left", &keys, None).unwrap();
        keys.reassign(proposed.chord, proposed.owner.unwrap(), Action::FocusRight)
            .unwrap();
        let mut saved: Shortcuts =
            serde_json::from_value(serde_json::to_value(keys).unwrap()).unwrap();
        assert_eq!(saved.get(Action::FocusLeft.binding()), None);
        assert_eq!(saved.owner(proposed.previous.unwrap()), None);
        let restore = Assignment::preview(
            Target::Shortcut(Action::FocusLeft),
            "Ctrl+Alt+Left",
            &saved,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(restore.owner, Some(Action::FocusRight));
        saved
            .reassign(restore.chord, restore.owner.unwrap(), Action::FocusLeft)
            .unwrap();
        saved.restore(Action::FocusRight).unwrap();
        assert_eq!(serde_json::to_string(&saved).unwrap(), "{}");
    }

    #[test]
    fn stale_click_cannot_replace_an_unreviewed_shortcut() {
        let mut keys = Shortcuts::default();
        let target = Target::Shortcut(Action::CopyOneLine);
        let free = Assignment::preview(target, "F7", &keys, None)
            .unwrap()
            .unwrap();
        keys.set(Action::PasteOneLine, Some(free.chord)).unwrap();
        assert!(free.confirm("F7", &keys, None).is_err());
        let change = Assignment::preview(target, "F7", &keys, None)
            .unwrap()
            .unwrap();
        assert_eq!(change.owner, Some(Action::PasteOneLine));
        assert!(change.confirm("F8", &keys, None).is_err());
        keys.set(Action::CopyOneLine, Some("F6".parse().unwrap()))
            .unwrap();
        assert!(change.confirm("F7", &keys, None).is_err());
        keys.set(Action::CopyOneLine, None).unwrap();
        keys.reassign(free.chord, Action::PasteOneLine, Action::FocusLeft)
            .unwrap();
        assert!(change.confirm("F7", &keys, None).is_err());
        assert_eq!(keys.owner(free.chord), Some(Action::FocusLeft));
        assert_eq!(target.chord(&keys, None), None);
    }

    #[test]
    fn shortcut_search_uses_the_current_binding_and_its_label() {
        let mut shortcuts = Shortcuts::default();
        let matches =
            |query: &str, shortcuts: &Shortcuts| matches_any(&Query::new(query), shortcuts, None);
        assert!(matches("palette command", &shortcuts));
        assert!(matches("Ctrl+Shift+K", &shortcuts));
        shortcuts
            .set(Action::CommandPalette, Some("F7".parse().unwrap()))
            .unwrap();
        assert!(matches("palette f7", &shortcuts));
        assert!(matches("^keyboard$ cmdplt ^f7$ !close", &shortcuts));
        assert!(!matches("^keyboard$ cmdplt ^f70$", &shortcuts));
        assert!(!matches("Ctrl+Shift+K", &shortcuts));
    }

    #[test]
    fn global_hotkey_keywords_find_only_the_summon_editor() {
        let shortcuts = Shortcuts::default();
        for input in [
            "global shortcut",
            "hotkey",
            "keyboard system-wide",
            "restore minimize",
        ] {
            let query = Query::new(input);
            assert!(matches_any(&query, &shortcuts, None));
            assert_eq!(
                Target::all()
                    .filter(|target| target.matches(&query, "Unassigned"))
                    .count(),
                1
            );
        }
        assert!(!Target::Summon.matches(&Query::new("shortcut !global"), "Unassigned"));
    }

    #[test]
    fn summon_search_and_conflicts_follow_local_binding_changes() {
        let mut shortcuts = Shortcuts::default();
        let chord = Some("Ctrl+Shift+K".parse().unwrap());
        let local = Target::Shortcut(Action::CommandPalette);
        assert!(
            check_conflict(&shortcuts, chord, Target::Summon)
                .unwrap_err()
                .to_string()
                .contains("Command palette")
        );
        shortcuts.set(Action::CommandPalette, None).unwrap();
        check_conflict(&shortcuts, chord, Target::Summon).unwrap();
        let query = Query::new("summon Ctrl+Shift+K");
        assert!(matches_any(&query, &shortcuts, chord));
        assert!(!matches_any(&query, &shortcuts, None));
        shortcuts.restore(Action::CommandPalette).unwrap();
        assert!(
            check_conflict(&shortcuts, chord, local)
                .unwrap_err()
                .to_string()
                .contains("Summon this window")
        );
    }
}
