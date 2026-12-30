//! Review local shortcut changes before applying a reset or importing a backup.
use super::*;
use std::path::PathBuf;
use w11term::shortcuts::KeyMap;

pub struct Review {
    before: Shortcuts,
    proposed: Shortcuts,
    source: Option<PathBuf>,
}

impl Review {
    pub(super) fn defaults(before: Shortcuts) -> Self {
        Self {
            before,
            proposed: Shortcuts::default(),
            source: None,
        }
    }

    pub(super) fn import(before: Shortcuts, proposed: Shortcuts, path: PathBuf) -> Self {
        Self {
            before,
            proposed,
            source: Some(path),
        }
    }

    pub(super) fn changes(&self) -> Vec<customized::Change> {
        customized::between(&self.before, &self.proposed)
    }

    fn check_summon(&self, summon: Option<Chord>) -> anyhow::Result<()> {
        if let Some(chord) = summon
            && let Some(action) = self.proposed.owner(chord)
        {
            anyhow::bail!(
                "{chord} would be assigned to {}. Change or clear Summon this window first.",
                action.binding().label
            );
        }
        Ok(())
    }
}

impl KeyboardPage {
    pub(super) fn review_action(
        &mut self,
        edit: Edit,
        summon: Option<Chord>,
    ) -> anyhow::Result<Option<(Shortcuts, KeyMap)>> {
        let Some(review) = &self.review else {
            return Ok(None);
        };
        let keys = match edit {
            Edit::Cancel => {
                self.review = None;
                self.error = None;
                return Ok(None);
            }
            Edit::ConfirmShortcuts(snapshot) if Arc::ptr_eq(&snapshot, review) => {
                review.check_summon(summon)?;
                Appearance::apply_shortcuts(&Appearance::path()?, &review.before, &review.proposed)?
            }
            Edit::ReloadShortcuts(snapshot)
                if self.error.is_some() && Arc::ptr_eq(&snapshot, review) =>
            {
                let loaded = Appearance::load(&Appearance::path()?)?.shortcuts;
                check_conflict(&loaded, summon, Target::Summon)?;
                loaded
            }
            _ => return Ok(None),
        };
        let keymap = keys.keymap()?;
        Ok(Some((keys, keymap)))
    }
}

fn row(action: &str, current: &str, proposed: &str) -> View {
    Grid::new()
        .columns([GridLength::Star(1.5), GridLength::STAR, GridLength::STAR])
        .column_spacing(12.0)
        .children((
            TextBlock::new()
                .text(action)
                .text_wrapping(TextWrapping::Wrap),
            TextBlock::new()
                .grid_column(1)
                .text(current)
                .text_wrapping(TextWrapping::Wrap),
            TextBlock::new()
                .grid_column(2)
                .text(proposed)
                .text_wrapping(TextWrapping::Wrap),
        ))
}

