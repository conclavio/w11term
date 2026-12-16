//! The quoted command lives in one place. Once included, keep only the
//! position of the output, never a second copy of an unredacted command.
use super::*;

const HEADER: &str = "Command line (quoted)\r";

pub(super) enum Line {
    Omitted(Zeroizing<String>),
    Included(usize),
}

impl Line {
    pub(super) fn from_capture(entry: &wezterm_term::CompletedCommand) -> Option<Self> {
        entry
            .command
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| {
                Self::Omitted(Zeroizing::new(
                    display_safe(s).replace("\r\n", "\r").replace('\n', "\r"),
                ))
            })
    }

    #[cfg(test)]
    pub(super) fn omitted(&self) -> &str {
        match self {
            Self::Omitted(line) => line,
            Self::Included(_) => panic!("expected an omitted command"),
        }
    }

    fn set_included(&mut self, text: &mut String, include: bool) -> bool {
        match (&*self, include) {
            (Self::Omitted(line), true) => {
                let prefix = format!("{HEADER}{}\r", line.as_str());
                text.insert_str(0, &prefix);
                *self = Self::Included(prefix.len());
            }
            (Self::Included(offset), false) => {
                let Some(command) = text
                    .get(..*offset)
                    .and_then(|s| s.strip_prefix(HEADER))
                    .and_then(|s| s.strip_suffix('\r'))
                else {
                    return false;
                };
                let line = Zeroizing::new(command.to_owned());
                text.replace_range(..*offset, "");
                *self = Self::Omitted(line);
            }
            _ => return false,
        }
        true
    }
}

// Normal edits change just one side. A bulk redaction may change both, so
// accept the old status heading only at an unambiguous line boundary.
fn moved_boundary(before: &str, after: &str, offset: usize) -> Option<usize> {
    let (prefix, output) = before.split_at_checked(offset)?;
    if after.starts_with(prefix) {
        return Some(offset);
    }
    let valid = |n| {
        let command = after.get(..n)?.strip_prefix(HEADER)?;
        command.ends_with('\r').then_some(n)
    };
    if !output.is_empty()
        && after.ends_with(output)
        && let Some(n) = valid(after.len() - output.len())
    {
        return Some(n);
    }
    let (heading, _) = output.split_once('\r')?;
    if !heading.starts_with("Completed command · ") && !heading.starts_with("Result ") {
        return None;
    }
    let marker = format!("\r{heading}\r");
    let (at, _) = after.split_once(&marker)?;
    if at.len() != after.rfind(&marker)? {
        return None;
    }
    valid(at.len() + 1)
}

impl PageState {
    pub(super) fn change_command(&mut self, sequence: u64, include: bool) -> bool {
        if sequence != self.sequence
            || !self.editable()
            || self.redaction.is_some()
            || self.editing_quote()
        {
            return false;
        }
        let Some(line) = self.command.as_mut() else {
            return false;
        };
        let text = self
            .attachment
            .as_mut()
            .filter(|_| !self.edit_primary)
            .map(Attachment::text_mut)
            .unwrap_or(&mut self.evidence);
        if line.set_included(text, include) {
            self.sequence += 1;
            self.input_edited |= self.turns.is_empty();
            self.review = None;
            self.status = None;
            return true;
        }
        false
    }

    pub(super) fn track_command_edit(command: &mut Option<Line>, before: &str, after: &str) {
        if let Some(Line::Included(offset)) = command {
            if let Some(next) = moved_boundary(before, after, *offset) {
                *offset = next;
            } else {
                // The user rewrote the structure. Leave the exact text alone
                // and withdraw the shortcut rather than remove unrelated rows.
                *command = None;
            }
        }
    }

