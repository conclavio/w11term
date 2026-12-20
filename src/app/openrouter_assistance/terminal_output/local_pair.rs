//! Reuse the reviewed output comparison for two independently edited files.
//! The file dialog is asynchronous. A second pick belongs to one revision
//! of the first copy, and carries no path into the analysis.
use super::*;

#[derive(Clone)]
pub enum Pick {
    First(u64, usize),
    Second(Arc<()>, Arc<()>),
}

impl PageState {
    pub(in crate::app::openrouter_assistance) fn can_pick_text(&self, target: &Pick) -> bool {
        match target {
            Pick::First(sequence, turns) => {
                self.sequence == *sequence
                    && self.turns.len() == *turns
                    && self.can_open_diagnostic_text()
            }
            Pick::Second(ticket, version) => {
                self.pending.is_none()
                    && self.terminal_output.as_ref().is_some_and(|panel| {
                        panel.can_add_file()
                            && Arc::ptr_eq(&panel.ticket, ticket)
                            && Arc::ptr_eq(&panel.staging, version)
                    })
            }
        }
    }

    pub(in crate::app::openrouter_assistance) fn picked_text(
        &mut self,
        target: &Pick,
        text: String,
    ) {
        if !self.can_pick_text(target) {
            return;
        }
        match target {
            Pick::First(..) => self.preview_diagnostic_text(text),
            Pick::Second(..) => {
                if let Some(panel) = &mut self.terminal_output {
                    panel.second_file = Some(text);
                    panel.ticket = Arc::new(());
                    panel.reset_staging();
                }
            }
        }
    }
}

impl Panel {
    fn can_add_file(&self) -> bool {
        self.is_local() && self.second_file.is_none() && !self.fitted && self.finder.is_none()
    }

    pub(super) fn second_file_button(
        &self,
        id: TabId,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if !self.can_add_file() {
            return View::empty();
        }
        let target = Pick::Second(self.ticket.clone(), self.staging.clone());
        let label = "Compare with another file…";
        title_tools::button(label)
            .is_enabled(idle)
            .on_click(
                ctx.callback(move |_| message(Action::OpenDiagnosticText(id, target.clone()))),
            )
            .content(FontIcon::new().glyph("\u{e8ab}"))
            .tooltip_with(title_tools::below(label))
    }

    pub(super) fn file_pair_fields(
        &self,
        id: TabId,
        second: &str,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
        fields: &mut Vec<KeyedView>,
    ) {
        let Some(first) = &self.preview else { return };
        let editor = |label: &'static str, text: &str, edit: fn(String) -> Edit| {
            let owner = self.ticket.clone();
            TextBox::new()
                .automation_name(label)
                .height(162.0)
                .accepts_return(true)
                .text_wrapping(TextWrapping::Wrap)
                .text(text)
                .is_enabled(idle)
                .on_text_changed(ctx.callback(move |s| event(id, owner.clone(), edit(s))))
        };
        let owner = self.ticket.clone();
        let version = self.staging.clone();
        let warning = pair_warning(&first.text, second);
        fields.extend([
            line("intro", "Edit both copies before comparing. Only the differences you review can enter the draft. Back removes the second file."),
            line("before", "File 1 · Before"),
            KeyedView::new("first-file", editor("First diagnostic file", &first.text, Edit::Text)),
            line("after", "File 2 · After"),
            KeyedView::new("second-file", editor("Second diagnostic file", second, Edit::SecondText)),
        ]);
        if let Some(warning) = warning {
            fields.push(line("warning", warning));
        }
        fields.push(KeyedView::new(
            "compare-files",
            Button::new()
                .is_enabled(idle && warning.is_none())
                .on_click(ctx.callback(move |_| {
                    event(id, owner.clone(), Edit::CompareFiles(version.clone()))
                }))
                .content("Compare edited files"),
        ));
    }

    pub(super) fn edit_pair(&mut self, edit: Edit) {
        let (Some(first), Some(second)) = (&mut self.preview, &mut self.second_file) else {
            return;
        };
        match edit {
            Edit::Text(text) if first.text != text => first.text = text,
            Edit::SecondText(text) if *second != text => *second = text,
            Edit::Back => {
                self.second_file = None;
                self.ticket = Arc::new(());
            }
            Edit::CompareFiles(version)
                if Arc::ptr_eq(&version, &self.staging)
                    && pair_warning(&first.text, second).is_none() =>
            {
                self.collection.comparison = Some(comparison::Preview::files(&first.text, second));
                self.ticket = Arc::new(());
            }
            _ => return,
        }
        self.reset_staging();
    }
}

fn pair_warning(first: &str, second: &str) -> Option<&'static str> {
    if first.len().max(second.len()) > 3 * openrouter::HARD_INPUT {
        Some("Shorten each edited file to 3 MiB to compare them.")
    } else if first.trim().is_empty() || second.trim().is_empty() {
        Some("Both files need text to compare.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_uses_only_current_edits_and_back_restores_the_first_copy() {
        let mut page = PageState::default();
        page.loaded = true;
        page.preview_diagnostic_text("source one".into());
        let panel = page.terminal_output.as_mut().unwrap();
        let pick = Pick::Second(panel.ticket.clone(), panel.staging.clone());
        panel.changed_limit();
        page.picked_text(&pick, "stale".into());
        let panel = page.terminal_output.as_ref().unwrap();
        assert!(panel.second_file.is_none());
        let pick = Pick::Second(panel.ticket.clone(), panel.staging.clone());
        page.picked_text(&pick, "source two".into());
        let panel = page.terminal_output.as_mut().unwrap();
        assert!(!panel.can_search());
        let stale = panel.staging.clone();
        panel.edit_pair(Edit::Text("same\rold".into()));
        panel.edit_pair(Edit::SecondText("same\rnew".into()));
        panel.edit_pair(Edit::CompareFiles(stale));
        assert!(panel.collection.comparison.is_none());
        panel.edit_pair(Edit::CompareFiles(panel.staging.clone()));
        let (subject, diff) = panel
            .save_snapshot(&panel.ticket, &panel.staging, page.input_limit)
            .unwrap();
        assert!(matches!(
            subject,
            text_export::Subject::DiagnosticTextDifferences
        ));
        assert!(
            diff.contains("- 2: old [no newline]\n+ 2: new [no newline]")
                && !diff.contains("same")
                && !diff.contains("source")
        );
        let saved = panel.staging.clone();
        panel.collection_edit(Edit::ComparisonQuery("new".into()), page.input_limit);
        assert!(
            panel
                .save_snapshot(&panel.ticket, &panel.staging, page.input_limit)
                .is_none()
        );
        assert!(
            panel
                .collection_edit(Edit::UseChanges(saved), page.input_limit)
                .is_none()
        );
        panel.collection_edit(Edit::Back, page.input_limit);
        assert_eq!(panel.second_file.as_deref(), Some("same\rnew"));
        panel.edit_pair(Edit::Back);
        assert_eq!(panel.preview.as_ref().unwrap().text, "same\rold");
        assert!(panel.second_file.is_none() && panel.can_search());
    }

    #[test]
    fn edited_files_require_two_bounded_nonempty_copies() {
        assert!(pair_warning("ok", " \r\n").is_some());
        assert!(pair_warning(&"x".repeat(3 * openrouter::HARD_INPUT + 1), "ok").is_some());
        assert!(pair_warning("a", "b").is_none());
    }
}
