//! Inspect a shortcut without changing the text search or triggering its action.
use super::*;

pub(super) enum Lookup {
    Key { chord: Chord, filter: String },
    Unavailable(String),
}

impl Lookup {
    pub(super) fn new(label: anyhow::Result<String>) -> Self {
        match label.and_then(|text| text.parse()) {
            Ok(chord) => Self::Key {
                chord,
                filter: String::new(),
            },
            Err(error) => Self::Unavailable(error.to_string()),
        }
    }
}

fn owner(chord: Chord, shortcuts: &Shortcuts, summon: Option<Chord>) -> Option<Target> {
    if Some(chord) == summon {
        Some(Target::Summon)
    } else {
        shortcuts.owner(chord).map(Target::Shortcut)
    }
}

fn eligible(action: Target, chord: Chord) -> bool {
    action != Target::Summon || chord.validate_summon().is_ok()
}

impl KeyboardPage {
    pub(super) fn filter_list(&mut self, source: Option<Chord>, text: String) {
        if self.draft.is_some() {
            return;
        }
        match (&mut self.lookup, source) {
            (None, None) => self.filter = text,
            (Some(Lookup::Key { chord, filter }), Some(key)) if *chord == key => *filter = text,
            _ => {}
        }
    }

    pub(super) fn choose_action(
        &mut self,
        action: Target,
        key: Chord,
        shortcuts: &Shortcuts,
        summon: Option<Chord>,
    ) {
        if self.draft.is_none()
            && matches!(self.lookup, Some(Lookup::Key { chord, .. }) if chord == key)
            && owner(key, shortcuts, summon).is_none()
            && eligible(action, key)
        {
            self.draft = Some((action, key.to_string()));
            self.error = None;
        }
    }

    pub(super) fn replacement_notice(&self, change: Assignment) -> Option<String> {
        if !matches!(self.lookup, Some(Lookup::Key { chord, .. }) if chord == change.chord) {
            return None;
        }
        Some(format!(
            "Saving {} will replace {} for {}.",
            change.chord,
            change.previous?,
            change.target.label()
        ))
    }

