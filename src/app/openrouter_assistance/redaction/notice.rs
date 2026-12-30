//! Check the exact messages about to leave the client, after history selection.
//! Keep only counts. No addresses, alias table or alternate drafts are retained.
use super::*;
use std::collections::HashSet;

#[derive(Default)]
pub(in crate::app::openrouter_assistance) struct Notice {
    draft: usize,
    pub(super) earlier: usize,
    second_opinion: bool,
}

impl Notice {
    pub(in crate::app::openrouter_assistance) fn scan(
        review: &Review,
        second_opinion: bool,
    ) -> Self {
        let mut draft = HashSet::new();
        let mut earlier = HashSet::new();
        // Walk back to the last answer. That answer and every preceding
        // message are frozen. A second opinion replays only frozen text.
        let mut frozen = second_opinion;
        for (role, text) in review.conversation_messages().rev() {
            frozen |= role == "assistant";
            let group = if frozen { &mut earlier } else { &mut draft };
            group.extend(addresses::recognized(text).map(|(_, _, ip)| ip));
        }
        Self {
            draft: draft.len(),
            earlier: earlier.len(),
            second_opinion,
        }
    }

    pub(in crate::app::openrouter_assistance) fn view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        review: &Review,
        idle: bool,
    ) -> Option<KeyedView> {
        let text = match (self.draft, self.earlier) {
            (0, 0) => return None,
            (0, prior) => format!(
                "Unmasked IP addresses in earlier messages ({prior}). This request includes them."
            ),
            (new, 0) => format!("Unmasked IP addresses in draft ({new})"),
            (new, prior) => format!(
                "Unmasked IP addresses in draft ({new}) and earlier messages ({prior}). Masking the draft leaves earlier messages unchanged."
            ),
        };
        let ticket = review.ticket();
        let copy = review.ticket();
        Some(KeyedView::new(
            "ip-notice",
            StackPanel::new().spacing(6.0).children((
                TextBlock::new().text(text).text_wrapping(TextWrapping::Wrap),
                if self.earlier > 0 {
                    TextBlock::new()
                        .text(if self.second_opinion {
                            "Mask the conversation for comparison. The first answer stays local. The original and its draft stay in Recent analyses."
                        } else {
                            "A masked copy replaces IPs in the history and draft. The original and its connections stay in Recent analyses."
                        })
                        .text_wrapping(TextWrapping::Wrap).into()
                } else { View::empty() },
                StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                    if self.earlier > 0 {
                        Button::new().is_enabled(idle)
                            .on_click(ctx.callback(move |_| message(Action::MaskConversation(id, copy.clone()))))
                            .content("Make masked copy")
                    } else { View::empty() },
                    if self.draft > 0 {
                        Button::new()
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| message(Action::MaskDraft(id, ticket.clone()))))
                            .content("Mask draft IPs")
                    } else { View::empty() },
                )),
            )),
        ))
    }
}

impl PageState {
    pub(in crate::app::openrouter_assistance) fn mask_reviewed_draft(&mut self, ticket: &Arc<()>) {
        if self.opinion.is_some()
            || self.redaction.is_some()
            || !self
                .review
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(&r.ticket(), ticket))
        {
            return;
        }
        self.redact(Edit::Toggle);
        self.redact(Edit::Scope(Scope::All));
        self.redact(Edit::MaskIps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn review(first: &str) -> Review {
        Review::prepare(
            Task::Viewport,
            Preferences {
                model: "fixture/test".into(),
                ..Default::default()
            },
            first.into(),
        )
        .unwrap()
    }

    #[test]
    fn exposure_count_and_mask_share_the_same_log_and_range_boundaries() {
        let evidence = "tcp:443:192.0.2.1-192.0.2.2 host-2001:db8::1: link down";
        let request = review(evidence);
        assert_eq!(Notice::scan(&request, false).draft, 3);
        let masked = addresses::Aliases::default().mask(evidence).unwrap();
        assert_eq!(masked.as_str(), "tcp:443:ip-1-ip-2 host-ip-3: link down");
        assert_eq!(Notice::scan(&review(&masked), false).draft, 0);
    }

    #[test]
    fn history_and_comparisons_report_only_addresses_in_the_reviewed_path() {
        let quote = Attachment::WebChat {
            web_chat: "192.0.2.4:221".into(),
        };
        let history = [
            ("192.0.2.5", Some(&quote), "2001:db8::2"),
            ("192.0.2.6", None, "192.0.2.7"),
        ];
        let comparison = review("192.0.2.4")
            .second_opinion(history.into_iter())
            .unwrap();
        let replay = Notice::scan(&comparison, true);
        assert_eq!((replay.draft, replay.earlier), (0, 4));
        let follow = review("192.0.2.4")
            .conversation([history[0]], "192.0.2.4 192.0.2.9", Some(&quote))
            .unwrap();
        let included = Notice::scan(&follow, false);
        assert_eq!((included.draft, included.earlier), (2, 3));
        let masked = review("ip-1").conversation([], "ip-2", None).unwrap();
        let none = Notice::scan(&masked, false);
        assert_eq!((none.draft, none.earlier), (0, 0));
    }

    #[test]
    fn only_the_current_review_can_reopen_for_masking() {
        let mut page = PageState::default();
        page.task = Some(Task::Viewport);
        page.evidence = "192.0.2.4".into();
        page.question = "192.0.2.4?".into();
        page.stage_excerpt(Attachment::RecentReply {
            recent_reply: "192.0.2.4".into(),
        });
        let request = review(&page.evidence)
            .conversation([], &page.question, page.attachment.as_ref())
            .unwrap();
        let scanned = Notice::scan(&request, false);
        assert_eq!((scanned.draft, scanned.earlier), (1, 0));
        let ticket = request.ticket();
        page.review = Some(request);
        page.mask_reviewed_draft(&Arc::new(()));
        assert!(page.review.is_some() && page.redaction.is_none());
        page.mask_reviewed_draft(&ticket);
        assert!(page.review.is_none() && page.redaction.is_some());
        assert_eq!(page.question, "ip-1?");
        assert_eq!(page.draft_text(), "ip-1");
        assert_eq!(page.evidence, "ip-1");
        page.redact(Edit::Undo);
        page.mask_reviewed_draft(&ticket);
        assert_eq!(page.question, "192.0.2.4?");
        assert_eq!(page.evidence, "192.0.2.4");
    }
}
