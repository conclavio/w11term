//! Trim only the editable preview. Never refill rows from the original capture.
use super::*;
use crate::app::log_text::{REVIEW_RADIUS, review_range};

mod relative;
pub use relative::RelativeTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    first: usize,
    selected: usize,
    last: usize,
}

impl Span {
    fn smaller(self, radius: usize) -> Self {
        Self {
            first: self.first.max(self.selected.saturating_sub(radius)),
            last: self.last.min(self.selected.saturating_add(radius)),
            ..self
        }
    }

    fn choices(self) -> impl Iterator<Item = (String, usize)> {
        (0..REVIEW_RADIUS)
            .map(move |radius| (self.smaller(radius), radius))
            .take_while(move |(span, _)| *span != self)
            .map(|(span, radius)| {
                let label = if radius == 0 {
                    format!("Keep line {} only", span.selected)
                } else {
                    format!("Keep lines {}–{}", span.first, span.last)
                };
                (label, radius)
            })
    }
}

struct Draft<'a> {
    span: Span,
    header: Vec<&'a str>,
    rows: Vec<&'a str>,
}

impl<'a> Draft<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        // An edit to the numbering or layout leaves the free-form editor
        // available, but cannot be interpreted as a safe automatic trim.
        if text.len() > openrouter::MAX_INPUT {
            return None;
        }
        let sep = if text.contains("\r\n") {
            "\r\n"
        } else if text.contains('\r') {
            "\r"
        } else {
            "\n"
        };
        let (head, body) = text.split_once(&format!("{sep}{sep}"))?;
        let header: Vec<_> = head.split(sep).take(6).collect();
        let rows: Vec<_> = body.split(sep).take(2 * REVIEW_RADIUS + 2).collect();
        if !(4..=5).contains(&header.len())
            || !(1..=2 * REVIEW_RADIUS + 1).contains(&rows.len())
            || header.iter().chain(&rows).any(|s| s.contains(['\r', '\n']))
        {
            return None;
        }
        let selected = citations::number(header[1].strip_prefix("Selected log line ")?)?;
        let first = citations::number(rows[0].split_once(": ")?.0)?;
        let last = first.checked_add(rows.len() - 1)?;
        let span = Span {
            first,
            selected,
            last,
        };
        if !(first..=last).contains(&selected)
            || span.smaller(REVIEW_RADIUS) != span
            || !header[3].starts_with(&review_range(first, last))
            || !(first..=last).zip(&rows).all(|(n, row)| {
                row.split_once(": ")
                    .and_then(|(prefix, _)| citations::number(prefix))
                    == Some(n)
            })
        {
            return None;
        }
        Some(Self { span, header, rows })
    }

    fn trim(&self, radius: usize) -> Option<String> {
        let keep = self.span.smaller(radius);
        if keep == self.span {
            return None;
        }
        let mut header = self.header.clone();
        let range = header[3].replacen(
            &review_range(self.span.first, self.span.last),
            &review_range(keep.first, keep.last),
            1,
        );
        header[3] = &range;
        let rows = &self.rows[keep.first - self.span.first..=keep.last - self.span.first];
        Some(format!("{}\r\r{}", header.join("\r"), rows.join("\r")))
    }
}

#[derive(Clone, Copy)]
pub struct Trim {
    sequence: u64,
    turns: usize,
    span: Span,
    radius: usize,
}

pub(in crate::app::openrouter_assistance) struct TrimMenu {
    target: (TabId, u64, usize, Span),
    menu: Menu,
}

