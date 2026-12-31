use crate::diagnostic_text::approval_multiline_text;
use crate::events::{CommandLink, Events, PromptToken, ShellPrompt};
use crate::interaction::{Interaction, PasteWarning};
use crate::saved_commands::valid_command_text;
use crate::terminal::{FrameStore, ScopedInput, Snapshot, TransportInput};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

/// A clipboard action originates on one pane and one connection. Its worker
/// decides whether the receiving application has actually enabled brackets.
#[derive(Debug)]
pub enum ClipboardPaste {
    New {
        text: String,
        raw: bool,
        connection: u64,
        preferences: Interaction,
    },
    OneLine {
        text: String,
        connection: u64,
    },
    InsertHistory {
        text: String,
        connection: u64,
        command: u64,
    },
    InsertArguments {
        text: String,
        connection: u64,
    },
    // The selected capture may be in a completely different terminal.
    // Resolve the original link again before encoding for the receiving shell.
    RecallHistory {
        source: FrameStore,
        link: CommandLink,
        connection: u64,
        edited: Option<String>,
    },
    InsertDraft {
        text: String,
        prompt: PromptToken,
    },
    InsertReviewed {
        text: String,
        prompt: PromptToken,
    },
    Confirm(PendingPaste),
    ConfirmEdited(PendingPaste, String),
}

#[derive(Debug)]
struct PasteVersion {
    text: String,
    preview: PastePreview,
    warning: PasteWarning,
}

impl PasteVersion {
    fn joined(input: &str) -> Result<Self, String> {
        let text = crate::clipboard::join_lines(input);
        if text.is_empty() {
            return Err("The clipboard has no text to paste as one line.".into());
        }
        if text
            .chars()
            .any(crate::diagnostic_text::approval_requires_escape)
        {
            return Err(
                "Paste as one line cannot include control characters or hidden formatting.".into(),
            );
        }
        Ok(Self {
            preview: PastePreview::render(&text, 4096, str::to_owned),
            text,
            warning: PasteWarning::OneLine,
        })
    }
}

// No Clone: the confirmation consumes the exact payload that was offered.
#[derive(Debug)]
pub struct PendingPaste {
    text: String,
    preview: PastePreview,
    other: Option<Box<PasteVersion>>,
    raw: bool,
    connection: u64,
    origin: Arc<()>,
    bracketed: bool,
    pub warning: PasteWarning,
}

impl PendingPaste {
    pub fn connection(&self) -> u64 {
        self.connection
    }
    pub fn is_raw(&self) -> bool {
        self.raw
    }

    pub fn preview(&self) -> &PastePreview {
        &self.preview
    }

    pub fn editable_line(&self) -> Option<&str> {
        (!self.raw
            && self.warning == PasteWarning::OneLine
            && self.preview.omitted_bytes == 0
            && ClipboardPaste::reviewable_line(&self.text))
        .then_some(&self.text)
    }

    pub fn edit_error(text: &str) -> Option<&'static str> {
        if text.len() > 4096 {
            Some("Shorten the line to 4,096 UTF-8 bytes or fewer.")
        } else if text.trim().is_empty() {
            Some("Enter text to paste.")
        } else if !ClipboardPaste::reviewable_line(text) {
            Some("Remove line breaks, tabs, control characters, or hidden formatting.")
        } else {
            None
        }
    }

    fn confirm(
        self,
        origin: &Arc<()>,
        bracketed: bool,
        edit: Option<String>,
    ) -> Result<Decision, String> {
        if !Arc::ptr_eq(&self.origin, origin) {
            return Err("The pane that requested this paste has closed.".into());
        }
        if !self.raw && self.bracketed != bracketed {
            return Err("The application changed paste mode. Paste again to review it.".into());
        }
        let text = if let Some(text) = edit {
            if self.editable_line().is_none() {
                return Err("This paste is no longer editable.".into());
            }
            if let Some(error) = Self::edit_error(&text) {
                return Err(error.into());
            }
            text
        } else {
            self.text
        };
        Ok(Decision::Send {
            text,
            raw: self.raw,
        })
    }

    pub fn can_toggle_join(&self) -> bool {
        self.other.is_some()
    }

    /// Switch both the bytes and their review together. No clipboard read or
    /// new request can change the pane, connection, or negotiated paste mode.
    pub fn set_joined(&mut self, joined: bool) {
        if (self.warning == PasteWarning::OneLine) != joined
            && let Some(other) = self.other.as_mut()
        {
            std::mem::swap(&mut self.text, &mut other.text);
            std::mem::swap(&mut self.preview, &mut other.preview);
            std::mem::swap(&mut self.warning, &mut other.warning);
        }
    }
}

