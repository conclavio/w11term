use super::*;

mod addresses;
mod copy;
mod notice;

pub(super) use copy::{chat_addresses, mask_chat};
pub(super) use notice::Notice;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Preview,
    Question,
    All,
}

const SCOPES: [(Scope, &str); 3] = [
    (Scope::Preview, "This preview"),
    (Scope::Question, "Question only"),
    (Scope::All, "All draft text"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Input,
    Attachment,
    Question,
}

type Changes = Vec<(Field, Zeroizing<String>)>;

fn fits_input(text: &str) -> bool {
    // Local edits may target evidence imported with a higher limit. The
    // active conversation limit is checked again when preparing a review.
    text.len() <= openrouter::HARD_INPUT * 2 && context::input_bytes(text) <= openrouter::HARD_INPUT
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Self::Input => "original input",
            Self::Attachment => "attachment",
            Self::Question => "question",
        }
    }
}

impl Scope {
    fn inputs(self, page: &PageState) -> Vec<(Field, &str)> {
        let mut fields = Vec::with_capacity(3);
        if self != Self::Question {
            if page.turns.is_empty()
                && (self == Self::All || page.attachment.is_none() || page.edit_primary)
            {
                fields.push((Field::Input, page.evidence.as_str()));
            }
            if let Some(text) = page.attachment.as_deref()
                && (self == Self::All || !page.edit_primary)
            {
                fields.push((Field::Attachment, text));
            }
        }
        if self != Self::Preview && page.has_question() {
            fields.push((Field::Question, page.question.as_str()));
        }
        fields
    }
}

pub enum Edit {
    Toggle,
    Scope(Scope),
    Find(String),
    Replacement(String),
    Apply,
    MaskIps,
    Undo,
}

#[derive(Default)]
pub(super) struct Editor {
    scope: Scope,
    find: Zeroizing<String>,
    replacement: Zeroizing<String>,
    undo: Changes,
}

impl PageState {
    pub(super) fn has_question(&self) -> bool {
        !self.turns.is_empty() || !matches!(self.task, None | Some(Task::Draft))
    }

    pub(super) fn edit_question(&mut self, text: String) {
        if let Some(editor) = &mut self.redaction {
            editor.clear_undo();
        }
        self.review = None;
        self.question = text;
    }

    pub(super) fn redaction_pending(&self) -> bool {
        self.redaction.as_ref().is_some_and(Editor::pending)
    }

    pub(super) fn redact(&mut self, edit: Edit) {
        self.review = None;
        if matches!(edit, Edit::Toggle) {
            self.redaction = self.redaction.is_none().then(|| Editor {
                scope: if self.editable() {
                    Scope::Preview
                } else {
                    Scope::Question
                },
                ..Default::default()
            });
        } else if let Edit::Scope(scope) = edit {
            if self.editable()
                && self.has_question()
                && let Some(editor) = &mut self.redaction
                && editor.scope != scope
            {
                editor.scope = scope;
                editor.clear_undo();
            }
        } else if let Some(mut editor) = self.redaction.take() {
            match edit {
                Edit::Find(value) => editor.find = Zeroizing::new(value),
                Edit::Replacement(value) => editor.replacement = Zeroizing::new(value),
                Edit::Undo => {
                    let mut previous = std::mem::take(&mut editor.undo);
                    self.swap_fields(&mut previous);
                }
                Edit::MaskIps | Edit::Apply if matches!(edit, Edit::Apply) == editor.pending() => {
                    // Validate all selected fields before changing any, including
                    // the other preview when one editor is offscreen.
                    if let Ok((mut changes, _)) = editor.plan(self)
                        && !changes.is_empty()
                    {
                        self.swap_fields(&mut changes);
                        editor = Editor {
                            scope: editor.scope,
                            undo: changes,
                            ..Default::default()
                        };
                    }
                }
                _ => (),
            }
            self.redaction = Some(editor);
        }
    }

