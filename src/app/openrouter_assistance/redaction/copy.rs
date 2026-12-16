//! Mask a local copy for further analysis or for an Open WebUI export.
//! Never edit a live conversation while preparing the new review.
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
            exchange.question.len() <= openrouter::HARD_INPUT,
            "A masked question exceeds 1 MiB"
        );
        anyhow::ensure!(
            exchange.reply.text.len() <= 1024 * 1024,
            "A masked reply exceeds 1 MiB"
        );
    }
    Ok(())
}

// Scan the raw fields that will be sent, before display escaping. In
// particular the destination URL and unsent edits are not part of a chat.
fn chat_fields<'a>(title: &'a str, data: &'a Transcript) -> impl Iterator<Item = &'a str> {
    [title, data.evidence.as_str()]
        .into_iter()
        .chain(data.turns.iter().flat_map(|t| {
            [
                t.attachment.as_deref(),
                Some(t.question.as_str()),
                Some(t.reply.text.as_str()),
                t.reply
                    .model
                    .as_deref()
                    .filter(|id| openrouter::webui::Upload::includes_model(id)),
            ]
            .into_iter()
            .flatten()
        }))
}

pub(in crate::app::openrouter_assistance) fn chat_addresses(
    title: &str,
    data: &Transcript,
) -> usize {
    chat_fields(title, data)
        .flat_map(addresses::recognized)
        .map(|(_, _, ip)| ip)
        .collect::<std::collections::HashSet<_>>()
        .len()
}

pub(in crate::app::openrouter_assistance) fn mask_chat(
    title: &mut String,
    data: &mut Transcript,
) -> anyhow::Result<()> {
    let mut aliases = Aliases::new(chat_fields(title, data));
    replace(&mut aliases, title);
    mask_completed(&mut aliases, data)?;
    // Do not invent identifiers that the receiving server might later
    // interpret as real models when continuing the exported conversation.
    for turn in &mut data.turns {
        turn.reply
            .model
            .take_if(|id| addresses::recognized(id).next().is_some());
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
        let check = Review::prepare_with_limit(
            transcript.task,
            prefs,
            transcript.evidence.clone(),
            review.web_server().cloned(),
            page.input_limit,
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
        let limit = page.input_limit;
        page.open_detached(self.transcript);
        page.input_limit = limit;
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
        let checked = Review::prepare_with_limit(
            Task::Viewport,
            page.prefs.clone(),
            page.evidence.clone(),
            None,
            page.input_limit,
        )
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
    fn chat_masks_the_title_and_completed_messages_without_using_draft_aliases() {
        let mut page = page();
        page.turns[0].reply.model = Some("private/203.0.113.4:80".into());
        let mut title = "Test 192.0.2.2".to_owned();
        let mut data = page.completed().unwrap();
        assert_eq!(chat_addresses(&title, &data), 4);
        mask_chat(&mut title, &mut data).unwrap();
        assert_eq!(title, "Test ip-2");
        assert_eq!(data.evidence, "ip-1 ip-3:22");
        let turn = &data.turns[0];
        assert_eq!(turn.attachment.as_deref(), Some("cmd ip-2"));
        assert_eq!(turn.question, "is ip-2 here?");
        assert_eq!(turn.reply.text, "check [ip-4]:22 and ip-3");
        assert!(turn.reply.model.is_none());
        assert_eq!(chat_addresses(&title, &data), 0);
        assert_eq!(
            page.turns[0].reply.model.as_deref(),
            Some("private/203.0.113.4:80")
        );
        assert_eq!(page.evidence, "ip-1 192.0.2.1:22");
        assert_eq!(page.draft_text(), "192.0.2.1 ip-2");
    }

    #[test]
    fn chat_scrubs_addresses_in_colon_prefixed_and_tagged_model_ids() {
        for label in ["local:1:192.0.2.10", "2001:db8::42:latest", "host-fe80::1"] {
            let mut data = page().completed().unwrap();
            data.turns[0].reply.model = Some(label.into());
            let mut title = "test".to_owned();
            assert_eq!(chat_addresses(&title, &data), 4);
            mask_chat(&mut title, &mut data).unwrap();
            assert!(data.turns[0].reply.model.is_none());
            assert_eq!(chat_addresses(&title, &data), 0);
        }
    }

    #[test]
    fn chat_scan_counts_only_exportable_model_labels_and_keeps_safe_ids() {
        let mut data = page().completed().unwrap();
        data.turns[0].reply.model = Some("ignored\n192.0.2.9".into());
        assert_eq!(chat_addresses("test", &data), 3);
        data.turns[0].reply.model = Some("fixture/ip-2".into());
        let mut title = "[2001:db8::1]".to_owned();
        mask_chat(&mut title, &mut data).unwrap();
        assert_eq!(title, "[ip-3]");
        assert_eq!(data.turns[0].reply.model.as_deref(), Some("fixture/ip-2"));
    }

    #[test]
    fn masked_copy_preserves_a_higher_review_limit_and_the_full_attachment() {
        let mut page = page();
        let limit = *openrouter::InputLimit::CHOICES.last().unwrap();
        page.input_limit = limit;
        let prefix = "x".repeat(openrouter::MAX_INPUT);
        page.attachment = Some(Attachment::Scratchpad {
            scratchpad: format!("{prefix} 192.0.2.2"),
        });
        let ticket = review(&mut page);
        page.mask_conversation(&ticket);
        assert_eq!(page.input_limit, limit);
        assert!(page.review.is_none());
        let draft = page.draft_text();
        assert!(
            draft.starts_with(&prefix) && draft.contains(" ip-") && !draft.contains("192.0.2.2")
        );
    }

    #[test]
    fn expansion_beyond_field_or_context_limit_never_replaces_the_original() {
        for context in [false, true] {
            let mut page = page();
            if context {
                page.turns[0].reply.text = "x".repeat(openrouter::MAX_CONTEXT - 5000);
                page.question = ":: ".repeat(1000);
            } else {
                page.question = format!("{} ::", "x".repeat(openrouter::MAX_INPUT - 3));
            }
            let original = page.question.clone();
            let ticket = review(&mut page);
            page.mask_conversation(&ticket);
            assert!(page.review.is_none() && page.recent.is_empty());
            assert_eq!(page.pane, Some((7, 1)));
            assert_eq!(page.evidence, "ip-1 192.0.2.1:22");
            assert_eq!(page.question, original);
            assert!(page.status.as_deref().unwrap().contains("unchanged"));
        }
    }
}