pub(super) fn view(
    review: &Arc<Review>,
    summon: Option<Chord>,
    error: Option<&str>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let changes = review.changes();
    let count = changes.len();
    let (heading, hint, column, apply) = if let Some(path) = &review.source {
        (
            if count == 1 {
                "Import 1 shortcut?".to_owned()
            } else {
                format!("Import {count} shortcuts?")
            },
            format!(
                "From {}\nChanges apply to this window and future launches. Your global summon shortcut stays unchanged.",
                path.display()
            ),
            "Imported",
            "Apply shortcuts",
        )
    } else {
        (
            if count == 1 { "Restore 1 customized shortcut?".to_owned() } else { format!("Restore {count} customized shortcuts?") },
            "Includes changes hidden by your search. Defaults apply to this window and future launches. Your global summon shortcut stays unchanged.".to_owned(),
            "Default",
            "Restore defaults",
        )
    };
    let table = changes
        .into_iter()
        .map(|change| {
            let binding = change.action.binding();
            KeyedView::new(
                binding.id,
                row(
                    binding.label,
                    &change.current_label(),
                    &change.proposed_label(),
                ),
            )
        })
        .collect::<Vec<_>>();
    let conflict = review.check_summon(summon).err().map(|e| e.to_string());
    let notice = error
        .or(conflict.as_deref())
        .map_or_else(View::empty, |message| {
            TextBlock::new()
                .text(message)
                .foreground(Color::rgb(255, 150, 130))
                .text_wrapping(TextWrapping::Wrap)
                .into()
        });
    let reload = if error.is_some() {
        let snapshot = review.clone();
        Button::new()
            .on_click(
                ctx.callback(move |_| Message::Keyboard(Edit::ReloadShortcuts(snapshot.clone()))),
            )
            .content("Reload shortcuts")
    } else {
        View::empty()
    };
    let snapshot = review.clone();
    Grid::new()
        .margin(32.0)
        .max_width(700.0)
        .rows([GridLength::Auto, GridLength::STAR, GridLength::Auto])
        .row_spacing(12.0)
        .children((
            StackPanel::new().spacing(10.0).children((
                TextBlock::new()
                    .text(heading)
                    .font_size(24.0)
                    .text_wrapping(TextWrapping::Wrap),
                TextBlock::new()
                    .text(hint)
                    .text_wrapping(TextWrapping::Wrap),
                row("Action", "Current", column),
            )),
            ScrollViewer::new()
                .grid_row(1)
                .content(StackPanel::new().spacing(10.0).keyed_children(table)),
            StackPanel::new().grid_row(2).spacing(10.0).children((
                notice,
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .on_click(ctx.callback(|_| Message::Keyboard(Edit::Cancel)))
                            .content("Cancel"),
                        reload,
                        Button::new()
                            .is_enabled(conflict.is_none())
                            .on_click(ctx.callback(move |_| {
                                Message::Keyboard(Edit::ConfirmShortcuts(snapshot.clone()))
                            }))
                            .content(apply),
                    )),
            )),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summon_conflicts_block_reset_without_changing_the_global_binding() {
        let chord = "Ctrl+Alt+Right".parse().unwrap();
        let review = Review::defaults(Shortcuts::default());
        let message = review.check_summon(Some(chord)).unwrap_err().to_string();
        assert!(message.contains("Focus right") && message.contains("Summon this window"));
        review
            .check_summon(Some("Ctrl+Alt+F20".parse().unwrap()))
            .unwrap();
        review.check_summon(None).unwrap();
    }

    #[test]
    fn import_checks_the_proposed_assignment_against_the_live_summon_key() {
        let chord = "Ctrl+Alt+F20".parse().unwrap();
        let mut proposed = Shortcuts::default();
        proposed.set(Action::FocusRight, Some(chord)).unwrap();
        let review = Arc::new(Review::import(
            Shortcuts::default(),
            proposed,
            "backup.json".into(),
        ));
        assert_eq!(review.changes().len(), 1);
        assert_eq!(review.changes()[0].proposed_label(), "Ctrl+Alt+F20");
        review
            .check_summon(Some("Ctrl+Alt+Right".parse().unwrap()))
            .unwrap();
        let mut page = KeyboardPage {
            review: Some(review.clone()),
            ..KeyboardPage::default()
        };
        let Err(error) = page.review_action(Edit::ConfirmShortcuts(review), Some(chord)) else {
            panic!("import ignored the global shortcut");
        };
        assert!(error.to_string().contains("Focus right"));
        assert!(page.review.is_some());
    }

    #[test]
    fn stale_confirmation_and_cancel_leave_the_filtered_list_intact() {
        let mut keys = Shortcuts::default();
        keys.set(Action::FocusRight, Some("F7".parse().unwrap()))
            .unwrap();
        let mut page = KeyboardPage {
            filter: "^F7$".to_owned(),
            customized_only: true,
            review: Some(Arc::new(Review::defaults(keys.clone()))),
            ..KeyboardPage::default()
        };
        let old = Arc::new(Review::defaults(keys));
        assert!(
            page.review_action(Edit::ConfirmShortcuts(old), None)
                .unwrap()
                .is_none()
        );
        assert!(page.review.is_some());
        page.review_action(Edit::Cancel, None).unwrap();
        assert!(page.review.is_none());
        assert!(page.customized_only);
        assert_eq!(page.filter, "^F7$");
    }
}