const PREVIEW_SIDE_BYTES: usize = 128;
const PREVIEW_SIDE_LINES: usize = 3;

#[derive(Debug)]
pub struct PastePreview {
    pub bytes: usize,
    pub lines: usize,
    pub text: String,
    pub omitted_bytes: usize,
    pub tail: String,
}

impl PastePreview {
    fn new(text: &str) -> Self {
        Self::render(text, PREVIEW_SIDE_BYTES * 2, approval_multiline_text)
    }

    fn render(text: &str, full_limit: usize, display: fn(&str) -> String) -> Self {
        let bytes = text.len();
        // A final line break includes its empty following line. CRLF is one
        // separator, even though the preview exposes CR and LF separately.
        let mut lines = usize::from(!text.is_empty());
        let mut input = text.bytes().peekable();
        while let Some(byte) = input.next() {
            match byte {
                b'\r' => {
                    let _ = input.next_if_eq(&b'\n');
                    lines += 1;
                }
                b'\n' => lines += 1,
                _ => {}
            }
        }
        if bytes <= full_limit
            && text
                .match_indices('\n')
                .nth(PREVIEW_SIDE_LINES * 2 - 1)
                .is_none()
        {
            return Self {
                bytes,
                lines,
                text: display(text),
                omitted_bytes: 0,
                tail: String::new(),
            };
        }
        let head = &text[..text.floor_char_boundary(PREVIEW_SIDE_BYTES)];
        let head_end = head
            .match_indices('\n')
            .nth(PREVIEW_SIDE_LINES - 1)
            .map_or(head.len(), |(index, _)| index);
        let tail_start = text.ceil_char_boundary(bytes.saturating_sub(PREVIEW_SIDE_BYTES));
        let tail_start = text[tail_start..]
            .rmatch_indices('\n')
            .nth(PREVIEW_SIDE_LINES - 1)
            .map_or(tail_start, |(index, _)| tail_start + index + 1);
        Self {
            bytes,
            lines,
            text: display(&text[..head_end]),
            omitted_bytes: tail_start - head_end,
            tail: display(&text[tail_start..]),
        }
    }
}

type PasteResult = Result<Option<PendingPaste>, String>;
pub type ClipboardReply = oneshot::Sender<PasteResult>;

#[derive(Debug)]
pub(super) enum Decision {
    Send { text: String, raw: bool },
    Confirm(PendingPaste),
}

impl ClipboardPaste {
    pub fn recall_line(frame: &Snapshot, link: CommandLink) -> Option<&str> {
        frame
            .command_for_link(link)?
            .command
            .as_deref()
            .filter(|text| Self::reviewable_line(text))
    }

    pub fn reviewable_line(text: &str) -> bool {
        valid_command_text(text)
            && !text
                .chars()
                .any(crate::diagnostic_text::approval_requires_escape)
    }

