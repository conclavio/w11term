//! Select settled SSH exits in one Find pane query. A check belongs to the
//! original window, pane and exit, never to a row index or a later failure.
use super::*;
use std::sync::LazyLock;
use tokio::sync::Semaphore;

const PARALLEL_LOGINS: usize = 4;
static LOGINS: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(PARALLEL_LOGINS)));

#[derive(Default)]
pub(super) struct Batch {
    scope: Arc<()>,
    eligible: Vec<Recovery>,
    checked: Vec<Recovery>,
}

pub struct BatchChange {
    scope: Arc<()>,
    edit: Edit,
}

#[derive(Clone)]
enum Edit {
    Check(Recovery, bool),
    All(Vec<Recovery>),
    Clear,
    Submit(Vec<Recovery>),
}

impl Batch {
    pub(super) fn new(mode: Mode, matches: &[Choice]) -> Self {
        let mut batch = Self::default();
        batch.refresh(mode, matches);
        batch
    }

    pub(super) fn refresh(&mut self, mode: Mode, matches: &[Choice]) {
        self.eligible = matches
            .iter()
            .filter_map(|row| row.restart_target(mode))
            .collect();
        self.checked.retain(|item| self.eligible.contains(item));
    }

    pub(super) fn visible(&self) -> bool {
        self.eligible.len() > 1 || !self.checked.is_empty()
    }

    fn apply(&mut self, change: BatchChange) -> Vec<Recovery> {
        if !Arc::ptr_eq(&self.scope, &change.scope) {
            return Vec::new();
        }
        match change.edit {
            Edit::Check(item, checked) => {
                if checked {
                    if self.eligible.contains(&item) && !self.checked.contains(&item) {
                        self.checked.push(item);
                    }
                } else {
                    self.checked.retain(|entry| *entry != item);
                }
            }
            Edit::All(offered) => {
                // New results may have arrived after the operator clicked.
                self.checked = offered
                    .into_iter()
                    .filter(|item| self.eligible.contains(item))
                    .collect();
                self.scope = Arc::new(());
            }
            Edit::Clear => {
                self.checked.clear();
                self.scope = Arc::new(());
            }
            Edit::Submit(offered) => {
                // Intersect with checks that survived the last live refresh.
                // Never include a later selection in an earlier button click.
                let targets = offered
                    .into_iter()
                    .filter(|item| self.checked.contains(item))
                    .collect();
                self.checked.clear();
                self.scope = Arc::new(());
                return targets;
            }
        }
        Vec::new()
    }

    pub(super) fn checkbox(
        &self,
        row: &Choice,
        mode: Mode,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(item) = row.restart_target(mode).filter(|_| self.visible()) else {
            return View::empty();
        };
        let scope = self.scope.clone();
        CheckBox::new()
            .grid_column(2)
            .vertical_alignment(VerticalAlignment::Center)
            .min_width(0.0)
            .width(28.0)
            .automation_name(format!("Select SSH pane {} for reconnect", row.pane))
            .automation_help_text(&row.destination)
            .is_checked(self.checked.contains(&item))
            .on_is_checked_changed(ctx.callback(move |checked| {
                Message::PickerBatch(BatchChange {
                    scope: scope.clone(),
                    edit: Edit::Check(item, checked),
                })
            }))
            .tooltip_with(title_tools::below(format!(
                "Include in reconnect · {}",
                row.destination
            )))
    }