impl PageState {
    fn log_draft(&self) -> Option<Draft<'_>> {
        // A first question can also hold a scratchpad. Only the visible
        // editor determines eligibility, even if both excerpts look like logs.
        let attachment = self.attachment.as_ref().filter(|_| !self.edit_primary);
        if !self.editable()
            || !matches!(
                (self.task, attachment),
                (
                    Some(Task::LogEntry),
                    None | Some(Attachment::LogEntry { .. })
                ) | (
                    Some(
                        Task::HealthInterval | Task::ServiceComparison | Task::ContainerComparison
                    ),
                    Some(Attachment::HealthLog { .. })
                )
            )
        {
            return None;
        }
        Draft::parse(self.draft_text())
    }

    pub(in crate::app::openrouter_assistance) fn trim_log(&mut self, trim: Trim) {
        if self.sequence != trim.sequence
            || self.turns.len() != trim.turns
            || !self.conversation_visible()
            || self.redaction_pending()
        {
            return;
        }
        let Some(text) = self
            .log_draft()
            .filter(|d| d.span == trim.span)
            .and_then(|d| d.trim(trim.radius))
        else {
            return;
        };
        self.input_edited |= self.turns.is_empty();
        self.review = None;
        self.status = None;
        if let Some(editor) = &mut self.redaction {
            editor.clear_undo();
        }
        *self
            .attachment
            .as_mut()
            .filter(|_| !self.edit_primary)
            .map(Attachment::text_mut)
            .unwrap_or(&mut self.evidence) = text;
    }

    pub(in crate::app::openrouter_assistance) fn log_trim_heading(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> Option<KeyedView> {
        let span = self.log_draft()?.span;
        if span.first == span.last {
            return None;
        }
        let sequence = self.sequence;
        let turns = self.turns.len();
        // A new Reactor callback invalidates the revision of an open flyout.
        // Retain only the numeric target across redraws, never the draft.
        let target = (id, sequence, turns, span);
        let mut cached = self.log_trim_menu.borrow_mut();
        if cached.as_ref().is_none_or(|c| c.target != target) {
            let menu = Menu::new(
                span.choices()
                    .map(|(label, radius)| MenuItem::item(radius.to_string(), label)),
                ctx.callback(move |label: String| {
                    let Some((_, radius)) = span.choices().find(|(name, _)| name == &label) else {
                        return Message::ControlIdle;
                    };
                    message(Action::TrimLog(
                        id,
                        Trim {
                            sequence,
                            turns,
                            span,
                            radius,
                        },
                    ))
                }),
            );
            *cached = Some(TrimMenu { target, menu });
        }
        let menu = cached.as_ref()?.menu.clone();
        Some(KeyedView::new(
            "log-context",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBlock::new()
                        .text(self.evidence_label())
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    Button::new()
                        .grid_column(1)
                        .style(ButtonStyle::Subtle)
                        .automation_name("Trim log context")
                        .is_enabled(idle && !self.redaction_pending())
                        .content("Trim context ▾")
                        .menu(menu),
                )),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn excerpt() -> String {
        ReviewTarget {
            view: 5,
            number: 7,
            first: 6,
            timestamps: crate::app::log_text::TimestampFormat::Server,
        }
        .excerpt("SSH journal", "Original log timestamps", 17, true, |n| {
            Some(if n == 7 {
                "改 [redacted]".into()
            } else {
                format!("event {n}").into()
            })
        })
        .unwrap()
    }

    #[test]
    fn offers_exact_ranges_at_page_edges_and_can_only_narrow() {
        for sep in ["\n", "\r", "\r\n"] {
            let text = excerpt().replace('\n', sep);
            let draft = Draft::parse(&text).unwrap();
            assert_eq!(
                draft.span.choices().map(|c| c.0).collect::<Vec<_>>(),
                ["Keep line 7 only", "Keep lines 6–8", "Keep lines 6–9"]
            );
            let small = draft.trim(1).unwrap();
            let next = Draft::parse(&small).unwrap();
            assert_eq!(next.span.choices().count(), 1);
            assert!(next.trim(2).is_none());
            let line = next.trim(0).unwrap();
            assert!(line.contains("The capture contains shortened entries."));
            assert!(line.contains("Page excerpt, line 7."));
            assert!(line.ends_with("\r\r7: 改 [redacted]"));
            assert!(!line.contains("event"));
            assert!(Draft::parse(&line).unwrap().trim(0).is_none());
        }
    }

    #[test]
    fn manual_layout_edits_and_extra_rows_disable_automatic_trimming() {
        let text = excerpt();
        for edited in [
            text.replace("6: event", "8: event"),
            text.replace("6–10", "6–8"),
            text.replace("line 7", "line 107"),
            text.replace("event 9", "event 9\n9: extra"),
            text.replace("event 9", "event 9\rextra"),
            format!("{text}\nnotes"),
        ] {
            assert!(Draft::parse(&edited).is_none());
        }
    }

    #[test]
    fn comparison_trimming_requires_a_log_attachment_and_preserves_the_pair() {
        for task in [Task::ServiceComparison, Task::ContainerComparison] {
            let mut page = PageState::default();
            page.task = Some(task);
            page.set_evidence(Ok("Before and After".into()));
            page.stage_excerpt(Attachment::InspectionComparison {
                inspection_comparison: excerpt(),
            });
            assert!(page.log_draft().is_none());
            page.stage_health_log(18, &excerpt());
            page.trim_log(Trim {
                sequence: page.sequence,
                turns: 0,
                span: page.log_draft().unwrap().span,
                radius: 0,
            });
            assert!(page.draft_text().starts_with("Health log 1 · SSH journal"));
            assert!(page.draft_text().ends_with("\r\r7: 改 [redacted]"));
            assert_eq!(page.evidence, "Before and After");
        }
    }

    #[test]
    fn trimming_the_first_log_preserves_an_edited_scratchpad_and_revokes_approval() {
        let mut page = PageState::default();
        page.task = Some(Task::LogEntry);
        page.set_evidence(Ok(excerpt()));
        page.stage_excerpt(Attachment::Scratchpad {
            scratchpad: excerpt().replace("改 [redacted]", "[masked check]"),
        });
        let check = page.draft_text().to_owned();
        assert!(Draft::parse(&check).is_some());
        assert!(page.log_draft().is_none());
        page.switch_excerpt(page.sequence);
        let trim = Trim {
            sequence: page.sequence,
            turns: 0,
            span: page.log_draft().unwrap().span,
            radius: 0,
        };
        page.switch_excerpt(page.sequence);
        page.trim_log(trim);
        assert_eq!(page.draft_text(), check);
        page.switch_excerpt(page.sequence);
        page.review = Some(
            Review::prepare(
                Task::LogEntry,
                Preferences {
                    model: "fixture/model".into(),
                    ..Default::default()
                },
                page.evidence.clone(),
            )
            .unwrap()
            .conversation([], "", page.attachment.as_ref())
            .unwrap(),
        );
        page.trim_log(trim);
        assert!(page.review.is_some() && page.draft_text().contains("event 8"));
        page.trim_log(Trim {
            sequence: page.sequence,
            ..trim
        });
        assert!(page.input_edited && page.review.is_none());
        assert!(page.draft_text().ends_with("\r\r7: 改 [redacted]"));
        page.switch_excerpt(page.sequence);
        assert_eq!(page.draft_text(), check);
        page.remove_attachment(page.sequence);
        assert!(page.draft_text().ends_with("\r\r7: 改 [redacted]"));
    }

    #[test]
    fn a_trim_is_bound_to_the_current_log_draft_and_revokes_redaction_undo() {
        let mut page = PageState::default();
        page.task = Some(Task::LogEntry);
        page.set_evidence(Ok(excerpt()));
        let trim = Trim {
            sequence: page.sequence,
            turns: 0,
            span: page.log_draft().unwrap().span,
            radius: 1,
        };
        let original = page.evidence.clone();
        page.trim_log(Trim {
            sequence: trim.sequence + 1,
            ..trim
        });
        page.trim_log(Trim { turns: 1, ..trim });
        page.redact(redaction::Edit::Toggle);
        page.redact(redaction::Edit::Find("改".into()));
        page.trim_log(trim);
        assert_eq!(page.evidence, original);
        page.redact(redaction::Edit::Apply);
        page.trim_log(trim);
        page.redact(redaction::Edit::Undo);
        assert!(page.evidence.contains("7: [redacted] [redacted]"));
        assert!(!page.evidence.contains("event 9"));
        page.trim_log(Trim { radius: 0, ..trim });
        assert!(page.evidence.contains("event 8"));
        page.attachment = Some(Attachment::Command(original));
        assert!(page.log_draft().is_none());
    }
}
