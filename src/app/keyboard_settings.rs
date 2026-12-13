use super::*;
use settings_search::Query;
use w11term::shortcuts::{Action, BINDINGS, Chord, Shortcuts};

pub(super) const SUMMON_SETUP: &str = "Set global shortcut to summon this window…";

#[derive(Clone, Copy, PartialEq, Eq)]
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

fn check_conflict(
    shortcuts: &Shortcuts,
    summon: Option<Chord>,
    editing: Target,
) -> anyhow::Result<()> {
    if let Some(chord) = summon
        && let Some(other) = BINDINGS.iter().find(|b| shortcuts.get(b) == Some(chord))
    {
        let label = if editing == Target::Summon {
            other.label
        } else {
            Target::Summon.label()
        };
        anyhow::bail!(
            "{chord} is already assigned to {label}. Clear or change that shortcut first."
        );
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct KeyboardPage {
    filter: String,
    draft: Option<(Target, String)>,
    error: Option<String>,
}
pub enum Edit {
    Show,
    Back,
    Filter(String),
    Select(Target),
    Text(Target, String),
    Save(Target),
    Clear(Target),
    Default(Target),
    Cancel,
}

impl TerminalApp {
    pub(super) fn can_edit_summon(&self) -> bool {
        self.tabs.entries().iter().all(|tab| match &tab.value.page {
            Page::Settings(Some(SettingsEditor::Keyboard(page))) => page
                .draft
                .as_ref()
                .is_none_or(|(target, _)| *target == Target::Summon),
            Page::Settings(Some(_)) => false,
            _ => true,
        })
    }

    pub(super) fn edit_summon(&mut self, context: &ComponentContext<Self>) {
        if !self.can_edit_summon() {
            return;
        }
        self.refresh_profiles();
        self.show_settings(context);
        self.edit_keyboard(Edit::Select(Target::Summon));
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
            let warning = format!("Window shortcut unavailable. {error}");
            self.window_error = Some(match self.window_error.take() {
                Some(previous) => format!("{previous} · {warning}"),
                None => warning,
            });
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
        match edit {
            // Direct palette entry must not carry an unrelated Settings
            // search into a newly opened keyboard list.
            Edit::Select(Target::Summon) if page.is_none() => {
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
        if let Edit::Filter(filter) = edit {
            if page.draft.is_none() {
                page.filter = filter;
            }
            return;
        }
        let mut appearance = self.appearance.read().unwrap().clone();
        let action = match edit {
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
                page.draft = None;
                page.error = None;
                return;
            }
            Edit::Save(action) | Edit::Clear(action) | Edit::Default(action) => action,
            Edit::Show | Edit::Back | Edit::Filter(_) => unreachable!(),
        };
        let Some((current, input)) = &page.draft else {
            return;
        };
        if *current != action {
            return;
        }
        let previous = appearance.clone();
        let result = (|| -> anyhow::Result<_> {
            let desired = match edit {
                Edit::Save(_) => Some(input.parse()?),
                Edit::Clear(_) | Edit::Default(_) => None,
                _ => unreachable!(),
            };
            let Target::Shortcut(local) = action else {
                check_conflict(&appearance.shortcuts, desired, action)?;
                self.keyboard.set_summon_chord(desired)?;
                return Ok(None);
            };
            if matches!(edit, Edit::Default(_)) {
                appearance.shortcuts.restore(local)?;
            } else {
                appearance.shortcuts.set(local, desired)?;
            }
            check_conflict(&appearance.shortcuts, self.keyboard.summon_chord(), action)?;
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
    let mut rows = vec![
        KeyedView::new(
            "back",
            Button::new()
                .on_click(ctx.callback(|_| Message::Keyboard(Edit::Back)))
                .content("Back to settings"),
        ),
        KeyedView::new("heading", TextBlock::new().text("Keyboard").font_size(26.0)),
    ];
    if let Some((action, input)) = &page.draft {
        let action = *action;
        let label = action.label();
        let current = action
            .chord(shortcuts, summon)
            .map_or_else(String::new, String::from);
        let changed = !input.trim().is_empty() && !input.trim().eq_ignore_ascii_case(&current);
        rows.extend([
            KeyedView::new("action", TextBlock::new().text(label).font_size(20.0)),
            KeyedView::new(
                "guide",
                TextBlock::new()
                    .text(match action {
                        Target::Summon => "Choose a system-wide shortcut such as Ctrl+Alt+F8. Press it to bring this window forward or minimize it. The shortcut expires when this window closes.",
                        Target::Shortcut(_) => "Enter a shortcut such as Ctrl+Alt+Right or F8.",
                    })
                    .text_wrapping(TextWrapping::Wrap),
            ),
            KeyedView::new(
                "input",
                TextBox::new()
                    .automation_name(format!("Shortcut for {label}"))
                    .width(320.0)
                    .text(input)
                    .on_text_changed(
                        ctx.callback(move |text| Message::Keyboard(Edit::Text(action, text))),
                    ),
            ),
            KeyedView::new(
                "buttons",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .keyed_children({
                        let mut buttons = vec![
                            KeyedView::new("save", Button::new()
                                .is_enabled(changed)
                                .on_click(ctx.callback(move |_| Message::Keyboard(Edit::Save(action))))
                                .content("Save shortcut")),
                            KeyedView::new("clear", Button::new()
                                .on_click(ctx.callback(move |_| Message::Keyboard(Edit::Clear(action))))
                                .content("Clear shortcut")),
                        ];
                        if action != Target::Summon {
                            buttons.push(KeyedView::new("default", Button::new()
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
        if let Some(error) = &page.error {
            rows.push(KeyedView::new(
                "error",
                TextBlock::new()
                    .text(error)
                    .text_wrapping(TextWrapping::Wrap)
                    .foreground(Color::rgb(255, 150, 130)),
            ));
        }
    } else {
        let query = Query::new(&page.filter);
        rows.push(KeyedView::new(
            "filter",
            settings_search::search_with_help(
                TextBox::new()
                    .automation_name("Search keyboard shortcuts")
                    .placeholder_text("Search by action or shortcut")
                    .text(&page.filter)
                    .on_text_changed(
                        ctx.callback(|filter| Message::Keyboard(Edit::Filter(filter))),
                    ),
                show_search_help,
                None,
                ctx,
            ),
        ));
        let first_result = rows.len();
        for action in Target::all() {
            let current = action.caption(shortcuts, summon);
            if !action.matches(&query, &current) {
                continue;
            }
            rows.push(KeyedView::new(
                action.id(),
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(16.0)
                    .children((
                        TextBlock::new()
                            .text(action.label())
                            .vertical_alignment(VerticalAlignment::Center),
                        TextBlock::new()
                            .grid_column(1)
                            .text(current)
                            .vertical_alignment(VerticalAlignment::Center),
                        Button::new()
                            .grid_column(2)
                            .automation_name(format!("Edit {}", action.label()))
                            .on_click(
                                ctx.callback(move |_| Message::Keyboard(Edit::Select(action))),
                            )
                            .content("Edit…"),
                    )),
            ));
        }
        if rows.len() == first_result {
            rows.push(KeyedView::new(
                "no-results",
                TextBlock::new().text("No keyboard shortcuts match this search."),
            ));
        }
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
