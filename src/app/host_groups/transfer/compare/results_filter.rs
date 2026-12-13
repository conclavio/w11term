use super::*;
use w11term::sftp::group_file_report::FileChange;

const SAVE_JSON: &str = "Save full report as JSON…";
const OPEN_BASELINE: &str = "Compare with saved report…";
const CLEAR_BASELINE: &str = "Clear saved baseline";
const LOCAL_TEXT: &str = "Compare with local text file…";
const CLEAR_TEXT: &str = "Clear local reference";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Show {
    All,
    Different,
    Matched,
    Mismatch,
    Changes,
    SavedChanges,
    Unverified,
    Unavailable,
}

impl Show {
    pub(super) fn available(self, report: &Report) -> bool {
        match self {
            Self::All | Self::Unavailable => true,
            Self::Different => report.pair.is_some() && report.verify.local_text.is_none(),
            Self::Matched | Self::Mismatch => report.verify.expected().is_some(),
            Self::Changes => report.history.is_some(),
            Self::SavedChanges | Self::Unverified => report.verify.saved.is_some(),
        }
    }

    fn includes(self, report: &Report, row: usize) -> bool {
        match self {
            Self::All => true,
            Self::Matched => report.matches_expected(row) == Some(true),
            Self::Mismatch => report.matches_expected(row) == Some(false),
            Self::Different => report.pair.is_some_and(|[first, _]| {
                report.rows[row].is_ok() && report.rows[row] != report.rows[first]
            }),
            Self::Changes => report.history.as_ref().is_some_and(|history| {
                matches!(
                    history.changes[row],
                    Change::Changed | Change::Recovered | Change::Lost
                )
            }),
            Self::SavedChanges => report.saved_change(row) == Some(FileChange::Changed),
            Self::Unverified => matches!(
                report.saved_change(row),
                Some(FileChange::Lost | FileChange::Recovered | FileChange::Unavailable)
            ),
            Self::Unavailable => report.rows[row].is_err(),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "All hosts",
            Self::Different => "Different from reference",
            Self::Matched => "Matches expected",
            Self::Mismatch => "Digest mismatch",
            Self::Changes => "Changed since first check",
            Self::SavedChanges => "Changed since saved report",
            Self::Unverified => "Unverified against saved report",
            Self::Unavailable => "Unavailable",
        }
    }
}

impl Report {
    pub(super) fn restore_selection(&mut self, previous: &Self) {
        // Row indices refer to the same reviewed panes for every check. Version
        // numbers can change if a file changes or a host becomes unavailable.
        if let Some([reference, other]) = previous.pair
            && self.pair.is_some()
            && self.rows[reference].is_ok()
        {
            let different =
                |row: usize| self.rows[row].is_ok() && self.rows[row] != self.rows[reference];
            if let Some(target) = Some(other)
                .filter(|row| different(*row))
                .or_else(|| (0..self.rows.len()).find(|row| different(*row)))
            {
                self.pair = Some([reference, target]);
            }
        }
        if previous.show.available(self) {
            self.show = previous.show;
        }
    }

    pub(super) fn visible(&self, row: usize) -> bool {
        self.show.includes(self, row)
    }

    pub(super) fn summary_view(
        &self,
        id: TabId,
        revision: u64,
        mode: Mode,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let choices = [
            Show::All,
            Show::Matched,
            Show::Mismatch,
            Show::Different,
            Show::Changes,
            Show::SavedChanges,
            Show::Unverified,
            Show::Unavailable,
        ]
        .into_iter()
        .filter(|show| show.available(self))
        .map(|show| {
            let count = (0..self.rows.len())
                .filter(|row| show.includes(self, *row))
                .count();
            let title = match (mode, show) {
                (Mode::Text, Show::Matched) => "Matches local file",
                (Mode::Text, Show::Mismatch) => "Different from local file",
                _ => show.label(),
            };
            (show, format!("{title} ({count})"))
        })
        .collect();
        let menu = View::component::<ResultsMenu>(MenuInput {
            id,
            revision,
            choices,
            current: self.show,
            local_text: self.verify.local_text.is_some(),
            baseline: (mode == Mode::Sha256).then_some(self.verify.saved.is_some()),
            can_export: !self.verify.pending(),
            sender: ctx.sender(),
        });
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                TextBlock::new()
                    .text(self.summary())
                    .text_wrapping(TextWrapping::Wrap)
                    .vertical_alignment(VerticalAlignment::Center),
                StackPanel::new().grid_column(1).children((menu,)),
            ))
    }
}

