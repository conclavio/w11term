//! Bound the number of live controls. Filtering changes visibility only.
use super::*;

const PAGE: usize = 20;

pub(super) struct Filter {
    editor: Arc<()>,
    text: String,
    matches: Vec<usize>,
    start: usize,
}

impl Filter {
    pub(super) fn new(count: usize) -> Self {
        Self {
            editor: Arc::new(()),
            text: String::new(),
            matches: (0..count).collect(),
            start: 0,
        }
    }

    pub(super) fn visible(&self) -> &[usize] {
        &self.matches[self.start..self.matches.len().min(self.start + PAGE)]
    }

    fn update(
        &mut self,
        text: String,
        entries: &[(usize, Arc<str>)],
        results: &results::Results,
    ) -> bool {
        if self.text == text {
            return false;
        }
        let query = Query::names_and_details(&text);
        let statuses = results.choice_statuses();
        self.matches = entries
            .iter()
            .enumerate()
            .filter_map(|(index, (number, command))| {
                if !query.is_empty() {
                    let status = statuses.get(command).map_or("No result", String::as_str);
                    let reply = format!("Reply {number}");
                    query.rank_text_fields(
                        [
                            (command.as_ref(), true),
                            (reply.as_str(), true),
                            (status, true),
                        ]
                        .into_iter(),
                    )?;
                }
                Some(index)
            })
            .collect();
        self.text = text;
        self.start = 0;
        true
    }

    fn step(&mut self, next: bool) -> bool {
        if next && self.start + PAGE < self.matches.len() {
            self.start += PAGE;
        } else if !next && self.start >= PAGE {
            self.start -= PAGE;
        } else {
            return false;
        }
        true
    }

    pub(super) fn view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        draft: &Draft,
        options: &Offers,
    ) -> View {
        if options.entries.len() <= 3 && options.turns == 1 {
            return View::empty();
        }
        let editor = self.editor.clone();
        let count = self.matches.len();
        let shown = self.visible();
        let hidden = draft
            .commands
            .iter()
            .filter(|check| {
                !shown
                    .iter()
                    .any(|&index| Arc::ptr_eq(&options.entries[index].1, check))
            })
            .count();
        let mut status = match count {
            0 => "No matching checks".to_owned(),
            1 => "1 match".to_owned(),
            n if n <= PAGE => format!("{n} matches"),
            n => format!("{}–{} of {n}", self.start + 1, self.start + shown.len()),
        };
        if hidden > 0 {
            status.push_str(&format!(" · {hidden} selected outside this list"));
        }
        let step = |next: bool, label: &str, glyph: &str| {
            if count <= PAGE {
                return View::empty();
            }
            let ticket = draft.ticket.clone();
            title_tools::button(label)
                .grid_column(if next { 3 } else { 2 })
                .is_enabled(if next {
                    self.start + PAGE < count
                } else {
                    self.start > 0
                })
                .on_click(ctx.callback(move |_| event(id, Edit::PageChoices(ticket.clone(), next))))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(label))
        };
        Grid::new()
            .columns([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .column_spacing(6.0)
            .children((
                TextBox::new()
                    .automation_name("Filter suggested checks")
                    .placeholder_text("Filter by command, reply or result")
                    .text(&self.text)
                    .on_text_changed(ctx.callback(move |value| {
                        event(id, Edit::FilterChoices(editor.clone(), value))
                    })),
                TextBlock::new()
                    .grid_column(1)
                    .font_size(12.0)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text(status),
                step(false, "Previous suggested checks", "\u{e76b}"),
                step(true, "Next suggested checks", "\u{e76c}"),
            ))
    }
}

impl Draft {
    pub(super) fn filter_choices(&mut self, edit: Edit, results: &results::Results) {
        let Some(options) = self.choices.as_mut() else {
            return;
        };
        let changed = match edit {
            Edit::FilterChoices(editor, text) if Arc::ptr_eq(&editor, &options.filter.editor) => {
                options.filter.update(text, &options.entries, results)
            }
            Edit::PageChoices(ticket, next) if Arc::ptr_eq(&ticket, &self.ticket) => {
                options.filter.step(next)
            }
            _ => false,
        };
        if changed {
            // Retire queued row toggles but continue to accept rapid search edits.
            self.ticket = Arc::new(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_covers_full_commands_and_preserves_newest_reply_order() {
        let mut filter = Filter::new(3);
        let entries = [
            (2, Arc::from(format!("{} tailneedle", "long".repeat(60)))),
            (2, Arc::from("df -h")),
            (1, Arc::from("tailneedle")),
        ];
        let results = results::Results::default();
        assert!(filter.update("tailneedle".into(), &entries, &results));
        assert_eq!(filter.visible(), &[0, 2]);
        assert!(filter.update("reply 1".into(), &entries, &results));
        assert_eq!(filter.visible(), &[2]);
        assert!(filter.update("unmatchedquery".into(), &entries, &results));
        assert!(filter.visible().is_empty());
        assert!(!filter.step(true) && !filter.step(false));
        assert!(filter.update(String::new(), &entries, &results));
        assert_eq!(filter.visible(), &[0, 1, 2]);
    }

    #[test]
    fn paging_and_filter_changes_retire_old_rows_without_losing_checks() {
        let mut page = PageState::default();
        let entries: Vec<_> = (0..=PAGE)
            .map(|i| (1, Arc::<str>::from(format!("cmd {i}"))))
            .collect();
        let filter = Filter::new(entries.len());
        let editor = filter.editor.clone();
        let initial = Arc::new(());
        page.scratchpad.draft = Some(Draft {
            ticket: initial.clone(),
            target: Destination {
                source: (1, 1),
                tab: 1,
                group: 1,
                label: "test".into(),
                fingerprint: "fp".into(),
            },
            choices: Some(Offers {
                sequence: page.sequence,
                turns: 0,
                entries,
                filter,
            }),
            commands: Vec::new(),
            previous: Default::default(),
            saved: None,
            sets: Default::default(),
            values: None,
        });
        let ticket = |page: &PageState| page.scratchpad.draft.as_ref().unwrap().ticket.clone();
        page.edit_choices(Edit::ToggleChoice(initial.clone(), PAGE, true));
        page.edit_choices(Edit::ToggleChoice(initial.clone(), 0, true));
        page.edit_choices(Edit::PageChoices(initial.clone(), true));
        let second = ticket(&page);
        assert!(!Arc::ptr_eq(&initial, &second));
        page.edit_choices(Edit::PageChoices(initial, false));
        page.edit_choices(Edit::ToggleChoice(second.clone(), PAGE, true));
        page.edit_choices(Edit::FilterChoices(editor.clone(), "needle".into()));
        page.edit_choices(Edit::FilterChoices(editor, "cmd 9".into()));
        page.edit_choices(Edit::ToggleChoice(second, PAGE, false));
        let draft = page.scratchpad.draft.as_ref().unwrap();
        assert_eq!(draft.commands.len(), 2);
        assert_eq!(&*draft.commands[0], "cmd 0");
        assert_eq!(&*draft.commands[1], format!("cmd {PAGE}"));
        let shown = draft.choices.as_ref().unwrap().filter.visible();
        assert_eq!(shown, &[9, 19]);
    }
}
