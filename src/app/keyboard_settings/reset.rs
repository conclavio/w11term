//! Review every local shortcut that will change before committing a single reset.
use super::*;
use w11term::shortcuts::KeyMap;

fn check_defaults(summon: Option<Chord>) -> anyhow::Result<()> {
    if let Some(chord) = summon
        && let Some(binding) = BINDINGS.iter().find(|b| b.default_chord() == Some(chord))
    {
        anyhow::bail!(
            "{chord} is the default for {}. Change or clear Summon this window before restoring it.",
            binding.label
        );
    }
    Ok(())
}

impl KeyboardPage {
    pub(super) fn reset_action(
        &mut self,
        edit: Edit,
        summon: Option<Chord>,
    ) -> anyhow::Result<Option<(Shortcuts, KeyMap)>> {
        let Some(review) = &self.reset else {
            return Ok(None);
        };
        let keys = match edit {
            Edit::Cancel => {
                self.reset = None;
                self.error = None;
                return Ok(None);
            }
            Edit::ConfirmReset(snapshot) if Arc::ptr_eq(&snapshot, review) => {
                check_defaults(summon)?;
                Appearance::reset_shortcuts(&Appearance::path()?, review)?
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

fn row(action: &str, current: &str, default: &str) -> View {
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
                .text(default)
                .text_wrapping(TextWrapping::Wrap),
        ))
}

pub(super) fn view(
    review: &Arc<Shortcuts>,
    summon: Option<Chord>,
    error: Option<&str>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let changes = customized::changes(review);
    let heading = match changes.len() {
        1 => "Restore 1 customized shortcut?".to_owned(),
        count => format!("Restore {count} customized shortcuts?"),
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
                    &change.default_label(),
                ),
            )
        })
        .collect::<Vec<_>>();
    let conflict = check_defaults(summon).err().map(|e| e.to_string());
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
                TextBlock::new().text(heading).font_size(24.0).text_wrapping(TextWrapping::Wrap),
                TextBlock::new()
                    .text("Includes changes hidden by your search. Defaults apply to this window and future launches. Your global summon shortcut stays unchanged.")
                    .text_wrapping(TextWrapping::Wrap),
                row("Action", "Current", "Default"),
            )),
            ScrollViewer::new().grid_row(1)
                .content(StackPanel::new().spacing(10.0).keyed_children(table)),
            StackPanel::new().grid_row(2).spacing(10.0).children((
                notice,
                StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                    Button::new()
                        .on_click(ctx.callback(|_| Message::Keyboard(Edit::Cancel)))
                        .content("Cancel"),
                    reload,
                    Button::new().is_enabled(conflict.is_none())
                        .on_click(ctx.callback(move |_| Message::Keyboard(Edit::ConfirmReset(snapshot.clone()))))
                        .content("Restore defaults"),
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
        let message = check_defaults(Some(chord)).unwrap_err().to_string();
        assert!(message.contains("Focus right") && message.contains("Summon this window"));
        check_defaults(Some("Ctrl+Alt+F20".parse().unwrap())).unwrap();
        check_defaults(None).unwrap();
    }

    #[test]
    fn stale_confirmation_and_cancel_leave_the_filtered_list_intact() {
        let mut keys = Shortcuts::default();
        keys.set(Action::FocusRight, Some("F7".parse().unwrap()))
            .unwrap();
        let mut page = KeyboardPage {
            filter: "^F7$".to_owned(),
            customized_only: true,
            reset: Some(Arc::new(keys.clone())),
            ..KeyboardPage::default()
        };
        let old = Arc::new(keys);
        assert!(
            page.reset_action(Edit::ConfirmReset(old), None)
                .unwrap()
                .is_none()
        );
        assert!(page.reset.is_some());
        page.reset_action(Edit::Cancel, None).unwrap();
        assert!(page.reset.is_none());
        assert!(page.customized_only);
        assert_eq!(page.filter, "^F7$");
    }
}