// Keep the native flyout and its callbacks alive across shell-output redraws.
#[derive(Clone)]
struct MenuInput {
    id: TabId,
    revision: u64,
    choices: Vec<(Show, String)>,
    current: Show,
    local_text: bool,
    baseline: Option<bool>,
    can_export: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.revision == other.revision
            && self.current == other.current
            && self.local_text == other.local_text
            && self.baseline == other.baseline
            && self.can_export == other.can_export
            && self.choices == other.choices
    }
}

struct ResultsMenu;

impl Component for ResultsMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let id = input.id;
        let revision = input.revision;
        let choices = input.choices.clone();
        let current = choices
            .iter()
            .find(|(choice, _)| *choice == input.current)
            .map_or("All hosts", |(_, label)| label);
        let items = input
            .choices
            .iter()
            .map(|(choice, label)| MenuItem::item(choice.label(), label.clone()))
            .chain([MenuItem::separator("filter-end")])
            .chain(
                input
                    .baseline
                    .is_none()
                    .then(|| command_menu_item("local-text", LOCAL_TEXT, input.can_export)),
            )
            .chain(
                input
                    .local_text
                    .then(|| command_menu_item("clear-text", CLEAR_TEXT, input.can_export)),
            )
            .chain(
                input
                    .baseline
                    .map(|_| command_menu_item("compare-saved", OPEN_BASELINE, input.can_export)),
            )
            .chain(
                (input.baseline == Some(true))
                    .then(|| command_menu_item("clear-saved", CLEAR_BASELINE, input.can_export)),
            )
            .chain([command_menu_item("save-json", SAVE_JSON, input.can_export)]);
        Button::new()
            .automation_name("Show comparison results")
            .content(format!("{current}  ▾"))
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    if label == LOCAL_TEXT {
                        return message(
                            id,
                            revision,
                            Action::Verify(verification::Action::PickText),
                        );
                    }
                    if label == CLEAR_TEXT {
                        return message(
                            id,
                            revision,
                            Action::Verify(verification::Action::ClearText),
                        );
                    }
                    if label == OPEN_BASELINE {
                        return message(
                            id,
                            revision,
                            Action::Verify(verification::Action::PickSaved),
                        );
                    }
                    if label == CLEAR_BASELINE {
                        return message(
                            id,
                            revision,
                            Action::Verify(verification::Action::ClearSaved),
                        );
                    }
                    if label == SAVE_JSON {
                        return message(id, revision, Action::SaveJson);
                    }
                    choices
                        .iter()
                        .find(|(_, text)| *text == label)
                        .map_or(Message::ControlIdle, |(show, _)| {
                            message(id, revision, Action::Show(*show))
                        })
                }),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(values: &[&str]) -> Report {
        Report::from_reads(
            values
                .iter()
                .map(|&value| {
                    if value == "-" {
                        Err("unavailable".into())
                    } else {
                        Ok(value.into())
                    }
                })
                .collect(),
        )
    }

    fn visible(report: &Report) -> Vec<usize> {
        (0..report.rows.len())
            .filter(|row| report.visible(*row))
            .collect()
    }

    #[test]
    fn differences_follow_the_selected_host_across_version_renumbering() {
        let mut first = check(&["a", "a", "b", "-"]);
        first.show = Show::Different;
        assert_eq!(visible(&first), [2]);
        first.select(0, 2);
        assert_eq!(visible(&first), [0, 1]);
        let mut second = check(&["b", "a", "b", "c"]);
        second.restore_selection(&first);
        assert_eq!(second.pair, Some([2, 1]));
        assert_eq!(visible(&second), [1, 3]);
        let mut third = check(&["b", "b", "b", "b"]);
        third.restore_selection(&second);
        assert_eq!(third.show, Show::All);
        assert_eq!(visible(&third), [0, 1, 2, 3]);
    }

    #[test]
    fn lost_and_recovered_files_are_changes_but_persistent_failures_are_not() {
        let first = check(&["a", "a", "a", "-", "-"]);
        let mut second = check(&["a", "b", "-", "c", "-"]).compare_to_first(Some(first.baseline()));
        second.show = Show::Changes;
        assert_eq!(visible(&second), [1, 2, 3]);
        second.show = Show::Unavailable;
        assert_eq!(visible(&second), [2, 4]);
        assert_eq!(
            second.summary(),
            "3 versions across 3 files · 2 unavailable"
        );
    }
}
