//! Shown host numbers belong to one ordered comparison under one policy.
//! A change to search or sort may hide a host but cannot renumber a link.
use super::*;
mod point;
pub(super) use point::Extra;
pub use point::{Point, Target};
use std::{collections::BTreeSet, sync::Weak};
use w11term::ssh::health::group::watch::evidence::comparison::{
    ArchiveSide, Comparison, HostRound, WatchReference,
};

pub(in crate::app) enum Location {
    History(usize),
    Round(ArchiveSide, HostRound),
    Chart(Point),
}

#[derive(Clone)]
pub(super) struct Source {
    comparison: Weak<Comparison>,
    links: Vec<WatchReference>,
    pub(super) aliases: point::Aliases,
}

impl Source {
    pub(super) fn new(
        comparison: &Arc<Comparison>,
        links: Vec<WatchReference>,
        text: &str,
    ) -> Self {
        Self {
            comparison: Arc::downgrade(comparison),
            aliases: point::Aliases::new(&links, text),
            links,
        }
    }

    pub(super) fn retain_reviewed(&mut self, text: &str) {
        self.aliases.reviewed(text);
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
    destination: Destination,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    Host(usize),
    Chart(Point),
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
        let answer = &last.reply.text;
        let mut hits = Vec::new();
        let mut add = |token: &str, destination: Destination, label: String| {
            if let Some(pos) = answer.find(token) {
                hits.push((
                    pos,
                    Citation {
                        tab,
                        sequence: self.sequence,
                        turns: self.turns.len(),
                        destination,
                    },
                    label,
                ));
            }
        };
        for index in source.cited(answer) {
            let link = &source.links[index];
            let mut label = format!("watch host {}", link.number);
            if let Some((side, location)) = link.round {
                let _ = write!(
                    label,
                    " · {} round {}",
                    side.label(),
                    location.round_index + 1
                );
            }
            add(&link.token, Destination::Host(index), label);
        }
        for extra in self.watch_points().filter(|extra| extra.approved) {
            add(
                &format!("[watch-point:{}]", extra.number),
                Destination::Chart(extra.point),
                format!("watch host {} · reading {}", extra.alias, extra.number),
            );
        }
        hits.sort_unstable_by_key(|(pos, _, _)| *pos);
        hits.into_iter()
            .take(8)
            .map(|(_, link, label)| (link, label))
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
            && let Some(source) = &page.watch_source
        {
            let location = match citation.destination {
                Destination::Host(index) => {
                    let link = &source.links[index];
                    match link.round {
                        Some((side, round)) => Location::Round(side, round),
                        None => Location::History(link.host),
                    }
                }
                Destination::Chart(point) => Location::Chart(point),
            };
            self.open_reviewed_watch(location, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_ambiguous_and_orphaned_rounds_do_not_link() {
        let mut source = Source {
            comparison: Weak::new(),
            links: Vec::new(),
            aliases: Default::default(),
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
