//! Build a detached transcript locally. The live analysis is untouched until
//! every field and the complete follow-up fit the same limits as a real request.
use super::*;
use addresses::Aliases;
use w11term::openrouter::saved::Transcript;

struct Copy {
    transcript: Transcript,
    attachment: Option<Attachment>,
    question: String,
    command: Option<command::Line>,
}

fn replace(aliases: &mut Aliases, text: &mut String) {
    if let Some(mut masked) = aliases.mask(text) {
        std::mem::swap(text, &mut masked);
    }
}

/// Prepare the whole path, including the first model answer kept locally for
/// side-by-side comparison. A second opinion never includes a pending draft.
fn mask_completed(aliases: &mut Aliases, transcript: &mut Transcript) -> anyhow::Result<()> {
    replace(aliases, &mut transcript.evidence);
    for exchange in &mut transcript.turns {
        if let Some(extra) = &mut exchange.attachment {
            replace(aliases, extra.text_mut());
        }
        replace(aliases, &mut exchange.question);
        replace(aliases, &mut exchange.reply.text);
        anyhow::ensure!(
            exchange.question.len() <= openrouter::MAX_INPUT,
            "A masked question exceeds 16 KiB"
        );
        anyhow::ensure!(
            exchange.reply.text.len() <= 1024 * 1024,
            "A masked reply exceeds 1 MiB"
        );
    }
    Ok(())
}

impl Copy {
    fn build(page: &PageState, review: &Review) -> anyhow::Result<Self> {
        let mut transcript = page
            .completed()
            .ok_or_else(|| anyhow::anyhow!("No completed analysis"))?;
        let opinion = page.opinion.is_some();
        let local_reply = transcript
            .turns
            .last()
            .filter(|_| opinion)
            .map(|t| t.reply.text.as_str());
        let mut aliases = Aliases::new(
            review
                .conversation_messages()
                .map(|(_, text)| text)
                .chain(local_reply),
        );
        mask_completed(&mut aliases, &mut transcript)?;
        let mut prefs = page.prefs.clone();
        prefs.model = review.model().to_owned();
        let check = Review::prepare_via(
            transcript.task,
            prefs,
            transcript.evidence.clone(),
            review.web_server().cloned(),
        )?;
        let history = transcript.turns.iter().map(|turn| {
            (
                turn.question.as_str(),
                turn.attachment.as_ref(),
                turn.reply.text.as_str(),
            )
        });
        if opinion {
            check.second_opinion(history)?;
            return Ok(Self {
                transcript,
                attachment: None,
                command: None,
                question: String::new(),
            });
        }
        let mut attachment = page.attachment.clone();
        let mut command = None;
        if let Some(extra) = &mut attachment {
            replace(&mut aliases, extra.text_mut());
            // Keep the toggle only for a command explicitly included in this
            // draft. An omitted command belongs to the original conversation.
            if let Some(command::Line::Included(offset)) = &page.command
                && let Some(before) = &page.attachment
            {
                command = Some(command::Line::Included(*offset));
                PageState::track_command_edit(&mut command, before, extra);
            }
        }
        let mut question = page.question.clone();
        replace(&mut aliases, &mut question);
        // Aliases can expand short IPv6 literals. Validate before archiving
        // anything, and never reuse the old approval for the new text.
        check.conversation(
            history,
            &question.replace("\r\n", "\n").replace('\r', "\n"),
            attachment.clone().map(Attachment::normalized).as_ref(),
        )?;
        Ok(Self {
            transcript,
            attachment,
            question,
            command,
        })
    }

    fn open(self, page: &mut PageState) {
        let opinion = page.opinion.take();
        page.open_detached(self.transcript);
        page.attachment = self.attachment;
        page.question = self.question;
        page.command = self.command;
        if let Some(mut panel) = opinion {
            panel.reset_approval();
            page.opinion = Some(panel);
            page.status = Some("Masked copy ready. Review the second opinion again. The original and draft are in Recent analyses.".into());
        } else {
            page.status = Some("Opened a masked copy. The original is in Recent analyses. Review this copy before sending.".into());
        }
    }
}

