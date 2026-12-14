//! Shown host numbers belong to one ordered comparison under one policy.
//! A change to search or sort may hide a host but cannot renumber a link.
use super::*;
use std::{collections::BTreeSet, sync::Weak};
use w11term::ssh::health::group::watch::evidence::comparison::{Comparison, WatchReference};

#[derive(Clone)]
pub(super) struct Source {
    comparison: Weak<Comparison>,
    links: Vec<WatchReference>,
}

impl Source {
    pub(super) fn new(comparison: &Arc<Comparison>, links: Vec<WatchReference>) -> Self {
        Self {
            comparison: Arc::downgrade(comparison),
            links,
        }
    }

    pub(super) fn retain_reviewed(&mut self, text: &str) {
        self.links.retain_mut(|link| {
            let mut lines = text
                .split(['\n', '\r'])
                .filter(|line| line.contains(&link.token));
            let approved = lines.next() == Some(link.line.as_str()) && lines.next().is_none();
            link.line.clear();
            approved
        });
        let hosts = self
            .links
            .iter()
            .filter(|link| link.round.is_none())
            .map(|link| link.number)
            .collect::<BTreeSet<_>>();
        self.links.retain(|link| hosts.contains(&link.number));
    }

    fn cited(&self, answer: &str) -> Vec<usize> {
        let mut positions = self
            .links
            .iter()
            .enumerate()
            .filter_map(|(index, link)| Some((answer.find(&link.token)?, index)))
            .collect::<Vec<_>>();
        positions.sort_unstable();
        positions
            .into_iter()
            .take(8)
            .map(|(_, index)| index)
            .collect()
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
    pub(super) fn watch_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<(Citation, String)> {
        let (Some(source), Some(last)) = (&self.watch_source, self.turns.last()) else {
            return Vec::new();
        };
        if self.task != Some(Task::WatchComparison)
            || !self.conversation_visible()
            || !app.reviewed_watch_available(&source.comparison)
        {
            return Vec::new();
        }
        source
            .cited(&last.reply.text)
            .into_iter()
            .map(|index| {
                let reference = &source.links[index];
                let mut label = format!("watch host {}", reference.number);
                if let Some((side, location)) = reference.round {
                    let _ = write!(
                        label,
                        " · {} round {}",
                        side.label(),
                        location.round_index + 1
                    );
                }
                (
                    Citation {
                        tab,
                        sequence: self.sequence,
                        turns: self.turns.len(),
                        index,
                    },
                    label,
                )
            })
            .collect()
    }
}

impl TerminalApp {
    pub(super) fn inspect_watch_citation(
        &mut self,
        citation: Citation,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() == Some(citation.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page
                .watch_citations(citation.tab, self)
                .iter()
                .any(|(candidate, _)| *candidate == citation)
            && let Some(link) = page
                .watch_source
                .as_ref()
                .and_then(|source| source.links.get(citation.index))
        {
            self.open_reviewed_watch(link.host, link.round, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::health::group::watch::evidence::comparison::{ArchiveSide, HostRound};

    #[test]
    fn edited_ambiguous_and_orphaned_rounds_do_not_link() {
        let mut source = Source {
            comparison: Weak::new(),
            links: Vec::new(),
        };
        let mut text = String::new();
        for n in 1..=4 {
            for round in [false, true] {
                let token = if round {
                    format!("[host:{n}:after:3]")
                } else {
                    format!("[host:{n}]")
                };
                let line = format!("reading {n} · {token}");
                let _ = writeln!(text, "{line}");
                source.links.push(WatchReference {
                    host: 20 - n,
                    number: n,
                    round: round.then_some((
                        ArchiveSide::After,
                        HostRound {
                            round_index: 2,
                            host_index: 42,
                        },
                    )),
                    token,
                    line,
                });
            }
        }
        text.push_str("duplicate [host:2:after:3]\n");
        text = text
            .replace("reading 3 · [host:3]", "edited · [host:3]")
            .replace("reading 4 · [host:4:after:3]", "");
        source.retain_reviewed(&text.replace('\n', "\r\n"));
        let cited=source.cited("[host:1:after:3] [host:1] [host:4:after:3] [host:3:after:3] [host:2:after:3] [host:1] [host:01] [host:1:before:3]");
        assert_eq!(cited, [1, 0]);
        assert_eq!(source.links[1].host, 19);
        assert_eq!(source.links[1].round.unwrap().1.host_index, 42);
    }
}