    fn swap_fields(&mut self, changes: &mut Changes) {
        for (field, value) in changes {
            if matches!(field, Field::Input)
                || (matches!(field, Field::Attachment) && !self.turns.is_empty())
            {
                self.freeze_command_preview();
            }
            let (text, tracks_command) = match field {
                Field::Input => {
                    self.input_edited = true;
                    (&mut self.evidence, true)
                }
                Field::Attachment => (
                    self.attachment
                        .as_mut()
                        .expect("current draft attachment")
                        .text_mut(),
                    !self.turns.is_empty(),
                ),
                Field::Question => (&mut self.question, false),
            };
            if tracks_command {
                Self::track_command_edit(&mut self.command, text, value);
            }
            std::mem::swap(text, value);
        }
    }
}

impl Editor {
    pub(super) fn targets_preview(&self) -> bool {
        self.scope == Scope::Preview
    }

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

    fn plan(&self, page: &PageState) -> Result<(Changes, usize), &'static str> {
        let inputs = self.scope.inputs(page);
        if !self.pending() {
            return addresses::mask_fields(&inputs);
        }
        if self.find.is_empty() {
            return Err("Enter exact text to replace. Matching is case-sensitive.");
        }
        let replacement = self.replacement();
        if replacement == self.find.as_str() {
            return Err("Choose a different replacement.");
        }
        let mut total = 0;
        let mut changes = Vec::new();
        for (field, text) in inputs {
            if !fits_input(text) {
                return Err("Shorten each field to 1 MiB before redacting.");
            }
            let count = text.matches(self.find.as_str()).count();
            if count == 0 {
                continue;
            }
            // CRLF can occupy two editor bytes per outbound byte. Cap the
            // allocation first, then count the exact CRLF pairs in the result
            // (including pairs split or joined at a replacement boundary).
            let retained = text.len() - self.find.len() * count;
            let oversized = "This would exceed 1 MiB in one field. Use a shorter replacement.";
            if replacement.len() > (openrouter::HARD_INPUT * 2 - retained) / count {
                return Err(oversized);
            }
            let edited = Zeroizing::new(text.replace(self.find.as_str(), replacement));
            if !fits_input(&edited) {
                return Err(oversized);
            }
            changes.push((field, edited));
            total += count;
        }
        if changes.is_empty() {
            return Err("No exact matches. Check capitalization or cancel redaction.");
        }
        Ok((changes, total))
    }

    pub(super) fn clear_undo(&mut self) {
        self.undo.clear();
    }

    pub(super) fn replace_log(&mut self, text: &mut String, edited: String) {
        *self = Self {
            undo: vec![(
                Field::Attachment,
                Zeroizing::new(std::mem::replace(text, edited)),
            )],
            ..Self::default()
        };
    }

    pub(super) fn view(
        &self,
        id: TabId,
        page: &PageState,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        offsets: Option<logs::RelativeTime>,
    ) -> KeyedView {
        let sequence = page.sequence;
        let planned = self.plan(page);
        let ready = planned
            .as_ref()
            .is_ok_and(|(changes, _)| !changes.is_empty());
        let mask = ready && !self.pending();
        let mut hint = match planned {
            Ok((_, 0)) => "Enter exact text to replace. Matching is case-sensitive.".to_owned(),
            Ok((changes, count)) => {
                let names = changes
                    .iter()
                    .map(|(field, _)| field.label())
                    .collect::<Vec<_>>()
                    .join(", ");
                if mask {
                    let noun = if count == 1 { "address" } else { "addresses" };
                    format!(
                        "Found {count} distinct IP {noun} in {names}. Mask locally or enter text to replace."
                    )
                } else {
                    let noun = if count == 1 { "match" } else { "matches" };
                    format!(
                        "{count} exact {noun} in {names}. Replace all or cancel redaction to review."
                    )
                }
            }
            Err(reason) => reason.into(),
        };
        if self.pending() {
            hint.push_str(" Apply or cancel the redaction before changing the input limit.");
        }
        if self.scope == Scope::All {
            hint.push_str(if page.turns.is_empty() {
                " This includes the question and both previews when an excerpt is attached."
            } else {
                " This includes the new attachment and question. Earlier messages stay unchanged."
            });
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
                if page.editable() && page.has_question() {
                    ComboBox::new()
                        .automation_name("Redact in")
                        .items_source(SCOPES.map(|(_, name)| name))
                        .selected_index(SCOPES.iter().position(|(scope, _)| *scope == self.scope))
                        .is_enabled(idle)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.and_then(|i| SCOPES.get(i)).map_or(
                                Message::ControlIdle,
                                |&(scope, _)| {
                                    message(Action::Redact(id, sequence, Edit::Scope(scope)))
                                },
                            )
                        }))
                        .into()
                } else if self.scope == Scope::Question {
                    TextBlock::new()
                        .text("Redacting the follow-up question only")
                        .into()
                } else {
                    View::empty()
                },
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
                            .is_enabled(idle && ready)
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
                            .is_enabled(idle && !self.undo.is_empty())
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
    fn a_queued_limit_change_waits_for_redaction_to_be_applied_or_discarded() {
        let mut page = PageState::default();
        page.evidence = "private".into();
        let small = openrouter::InputLimit::CHOICES[0];
        let original = page.input_limit;
        page.redact(Edit::Toggle);
        page.redact(Edit::Replacement("edited".into()));
        page.change_input_limit(small);
        assert_eq!(page.input_limit, original);
        page.redact(Edit::Toggle);
        page.change_input_limit(small);
        assert_eq!(page.input_limit, small);
        page.redact(Edit::Toggle);
        page.redact(Edit::Find("private".into()));
        page.change_input_limit(original);
        assert_eq!(page.input_limit, small);
        page.redact(Edit::Apply);
        page.change_input_limit(original);
        assert_eq!(page.input_limit, original);
        assert_eq!(page.evidence, "[redacted]");
    }

    #[test]
    fn exact_edits_and_ip_masking_use_the_same_crlf_budget_as_review_and_preserve_undo() {
        let mut page = PageState::default();
        let prefix = "\r\n".repeat(openrouter::HARD_INPUT - "192.0.2.1".len());
        let original = format!("{prefix}192.0.2.1");
        page.evidence = original.clone();
        page.redact(Edit::Toggle);
        page.redact(Edit::MaskIps);
        assert_eq!(page.evidence, format!("{prefix}ip-1"));
        page.redact(Edit::Undo);
        assert_eq!(page.evidence, original);
        page.redact(Edit::Find("192.0.2.1".into()));
        page.redact(Edit::Replacement("é".repeat(5)));
        assert!(page.redaction.as_ref().unwrap().plan(&page).is_err());
        page.redact(Edit::Replacement("masked!\r\nx".into()));
        page.redact(Edit::Apply);
        assert_eq!(page.evidence, format!("{prefix}masked!\r\nx"));
        page.redact(Edit::Undo);
        assert_eq!(page.evidence, original);
        page.evidence.push('x');
        page.redact(Edit::Find("192.0.2.1".into()));
        assert!(page.redaction.as_ref().unwrap().plan(&page).is_err());
    }

    #[test]
    fn exact_redaction_preserves_case_newlines_and_literal_syntax_and_can_be_undone_once() {
        let mut page = PageState::default();
        page.evidence = "雪.*\r雪.* test Test".into();
        page.redact(Edit::Toggle);
        page.redact(Edit::Find("雪.*".into()));
        assert_eq!(page.redaction.as_ref().unwrap().plan(&page).unwrap().1, 2);
        page.redact(Edit::Apply);
        assert_eq!(page.evidence, "[redacted]\r[redacted] test Test");
        page.redact(Edit::Find("test".into()));
        page.redact(Edit::Replacement("$1".into()));
        page.redact(Edit::Apply);
        assert_eq!(page.evidence, "[redacted]\r[redacted] $1 Test");
        page.redact(Edit::Undo);
        page.redact(Edit::Undo);
        assert_eq!(page.evidence, "[redacted]\r[redacted] test Test");
    }

    #[test]
    fn invalid_edits_leave_preview_unchanged_and_the_limit_counts_utf8_bytes() {
        let mut page = PageState::default();
        page.evidence = "x".repeat(openrouter::HARD_INPUT / 2);
        page.redact(Edit::Toggle);
        for (find, replace) in [("", ""), ("X", ""), ("x", "x"), ("x", "雪")] {
            page.redact(Edit::Find(find.into()));
            page.redact(Edit::Replacement(replace.into()));
            assert!(
                !page
                    .redaction
                    .as_ref()
                    .unwrap()
                    .plan(&page)
                    .is_ok_and(|(changes, _)| !changes.is_empty())
            );
            page.redact(Edit::Apply);
            assert!(page.redaction.as_ref().unwrap().undo.is_empty());
        }
        page.redact(Edit::Replacement("é".into()));
        page.redact(Edit::Apply);
        assert_eq!(page.evidence, "é".repeat(openrouter::HARD_INPUT / 2));
        page.redaction.as_mut().unwrap().clear_undo();
        page.redact(Edit::Undo);
        assert_eq!(page.evidence.len(), openrouter::HARD_INPUT);
    }

    #[test]
    fn question_redaction_keeps_the_command_and_undo_in_their_own_fields() {
        let mut page = PageState::default();
        page.task = Some(Task::CommandOutput);
        page.command = Some(command::Line::Omitted(Zeroizing::new(
            "inspect secret".into(),
        )));
        page.evidence = "Completed command · exit 0\r1: secret".into();
        page.question = "Where is secret?".into();
        page.redact(Edit::Toggle);
        page.redact(Edit::Find("secret".into()));
        page.redact(Edit::Scope(Scope::Question));
        assert!(page.redaction_pending());
        page.redact(Edit::Apply);
        assert_eq!(page.question, "Where is [redacted]?");
        assert!(!page.input_edited && page.evidence.ends_with("1: secret"));
        page.redact(Edit::Undo);
        assert_eq!(page.question, "Where is secret?");
        page.redact(Edit::Find("secret".into()));
        page.redact(Edit::Apply);
        page.edit_question("New question".into());
        page.redact(Edit::Undo);
        assert_eq!(page.question, "New question");
        page.redact(Edit::Scope(Scope::Preview));
        page.redact(Edit::Find("secret".into()));
        page.redact(Edit::Apply);
        page.redact(Edit::Scope(Scope::Question));
        page.redact(Edit::Undo);
        assert_eq!(page.question, "New question");
        assert!(page.evidence.ends_with("1: [redacted]"));
        assert_eq!(page.command.as_ref().unwrap().omitted(), "inspect secret");
    }

    #[test]
    fn all_fields_mask_together_without_touching_the_hidden_command_and_undo_as_one() {
        let mut page = PageState::default();
        page.task = Some(Task::CommandOutput);
        page.evidence = "src=192.0.2.4 [2001:db8::1]:443".into();
        page.command = Some(command::Line::Omitted(Zeroizing::new(
            "inspect 192.0.2.4".into(),
        )));
        page.stage_excerpt(Attachment::WebChat {
            web_chat: "192.0.2.4:25 ip-1".into(),
        });
        page.question = "Does 2001:db8:0:0:0:0:0:1 match 192.0.2.5?".into();
        page.redact(Edit::Toggle);
        page.redact(Edit::Scope(Scope::All));
        assert_eq!(page.redaction.as_ref().unwrap().plan(&page).unwrap().1, 3);
        page.redact(Edit::MaskIps);
        assert_eq!(page.evidence, "src=ip-2 [ip-3]:443");
        assert_eq!(page.draft_text(), "ip-2:25 ip-1");
        assert_eq!(page.question, "Does ip-3 match ip-4?");
        assert_eq!(
            page.command.as_ref().unwrap().omitted(),
            "inspect 192.0.2.4"
        );
        assert!(page.input_edited);
        page.redact(Edit::Undo);
        assert_eq!(page.evidence, "src=192.0.2.4 [2001:db8::1]:443");
        assert_eq!(page.draft_text(), "192.0.2.4:25 ip-1");
        assert_eq!(page.question, "Does 2001:db8:0:0:0:0:0:1 match 192.0.2.5?");
        page.redact(Edit::MaskIps);
        page.switch_away();
        page.resume(page.sequence);
        page.redact(Edit::Undo);
        assert_eq!(page.evidence, "src=ip-2 [ip-3]:443");
        assert_eq!(page.draft_text(), "ip-2:25 ip-1");
    }

    #[test]
    fn combined_replacements_reject_the_whole_change_on_any_oversized_result() {
        let mut page = PageState::default();
        page.task = Some(Task::Viewport);
        page.evidence = "雪 192.0.2.3".into();
        page.stage_excerpt(Attachment::RecentReply {
            recent_reply: "雪 192.0.2.4".into(),
        });
        let prefix = "x".repeat(openrouter::HARD_INPUT - 4);
        page.question = format!("{prefix} ::");
        page.redact(Edit::Toggle);
        page.redact(Edit::Scope(Scope::All));
        page.redact(Edit::MaskIps);
        assert_eq!(page.evidence, "雪 192.0.2.3");
        assert_eq!(page.draft_text(), "雪 192.0.2.4");
        page.edit_question(format!("{prefix} 雪"));
        page.redact(Edit::Find("雪".into()));
        page.redact(Edit::Apply);
        assert_eq!(page.evidence, "雪 192.0.2.3");
        assert_eq!(page.draft_text(), "雪 192.0.2.4");
        assert!(page.redaction_pending());
        page.edit_question("雪".into());
        page.redact(Edit::Apply);
        assert_eq!(page.evidence, "[redacted] 192.0.2.3");
        assert_eq!(page.draft_text(), "[redacted] 192.0.2.4");
        assert_eq!(page.question, "[redacted]");
        page.edit_question("Edited".into());
        page.redact(Edit::Undo);
        assert_eq!(page.question, "Edited");
        assert_eq!(page.evidence, "[redacted] 192.0.2.3");
    }

    #[test]
    fn a_follow_up_can_mask_addresses_without_touching_the_approved_capture() {
        let mut page = PageState::default();
        page.task = Some(Task::Viewport);
        page.evidence = "192.0.2.4".into();
        page.question = "Why 192.0.2.4?".into();
        page.turns.push(Turn {
            output: None,
            formatted: Default::default(),
            question: String::new(),
            attachment: None,
            reply: Reply {
                text: "192.0.2.4".into(),
                model: None,
                truncated: false,
                usage: None,
            },
        });
        page.redact(Edit::Toggle);
        page.redact(Edit::Scope(Scope::Preview));
        page.redact(Edit::Find("192".into()));
        assert!(!page.can_attach());
        page.switch_away();
        page.resume(page.sequence);
        assert!(page.redaction_pending());
        page.redact(Edit::Find(String::new()));
        page.redact(Edit::MaskIps);
        assert_eq!(page.question, "Why ip-1?");
        assert_eq!(page.evidence, "192.0.2.4");
        assert_eq!(page.turns[0].reply.text, "192.0.2.4");
        page.redact(Edit::Toggle);
        page.stage_excerpt(Attachment::RecentReply {
            recent_reply: "192.0.2.4".into(),
        });
        page.edit_question("192.0.2.4?".into());
        page.redact(Edit::Toggle);
        page.redact(Edit::Scope(Scope::All));
        page.redact(Edit::MaskIps);
        assert_eq!(page.draft_text(), "ip-1");
        assert_eq!(page.question, "ip-1?");
        assert_eq!(page.evidence, "192.0.2.4");
        assert_eq!(page.turns[0].reply.text, "192.0.2.4");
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
