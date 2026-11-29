use super::{CommandId, Row};
use std::{
    collections::VecDeque,
    mem::{Discriminant, discriminant},
};

const LIMIT: usize = 6;

#[derive(Default)]
pub(in crate::app) struct RecentActions(VecDeque<RecentAction>);

struct RecentAction {
    kind: Discriminant<CommandId>,
    label: String,
}

impl RecentAction {
    fn matches(&self, row: &Row) -> bool {
        self.kind == discriminant(&row.id) && self.label == row.label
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
        self.0.retain(|action| !action.matches(row));
        // The window's live rows supply the current target when this action is run again.
        self.0.push_front(RecentAction {
            kind: discriminant(&row.id),
            label: row.label.clone(),
        });
        self.0.truncate(LIMIT);
    }

    pub(super) fn promote(&self, rows: &mut [Row]) {
        let mut start = 0;
        for action in &self.0 {
            if let Some(index) = action.enabled_index(&rows[start..]) {
                rows[start..=start + index].rotate_right(1);
                start += 1;
            }
        }
    }

    pub(super) fn visible_count(&self, rows: &[Row]) -> usize {
        self.0
            .iter()
            .filter(|action| action.enabled_index(rows).is_some())
            .count()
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
        recent.promote(&mut rows);
        assert_eq!(recent.visible_count(&rows), 2);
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
        recent.promote(&mut rows);
        assert_eq!(recent.visible_count(&rows), 0);
        assert_eq!(rows[0].label, "Command reference");

        let mut rows = [
            menu("Command reference"),
            rename(2, true),
            rename(3, true),
            menu("Action 1"),
        ];
        recent.promote(&mut rows);
        assert_eq!(recent.visible_count(&rows), 1);
        assert_eq!(rows[0].label, "Action 1");
        assert_eq!(rows[1].label, "Command reference");
    }
}
