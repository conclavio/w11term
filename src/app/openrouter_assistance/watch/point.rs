//! A follow-up quotes one selected pair of readings. Stable host aliases and
//! chart positions stay local and are never reconstructed from model output.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub(in crate::app) host: usize,
    pub(in crate::app) elapsed: bool,
    pub(in crate::app) slot: usize,
    pub(in crate::app) metric: usize,
}

#[derive(Clone, Default)]
pub(in crate::app::openrouter_assistance) struct Aliases {
    hosts: Vec<Alias>,
    last: usize,
}

type Signatures = [[u8; 32]; 2];

#[derive(Clone)]
struct Alias {
    host: usize,
    original: Signatures,
    withheld: [bool; 2],
}

fn signatures(text: &str) -> Signatures {
    ["Before", "After"].map(|label| {
        let mut hash = Sha256::new();
        for line in text.lines().filter(|line| {
            line.starts_with(label)
                || line.starts_with("Shown host ")
                || line.starts_with("[watch-point:")
        }) {
            hash.update(line.as_bytes());
            hash.update(b"\n");
        }
        hash.finalize().into()
    })
}

fn sections(text: &str) -> BTreeMap<usize, Signatures> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    // A removed host must not move the following host into its privacy slot.
    let mut hashes = BTreeMap::new();
    for block in normalized.split("\n\n") {
        if let Some(number) = block
            .strip_prefix("Shown host ")
            .and_then(|tail| tail.split_once(' '))
            .and_then(|(n, _)| citations::number(n))
        {
            hashes
                .entry(number)
                .and_modify(|hash| *hash = Signatures::default())
                .or_insert_with(|| signatures(block));
        }
    }
    hashes
}

impl Aliases {
    pub(super) fn new(links: &[WatchReference], text: &str) -> Self {
        let hashes = sections(text);
        let hosts = links
            .iter()
            .filter(|link| link.round.is_none())
            .map(|link| Alias {
                host: link.host,
                original: hashes.get(&link.number).copied().unwrap_or_default(),
                withheld: [false; 2],
            })
            .collect();
        Self { hosts, last: 0 }
    }

    pub(super) fn reviewed(&mut self, text: &str) {
        let hashes = sections(text);
        for (i, alias) in self.hosts.iter_mut().enumerate() {
            alias.withheld = [0, 1].map(|side| {
                hashes
                    .get(&(i + 1))
                    .is_none_or(|item| item[side] != alias.original[side])
            });
        }
    }

    fn identify(&self, host: usize) -> (usize, [bool; 2]) {
        self.hosts
            .iter()
            .enumerate()
            .find(|(_, a)| a.host == host)
            .map_or((self.hosts.len() + 1, [false; 2]), |(i, a)| {
                (i + 1, a.withheld)
            })
    }

    pub(in crate::app::openrouter_assistance) fn approve(&mut self, extra: &mut Extra, text: &str) {
        self.last = extra.number;
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let reviewed = signatures(&normalized);
        let alias = extra.alias - 1;
        if alias == self.hosts.len() {
            self.hosts.push(Alias {
                host: extra.point.host,
                original: extra.original,
                withheld: [false; 2],
            });
        }
        if let Some(entry) = self
            .hosts
            .get_mut(alias)
            .filter(|item| item.host == extra.point.host)
        {
            for (side, hash) in reviewed.iter().enumerate() {
                entry.withheld[side] |= *hash != extra.original[side];
            }
            extra.approved = reviewed == extra.original
                && normalized
                    .matches(&format!("[watch-point:{}]", extra.number))
                    .count()
                    == 1;
        }
    }
}

#[derive(Clone)]
pub(in crate::app::openrouter_assistance) struct Extra {
    pub(super) point: Point,
    pub(super) number: usize,
    pub(super) alias: usize,
    original: Signatures,
    pub(super) approved: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    sequence: u64,
    turns: usize,
    point: Point,
    number: usize,
    alias: usize,
    withheld: [bool; 2],
}

impl Target {
    pub(in crate::app::openrouter_assistance) fn button(
        self,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let control = if self.withheld == [true, true] {
            TextBlock::new()
                .text("Readings for this host are withheld after edits to its evidence.")
                .text_wrapping(TextWrapping::Wrap)
                .into()
        } else {
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| message(Action::AttachWatchPoint(self))))
                .content("Attach selected watch readings")
        };
        KeyedView::new("attach-watch", control)
    }
}

