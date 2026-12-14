//! Interval references are offsets in a particular frozen window. Never use
//! the model's text as a filename, a source ID or an absolute timestamp.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    age: u64,
}

fn seconds(token: &str) -> Option<u64> {
    if token == "0" {
        return Some(0);
    }
    if token.starts_with('0') || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    token.parse().ok()
}

fn reviewed_offset(line: &str) -> Option<u64> {
    if let Some(range) = line.strip_prefix("Range · ") {
        let (heading, values) = range.split_once("] · ")?;
        let (_, token) = heading.rsplit_once(" [interval:")?;
        let age = seconds(token)?;
        return (!values.trim().is_empty()
            && health::review_offset(age).strip_suffix(']') == Some(heading))
        .then_some(age);
    }
    let value = [
        "Selected · ",
        "Before · Pinned baseline · ",
        "After · Selected · ",
    ]
    .iter()
    .find_map(|prefix| line.strip_prefix(prefix))?;
    let (_, token) = value.strip_suffix(']')?.rsplit_once(" [interval:")?;
    let age = seconds(token)?;
    (health::review_offset(age) == value).then_some(age)
}

impl PageState {
    fn cited_offsets(&self) -> Vec<u64> {
        let Some(last) = self.turns.last() else {
            return Vec::new();
        };
        if !last.reply.text.contains("[interval:") {
            return Vec::new();
        }
        // Ignore the pending draft, questions, model replies and attachments
        // from other sources, even when they repeat a valid-looking header.
        let attachments = self.turns.iter().filter_map(|turn| match &turn.attachment {
            Some(Attachment::HealthInterval { health_interval }) => Some(health_interval.as_str()),
            _ => None,
        });
        let mut reviewed: BTreeSet<_> = std::iter::once(self.evidence.as_str())
            .chain(attachments)
            .flat_map(|text| text.split(['\r', '\n']))
            .filter_map(reviewed_offset)
            .collect();
        last.reply
            .text
            .split("[interval:")
            .skip(1)
            .filter_map(|part| seconds(clip(part, 21).split_once(']')?.0))
            .filter(|age| reviewed.remove(age))
            .collect()
    }

    pub(in crate::app::openrouter_assistance) fn interval_citations(
        &self,
        tab: TabId,
        app: &TerminalApp,
    ) -> Vec<(Citation, String)> {
        if self.task != Some(Task::HealthInterval) || !self.conversation_visible() {
            return Vec::new();
        }
        let Some(visit) = self.health_history.upgrade() else {
            return Vec::new();
        };
        self.cited_offsets()
            .into_iter()
            .filter_map(|age| {
                let (_, label) = app.health_citation(&visit, age)?;
                Some((
                    Citation {
                        tab,
                        sequence: self.sequence,
                        turns: self.turns.len(),
                        age,
                    },
                    label,
                ))
            })
            .take(8)
            .collect()
    }
}

impl TerminalApp {
    pub(in crate::app::openrouter_assistance) fn inspect_interval_citation(
        &mut self,
        citation: Citation,
    ) {
        if self.tabs.active_id() == Some(citation.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page
                .interval_citations(citation.tab, self)
                .iter()
                .any(|(item, _)| *item == citation)
            && let Some(visit) = page.health_history.upgrade()
        {
            self.reveal_health_citation(&visit, citation.age);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewed_range_rows_require_a_canonical_offset_and_readings() {
        assert_eq!(
            reviewed_offset("Range · 15 s before latest [interval:15] · CPU 85%"),
            Some(15)
        );
        assert_eq!(
            reviewed_offset("Range · Latest interval [interval:0] · RX 0 B/s"),
            Some(0)
        );
        for invalid in [
            "Range · 15 s before latest [interval:10] · CPU 85%",
            "Range · 15 s before latest [interval:15] · ",
            "Gap · 15 s before latest [interval:15]",
            "Range · Latest interval [interval:0]",
        ] {
            assert_eq!(reviewed_offset(invalid), None);
        }
    }

    #[test]
    fn only_complete_matching_headings_in_reviewed_intervals_enable_citations() {
        let header = |age| format!("Selected · {}", health::review_offset(age));
        let turn = |attachment, text: &str| Turn {
            output: None,
            question: header(25),
            attachment,
            reply: Reply {
                text: text.to_owned(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        };
        let mut page = PageState::default();
        page.evidence = format!(
            "Before · Pinned baseline · {}\rAfter · {}\r\nSelected · 50 s before latest [interval:5]\n{}",
            health::review_offset(10),
            header(0),
            header(40)
        );
        page.attachment = Some(Attachment::HealthInterval {
            health_interval: header(15),
        });
        page.turns = vec![
            turn(None, &header(30)),
            turn(
                Some(Attachment::RecentReply {
                    recent_reply: header(20),
                }),
                "other",
            ),
            turn(
                Some(Attachment::HealthInterval {
                    health_interval: header(35),
                }),
                "[interval:35] [interval:0] [interval:10] [interval:0] [interval:5] [interval:15] [interval:20] [interval:25] [interval:30] [interval:040] [interval:+40] [interval:40:0] [interval:18446744073709551616] [interval:40",
            ),
        ];
        assert_eq!(page.cited_offsets(), [35, 0, 10]);
        page.turns.last_mut().unwrap().attachment = None;
        page.evidence = "Selected · [redacted] [interval:0]".into();
        assert!(page.cited_offsets().is_empty());
    }
}