    pub(super) fn evaluate(
        self,
        origin: &Arc<()>,
        connection: u64,
        bracketed: bool,
    ) -> Result<Decision, String> {
        let expected = match &self {
            Self::New { connection, .. }
            | Self::OneLine { connection, .. }
            | Self::InsertArguments { connection, .. }
            | Self::InsertHistory { connection, .. }
            | Self::RecallHistory { connection, .. } => *connection,
            Self::InsertDraft { prompt, .. } | Self::InsertReviewed { prompt, .. } => {
                prompt.connection
            }
            Self::Confirm(pending) | Self::ConfirmEdited(pending, _) => pending.connection,
        };
        if expected != connection {
            return Err("The pane reconnected. Paste again to use the new connection.".into());
        }
        match self {
            Self::InsertDraft { text, .. }
            | Self::InsertReviewed { text, .. }
            | Self::InsertArguments { text, .. } => {
                if !Self::reviewable_line(&text) {
                    return Err(
                        "Use one line of up to 4096 bytes without hidden formatting.".into(),
                    );
                }
                Ok(Decision::Send { text, raw: false })
            }
            Self::RecallHistory {
                source,
                link,
                edited,
                ..
            } => {
                let frame = source.load();
                let original = Self::recall_line(&frame, link)
                    .ok_or("This command is no longer available for insertion.")?;
                if let Some(error) = edited.as_deref().and_then(PendingPaste::edit_error) {
                    return Err(error.into());
                }
                Ok(Decision::Send {
                    text: edited.unwrap_or_else(|| original.to_owned()),
                    raw: false,
                })
            }
            Self::InsertHistory { text, .. } => {
                if !valid_command_text(&text) {
                    return Err("History insertion requires one line of up to 4096 bytes.".into());
                }
                Ok(Decision::Send { text, raw: false })
            }
            Self::OneLine { text, .. } => {
                let PasteVersion {
                    text,
                    preview,
                    warning,
                } = PasteVersion::joined(&text)?;
                Ok(Decision::Confirm(PendingPaste {
                    text,
                    preview,
                    warning,
                    other: None,
                    raw: false,
                    connection,
                    origin: origin.clone(),
                    bracketed,
                }))
            }
            Self::New {
                mut text,
                raw,
                preferences,
                ..
            } => {
                let (prepared, warning) = preferences.clipboard_paste(&text, raw, bracketed);
                text.truncate(prepared.len());
                Ok(match warning {
                    Some(warning) => {
                        let other = if !raw
                            && warning != PasteWarning::ControlCharacters
                            && text.contains(['\r', '\n'])
                        {
                            PasteVersion::joined(&text).ok().map(Box::new)
                        } else {
                            None
                        };
                        Decision::Confirm(PendingPaste {
                            preview: PastePreview::new(&text),
                            text,
                            warning,
                            other,
                            raw,
                            connection,
                            origin: origin.clone(),
                            bracketed,
                        })
                    }
                    None => Decision::Send { text, raw },
                })
            }
            Self::Confirm(pending) => pending.confirm(origin, bracketed, None),
            Self::ConfirmEdited(pending, text) => pending.confirm(origin, bracketed, Some(text)),
        }
    }
}

/// Recheck the exact semantic prompt in the input queue. Explicitly exclude
/// text-matched prompts, which can otherwise be claimed by SSH groups.
pub(super) fn claim_draft_prompt(
    terminal: &wezterm_term::Terminal,
    events: &Events,
    connection: u64,
    prompt: PromptToken,
    text: &str,
) -> bool {
    if connection == 0
        || connection != prompt.connection
        || !ClipboardPaste::reviewable_line(text)
        || !events.idle_shell(connection)
        || events.shell_prompt() != Some(ShellPrompt::Ready(prompt))
        || !terminal.at_shell_input_start()
        || terminal.synchronized_output()
    {
        return false;
    }
    // An application can prefill the input and move Home in one output
    // packet, leaving the cursor exactly at the OSC 133 input boundary.
    let cursor = terminal.cursor_pos();
    let screen = terminal.screen();
    let Some(line) = screen.physical_lines().nth(screen.phys_row(cursor.y)) else {
        return false;
    };
    !line.last_cell_was_wrapped()
        && !line
            .visible_cells()
            .any(|cell| cell.cell_index() + cell.width() > cursor.x && cell.str() != " ")
        && events.claim_shell_prompt(prompt)
}