    pub(super) fn command_toggle(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> Option<KeyedView> {
        let sequence = self.sequence;
        if self.editing_quote() {
            return None;
        }
        let include = matches!(self.command.as_ref()?, Line::Omitted(_));
        let (label, note) = if include {
            (
                "Include command line",
                "Command omitted. Check arguments for secrets before sharing.",
            )
        } else {
            (
                "Remove command line",
                "Command included. Check the preview for sensitive arguments.",
            )
        };
        Some(KeyedView::new(
            "command-toggle",
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(10.0)
                .children((
                    Button::new()
                        .automation_name(label)
                        .is_enabled(idle && self.redaction.is_none())
                        .on_click(
                            ctx.callback(move |_| {
                                message(Action::CommandLine(id, sequence, include))
                            }),
                        )
                        .content(label),
                    TextBlock::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center)
                        .font_size(12.0)
                        .text_wrapping(TextWrapping::Wrap)
                        .text(note),
                )),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(page: &mut PageState, text: &str) {
        PageState::track_command_edit(&mut page.command, &page.evidence, text);
        page.evidence = text.into();
    }

    fn draft() -> PageState {
        let mut page = PageState::default();
        page.command = Some(Line::Omitted(Zeroizing::new(
            "check private\rnext 雪".into(),
        )));
        page.evidence = "Completed command · exit 1\rCaptured output\r1: private failed".into();
        page
    }

    #[test]
    fn initial_quotes_preserve_command_boundaries_and_redactions_across_draft_switches() {
        let mut page = draft();
        page.task = Some(Task::CommandOutput);
        page.question = "Still happening?".into();
        page.change_command(0, true);
        let original = page.evidence.clone();
        let old = page.sequence;
        page.redact(redaction::Edit::Toggle);
        page.redact(redaction::Edit::Find("private".into()));
        assert!(page.quote_target().is_none());
        page.redact(redaction::Edit::Toggle);
        assert_eq!(page.quote_target(), Some("first question"));
        page.stage_excerpt(Attachment::WebChat {
            web_chat: "older private result".into(),
        });
        assert!(page.quote_target().is_none());
        page.switch_excerpt(old);
        page.change_command(page.sequence, false);
        page.redact(redaction::Edit::Toggle);
        page.redact(redaction::Edit::Find("private".into()));
        page.switch_excerpt(page.sequence);
        assert!(page.editing_quote());
        page.redact(redaction::Edit::Apply);
        assert_eq!(page.draft_text(), "older [redacted] result");
        assert_eq!(page.evidence, original);
        page.switch_excerpt(page.sequence);
        assert_eq!(page.draft_text(), original);
        page.redact(redaction::Edit::Toggle);
        page.redact(redaction::Edit::Find("private".into()));
        page.remove_attachment(page.sequence);
        assert!(page.has_initial_quote());
        page.switch_away();
        page.resume(page.sequence);
        assert!(page.edit_primary && page.redaction_pending());
        page.redact(redaction::Edit::Apply);
        page.redact(redaction::Edit::Toggle);
        page.change_command(page.sequence, false);
        assert_eq!(
            page.command.as_ref().unwrap().omitted(),
            "check [redacted]\rnext 雪"
        );
        assert!(!page.evidence.contains("private"));
        page.switch_excerpt(page.sequence);
        assert_eq!(page.draft_text(), "older [redacted] result");
        page.remove_attachment(page.sequence);
        assert_eq!(page.question, "Still happening?");
        assert!(page.attachment.is_none());
        page.change_command(page.sequence, true);
        assert_eq!(page.draft_text(), original.replace("private", "[redacted]"));
    }

    #[test]
    fn toggling_preserves_redactions_in_multiline_commands_and_output() {
        let mut page = draft();
        page.change_command(0, true);
        assert!(
            page.evidence
                .starts_with("Command line (quoted)\rcheck private\rnext 雪\r")
        );
        page.redact(redaction::Edit::Toggle);
        page.redact(redaction::Edit::Find("private".into()));
        page.redact(redaction::Edit::Apply);
        page.change_command(page.sequence, false);
        assert!(page.evidence.starts_with(HEADER));
        page.redact(redaction::Edit::Toggle);
        let masked = page.evidence.clone();
        page.change_command(page.sequence, false);
        assert_eq!(
            page.evidence,
            "Completed command · exit 1\rCaptured output\r1: [redacted] failed"
        );
        assert_eq!(
            page.command.as_ref().unwrap().omitted(),
            "check [redacted]\rnext 雪"
        );
        page.change_command(page.sequence, true);
        assert_eq!(page.evidence, masked);
        assert!(!page.evidence.contains("private"));
    }

    #[test]
    fn explicit_edits_on_either_side_and_stale_toggle_actions_are_safe() {
        let mut page = draft();
        page.change_command(0, true);
        page.change_command(0, false);
        assert!(page.evidence.starts_with(HEADER));
        let shorter = page.evidence.replace("check private\rnext 雪", "other");
        edit(&mut page, &shorter);
        edit(&mut page, "Command line (quoted)\rother\rnow only this row");
        page.change_command(page.sequence, false);
        assert_eq!(page.evidence, "now only this row");
        assert_eq!(page.command.as_ref().unwrap().omitted(), "other");
        page.change_command(page.sequence, true);
        edit(&mut page, "A fully rewritten preview");
        page.change_command(page.sequence, false);
        assert!(page.command.is_none());
        assert_eq!(page.evidence, "A fully rewritten preview");
    }

    #[test]
    fn a_follow_up_only_edits_the_pending_result_and_loses_approval() {
        let mut page = draft();
        let original = page.evidence.clone();
        page.attachment = Some(Attachment::Command(
            "Result 1 · exit 0\rCaptured output\r1: ok".into(),
        ));
        let prefs = Preferences {
            model: "fixture/model".into(),
            ..Preferences::default()
        };
        page.review = Some(Review::prepare(Task::CommandOutput, prefs, original.clone()).unwrap());
        page.change_command(0, true);
        assert!(page.review.is_none() && page.draft_text().starts_with(HEADER));
        page.change_command(page.sequence, false);
        assert_eq!(
            page.draft_text(),
            "Result 1 · exit 0\rCaptured output\r1: ok"
        );
        assert_eq!(page.evidence, original);
    }

    #[test]
    fn ambiguous_edited_boundaries_do_not_remove_a_guessed_range() {
        let original = "Command line (quoted)\rfirst\rCompleted command · exit 0\r1: before";
        let ambiguous = "Command line (quoted)\rchanged\rCompleted command · exit 0\rtext\rCompleted command · exit 0\r1: after";
        assert_eq!(
            moved_boundary(original, ambiguous, original.find("Completed").unwrap()),
            None
        );
    }
}