impl PageState {
    pub(super) fn watch_points(&self) -> impl Iterator<Item = &Extra> {
        self.turns.iter().filter_map(|turn| match &turn.output {
            Some(CapturedOutput::WatchPoint(extra)) => Some(extra),
            _ => None,
        })
    }
}

impl TerminalApp {
    pub(in crate::app::openrouter_assistance) fn watch_target(&self) -> Option<Target> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        if page.task != Some(Task::WatchComparison)
            || !page.conversation_visible()
            || !page.can_attach()
        {
            return None;
        }
        let source = page.watch_source.as_ref()?;
        let point = self.reviewed_chart(&source.comparison)?;
        if page.watch_points().any(|item| item.point == point) {
            return None;
        }
        let (alias, withheld) = source.aliases.identify(point.host);
        Some(Target {
            tab: self.tabs.active_id()?,
            sequence: page.sequence,
            turns: page.turns.len(),
            point,
            alias,
            withheld,
            number: source.aliases.last.checked_add(1)?,
        })
    }

    pub(in crate::app::openrouter_assistance) fn attach_watch_point(&mut self, target: Target) {
        if self.watch_target() == Some(target)
            && target.withheld != [true, true]
            && let Some(reading) = self.watch_reading(target.point, target.withheld)
            && let Some(page) = self.openrouter_page(target.tab)
        {
            let watch_point = format!(
                "[watch-point:{}] Watch host {} · {reading}",
                target.number, target.alias
            );
            let extra = Extra {
                point: target.point,
                number: target.number,
                alias: target.alias,
                original: signatures(&watch_point),
                approved: false,
            };
            page.stage_excerpt(Attachment::WatchPoint { watch_point });
            page.staged_output = Some(CapturedOutput::WatchPoint(extra));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn omitting_one_host_does_not_mask_its_neighbor_or_reuse_its_number() {
        let text = "Summary\n\nShown host 1 · [host:1]\nBefore 1\nAfter 2\n\nShown host 2 · [host:2]\nBefore 3\nAfter 4";
        let links = [1, 2].map(|number| WatchReference {
            host: number + 8,
            number,
            round: None,
            token: format!("[host:{number}]"),
            line: String::new(),
        });
        let mut aliases = Aliases::new(&links, text);
        aliases.reviewed("Summary\n\nShown host 2 · [host:2]\nBefore 3\nAfter 4");
        assert_eq!(aliases.identify(9), (1, [true, true]));
        assert_eq!(aliases.identify(10), (2, [false, false]));
        let mut duplicate = Aliases::new(&links, text);
        duplicate.reviewed(&format!(
            "{text}\n\nShown host 2 · [host:2]\nBefore 3\nAfter 4"
        ));
        assert_eq!(duplicate.identify(10), (2, [true, true]));
    }

    #[test]
    fn host_numbers_survive_filtering_and_edits_only_hide_the_affected_side() {
        let text = "Summary\n\nShown host 1 · [host:1]\nBefore 10\nAfter 11\nAfter peak 8.5\n";
        let links = [WatchReference {
            host: 6,
            number: 1,
            round: None,
            token: "[host:1]".into(),
            line: "Shown host 1 · [host:1]".into(),
        }];
        let mut aliases = Aliases::new(&links, text);
        aliases.reviewed(&text.replace("8.5", "[redacted]").replace('\n', "\r\n"));
        assert_eq!(aliases.identify(6), (1, [false, true]));
        assert_eq!(aliases.identify(1), (2, [false, false]));
        let pair = "[watch-point:1] Watch host 2 · Load\nBefore 0\nAfter 1";
        let mut extra = Extra {
            point: Point {
                host: 1,
                elapsed: false,
                slot: 0,
                metric: 2,
            },
            alias: 2,
            number: 1,
            original: signatures(pair),
            approved: false,
        };
        aliases.approve(&mut extra, &pair.replace("Before 0", "Before [redacted]"));
        assert_eq!(aliases.identify(1), (2, [true, false]));
        assert_eq!(aliases.identify(3), (3, [false, false]));
        assert!(!extra.approved);
    }
}
