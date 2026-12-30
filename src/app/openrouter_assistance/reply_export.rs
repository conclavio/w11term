//! Export exactly one displayed answer. Never reconstruct the model request.
use super::*;

#[derive(Clone)]
pub enum Target {
    Turn { index: usize, ticket: Arc<()> },
    Partial(Arc<()>),
}

impl Target {
    pub(super) fn turn(index: usize, answer: &Formatted) -> Self {
        Self::Turn {
            index,
            ticket: answer.outline.ticket.clone(),
        }
    }

    pub(super) fn button(self, id: TabId, enabled: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let label = match self {
            Self::Turn { index, .. } => format!("Save reply {} as Markdown…", index + 1),
            Self::Partial(_) => "Save partial reply as Markdown…".to_owned(),
        };
        title_tools::button(&label)
            .is_enabled(enabled)
            .on_click(ctx.callback(move |_| message(Action::SaveReply(id, self.clone()))))
            .content(
                FontIcon::new()
                    .glyph("\u{e74e}")
                    .tooltip_with(title_tools::below(format!(
                        "{label}\nUnencrypted file. The answer may quote sensitive text."
                    ))),
            )
    }

    pub(super) fn snapshot(self, page: &PageState) -> Option<(text_export::Subject, String)> {
        if page.pending.is_some() {
            return None;
        }
        let (text, warning) = match self {
            Self::Partial(ticket) => {
                let (owner, preview) = page.paused_reply.as_ref()?;
                if !Arc::ptr_eq(owner, &ticket) || !preview.interrupted() {
                    return None;
                }
                (
                    preview.visible(),
                    Some("The connection ended before the reply finished."),
                )
            }
            Self::Turn { index, ticket } => {
                let turn = page.turns.get(index)?;
                let current = &turn.formatted.get()?.outline.ticket;
                if !page.conversation_visible() || !Arc::ptr_eq(current, &ticket) {
                    return None;
                }
                (
                    turn.reply.text.as_str(),
                    turn.reply
                        .truncated
                        .then_some("The model reached its reply limit."),
                )
            }
        };
        Some(markdown(text, warning))
    }
}

fn markdown(text: &str, warning: Option<&str>) -> (text_export::Subject, String) {
    let subject = text_export::Subject::ReplyMarkdown {
        incomplete: warning.is_some(),
    };
    let body = display_safe(text);
    let text = match warning {
        Some(reason) => {
            format!("> **Incomplete reply.** {reason} Commands may be incomplete.\n\n{body}")
        }
        None => body,
    };
    (subject, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_markdown_keeps_fences_and_tables_and_reveals_invisible_controls() {
        let answer = "## CPU\n\n| core | busy |\n|---|---|\n| 0 | 92% |\n\n```sh\nmpstat\n```\n";
        let (subject, text) = markdown(answer, None);
        assert_eq!(
            subject,
            text_export::Subject::ReplyMarkdown { incomplete: false }
        );
        assert_eq!(text, answer);
        let (_, text) = markdown("line\u{202e}", Some("Limit reached."));
        assert!(!text.contains('\u{202e}'));
        assert!(text.starts_with("> **Incomplete reply.** Limit reached."));
    }

    #[test]
    fn interrupted_export_belongs_to_one_reader_and_omits_the_draft() {
        let mut page = PageState::default();
        page.question.push_str("private question");
        page.evidence.push_str("private report");
        let (ticket, _) = page.begin("Waiting", true);
        let mut preview = streaming::Preview::default();
        preview.append("### result\n");
        preview.follow(false);
        preview.append("last fragment");
        page.pending.as_mut().unwrap().preview = Some(preview);
        assert!(Target::Partial(ticket.clone()).snapshot(&page).is_none());
        page.finish(ticket.clone(), Err("private transport details".into()));
        assert!(Target::Partial(ticket).snapshot(&page).is_none());
        let owner = page.stream_preview().unwrap().0.clone();
        let target = Target::Partial(owner.clone());
        let (subject, text) = target.clone().snapshot(&page).unwrap();
        assert_eq!(
            subject,
            text_export::Subject::ReplyMarkdown { incomplete: true }
        );
        assert!(text.ends_with("### result\nlast fragment"));
        assert!(!text.contains("private"));
        page.scroll_preview(&owner, true);
        assert!(target.snapshot(&page).is_none());
    }
}
