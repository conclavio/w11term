use super::*;

mod addresses;

pub enum Edit {
    Toggle,
    Find(String),
    Replacement(String),
    Apply,
    MaskIps,
    Undo,
}

#[derive(Default)]
pub(super) struct Editor {
    find: Zeroizing<String>,
    replacement: Zeroizing<String>,
    undo: Option<Zeroizing<String>>,
}

impl PageState {
    pub(super) fn redaction_pending(&self) -> bool {
        self.redaction.as_ref().is_some_and(Editor::pending)
    }

    pub(super) fn redact(&mut self, edit: Edit) {
        let editing_quote = self.editing_quote();
        self.review = None;
        if matches!(edit, Edit::Toggle) {
            self.redaction = self.redaction.is_none().then(Editor::default);
        } else if let Some(editor) = &mut self.redaction {
            let text = self
                .attachment
                .as_mut()
                .filter(|_| !self.edit_primary)
                .map(Attachment::text_mut)
                .unwrap_or(&mut self.evidence);
            let before = (!editing_quote
                && matches!(self.command, Some(command::Line::Included(_)))
                && matches!(edit, Edit::Apply | Edit::MaskIps | Edit::Undo))
            .then(|| Zeroizing::new(text.clone()));
            editor.update(text, edit);
            if let Some(before) = before {
                Self::track_command_edit(&mut self.command, &before, text);
            }
            self.input_edited |= !editing_quote && self.turns.is_empty() && editor.undo.is_some();
        }
    }
}

impl Editor {
    fn pending(&self) -> bool {
        !self.find.is_empty() || !self.replacement.is_empty()
    }

    fn replacement(&self) -> &str {
        if self.replacement.is_empty() {
            "[redacted]"
        } else {
            &self.replacement
        }
    }

