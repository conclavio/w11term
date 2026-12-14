use super::*;
use openrouter::{MAX_CONTEXT, MAX_HISTORY, MAX_INPUT};

pub(super) const CONTINUATION: &str = "Continue where your previous answer stopped. Skip the sections already covered. If a command, code block or table was cut off, repeat it in full.";

fn input_bytes(text: &str) -> usize {
    // Review converts CRLF and single CR to LF. Saved exchanges are already
    // in their outbound form, including any newlines in the model reply.
    text.len() - text.matches("\r\n").count()
}

impl Turn {
    fn context_bytes(&self) -> usize {
        self.question.len()
            + self.reply.text.len()
            + self.attachment.as_ref().map_or(0, Attachment::quoted_bytes)
    }
}

pub(super) struct Usage {
    bytes: usize,
    replies: usize,
    oversized: Option<&'static str>,
}

impl PageState {
    pub(super) fn context_usage(&self) -> Usage {
        let evidence = input_bytes(&self.evidence);
        let question = if self.can_continue() {
            CONTINUATION.len()
        } else {
            input_bytes(&self.question)
        };
        let extra = self.attachment.as_deref().map_or(0, input_bytes);
        let quoted = self
            .attachment
            .as_ref()
            .map_or(0, |text| text.quoted_bytes() - text.len() + extra);
        Usage {
            bytes: evidence
                + self.turns.iter().map(Turn::context_bytes).sum::<usize>()
                + question
                + quoted,
            replies: self.turns.len(),
            oversized: [
                (evidence, "original input"),
                (question, "question"),
                (extra, "attachment"),
            ]
            .into_iter()
            .find(|(bytes, _)| *bytes > MAX_INPUT)
            .map(|(_, label)| label),
        }
    }
}

impl Usage {
    pub(super) fn caption(&self) -> String {
        format!(
            "Context with original input · {} of {MAX_HISTORY} prior replies · {} bytes of 64 KiB",
            self.replies, self.bytes
        )
    }

    pub(super) fn warning(&self) -> Option<String> {
        if let Some(label) = self.oversized {
            Some(format!(
                "Shorten the {label} to 16 KiB to review this request."
            ))
        } else if self.replies > MAX_HISTORY {
            Some("Too many replies. Branch from an earlier reply or start over with the original input.".into())
        } else if self.bytes > MAX_CONTEXT {
            Some(format!(
                "{} bytes over the context limit. Shorten the draft, branch from an earlier reply or start over.",
                self.bytes - MAX_CONTEXT
            ))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(text: &str) -> Turn {
        Turn {
            question: String::new(),
            attachment: None,
            reply: Reply {
                text: text.into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        }
    }

    #[test]
    fn context_counts_utf8_normalized_edits_and_quoted_source_headers() {
        let mut page = PageState::default();
        page.evidence = "雪\r\nx\r".into();
        page.question = "why\r\n?".into();
        page.attachment = Some(Attachment::Command("π\r\n".into()));
        let mut prior = turn("reply\r\n");
        prior.question = "q".into();
        prior.attachment = Some(Attachment::Selection {
            selection: "old".into(),
        });
        page.turns.push(prior);
        let expected = "雪\nx\nwhy\n?reply\r\nq".len()
            + Attachment::Command("π\n".into()).quoted_bytes()
            + page.turns[0].attachment.as_ref().unwrap().quoted_bytes();
        assert_eq!(page.context_usage().bytes, expected);
        page.attachment = None;
        page.turns[0].reply.truncated = true;
        page.question.clear();
        let continuation = page.context_usage().bytes;
        assert!(page.draft_continuation(0, 1));
        assert_eq!(page.context_usage().bytes, continuation);
    }

    #[test]
    fn only_exceeding_the_limits_blocks_review() {
        let mut page = PageState::default();
        page.evidence = "a".repeat(MAX_INPUT);
        page.question = "é".repeat(MAX_INPUT / 2);
        page.turns = (0..MAX_HISTORY).map(|_| turn("x")).collect();
        let remaining = MAX_CONTEXT - page.context_usage().bytes;
        page.turns[0].reply.text.push_str(&"a".repeat(remaining));
        assert!(page.context_usage().warning().is_none());
        page.turns[0].reply.text.push('π');
        assert!(
            page.context_usage()
                .warning()
                .unwrap()
                .starts_with("2 bytes over")
        );
        page.turns[0] = turn("x");
        page.turns.push(turn("y"));
        assert!(page.context_usage().warning().unwrap().contains("replies"));
        page.turns.pop();
        page.question.push('x');
        assert!(page.context_usage().warning().unwrap().contains("question"));
        page.question.clear();
        page.attachment = Some(Attachment::Command(" ".repeat(MAX_INPUT + 1)));
        assert!(
            page.context_usage()
                .warning()
                .unwrap()
                .contains("attachment")
        );
    }
}