    pub(super) fn toolbar(&self, ctx: &ViewContext<TerminalApp>) -> View {
        if !self.visible() {
            return View::empty();
        }
        let button = |label: String, edit: Edit, enabled: bool, hint: String| {
            let scope = self.scope.clone();
            Button::new()
                .automation_name(&label)
                .is_enabled(enabled)
                .style(ButtonStyle::Subtle)
                .on_click(ctx.callback(move |_| {
                    Message::PickerBatch(BatchChange {
                        scope: scope.clone(),
                        edit: edit.clone(),
                    })
                }))
                .content(TextBlock::new().text(label))
                .tooltip_with(title_tools::below(hint))
        };
        let count = self.checked.len();
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(6.0)
            .children((
                if count == 0 {
                    button(
                        format!("Check all ({})", self.eligible.len()),
                        Edit::All(self.eligible.clone()),
                        true,
                        "Check every reconnectable shell in these results, across all pages".into(),
                    )
                } else {
                    button(
                        "Clear checks".into(),
                        Edit::Clear,
                        true,
                        "Uncheck all SSH panes in these results".into(),
                    )
                },
                button(
                    format!("Reconnect checked ({count})"),
                    Edit::Submit(self.checked.clone()),
                    count > 0,
                    format!("Start fresh sessions in the checked SSH panes, up to {PARALLEL_LOGINS} logins at a time"),
                ),
            ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn change_picker_batch(
        &mut self,
        change: BatchChange,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.picker.as_ref().is_some_and(|picker| {
            picker.mode == Mode::Focus && Arc::ptr_eq(&picker.batch.scope, &change.scope)
        }) {
            return;
        }
        self.refresh_window_pane_search(ctx);
        let Some(picker) = &mut self.picker else {
            return;
        };
        let targets = picker.batch.apply(change);
        if !targets.is_empty() {
            self.last_picker_reconnect = targets.iter().map(|target| target.pane).collect();
            for target in targets {
                self.dispatch_picker_recovery(target, Some(LOGINS.clone()), ctx);
            }
            self.show_reconnect_report();
        }
        self.focus_picker_input(0, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{recovery::Action, tests::row};
    use super::*;
    use w11term::events::SshConnectionPhase;

    fn shell(pane: u64) -> Choice {
        let mut entry = row(pane, "shell", "dev", "ops@host");
        entry.connection = Some(ssh_status::Status::new(
            SshConnectionPhase::Disconnected,
            None,
        ));
        entry.recovery = Some(Action::Restart(1));
        entry
    }

    impl Batch {
        fn offer(&self, edit: Edit) -> BatchChange {
            BatchChange {
                scope: self.scope.clone(),
                edit,
            }
        }
    }

    #[test]
    fn check_all_cannot_adopt_late_results_or_change_the_exit_being_restarted() {
        let mut rows = vec![shell(1), shell(2), shell(3), shell(4)];
        rows[3].window = Some(8);
        let mut batch = Batch::new(Mode::Focus, &rows);
        let all = batch.offer(Edit::All(batch.eligible.clone()));
        rows.push(shell(5));
        rows.reverse();
        batch.refresh(Mode::Focus, &rows);
        assert!(batch.apply(all).is_empty());
        assert_eq!(batch.checked.len(), 4);
        let submit = batch.offer(Edit::Submit(batch.checked.clone()));
        let original = batch.checked[0];
        rows[1].window = None;
        rows[2].group += 1;
        rows[3].recovery = Some(Action::Restart(7));
        batch.refresh(Mode::Focus, &rows);
        assert_eq!(batch.apply(submit), [original]);
        assert!(batch.checked.is_empty());
    }

    #[test]
    fn applying_checks_is_separate_from_submission_and_bound_to_one_query() {
        let rows = [shell(1), shell(2)];
        let mut batch = Batch::new(Mode::Focus, &rows);
        let first = batch.eligible[0];
        let second = batch.eligible[1];
        let old = batch.offer(Edit::Check(first, true));
        batch = Batch::new(Mode::Focus, &rows);
        batch.apply(old);
        assert!(batch.checked.is_empty());
        batch.apply(batch.offer(Edit::Check(first, true)));
        let submit = batch.offer(Edit::Submit(batch.checked.clone()));
        batch.apply(batch.offer(Edit::Check(first, false)));
        batch.apply(batch.offer(Edit::Check(second, true)));
        assert!(batch.apply(submit).is_empty());
        batch.apply(batch.offer(Edit::All(batch.eligible.clone())));
        let submit = batch.offer(Edit::Submit(batch.checked.clone()));
        batch.apply(batch.offer(Edit::Clear));
        batch.apply(batch.offer(Edit::Check(second, true)));
        assert!(batch.apply(submit).is_empty());
        assert_eq!(batch.checked, [second]);
    }

    #[test]
    fn only_settled_exits_in_find_pane_are_checkable() {
        let mut rows = [shell(1), shell(2), shell(3)];
        rows[1].recovery = Some(Action::Retry(std::num::NonZeroU64::new(1).unwrap().into()));
        rows[2].recovery = None;
        let mut batch = Batch::new(Mode::Focus, &rows);
        assert_eq!(batch.eligible.len(), 1);
        assert!(!batch.visible());
        batch.refresh(Mode::Destination { source: 7 }, &rows);
        assert!(batch.eligible.is_empty());
    }
}
