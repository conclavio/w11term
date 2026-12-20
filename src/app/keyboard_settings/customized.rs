//! Compare effective assignments for the customized list and bulk reviews.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Change {
    pub(super) action: Action,
    current: Option<Chord>,
    proposed: Option<Chord>,
}

impl Change {
    pub(super) fn current_label(self) -> String {
        self.current
            .map_or_else(|| "Unassigned".into(), String::from)
    }

    pub(super) fn proposed_label(self) -> String {
        self.proposed
            .map_or_else(|| "Unassigned".into(), String::from)
    }

    pub(super) fn matches(&self, query: &Query) -> bool {
        query.shortcut(
            self.action.binding().label,
            &self.current_label(),
            &self.proposed_label(),
        )
    }
}

pub(super) fn changes(shortcuts: &Shortcuts) -> Vec<Change> {
    between(shortcuts, &Shortcuts::default())
}

pub(super) fn between(shortcuts: &Shortcuts, target: &Shortcuts) -> Vec<Change> {
    // An override made in an older version can displace another action's
    // new default even when there is no explicit entry for that action.
    BINDINGS
        .iter()
        .filter_map(|binding| {
            let current = shortcuts.get(binding);
            let proposed = target.get(binding);
            (current != proposed).then_some(Change {
                action: binding.action,
                current,
                proposed,
            })
        })
        .collect()
}

impl KeyboardPage {
    pub(super) fn customized_controls(
        &self,
        count: usize,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        KeyedView::new(
            "customized",
            Grid::new()
                .columns([
                    GridLength::STAR,
                    GridLength::Auto,
                    GridLength::Auto,
                    GridLength::Auto,
                ])
                .column_spacing(8.0)
                .children((
                    CheckBox::new()
                        .automation_name("Show customized shortcuts only")
                        .is_checked(self.customized_only)
                        .on_is_checked_changed(
                            ctx.callback(|checked| {
                                Message::Keyboard(Edit::CustomizedOnly(checked))
                            }),
                        )
                        .content(format!("Customized only ({count})")),
                    title_tools::button("Export keyboard shortcuts")
                        .grid_column(1)
                        .is_enabled(self.file_ticket.is_none())
                        .on_click(ctx.callback(|_| Message::KeyboardFile(transfer::Action::Export)))
                        .content(FontIcon::new().glyph("\u{e74e}"))
                        .tooltip_with(title_tools::below("Export keyboard shortcuts")),
                    title_tools::button("Import keyboard shortcuts")
                        .grid_column(2)
                        .is_enabled(self.file_ticket.is_none())
                        .on_click(ctx.callback(|_| Message::KeyboardFile(transfer::Action::Import)))
                        .content(FontIcon::new().glyph("\u{e8e5}"))
                        .tooltip_with(title_tools::below("Import keyboard shortcuts")),
                    Button::new()
                        .grid_column(3)
                        .is_enabled(count > 0 && self.file_ticket.is_none())
                        .on_click(ctx.callback(|_| Message::Keyboard(Edit::ReviewReset)))
                        .content("Review reset…"),
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_include_both_sides_of_reassignment_and_disappear_on_restore() {
        let mut keys = Shortcuts::default();
        assert!(changes(&keys).is_empty());
        let key = "Ctrl+Alt+Right".parse().unwrap();
        keys.reassign(key, Action::FocusRight, Action::CopyOneLine)
            .unwrap();
        let changed = changes(&keys);
        assert_eq!(changed.len(), 2);
        assert_eq!(changed[0].action, Action::FocusRight);
        assert_eq!(changed[0].current_label(), "Unassigned");
        assert_eq!(changed[0].proposed_label(), "Ctrl+Alt+Right");
        assert_eq!(changed[1].action, Action::CopyOneLine);
        assert_eq!(changed[1].current_label(), "Ctrl+Alt+Right");
        assert_eq!(changed[1].proposed_label(), "Unassigned");
        keys.reassign(key, Action::CopyOneLine, Action::FocusRight)
            .unwrap();
        assert!(changes(&keys).is_empty());
    }

    #[test]
    fn changed_search_matches_the_default_and_current_key_for_the_same_action() {
        let mut keys = Shortcuts::default();
        keys.set(Action::FocusRight, Some("F7".parse().unwrap()))
            .unwrap();
        let changed = changes(&keys);
        let change = changed.first().unwrap();
        for query in [
            "focus right",
            "^F7$",
            "^Ctrl+Alt+Right$",
            "fcsrt ^F7$ ^Ctrl+Alt+Right$",
        ] {
            assert!(change.matches(&Query::new(query)), "{query}");
        }
        for query in ["^F17$", "focus !^f7$", "focus !^ctrl+alt+right$"] {
            assert!(!change.matches(&Query::new(query)), "{query}");
        }
    }

    #[test]
    fn effective_changes_include_shadowed_defaults_and_ignore_unrecognized_entries() {
        let keys: Shortcuts = serde_json::from_str(
            r#"{"focus_right":"Ctrl+Shift+P","focus_left":"Ctrl+Alt+Left","future_action":"F9"}"#,
        )
        .unwrap();
        let changed = changes(&keys);
        assert_eq!(changed.len(), 2);
        assert!(
            changed
                .iter()
                .any(|item| item.action == Action::PanePicker && item.current.is_none())
        );
        assert!(changed.iter().any(|item| item.action == Action::FocusRight));
    }
}