impl PageState {
    pub(in crate::app::openrouter_assistance) fn mask_conversation(&mut self, ticket: &Arc<()>) {
        let Some(review) = self.review.as_ref().filter(|review| {
            ((self.conversation_visible() && self.redaction.is_none())
                || (self.pending.is_none()
                    && self.opinion.as_ref().is_some_and(|p| p.second.is_none())))
                && self.addresses.earlier > 0
                && Arc::ptr_eq(&review.ticket(), ticket)
        }) else {
            return;
        };
        match Copy::build(self, review) {
            Ok(copy) => copy.open(self),
            Err(error) => {
                self.review = None;
                if let Some(panel) = &mut self.opinion {
                    panel.reset_approval();
                }
                self.status = Some(format!(
                    "Could not make a masked copy. Your draft is unchanged. {error:#}"
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> PageState {
        let mut page = PageState::default();
        page.task = Some(Task::Viewport);
        page.prefs.model = "fixture/model".into();
        page.pane = Some((7, 1));
        page.evidence = "ip-1 192.0.2.1:22".into();
        page.turns.push(Turn {
            output: None,
            attachment: Some(Attachment::Command("cmd 192.0.2.2".into())),
            question: "is 192.0.2.2 here?".into(),
            reply: Reply {
                text: "check [2001:db8::1]:22 and 192.0.2.1".into(),
                model: None,
                usage: None,
                truncated: false,
            },
            formatted: Default::default(),
        });
        page.question = "Try 2001:db8::1?".into();
        page.attachment = Some(Attachment::Viewport {
            viewport: "192.0.2.1 ip-2".into(),
        });
        page
    }

    fn review(page: &mut PageState) -> Arc<()> {
        let checked = Review::prepare(Task::Viewport, page.prefs.clone(), page.evidence.clone())
            .unwrap()
            .conversation(
                page.turns.iter().map(Turn::parts),
                &page.question,
                page.attachment.as_ref(),
            )
            .unwrap();
        let ticket = checked.ticket();
        page.addresses = Notice::scan(&checked, false);
        page.review = Some(checked);
        ticket
    }

    #[test]
    fn masked_branch_is_detached_and_original_session_and_draft_survive() {
        let mut page = page();
        let ticket = review(&mut page);
        page.mask_conversation(&Arc::new(()));
        assert!(page.review.is_some() && page.recent.is_empty());
        page.mask_conversation(&ticket);
        assert!(page.review.is_none() && page.terminal().is_none() && page.saved_origin.is_none());
        assert_eq!(page.evidence, "ip-1 ip-3:22");
        assert_eq!(page.turns[0].attachment.as_deref(), Some("cmd ip-4"));
        assert_eq!(page.turns[0].question, "is ip-4 here?");
        assert_eq!(page.turns[0].reply.text, "check [ip-5]:22 and ip-3");
        assert_eq!(page.question, "Try ip-5?");
        assert_eq!(page.draft_text(), "ip-3 ip-2");
        assert_eq!(page.selected_model(), "fixture/model");
        let original = page.sequence;
        page.mask_conversation(&ticket);
        assert_eq!(page.recent.len(), 1);
        page.resume(original);
        assert_eq!(page.pane, Some((7, 1)));
        assert_eq!(page.evidence, "ip-1 192.0.2.1:22");
        assert_eq!(page.question, "Try 2001:db8::1?");
        assert_eq!(page.draft_text(), "192.0.2.1 ip-2");
        assert!(page.turns[0].reply.text.contains("2001:db8::1"));
        assert!(page.review.is_none());
    }

    #[test]
    fn expansion_beyond_field_or_context_limit_never_replaces_the_original() {
        for reply in [false, true] {
            let mut page = page();
            if reply {
                page.turns[0].reply.text = ":: ".repeat(16_000);
            } else {
                page.turns[0].question = ":: ".repeat(4_000);
            }
            let ticket = review(&mut page);
            page.mask_conversation(&ticket);
            assert!(page.review.is_none() && page.recent.is_empty());
            assert_eq!(page.pane, Some((7, 1)));
            assert_eq!(page.evidence, "ip-1 192.0.2.1:22");
            assert_eq!(page.question, "Try 2001:db8::1?");
            assert!(page.status.as_deref().unwrap().contains("unchanged"));
        }
    }
}
