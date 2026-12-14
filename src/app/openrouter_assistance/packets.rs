//! Chart positions belong to one recording or one ordered comparison.
use super::*;
use std::{ops::RangeInclusive, sync::Weak};

#[derive(Clone)]
pub(super) struct Reading {
    span: Span,
    label: String,
    token: String,
    line: String,
    approved: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Span {
    first: usize,
    last: usize,
}

impl Span {
    fn range(self) -> RangeInclusive<usize> {
        self.first..=self.last
    }

    fn overlaps(self, other: Self) -> bool {
        self.first <= other.last && other.first <= self.last
    }
}

impl Reading {
    fn new(span: Span, label: String, token: String, counts: &str) -> Self {
        let line = format!("{token} {label} · {counts}");
        Self {
            span,
            label,
            token,
            line,
            approved: false,
        }
    }

    fn range(span: Span, label: String, counts: &str) -> Self {
        let token = format!("[packet-range:{}-{}]", span.first + 1, span.last + 1);
        Self::new(span, label, token, counts)
    }

    pub(super) fn approve(&mut self, text: &str) {
        let mut matching = text
            .split(['\r', '\n'])
            .filter(|line| line.contains(&self.token));
        self.approved = matching.next() == Some(self.line.as_str()) && matching.next().is_none();
        self.line.clear();
    }
}

#[derive(Clone)]
pub(in crate::app) enum Origin {
    Compared(Weak<()>),
    Local(Weak<w11term::ssh::LocalPacketCapture>),
}

#[derive(Clone)]
pub(in crate::app) struct Source {
    revision: Origin,
    highlights: Vec<Reading>,
}

impl Source {
    pub(in crate::app) fn new(revision: &Arc<()>) -> Self {
        Self {
            revision: Origin::Compared(Arc::downgrade(revision)),
            highlights: Vec::new(),
        }
    }

    pub(super) fn task(&self) -> Task {
        match self.revision {
            Origin::Compared(_) => Task::PacketComparison,
            Origin::Local(_) => Task::PacketInterval,
        }
    }

    pub(in crate::app) fn interval(
        capture: &Arc<w11term::ssh::LocalPacketCapture>,
        range: RangeInclusive<usize>,
        label: String,
        counts: &str,
    ) -> (Self, String) {
        let row = Reading::range(
            Span {
                first: *range.start(),
                last: *range.end(),
            },
            label,
            counts,
        );
        let text = format!("Saved packet capture · Selected interval\n{}\n", row.line);
        let source = Self {
            revision: Origin::Local(Arc::downgrade(capture)),
            highlights: vec![row],
        };
        (source, text)
    }

    pub(in crate::app) fn highlight(
        &mut self,
        text: &mut String,
        index: usize,
        label: String,
        counts: &str,
    ) {
        let token = format!("[packet-bin:{}]", index + 1);
        let item = Reading::new(
            Span {
                first: index,
                last: index,
            },
            label,
            token,
            counts,
        );
        let _ = writeln!(text, "{}", item.line);
        self.highlights.push(item);
    }