    fn matches(&self, text: &str) -> Result<usize, &'static str> {
        if self.find.is_empty() {
            return Err(
                "Enter exact text to replace throughout this preview. Matching is case-sensitive.",
            );
        }
        if text.len() > openrouter::MAX_INPUT {
            return Err("Shorten the preview to 16 KiB before redacting.");
        }
        let count = text.matches(self.find.as_str()).count();
        if count == 0 {
            return Err("No exact matches. Check capitalization or cancel redaction.");
        }
        let replacement = self.replacement();
        if replacement == self.find.as_str() {
            return Err("Choose a different replacement.");
        }
        // Check the result before allocating. A short needle can occur thousands of times.
        let retained = text.len() - self.find.len() * count;
        if replacement.len() > (openrouter::MAX_INPUT - retained) / count {
            return Err("This would exceed 16 KiB. Use a shorter replacement.");
        }
        Ok(count)
    }

    pub(super) fn clear_undo(&mut self) {
        self.undo = None;
    }

    pub(super) fn replace(&mut self, text: &mut String, edited: String) {
        *self = Self {
            undo: Some(Zeroizing::new(std::mem::replace(text, edited))),
            ..Self::default()
        };
    }

    fn update(&mut self, text: &mut String, edit: Edit) {
        match edit {
            Edit::Find(value) => self.find = Zeroizing::new(value),
            Edit::Replacement(value) => self.replacement = Zeroizing::new(value),
            Edit::Apply if self.matches(text).is_ok() => {
                let edited = text.replace(self.find.as_str(), self.replacement());
                self.replace(text, edited);
            }
            Edit::MaskIps if !self.pending() => {
                if let Ok(Some((edited, _))) = addresses::mask(text) {
                    self.replace(text, edited);
                }
            }
            Edit::Undo => {
                if let Some(mut previous) = self.undo.take() {
                    *text = std::mem::take(&mut previous);
                }
            }
            _ => (),
        }
    }

    pub(super) fn view(
        &self,
        id: TabId,
        sequence: u64,
        ctx: &ViewContext<TerminalApp>,
        text: &str,
        idle: bool,
        offsets: Option<logs::RelativeTime>,
    ) -> KeyedView {
        let matches = self.matches(text);
        let mut hint = match matches {
            Ok(1) => "1 exact match. Replace it or cancel redaction to review.".to_owned(),
            Ok(count) => {
                format!("{count} exact matches. Replace all or cancel redaction to review.")
            }
            Err(reason) => reason.into(),
        };
        let mut mask = false;
        if !self.pending() {
            match addresses::mask(text) {
                Ok(Some((_, count))) => {
                    mask = true;
                    let noun = if count == 1 { "address" } else { "addresses" };
                    hint = format!(
                        "Found {count} distinct IP {noun}. Mask them locally or enter exact text to replace."
                    );
                }
                Err(reason) => hint = reason.into(),
                Ok(None) => (),
            }
        }
        if offsets.is_some() {
            hint.push_str(" Choose Use time offsets to replace leading timestamps with seconds from the selected sample. Dates within messages stay visible.");
        }
        let input = |label: &str, value: &str, change: fn(String) -> Edit| {
            TextBox::new()
                .automation_name(label)
                .placeholder_text(label)
                .text(value)
                .is_enabled(idle)
                .on_text_changed(
                    ctx.callback(move |s| message(Action::Redact(id, sequence, change(s)))),
                )
        };
        KeyedView::new(
            "local-redaction",
            StackPanel::new().spacing(6.0).children((
                Grid::new()
                    .columns([GridLength::STAR, GridLength::STAR])
                    .column_spacing(8.0)
                    .children((
                        input("Text to redact", &self.find, Edit::Find),
                        input(
                            "Replace with (default [redacted])",
                            &self.replacement,
                            Edit::Replacement,
                        )
                        .grid_column(1),
                    )),
                TextBlock::new()
                    .text(hint)
                    .text_wrapping(TextWrapping::Wrap),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(idle && (mask || matches.is_ok()))
                            .on_click(ctx.callback(move |_| {
                                let edit = if mask { Edit::MaskIps } else { Edit::Apply };
                                message(Action::Redact(id, sequence, edit))
                            }))
                            .content(if mask {
                                "Mask IP addresses"
                            } else {
                                "Replace all"
                            }),
                        offsets.map_or_else(View::empty, |target| {
                            Button::new()
                                .is_enabled(idle)
                                .on_click(
                                    ctx.callback(move |_| message(Action::RelativeLogTime(target))),
                                )
                                .content("Use time offsets")
                        }),
                        Button::new()
                            .is_enabled(idle && self.undo.is_some())
                            .on_click(ctx.callback(move |_| {
                                message(Action::Redact(id, sequence, Edit::Undo))
                            }))
                            .content("Undo redaction"),
                    )),
            )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_redaction_preserves_case_newlines_and_literal_syntax_and_can_be_undone_once() {
        let mut editor = Editor::default();
        let mut text = String::from("雪.*\r雪.* test Test");
        editor.update(&mut text, Edit::Find("雪.*".into()));
        assert_eq!(editor.matches(&text), Ok(2));
        editor.update(&mut text, Edit::Apply);
        assert_eq!(text, "[redacted]\r[redacted] test Test");
        editor.update(&mut text, Edit::Find("test".into()));
        editor.update(&mut text, Edit::Replacement("$1".into()));
        editor.update(&mut text, Edit::Apply);
        assert_eq!(text, "[redacted]\r[redacted] $1 Test");
        editor.update(&mut text, Edit::Undo);
        editor.update(&mut text, Edit::Undo);
        assert_eq!(text, "[redacted]\r[redacted] test Test");
    }

    #[test]
    fn invalid_edits_leave_preview_unchanged_and_the_limit_counts_utf8_bytes() {
        let mut editor = Editor::default();
        let mut text = "x".repeat(openrouter::MAX_INPUT / 2);
        for (find, replace) in [("", ""), ("X", ""), ("x", "x"), ("x", "雪")] {
            editor.update(&mut text, Edit::Find(find.into()));
            editor.update(&mut text, Edit::Replacement(replace.into()));
            assert!(editor.matches(&text).is_err());
            editor.update(&mut text, Edit::Apply);
            assert!(editor.undo.is_none());
        }
        editor.update(&mut text, Edit::Replacement("é".into()));
        editor.update(&mut text, Edit::Apply);
        assert_eq!(text, "é".repeat(openrouter::MAX_INPUT / 2));
        editor.clear_undo();
        editor.update(&mut text, Edit::Undo);
        assert_eq!(text.len(), openrouter::MAX_INPUT);
    }

    #[test]
    fn pending_edits_block_review_and_closing_discards_the_fields() {
        let mut page = PageState::default();
        page.set_evidence(Ok("path".into()));
        page.redact(Edit::Toggle);
        page.redact(Edit::Find("path".into()));
        assert!(page.redaction_pending());
        page.redact(Edit::Toggle);
        assert!(!page.redaction_pending());
        page.redact(Edit::Apply);
        assert_eq!(page.evidence, "path");
    }
}