/// A disconnect can occur after the terminal worker checks the generation
/// and before the transport consumes this message. The transport checks again.
pub(super) fn write(
    writer: &mpsc::UnboundedSender<TransportInput>,
    connection: u64,
    bytes: Vec<u8>,
    reply: ClipboardReply,
) {
    let (ack, received) = oneshot::channel();
    if writer
        .send(TransportInput::Scoped {
            connection,
            bytes,
            reply: ack,
            kind: ScopedInput::Clipboard,
        })
        .is_err()
    {
        let _ = reply.send(Err("Terminal connection is closed".into()));
        return;
    }
    tokio::spawn(async move {
        let result = received
            .await
            .unwrap_or_else(|_| Err("The connection closed before acknowledging paste.".into()));
        let _ = reply.send(result.map(|()| None));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(origin: &Arc<()>, raw: bool) -> PendingPaste {
        let request = ClipboardPaste::New {
            text: "one\r\ntwo \r\n".into(),
            raw,
            connection: 4,
            preferences: Interaction::default(),
        };
        let Decision::Confirm(pending) = request.evaluate(origin, 4, false).unwrap() else {
            panic!("expected an offer for multiline clipboard text");
        };
        pending
    }

    #[test]
    fn delayed_confirmation_cannot_follow_a_pane_or_a_connection_change() {
        let original = Arc::new(());
        assert!(
            ClipboardPaste::Confirm(offer(&original, false))
                .evaluate(&Arc::new(()), 4, false)
                .is_err()
        );
        assert!(
            ClipboardPaste::Confirm(offer(&original, true))
                .evaluate(&original, 5, false)
                .is_err()
        );
        assert!(
            ClipboardPaste::Confirm(offer(&original, false))
                .evaluate(&original, 4, true)
                .is_err()
        );
    }

    #[test]
    fn confirmed_text_is_the_prepared_original_and_raw_ignores_bracket_changes() {
        let pane = Arc::new(());
        for (raw, bracketed, expected) in [
            (false, false, "one\r\ntwo"),
            (true, true, "one\r\ntwo \r\n"),
        ] {
            let pending = offer(&pane, raw);
            assert_eq!(pending.preview().bytes, expected.len());
            assert_eq!(pending.preview().lines, if raw { 3 } else { 2 });
            assert_eq!(
                pending.preview().text,
                if raw {
                    "one\\r\ntwo \\r\n"
                } else {
                    "one\\r\ntwo"
                }
            );
            let confirmed = ClipboardPaste::Confirm(pending)
                .evaluate(&pane, 4, bracketed)
                .unwrap();
            assert!(
                matches!(confirmed, Decision::Send { text, raw: mode } if text == expected && raw == mode)
            );
        }
        let stale = ClipboardPaste::New {
            text: "one".into(),
            raw: false,
            connection: 4,
            preferences: Interaction::default(),
        };
        assert!(stale.evaluate(&pane, 5, false).is_err());
    }

    fn joined(pane: &Arc<()>, text: &str, bracketed: bool) -> Result<Decision, String> {
        ClipboardPaste::OneLine {
            text: text.into(),
            connection: 7,
        }
        .evaluate(pane, 7, bracketed)
    }

    #[test]
    fn switching_the_review_keeps_the_original_offer_and_uses_the_selected_bytes() {
        let pane = Arc::new(());
        for joined in [true, false] {
            let mut pending = offer(&pane, false);
            assert!(pending.can_toggle_join());
            pending.set_joined(true);
            pending.set_joined(true);
            assert_eq!(pending.warning, PasteWarning::OneLine);
            assert_eq!(pending.preview().text, "one two");
            pending.set_joined(joined);
            if !joined {
                assert_eq!(pending.warning, PasteWarning::MultiLine);
                assert_eq!(pending.preview().lines, 2);
            }
            let expected = if joined { "one two" } else { "one\r\ntwo" };
            assert!(
                matches!(ClipboardPaste::Confirm(pending).evaluate(&pane, 4, false).unwrap(),
                Decision::Send { text, raw: false } if text == expected)
            );
        }
        let mut stale = offer(&pane, false);
        stale.set_joined(true);
        assert!(
            ClipboardPaste::Confirm(stale)
                .evaluate(&pane, 4, true)
                .is_err()
        );
    }

    #[test]
    fn raw_and_unsafe_multiline_pastes_never_offer_a_join() {
        let pane = Arc::new(());
        let mut raw = offer(&pane, true);
        assert!(!raw.can_toggle_join());
        raw.set_joined(true);
        assert!(
            matches!(ClipboardPaste::Confirm(raw).evaluate(&pane, 4, false).unwrap(),
            Decision::Send { text, raw: true } if text == "one\r\ntwo \r\n")
        );
        for text in ["a\n\u{202e}b", "a\n\x1b[201~b", "\n\t "] {
            let request = ClipboardPaste::New {
                text: text.into(),
                raw: false,
                connection: 4,
                preferences: Interaction {
                    trim_paste: false,
                    ..Interaction::default()
                },
            };
            let Decision::Confirm(pending) = request.evaluate(&pane, 4, false).unwrap() else {
                panic!("the original needs confirmation")
            };
            assert!(!pending.can_toggle_join());
        }
    }

    #[test]
    fn only_complete_safe_single_line_offers_accept_edits_and_keep_their_origin() {
        let pane = Arc::new(());
        let request = |text: &str| {
            let Decision::Confirm(pending) = joined(&pane, "echo\n  old", true).unwrap() else {
                panic!("expected review")
            };
            assert_eq!(pending.editable_line(), Some("echo old"));
            ClipboardPaste::ConfirmEdited(pending, text.into())
        };
        let changed = "  echo '雪' \\  ";
        assert!(matches!(request(changed).evaluate(&pane, 7, true).unwrap(),
            Decision::Send { text, raw: false } if text == changed));
        assert!(request("ok").evaluate(&pane, 8, true).is_err());
        assert!(request("ok").evaluate(&Arc::new(()), 7, true).is_err());
        assert!(request("ok").evaluate(&pane, 7, false).is_err());
        for text in [
            " ",
            "one\rtwo",
            "a\nb",
            "a\tb",
            "a\x1b[201~",
            "a\u{200b}b",
            "a\u{202e}b",
        ] {
            assert!(request(text).evaluate(&pane, 7, true).is_err());
        }
        let limit = "é".repeat(2048);
        assert!(request(&limit).evaluate(&pane, 7, true).is_ok());
        assert!(request(&(limit + "!")).evaluate(&pane, 7, true).is_err());
        let Decision::Confirm(long) = joined(&pane, &"a".repeat(4097), true).unwrap() else {
            panic!("expected partial preview")
        };
        assert!(long.editable_line().is_none());
        assert!(
            ClipboardPaste::ConfirmEdited(long, "short".into())
                .evaluate(&pane, 7, true)
                .is_err()
        );
        for raw in [true, false] {
            assert!(
                ClipboardPaste::ConfirmEdited(offer(&pane, raw), "edit".into())
                    .evaluate(&pane, 4, false)
                    .is_err()
            );
        }
    }

    #[test]
    fn one_line_requires_review_and_keeps_shell_text_literal() {
        let pane = Arc::new(());
        for bracketed in [false, true] {
            let Decision::Confirm(pending) = joined(
                &pane,
                "  rg  'two  words'  \r\n\t\r  C:\\src\t雪\n    --files \r",
                bracketed,
            )
            .unwrap() else {
                panic!("the joined text must be reviewed")
            };
            let expected = "  rg  'two  words' C:\\src 雪 --files";
            assert!(!pending.can_toggle_join());
            assert_eq!(pending.warning, PasteWarning::OneLine);
            assert_eq!(pending.preview().text, expected);
            assert_eq!(pending.preview().lines, 1);
            assert_eq!(pending.preview().bytes, expected.len());
            assert!(
                matches!(ClipboardPaste::Confirm(pending).evaluate(&pane, 7, bracketed).unwrap(),
                Decision::Send { text, raw: false } if text == expected)
            );
        }
    }

    #[test]
    fn one_line_rejects_empty_or_hidden_input_and_stale_confirmation() {
        let pane = Arc::new(());
        for input in [
            "",
            "\r\n\t  ",
            "first\n\x1b[201~",
            "\u{202e}hidden",
            "first\u{2028}second",
            "x\0y",
        ] {
            assert!(joined(&pane, input, true).is_err());
        }
        let request = || {
            let Decision::Confirm(pending) = joined(&pane, "a\nb", false).unwrap() else {
                panic!("expected a preview")
            };
            ClipboardPaste::Confirm(pending)
        };
        assert!(request().evaluate(&pane, 8, false).is_err());
        assert!(request().evaluate(&Arc::new(()), 7, false).is_err());
        assert!(request().evaluate(&pane, 7, true).is_err());
    }

    #[test]
    fn one_line_bounds_large_previews_without_shortening_the_paste() {
        let pane = Arc::new(());
        let text = "雪".repeat(2000);
        let Decision::Confirm(pending) = joined(&pane, &text, false).unwrap() else {
            panic!("expected a preview")
        };
        let preview = pending.preview();
        assert!(preview.omitted_bytes > 0);
        assert_eq!(
            preview.text.len() + preview.tail.len() + preview.omitted_bytes,
            text.len()
        );
        assert!(
            matches!(ClipboardPaste::Confirm(pending).evaluate(&pane, 7, false).unwrap(),
            Decision::Send { text: sent, raw: false } if sent == text)
        );
    }

    #[test]
    fn preview_distinguishes_literal_escapes_from_controls_and_hidden_formatting() {
        let text = "plan\\r\r\n雪\t\u{1b} \u{202e}\u{2066}👩\u{200d}💻\u{e0061}\\u{1b}\r";
        let preview = PastePreview::new(text);
        assert_eq!(preview.bytes, text.len());
        assert_eq!(preview.lines, 3);
        assert_eq!(
            preview.text,
            concat!(
                r"plan\\r\r",
                "\n",
                r"雪\t\u{1b} \u{202e}\u{2066}👩\u{200d}💻\u{e0061}\\u{1b}\r",
            ),
        );
    }

    #[test]
    fn preview_counts_mixed_line_endings_and_the_empty_final_line() {
        for (text, lines) in [
            ("", 0),
            ("text", 1),
            ("\r\n", 2),
            ("a\rb\nc\r\nd", 4),
            ("\n\n", 3),
        ] {
            assert_eq!(PastePreview::new(text).lines, lines, "{text:?}");
        }
    }

    #[test]
    fn preview_keeps_utf8_complete_on_both_sides_of_an_omission() {
        let head = format!("first{}", "a".repeat(PREVIEW_SIDE_BYTES - 6));
        let tail = format!("{}last", "b".repeat(PREVIEW_SIDE_BYTES - 5));
        let middle = format!("雪{}界", "x".repeat(PREVIEW_SIDE_BYTES));
        let text = format!("{head}{middle}{tail}");
        let preview = PastePreview::new(&text);
        assert_eq!(preview.bytes, text.len());
        assert_eq!(preview.lines, 1);
        assert_eq!(preview.text, head);
        assert_eq!(preview.omitted_bytes, middle.len());
        assert_eq!(preview.tail, tail);
    }

    #[test]
    fn preview_bounds_the_displayed_rows_and_keeps_both_ends() {
        let full = "1\n2\n3\n4\n5\n6";
        let complete = PastePreview::new(full);
        assert_eq!(complete.text, full);
        assert_eq!(complete.omitted_bytes, 0);
        assert!(complete.tail.is_empty());
        let text = "first\n2\n3\nmiddle\n5\n6\nlast\n";
        let preview = PastePreview::new(text);
        assert_eq!(preview.lines, 8);
        assert_eq!(preview.text, "first\n2\n3");
        assert_eq!(preview.omitted_bytes, "\nmiddle\n5\n".len());
        assert_eq!(preview.tail, "6\nlast\n");
    }

    #[test]
    fn reviewed_lines_refuse_controls_and_invisible_formatting() {
        assert!(ClipboardPaste::reviewable_line("printf '%s\\n' 'café'"));
        for line in [
            "",
            " \t",
            "uptime\r",
            "first\nsecond",
            "\x1b[201~",
            "ab\u{200b}cd",
            "a\u{202e}b",
            "a\u{2028}b",
        ] {
            assert!(!ClipboardPaste::reviewable_line(line));
        }
        assert!(!ClipboardPaste::reviewable_line(&"x".repeat(4097)));
    }

    #[test]
    fn recall_uses_the_original_command_and_checks_both_connections() {
        let (tx, _) = mpsc::unbounded_channel();
        let mut terminal = crate::terminal::create(
            wezterm_term::TerminalSize {
                cols: 80,
                rows: 8,
                ..Default::default()
            },
            tx,
        );
        terminal.advance_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07git log -5\r\n\x1b]133;C\x07unrelated output\r\n\x1b]133;D;0\x07");
        let mut frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        frame.connection_generation = 7;
        let link = CommandLink {
            generation: 7,
            id: frame.command_history[0].id,
        };
        let source = FrameStore::new(frame.clone());
        let request = |edited: Option<&str>| ClipboardPaste::RecallHistory {
            source: source.clone(),
            link,
            connection: 3,
            edited: edited.map(str::to_owned),
        };
        let pane = Arc::new(());
        for bracketed in [false, true] {
            terminal.advance_bytes(if bracketed {
                b"\x1b[?2004h"
            } else {
                b"\x1b[?2004l"
            });
            let edited = "  git log --grep='café' ";
            for edit in [None, Some(edited)] {
                let Decision::Send { text, raw: false } =
                    request(edit).evaluate(&pane, 3, bracketed).unwrap()
                else {
                    panic!("recall must use normal paste encoding")
                };
                let expected = edit.unwrap_or("git log -5");
                assert_eq!(text, expected);
                let encoded = terminal.encode_paste(&text);
                if bracketed {
                    assert_eq!(encoded, format!("\x1b[200~{expected}\x1b[201~"));
                } else {
                    assert_eq!(encoded, expected);
                }
                assert!(request(edit).evaluate(&pane, 4, bracketed).is_err());
            }
            let limit = "é".repeat(2048);
            assert!(request(Some(&limit)).evaluate(&pane, 3, bracketed).is_ok());
            for bad in [
                "",
                "  ",
                "x\ny",
                "x\ry",
                "x\ty",
                "\x1b[201~",
                "x\u{200b}y",
                "x\u{202e}y",
                &format!("{limit}!"),
            ] {
                assert!(request(Some(bad)).evaluate(&pane, 3, bracketed).is_err());
            }
        }
        // Editing must not turn an expired history link into a generic paste.
        let queued = request(Some("edited"));
        let mut expired = frame.clone();
        expired.command_history = Default::default();
        source.publish(expired);
        assert!(queued.evaluate(&pane, 3, false).is_err());

        source.publish(frame.clone());
        let queued = [request(None), request(Some("edited"))];
        frame.connection_generation = 8;
        source.publish(frame);
        for recall in queued {
            assert!(recall.evaluate(&pane, 3, false).is_err());
        }
    }

    fn draft_shell() -> (wezterm_term::Terminal, Events) {
        let events = Events::default();
        events.command_stream(Some(4));
        let mut terminal = crate::terminal::create(Default::default(), mpsc::unbounded_channel().0);
        terminal.set_notification_handler(Box::new(crate::sound::Alerts {
            events: events.clone(),
            notices: mpsc::channel(1).0,
            player: Default::default(),
        }));
        (terminal, events)
    }

    fn ready(events: &Events) -> PromptToken {
        let Some(ShellPrompt::Ready(prompt)) = events.shell_prompt() else {
            panic!("expected a fresh semantic prompt");
        };
        prompt
    }

    #[test]
    fn draft_claims_one_empty_prompt_and_inserts_without_enter_or_review_tracking() {
        for bracketed in [false, true] {
            let (mut term, events) = draft_shell();
            if bracketed {
                term.advance_bytes(b"\x1b[?2004h");
            }
            term.advance_bytes(b"\x1b]133;A\x07PS C:\\> \x1b]133;B\x07");
            let prompt = ready(&events);
            let request = |text: &str| ClipboardPaste::InsertDraft {
                text: text.into(),
                prompt,
            };
            let pane = Arc::new(());
            for bad in [
                " ",
                "a\nb",
                "\t",
                "\x1b[201~",
                "a\u{202e}b",
                &"a".repeat(4097),
            ] {
                assert!(!claim_draft_prompt(&term, &events, 4, prompt, bad));
                assert!(request(bad).evaluate(&pane, 4, bracketed).is_err());
            }
            let input = "echo '雪  day'";
            assert!(request(input).evaluate(&pane, 5, bracketed).is_err());
            assert!(!claim_draft_prompt(&term, &events, 5, prompt, input));
            assert!(claim_draft_prompt(&term, &events, 4, prompt, input));
            assert!(!claim_draft_prompt(&term, &events, 4, prompt, input));
            assert_eq!(
                events.reviewed_command(prompt),
                crate::events::ReviewedCommand::Unmatched
            );
            let Decision::Send { text, raw: false } =
                request(input).evaluate(&pane, 4, bracketed).unwrap()
            else {
                panic!("expected a normal paste");
            };
            assert_eq!(
                term.encode_paste(&text),
                if bracketed {
                    "\x1b[200~echo '雪  day'\x1b[201~"
                } else {
                    input
                }
            );
        }
    }

    #[test]
    fn draft_rejects_inferred_edited_replaced_and_interrupted_prompts() {
        let (mut term, events) = draft_shell();
        events.observe_matched_shell_prompt();
        let Some(ShellPrompt::Matched(inferred)) = events.shell_prompt() else {
            panic!()
        };
        let claim = |term: &wezterm_term::Terminal, prompt| {
            claim_draft_prompt(term, &events, 4, prompt, "pwd")
        };
        assert!(!claim(&term, inferred));
        let marker = b"\r\n\x1b]133;A\x07$ \x1b]133;B\x07";
        term.advance_bytes(marker);
        let first = ready(&events);
        term.advance_bytes(b"abc\x1b[3D");
        assert!(term.at_shell_input_start());
        assert!(!claim(&term, first));
        term.advance_bytes(marker);
        let second = ready(&events);
        assert!(!claim(&term, first));
        events.invalidate_shell_prompt();
        assert!(!claim(&term, second));
        term.advance_bytes(marker);
        let third = ready(&events);
        term.advance_bytes(b"\x1b[?1049h");
        assert!(!claim(&term, third));
        term.advance_bytes(b"\x1b[?1049l");
        term.advance_bytes(marker);
        let last = ready(&events);
        term.advance_bytes(b"sleep 1\r\n\x1b]133;C\x07");
        assert!(!claim(&term, last));
        events.command_stream(Some(5));
        assert!(!claim(&term, last));
    }

    #[test]
    fn hint_arguments_stay_one_editable_line_on_the_original_connection() {
        let pane = Arc::new(());
        let request = |text: &str| ClipboardPaste::InsertArguments {
            text: text.into(),
            connection: 4,
        };
        for bracketed in [false, true] {
            let args = r"'/work directory/x' /tmp/a.rs";
            assert!(matches!(
                request(args).evaluate(&pane, 4, bracketed).unwrap(),
                Decision::Send { text, raw: false } if text == args
            ));
            assert!(request(args).evaluate(&pane, 5, bracketed).is_err());
            for bad in [
                "",
                "a\nb",
                "a\rb",
                "a\u{202e}b",
                "\x1b[201~",
                &"z".repeat(4097),
            ] {
                assert!(request(bad).evaluate(&pane, 4, bracketed).is_err());
            }
        }
    }

    #[test]
    fn history_insertion_requires_one_line_in_both_paste_modes() {
        let pane = Arc::new(());
        let request = |text: &str| ClipboardPaste::InsertHistory {
            text: text.into(),
            connection: 4,
            command: 9,
        };
        for bracketed in [false, true] {
            for text in ["echo 雪 ", &"x".repeat(4096)] {
                let result = request(text).evaluate(&pane, 4, bracketed).unwrap();
                assert!(
                    matches!(result, Decision::Send { text: sent, raw: false } if sent == text)
                );
            }
            for text in [
                "",
                " ",
                "first\nsecond",
                "first\rsecond",
                "first\r\nsecond",
                "first\tsecond",
                "first\u{2028}second",
                "first\u{2029}second",
                &"x".repeat(4097),
            ] {
                assert!(request(text).evaluate(&pane, 4, bracketed).is_err());
            }
            assert!(request("echo x").evaluate(&pane, 5, bracketed).is_err());
        }
    }
}