    pub(super) fn retain_reviewed(&mut self, text: &str) {
        for item in &mut self.highlights {
            item.approve(text);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    span: Span,
}

impl PageState {
    fn packet_readings<'a>(&'a self, source: &'a Source) -> impl Iterator<Item = &'a Reading> {
        source
            .highlights
            .iter()
            .chain(self.turns.iter().filter_map(|turn| match &turn.output {
                Some(CapturedOutput::PacketRange(reading)) => Some(reading),
                _ => None,
            }))
    }

    pub(super) fn packet_citations(
        &self,
        tab: TabId,
        app: &TerminalApp,
    ) -> Vec<(Citation, String)> {
        let (Some(source), Some(last)) = (&self.packet_source, self.turns.last()) else {
            return Vec::new();
        };
        if self.task != Some(source.task())
            || !self.conversation_visible()
            || !app.reviewed_packets_available(&source.revision)
        {
            return Vec::new();
        }
        let mut hits = self
            .packet_readings(source)
            .filter(|item| item.approved)
            .filter_map(|item| {
                let pos = last.reply.text.find(&item.token)?;
                Some((pos, item))
            })
            .collect::<Vec<_>>();
        hits.sort_unstable_by_key(|(pos, _)| *pos);
        hits.into_iter()
            .take(8)
            .map(|(_, item)| {
                (
                    Citation {
                        tab,
                        sequence: self.sequence,
                        turns: self.turns.len(),
                        span: item.span,
                    },
                    format!("packet interval {}", item.label),
                )
            })
            .collect()
    }
}

impl TerminalApp {
    pub(super) fn inspect_packet_citation(&mut self, citation: Citation) {
        if self.tabs.active_id() == Some(citation.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page
                .packet_citations(citation.tab, self)
                .iter()
                .any(|(link, _)| *link == citation)
        {
            self.inspect_packet_range(citation.span.range());
        }
    }
}

impl TerminalApp {
    fn packet_target(&self) -> Option<(Citation, bool)> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        let source = page.packet_source.as_ref()?;
        if page.task != Some(source.task()) || !page.conversation_visible() || !page.can_attach() {
            return None;
        }
        let range = self.selected_packet_range(&source.revision)?;
        let span = Span {
            first: *range.start(),
            last: *range.end(),
        };
        let mut withheld = false;
        for item in page.packet_readings(source) {
            if item.approved && span == item.span {
                return None;
            }
            withheld |= !item.approved && span.overlaps(item.span);
        }
        Some((
            Citation {
                tab: self.tabs.active_id()?,
                sequence: page.sequence,
                turns: page.turns.len(),
                span,
            },
            withheld,
        ))
    }

    pub(super) fn packet_attachment_button(&self, ctx: &ViewContext<Self>) -> Option<KeyedView> {
        let (target, withheld) = self.packet_target()?;
        let control = if withheld {
            TextBlock::new().text("This selection overlaps edited or removed readings. Select a different interval to attach.")
                .text_wrapping(TextWrapping::Wrap).into()
        } else {
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| message(Action::AttachPacketRange(target))))
                .content("Attach selected packet interval")
        };
        Some(KeyedView::new("attach-packet-interval", control))
    }

    pub(super) fn attach_packet_range(&mut self, target: Citation) {
        if self.packet_target() == Some((target, false))
            && let Some((label, counts)) = self.packet_range_summary(target.span.range())
            && let Some(page) = self.openrouter_page(target.tab)
        {
            let reading = Reading::range(target.span, label, &counts);
            page.stage_excerpt(Attachment::PacketRange {
                packet_range: reading.line.clone(),
            });
            page.staged_output = Some(CapturedOutput::PacketRange(reading));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_range_includes_both_endpoints_but_no_adjacent_intervals() {
        let range = Span { first: 3, last: 7 };
        assert!(range.overlaps(Span { first: 7, last: 9 }));
        assert!(range.overlaps(Span { first: 1, last: 3 }));
        assert!(range.overlaps(Span { first: 4, last: 4 }));
        assert!(!range.overlaps(Span { first: 8, last: 9 }));
        assert!(!range.overlaps(Span { first: 1, last: 2 }));
    }

    #[test]
    fn only_intact_unique_rows_are_navigable() {
        let mut source = Source::new(&Arc::new(()));
        let mut text = String::new();
        for i in 0..5 {
            source.highlight(&mut text, i, format!("time {i}"), &format!("count {i}"));
        }
        let edited = text
            .replace("count 0", "redacted")
            .replace("[packet-bin:2]", "[packet-bin:99]")
            .replace("count 3", "count 3 [packet-bin:3]")
            .replace('\n', "\r\n");
        source.retain_reviewed(&edited);
        assert_eq!(
            source.highlights.iter().filter(|row| row.approved).count(),
            1
        );
        assert!(source.highlights[4].approved);
    }
}
