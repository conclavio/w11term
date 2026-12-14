//! Only the originally reviewed, ordered pair of files owns these chart positions.
use super::*;
use std::sync::Weak;

#[derive(Clone)]
struct Highlight {
    index: usize,
    label: String,
    token: String,
    line: String,
}

#[derive(Clone)]
pub(in crate::app) struct Source {
    revision: Weak<()>,
    highlights: Vec<Highlight>,
}

impl Source {
    pub(in crate::app) fn new(revision: &Arc<()>) -> Self {
        Self {
            revision: Arc::downgrade(revision),
            highlights: Vec::new(),
        }
    }

    pub(in crate::app) fn highlight(
        &mut self,
        text: &mut String,
        index: usize,
        label: String,
        counts: &str,
    ) {
        let token = format!("[packet-bin:{}]", index + 1);
        let line = format!("{token} {label} · {counts}");
        let _ = writeln!(text, "{line}");
        self.highlights.push(Highlight {
            index,
            label,
            token,
            line,
        });
    }

    pub(super) fn retain_reviewed(&mut self, text: &str) {
        self.highlights.retain_mut(|item| {
            let mut matching = text
                .split(['\r', '\n'])
                .filter(|line| line.contains(&item.token));
            let ok = matching.next() == Some(item.line.as_str()) && matching.next().is_none();
            item.line.clear();
            ok
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    index: usize,
}

impl PageState {
    pub(super) fn packet_citations(
        &self,
        tab: TabId,
        app: &TerminalApp,
    ) -> Vec<(Citation, String)> {
        let (Some(source), Some(last)) = (&self.packet_source, self.turns.last()) else {
            return Vec::new();
        };
        if self.task != Some(Task::PacketComparison)
            || !self.conversation_visible()
            || !app.reviewed_packets_available(&source.revision)
        {
            return Vec::new();
        }
        let mut hits = source
            .highlights
            .iter()
            .filter_map(|item| {
                let pos = last.reply.text.find(&item.token)?;
                Some((pos, item))
            })
            .collect::<Vec<_>>();
        hits.sort_unstable_by_key(|(pos, _)| *pos);
        hits.into_iter()
            .map(|(_, item)| {
                (
                    Citation {
                        tab,
                        sequence: self.sequence,
                        turns: self.turns.len(),
                        index: item.index,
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
            self.inspect_packet_range(citation.index..=citation.index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(source.highlights.len(), 1);
        assert_eq!(source.highlights[0].index, 4);
    }
}
