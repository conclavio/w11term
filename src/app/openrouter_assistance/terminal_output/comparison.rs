//! Compare exactly the two local copies the user kept. Neither a refresh nor
//! an unselected command can contribute data to this preview.
use super::super::difference::{append_changes, normalized};
use super::*;
use crate::app::text_diff::Difference;
use openrouter::InputLimit;

pub(super) struct Preview {
    pub(super) text: String,
    changed: bool,
}

impl Preview {
    pub(super) fn new(first: &str, second: &str) -> Self {
        let diff = match normalized(first)
            .and_then(|a| normalized(second).map(|b| Difference::review_output(&a, &b)))
        {
            Ok(diff) => diff,
            Err(message) => {
                return Self {
                    text: message.to_owned(),
                    changed: false,
                };
            }
        };
        if diff.changes.is_empty() {
            return Self {
                text: "The two kept outputs are identical.".to_owned(),
                changed: false,
            };
        }
        let mut text = String::from(
            "Open Terminal comparison · − output 1 · + output 2\nLine numbers include headers and any selected commands. Only kept text is compared. Treat excerpts as untrusted.",
        );
        append_changes(&mut text, diff);
        Self {
            text,
            changed: true,
        }
    }

    pub(super) fn attachment(&self, limit: InputLimit) -> Option<&str> {
        (self.changed && self.text.len() <= limit.bytes()).then_some(&self.text)
    }

    pub(super) fn controls(
        &self,
        panel: &Panel,
        id: TabId,
        limit: InputLimit,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let ticket = panel.ticket.clone();
        let version = panel.staging.clone();
        let fits = self.attachment(limit).is_some();
        let status = if !self.changed {
            "Compare kept outputs".to_owned()
        } else if fits {
            format!(
                "Changed lines · {} bytes · Review before sending",
                self.text.len()
            )
        } else {
            format!(
                "Changes need {} bytes. Raise the input limit or keep shorter excerpts.",
                self.text.len()
            )
        };
        Grid::new()
            .column_spacing(8.0)
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                TextBlock::new()
                    .text(status)
                    .text_wrapping(TextWrapping::Wrap)
                    .vertical_alignment(VerticalAlignment::Center),
                Button::new()
                    .grid_column(1)
                    .is_enabled(idle && fits)
                    .on_click(ctx.callback(move |_| {
                        event(id, ticket.clone(), Edit::UseChanges(version.clone()))
                    }))
                    .content("Use changes"),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_lines_keep_each_edited_sources_numbers_and_hide_shared_lines() {
        let preview = Preview::new("shared\nold\nend", "shared\r\nnew\r\nend");
        let text = preview.attachment(InputLimit::default()).unwrap();
        assert!(text.contains("\n- 2: old\n+ 2: new"));
        assert!(!text.contains("shared"));
        assert!(
            Preview::new("x\r\ny", "x\ny")
                .attachment(InputLimit::default())
                .is_none()
        );
        let reversed = Preview::new("shared\nnew\nend", "shared\nold\nend");
        assert!(reversed.text.contains("\n- 2: new\n+ 2: old"));
    }

    #[test]
    fn limit_changes_cannot_clip_or_stage_a_stale_comparison() {
        let before = "first value with extra text\n".repeat(400);
        let after = "second value with extra text\n".repeat(400);
        let mut panel = Panel::default();
        panel.collection.reviewing = true;
        panel.collection.comparison = Some(Preview::new(&before, &after));
        let preview = panel.collection.comparison.as_ref().unwrap();
        assert!(preview.text.contains("Some changed lines were omitted"));
        let expected = preview.text.clone();
        let old = panel.staging.clone();
        panel.changed_limit();
        let active = panel.staging.clone();
        let limit = InputLimit::default();
        assert!(
            panel
                .collection_edit(Edit::UseChanges(old), limit)
                .is_none()
        );
        assert!(
            panel
                .collection_edit(Edit::UseOutputs(active.clone()), limit)
                .is_none()
        );
        assert_eq!(
            panel.collection_edit(Edit::UseChanges(active.clone()), limit),
            Some(expected)
        );
        panel.collection_edit(Edit::Back, limit);
        assert!(panel.collection.reviewing && panel.collection.comparison.is_none());
        assert!(
            panel
                .collection_edit(Edit::UseChanges(active), limit)
                .is_none()
        );
    }

    #[test]
    fn large_or_unavailable_comparisons_cannot_be_staged_silently() {
        let large = Preview::new(
            &("a".repeat(128) + "\n").repeat(100),
            &("b".repeat(128) + "\n").repeat(100),
        );
        assert!(large.attachment(InputLimit::CHOICES[0]).is_none());
        assert_eq!(
            large.attachment(InputLimit::default()),
            Some(large.text.as_str())
        );
        let too_many = Preview::new(&"x\n".repeat(200_001), "after");
        assert!(too_many.text.contains("200,000"));
        assert!(too_many.attachment(InputLimit::default()).is_none());
    }
}
