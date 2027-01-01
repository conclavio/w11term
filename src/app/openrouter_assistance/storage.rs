//! Process I/O sample numbers are relative to one side of a particular
//! review. Keep only fingerprints and a weak link to the open local history.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Weak,
};
use w11term::ssh::health::{HISTORY_INTERVAL, HISTORY_SLOTS, process_io::history::Observation};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Side {
    Single,
    Before,
    After,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Sample {
    side: Side,
    number: usize,
}

fn number(text: &str) -> Option<usize> {
    citations::number(clip(text, 21).split_once(']')?.0)
}

fn rows(text: &str) -> impl Iterator<Item = (Sample, &str)> {
    text.split(['\r', '\n']).filter_map(|line| {
        let (prefix, rest) = line.split_once("[sample:")?;
        let side = match prefix {
            "" => Side::Single,
            "Before " => Side::Before,
            "After " => Side::After,
            _ => return None,
        };
        Some((
            Sample {
                side,
                number: number(rest)?,
            },
            line,
        ))
    })
}

#[derive(Clone)]
pub(super) struct Source {
    visit: Weak<()>,
    rows: BTreeMap<Sample, [u8; 32]>,
}

impl Source {
    pub(super) fn new(visit: Weak<()>, text: &str) -> Self {
        Self {
            visit,
            rows: rows(text)
                .filter(|(_, line)| !line.ends_with("No measured interval"))
                .map(|(key, line)| (key, Sha256::digest(line).into()))
                .collect(),
        }
    }

    pub(super) fn retain_reviewed(&mut self, approved: &str) {
        let mut seen = BTreeSet::new();
        for (sample, line) in rows(approved) {
            if let Some(hash) = self.rows.get(&sample)
                && (!seen.insert(sample) || *hash != <[u8; 32]>::from(Sha256::digest(line)))
            {
                self.rows.remove(&sample);
            }
        }
        self.rows.retain(|sample, _| seen.contains(sample));
    }

    fn cited<'a>(&'a self, reply: &'a str) -> impl Iterator<Item = Sample> + 'a {
        let mut seen = BTreeSet::new();
        reply
            .match_indices("[sample:")
            .filter_map(move |(start, marker)| {
                let prefix = &reply[..start];
                let side = if let Some(rest) = prefix.strip_suffix("Before ") {
                    if rest.ends_with(char::is_alphanumeric) {
                        return None;
                    }
                    Side::Before
                } else if let Some(rest) = prefix.strip_suffix("After ") {
                    if rest.ends_with(char::is_alphanumeric) {
                        return None;
                    }
                    Side::After
                } else {
                    Side::Single
                };
                let tag = Sample {
                    side,
                    number: number(&reply[start + marker.len()..])?,
                };
                (self.rows.contains_key(&tag) && seen.insert(tag)).then_some(tag)
            })
            .take(8)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    sample: Sample,
}

impl Citation {
    pub(super) fn label(self) -> String {
        let side = match self.sample.side {
            Side::Single => "",
            Side::Before => "Before ",
            Side::After => "After ",
        };
        format!("{side}storage sample {}", self.sample.number)
    }

    fn reading<'a>(
        &self,
        page: &PageState,
        app: &'a TerminalApp,
    ) -> Option<(usize, &'a Observation)> {
        let visit = page.storage_source.as_ref()?.visit.upgrade()?;
        app.reviewed_storage_reading(&visit, self.sample.side == Side::After, self.sample.number)
    }

    pub(super) fn view(self, page: &PageState, app: &TerminalApp) -> View {
        let Some((index, point)) = self.reading(page, app) else {
            return View::empty();
        };
        let time = point.sample_time().map_or_else(
            |_| "Time unavailable".into(),
            |time| {
                time.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M:%S %:z")
                    .to_string()
            },
        );
        let age = (HISTORY_SLOTS - 1 - index) as u64 * HISTORY_INTERVAL.as_secs();
        let rate = |value: Option<u64>| {
            value.map_or_else(|| "unavailable".to_owned(), |v| format!("{v} B/s"))
        };
        let line = |text: String| {
            TextBlock::new()
                .text(text)
                .text_wrapping(TextWrapping::Wrap)
                .is_text_selection_enabled(true)
        };
        StackPanel::new().spacing(4.0).children((
            line(format!(
                "{} · {time} · {age} s before latest bucket",
                self.label()
            )),
            line(format!(
                "Read {} · Write {} · Elapsed {} s",
                rate(point.read_bytes_per_second),
                rate(point.write_bytes_per_second),
                point.interval_seconds
            )),
        ))
    }
}

impl PageState {
    pub(super) fn storage_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Citation> {
        if !matches!(
            self.task,
            Some(Task::ProcessStorage | Task::ProcessStorageComparison)
        ) || !self.conversation_visible()
        {
            return vec![];
        }
        let (Some(source), Some(last)) = (&self.storage_source, self.turns.last()) else {
            return vec![];
        };
        source
            .cited(&last.reply.text)
            .filter_map(|sample| {
                let citation = Citation {
                    tab,
                    sequence: self.sequence,
                    turns: self.turns.len(),
                    sample,
                };
                citation.reading(self, app)?;
                Some(citation)
            })
            .collect()
    }
}

impl TerminalApp {
    pub(in crate::app) fn review_storage_history(
        &mut self,
        task: Task,
        visit: &Arc<()>,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        if self.can_start_analysis() {
            self.show_openrouter(task, Evidence::Storage(Arc::downgrade(visit), text), ctx);
        }
    }

    pub(super) fn inspect_storage_citation(&mut self, target: Citation) {
        if self.tabs.active_id() == Some(target.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page.storage_citations(target.tab, self).contains(&target)
            && let Some(page) = self.openrouter_page(target.tab)
        {
            page.storage_focus = (page.storage_focus != Some(target)).then_some(target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_require_unique_unchanged_measured_rows_and_an_explicit_side() {
        let before = "Before [sample:2] 0 s | 5 | 0 | 3072";
        let after = "After [sample:2] 5 s | 5 | ? | 0";
        let evidence = format!(
            "Read peak 0 B/s at Before [sample:2]\nBefore [sample:1] 5 s | No measured interval\n{before}\n{after}"
        );
        let mut source = Source::new(Weak::new(), &evidence);
        let answer = "[sample:2] Before [sample:1] NotBefore [sample:2] After [sample:02] After [sample:2] **Before [sample:2]** After [sample:2] Before [sample:2";
        source.retain_reviewed(&evidence.replace('\n', "\r\n"));
        assert_eq!(
            source.cited(answer).map(|s| s.side).collect::<Vec<_>>(),
            [Side::After, Side::Before]
        );
        source.retain_reviewed(&format!("{after}\n{after}\n{before} extra"));
        assert!(source.cited(answer).next().is_none());
    }

    #[test]
    fn single_history_links_survive_recent_without_pinning_removed_measurements_or_the_window() {
        let visit = Arc::new(());
        let text = "[sample:1] 10 s | 5 | 128 | ?\n[sample:2] 5 s | 5 | 0 | 0\n[sample:3] 0 s | 5 | 0 | 100";
        let mut page = PageState::default();
        page.task = Some(Task::ProcessStorage);
        page.storage_source = Some(Source::new(Arc::downgrade(&visit), text));
        page.evidence = text
            .lines()
            .take(2)
            .collect::<Vec<_>>()
            .join("\n")
            .replace("128", "[redacted]");
        let (ticket, _) = page.begin("review", false);
        page.finish(
            ticket,
            Ok(Outcome::Reply(Reply {
                text: "[sample:1] Before [sample:2] [sample:3] [sample:2]".into(),
                model: None,
                truncated: false,
                usage: None,
            })),
        );
        page.switch_away();
        assert!(page.storage_source.is_none());
        page.resume(page.sequence);
        let source = page.storage_source.as_ref().unwrap();
        assert_eq!(
            source.cited(&page.turns[0].reply.text).collect::<Vec<_>>(),
            [Sample {
                side: Side::Single,
                number: 2
            }]
        );
        assert!(source.visit.ptr_eq(&Arc::downgrade(&visit)));
        drop(visit);
        assert!(source.visit.upgrade().is_none());
    }
}
