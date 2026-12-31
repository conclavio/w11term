use super::{CommandId, Row};
use std::{
    collections::VecDeque,
    mem::{Discriminant, discriminant},
};
use w11term::palette_pins::Kind;

const LIMIT: usize = 6;

#[derive(Default)]
pub(in crate::app) struct RecentActions(VecDeque<RecentAction>);

enum RecentAction {
    Toggle((Kind, &'static str)),
    Label {
        kind: Discriminant<CommandId>,
        label: String,
    },
}

impl RecentAction {
    fn matches(&self, row: &Row) -> bool {
        match self {
            Self::Toggle(identity) => row.toggle_identity() == Some(*identity),
            Self::Label { kind, label } => *kind == discriminant(&row.id) && *label == row.label,
        }
    }

    fn enabled_index(&self, rows: &[Row]) -> Option<usize> {
        let mut matches = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.enabled && self.matches(row));
        let (index, _) = matches.next()?;
        matches.next().is_none().then_some(index)
    }
}

impl RecentActions {
    pub(in crate::app) fn record(&mut self, row: &Row) {
        if matches!(
            row.id,
            CommandId::ResumeDraft(..) | CommandId::ResumeCommandDraft(..)
        ) {
            return;
        }
        self.0.retain(|action| !action.matches(row));
        // The window's live rows supply the current target when this action is run again.
        let action = if let Some(identity) = row.toggle_identity() {
            RecentAction::Toggle(identity)
        } else {
            RecentAction::Label {
                kind: discriminant(&row.id),
                label: row.label.clone(),
            }
        };
        self.0.push_front(action);
        self.0.truncate(LIMIT);
    }

    pub(super) fn resolved(&self, rows: &[Row]) -> Vec<CommandId> {
        self.0
            .iter()
            .filter_map(|action| action.enabled_index(rows))
            .map(|index| rows[index].id.clone())
            .collect()
    }

    pub(super) fn promote(&self, rows: &mut [Row]) -> usize {
        let mut start = 0;
        for action in &self.0 {
            if let Some(index) = action.enabled_index(&rows[start..]) {
                rows[start..=start + index].rotate_right(1);
                start += 1;
            }
        }
        start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rename(pane: u64, enabled: bool) -> Row {
        Row {
            id: CommandId::RenamePane(Some((pane, 1))),
            label: "Rename pane…".into(),
            chord: String::new(),
            enabled,
        }
    }

    fn menu(label: &str) -> Row {
        Row {
            id: CommandId::Menu(label.into()),
            label: label.into(),
            chord: String::new(),
            enabled: true,
        }
    }

    #[test]
    fn promotes_distinct_recent_actions_using_the_current_target() {
        let mut recent = RecentActions::default();
        recent.record(&rename(1, true));
        recent.record(&menu("Settings"));
        recent.record(&rename(2, true));
        let mut rows = [menu("Command reference"), menu("Settings"), rename(3, true)];
        assert_eq!(recent.promote(&mut rows), 2);
        assert_eq!(rows[0].id, CommandId::RenamePane(Some((3, 1))));
        assert_eq!(rows[1].label, "Settings");
        assert_eq!(rows[2].label, "Command reference");
    }

    #[test]
    fn skips_disabled_and_ambiguous_rows_and_bounds_recency() {
        let mut recent = RecentActions::default();
        for index in 0..LIMIT {
            recent.record(&menu(&format!("Action {index}")));
        }
        recent.record(&rename(1, true));

        let mut rows = [
            menu("Command reference"),
            menu("Action 0"),
            rename(2, false),
        ];
        assert_eq!(recent.promote(&mut rows), 0);
        assert_eq!(rows[0].label, "Command reference");

        let mut rows = [
            menu("Command reference"),
            rename(2, true),
            rename(3, true),
            menu("Action 1"),
        ];
        assert_eq!(recent.promote(&mut rows), 1);
        assert_eq!(rows[0].label, "Action 1");
        assert_eq!(rows[1].label, "Command reference");
    }

    #[test]
    fn stateful_recents_follow_menu_and_shortcut_state_without_duplicate_history() {
        use super::super::Shortcut;

        let shortcut = |shortcut, label: &str| Row {
            id: CommandId::Shortcut(shortcut),
            ..menu(label)
        };
        let mut recent = RecentActions::default();
        recent.record(&menu("Mute: Off"));
        recent.record(&shortcut(Shortcut::Fullscreen, "Fullscreen: Off"));
        recent.record(&shortcut(Shortcut::FocusMode, "Enter focus mode"));
        recent.record(&shortcut(
            Shortcut::ToggleTabSidebar,
            "Show tab sidebar in wide windows",
        ));
        recent.record(&shortcut(Shortcut::ToggleTabSidebar, "Hide tab sidebar"));
        recent.record(&menu("Settings: Off"));
        recent.record(&menu("Mute: On"));
        assert_eq!(recent.0.len(), 5);

        let mut rows = [
            menu("Settings: On"),
            shortcut(Shortcut::Fullscreen, "Fullscreen: On"),
            shortcut(Shortcut::FocusMode, "Exit focus mode"),
            shortcut(Shortcut::ToggleTabSidebar, "Show tab sidebar"),
            menu("Mute: Off"),
        ];
        assert_eq!(recent.promote(&mut rows), 4);
        assert_eq!(
            rows.map(|row| row.label),
            [
                "Mute: Off",
                "Show tab sidebar",
                "Exit focus mode",
                "Fullscreen: On",
                "Settings: On"
            ]
        );
    }
}