    pub(super) fn heading(&self, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        let heading = TextBlock::new().text("Keyboard").font_size(26.0);
        if self.draft.is_some() {
            return KeyedView::new("heading", heading);
        }
        let recording = self.recording.is_some();
        KeyedView::new(
            "list-heading",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    heading,
                    Button::new()
                        .grid_column(1)
                        .on_click(ctx.callback(move |_| {
                            Message::Keyboard(if recording {
                                Edit::StopRecording
                            } else {
                                Edit::Record(None)
                            })
                        }))
                        .content(if recording {
                            "Stop listening"
                        } else {
                            "Find by key"
                        }),
                )),
        )
    }

    pub(super) fn list_shortcuts(
        &self,
        rows: &mut Vec<KeyedView>,
        shortcuts: &Shortcuts,
        summon: Option<Chord>,
        show_search_help: bool,
        ctx: &ViewContext<TerminalApp>,
    ) {
        if self.recording.is_some() {
            rows.push(KeyedView::new(
                "listening",
                TextBlock::new()
                    .text("Press a shortcut to find its action. Esc cancels.")
                    .text_wrapping(TextWrapping::Wrap),
            ));
            return;
        }
        if let Some(status) = &self.file_status {
            rows.push(KeyedView::new(
                "shortcut-file-status",
                TextBlock::new()
                    .text(status)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if let Some(error) = &self.error {
            rows.push(KeyedView::new(
                "lookup-error",
                TextBlock::new()
                    .text(error)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        let (available, filter) = match &self.lookup {
            None => (None, &self.filter),
            Some(Lookup::Unavailable(reason)) => {
                rows.push(KeyedView::new(
                    "unavailable",
                    TextBlock::new()
                        .text(reason)
                        .text_wrapping(TextWrapping::Wrap),
                ));
                return;
            }
            Some(Lookup::Key { chord, filter }) => {
                if let Some(action) = owner(*chord, shortcuts, summon) {
                    rows.push(action_row(action, chord.to_string(), None, None, ctx));
                    return;
                }
                rows.push(KeyedView::new(
                    "available",
                    TextBlock::new()
                        .text(format!(
                            "{chord} is unassigned. Choose an action to preview the change."
                        ))
                        .text_wrapping(TextWrapping::Wrap),
                ));
                (Some(*chord), filter)
            }
        };
        let query = Query::new(filter);
        rows.push(KeyedView::new(
            if available.is_some() {
                "assignment-filter"
            } else {
                "filter"
            },
            settings_search::search_with_help(
                TextBox::new()
                    .automation_name("Search keyboard shortcuts")
                    .placeholder_text("Search by action or shortcut")
                    .text(filter)
                    .on_text_changed(
                        ctx.callback(move |text| Message::Keyboard(Edit::Filter(available, text))),
                    ),
                show_search_help,
                None,
                ctx,
            ),
        ));
        if available.is_none() {
            let changes = customized::changes(shortcuts);
            rows.push(self.customized_controls(changes.len(), ctx));
            if self.customized_only {
                let start = rows.len();
                for change in changes.iter().filter(|change| change.matches(&query)) {
                    rows.push(action_row(
                        Target::Shortcut(change.action),
                        change.current_label(),
                        None,
                        Some(change.proposed_label()),
                        ctx,
                    ));
                }
                if rows.len() == start {
                    let message = if changes.is_empty() {
                        "All saved keyboard shortcuts use their defaults."
                    } else {
                        "No customized shortcuts match this search."
                    };
                    rows.push(KeyedView::new(
                        "no-customized",
                        TextBlock::new().text(message),
                    ));
                }
                return;
            }
        }
        let first_result = rows.len();
        for action in Target::all() {
            let current = action.caption(shortcuts, summon);
            if action.matches(&query, &current) && available.is_none_or(|key| eligible(action, key))
            {
                rows.push(action_row(action, current, available, None, ctx));
            }
        }
        if rows.len() == first_result {
            rows.push(KeyedView::new(
                "no-results",
                TextBlock::new().text("No keyboard shortcuts match this search."),
            ));
        }
    }
}

fn action_row(
    action: Target,
    current: String,
    available: Option<Chord>,
    default: Option<String>,
    ctx: &ViewContext<TerminalApp>,
) -> KeyedView {
    let (name, caption) = match available {
        Some(key) => (
            format!("Assign {key} to {}", action.label()),
            format!("Use {key}"),
        ),
        None => (format!("Edit {}", action.label()), "Edit…".to_owned()),
    };
    let label = TextBlock::new()
        .text(action.label())
        .text_wrapping(TextWrapping::Wrap);
    let details: View = match default {
        Some(key) => StackPanel::new()
            .vertical_alignment(VerticalAlignment::Center)
            .children((
                label,
                TextBlock::new()
                    .text(format!("Default  {key}"))
                    .font_size(12.0)
                    .opacity(0.78),
            )),
        None => label.vertical_alignment(VerticalAlignment::Center).into(),
    };
    KeyedView::new(
        action.id(),
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(16.0)
            .children((
                details,
                TextBlock::new()
                    .grid_column(1)
                    .text(current)
                    .vertical_alignment(VerticalAlignment::Center),
                Button::new()
                    .grid_column(2)
                    .automation_name(name)
                    .on_click(ctx.callback(move |_| {
                        Message::Keyboard(match available {
                            Some(key) => Edit::Assign(action, key),
                            None => Edit::Select(action),
                        })
                    }))
                    .content(caption),
            )),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_tracks_the_current_owner_and_rejects_unavailable_keys() {
        let mut shortcuts = Shortcuts::default();
        let key = "Ctrl+Alt+Right".parse().unwrap();
        assert_eq!(
            owner(key, &shortcuts, None),
            Some(Target::Shortcut(Action::FocusRight))
        );
        shortcuts
            .set(Action::FocusRight, Some("F17".parse().unwrap()))
            .unwrap();
        assert_eq!(owner("F7".parse().unwrap(), &shortcuts, None), None);
        assert_eq!(owner(key, &shortcuts, None), None);
        assert_eq!(owner(key, &shortcuts, Some(key)), Some(Target::Summon));
        assert!(
            matches!(Lookup::new(Ok("F11".to_owned())), Lookup::Unavailable(reason) if reason.contains("F11"))
        );
        assert!(matches!(
            Lookup::new(Err(anyhow::anyhow!("Not supported"))),
            Lookup::Unavailable(_)
        ));
    }

    #[test]
    fn choosing_an_available_key_preserves_both_filters_and_only_prepares_a_draft() {
        let shortcuts = Shortcuts::default();
        let key = "F7".parse().unwrap();
        let mut page = KeyboardPage {
            filter: "pane".into(),
            lookup: Some(Lookup::new(Ok("F7".into()))),
            ..KeyboardPage::default()
        };
        page.filter_list(Some(key), "focus right".into());
        page.filter_list(None, "stale".into());
        assert_eq!(page.filter, "pane");
        assert!(
            matches!(&page.lookup, Some(Lookup::Key { filter, .. }) if filter == "focus right")
        );
        page.choose_action(Target::Summon, key, &shortcuts, None);
        assert!(page.draft.is_none());
        let action = Target::Shortcut(Action::FocusRight);
        page.choose_action(action, key, &shortcuts, None);
        assert_eq!(page.draft, Some((action, "F7".into())));
        assert_eq!(shortcuts.owner(key), None);
        let change = Assignment::preview(action, "F7", &shortcuts, None)
            .unwrap()
            .unwrap();
        assert!(
            page.replacement_notice(change)
                .unwrap()
                .contains("Ctrl+Alt+Right")
        );
        page.draft = None;
        page.lookup = None;
        page.filter_list(Some(key), "late".into());
        assert_eq!(page.filter, "pane");
    }

    #[test]
    fn delayed_use_key_cannot_open_a_draft_for_another_or_newly_claimed_combination() {
        let mut shortcuts = Shortcuts::default();
        let key = "Ctrl+Alt+F20".parse().unwrap();
        let action = Target::Shortcut(Action::PasteOneLine);
        let mut page = KeyboardPage {
            lookup: Some(Lookup::new(Ok("Ctrl+Alt+F20".into()))),
            ..KeyboardPage::default()
        };
        page.choose_action(action, "F8".parse().unwrap(), &shortcuts, None);
        page.choose_action(action, key, &shortcuts, Some(key));
        shortcuts.set(Action::CopyOneLine, Some(key)).unwrap();
        page.choose_action(action, key, &shortcuts, None);
        assert!(page.draft.is_none());
        shortcuts.set(Action::CopyOneLine, None).unwrap();
        page.choose_action(Target::Summon, key, &shortcuts, None);
        assert_eq!(page.draft, Some((Target::Summon, "Ctrl+Alt+F20".into())));
    }
}
