//! Check sets are local recipes. Choose the destination from the live SSH pane.
use super::*;
use w11term::saved_check_sets::{CheckSet, Library};

fn row(origin: clipboard_paste::Origin, set: &Arc<CheckSet>, capacity: usize) -> Row {
    let n = set.commands.len();
    Row {
        id: CommandId::ReviewCheckSet(origin, set.clone()),
        label: format!("Review SSH check set · {}", set.name),
        chord: if n == 1 {
            "1 check".into()
        } else {
            format!("{n} checks")
        },
        enabled: n <= capacity,
    }
}

fn confirm(path: &std::path::Path, selected: &CheckSet) -> anyhow::Result<()> {
    anyhow::ensure!(
        Library::load(path)?.entries().contains(selected),
        "This check set changed. Open the palette again to review the current version."
    );
    Ok(())
}

impl TerminalApp {
    pub(in crate::app) fn reload_palette_check_sets(&mut self) {
        self.palette_check_sets.clear();
        if !self.saved_command_origin().is_some_and(|origin| {
            self.suggestion_source(Some((origin.pane, origin.connection)))
                .is_some()
        }) {
            return;
        }
        // Read once on open. Query edits and keyboard navigation use the
        // same snapshot, then activation compares the full ordered set.
        match Library::path().and_then(|path| Library::load(&path)) {
            Ok(library) => self
                .palette_check_sets
                .extend(library.entries().iter().cloned().map(Arc::new)),
            Err(error) => log::warn!("Could not load SSH check sets for the palette: {error}"),
        }
    }

    pub(super) fn add_palette_check_sets(
        &self,
        origin: clipboard_paste::Origin,
        rows: &mut Vec<Row>,
    ) {
        if self.palette_check_sets.is_empty() || self.saved_command_origin() != Some(origin) {
            return;
        }
        let capacity = (1..=w11term::ssh::ReviewedCheck::MAX_GROUP)
            .rev()
            .find(|&n| self.new_checks_problem(origin, n).is_none())
            .unwrap_or(0);
        rows.extend(
            self.palette_check_sets
                .iter()
                .map(|set| row(origin, set, capacity)),
        );
    }

    pub(super) fn review_palette_check_set(
        &mut self,
        origin: clipboard_paste::Origin,
        set: &CheckSet,
        ctx: &ComponentContext<Self>,
    ) {
        if let Err(error) = Library::path().and_then(|path| confirm(&path, set)) {
            self.window_error = Some(format!("{error:#}"));
            return;
        }
        self.review_saved_checks(origin, &set.commands, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> CheckSet {
        CheckSet {
            name: "Service pair".into(),
            commands: vec![
                "systemctl status {{unit}}".into(),
                "journalctl -u {{unit}}".into(),
            ],
        }
    }

    #[test]
    fn palette_matches_set_names_without_searching_or_displaying_commands() {
        let origin = clipboard_paste::Origin {
            pane: 1,
            group: 2,
            connection: 3,
        };
        let set = Arc::new(pair());
        let rows = || vec![row(origin, &set, 2)];
        for query in [r"^service\ pair$", "srvpair", "ssh check set"] {
            let result = filter_commands(rows(), query);
            assert_eq!(result.len(), 1);
            let found = &result[0];
            assert!(found.enabled);
            assert_eq!(found.label, "Review SSH check set · Service pair");
            assert_eq!(found.chord, "2 checks");
            assert_eq!(found.id, CommandId::ReviewCheckSet(origin, set.clone()));
        }
        assert!(filter_commands(rows(), "journalctl").is_empty());
        assert!(!row(origin, &set, 1).enabled);
    }

    #[test]
    fn palette_rechecks_the_selected_set_including_order_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sets.json");
        let selected = pair();
        Library::update(&path, None, Some(selected.clone())).unwrap();
        let mut changed = selected.clone();
        changed.commands.reverse();
        confirm(&path, &selected).unwrap();
        Library::update(&path, Some(&selected), Some(changed.clone())).unwrap();
        assert!(confirm(&path, &selected).is_err());
        confirm(&path, &changed).unwrap();
        Library::update(&path, Some(&changed), None).unwrap();
        assert!(confirm(&path, &changed).is_err());
    }
}
