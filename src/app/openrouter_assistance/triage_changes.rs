//! Resolve only generated, reviewed comparison rows. Report data stays in the
//! drawer. Neither the local row mapping nor the drawer identity is serialized.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, sync::Weak};
use w11term::triage_comparison::Scope;
mod extra;
pub(super) use extra::Extra;
pub(in crate::app) use extra::Selection;
pub use extra::Target;

#[derive(Clone)]
struct Row {
    // A budget can cover multiple scopes, or a missing resource with no local row.
    selection: Option<Selection>,
    digest: [u8; 32],
    approved: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Changes(Scope),
    Columns(Scope),
    Budget,
}

#[derive(Clone)]
pub(in crate::app) struct Source {
    visit: Weak<()>,
    swapped: bool,
    kind: Kind,
    rows: Vec<Row>,
    last_extra: usize,
}

// A table is one reviewed citation. Normalize the line endings used by
// the Windows editor, but reject edits to any value, unit or source line.
pub(super) fn table_digest(text: &str) -> [u8; 32] {
    Sha256::digest(
        text.trim_end_matches(['\r', '\n'])
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .as_bytes(),
    )
    .into()
}

impl Source {
    pub(in crate::app) fn new(visit: &Arc<()>, swapped: bool, scope: Scope) -> Self {
        Self {
            visit: Arc::downgrade(visit),
            swapped,
            kind: Kind::Changes(scope),
            rows: Vec::new(),
            last_extra: 0,
        }
    }

    pub(in crate::app) fn columns(
        visit: &Arc<()>,
        swapped: bool,
        scope: Scope,
        index: usize,
        interval: Option<usize>,
        text: &str,
    ) -> Option<(String, Self)> {
        let mut source = Self::new(visit, swapped, scope);
        source.kind = Kind::Columns(scope);
        let mut preview = String::new();
        source
            .append(&mut preview, index, interval, text)
            .then_some((preview, source))
    }

    pub(in crate::app) fn matches(&self, visit: &Arc<()>, swapped: bool) -> bool {
        self.swapped == swapped && self.visit.ptr_eq(&Arc::downgrade(visit))
    }

    pub(in crate::app) fn is_budget(&self) -> bool {
        self.kind == Kind::Budget
    }

    pub(in crate::app) fn budget(
        verdict: &Arc<()>,
        swapped: bool,
        preview: &mut String,
        rows: &[w11term::triage_comparison::VerdictRow],
    ) -> Self {
        let mut source = Self {
            visit: Arc::downgrade(verdict),
            swapped,
            kind: Kind::Budget,
            rows: Vec::new(),
            last_extra: 0,
        };
        for row in rows {
            let selection = row.target.map(|(scope, index)| Selection {
                scope,
                index,
                interval: None,
            });
            if !source.push(preview, selection, &row.review_text) {
                preview.push_str("[Additional budget limits omitted from this preview]\n");
                break;
            }
        }
        source
    }

    pub(in crate::app) fn append(
        &mut self,
        preview: &mut String,
        index: usize,
        interval: Option<usize>,
        metric: &str,
    ) -> bool {
        let (Kind::Changes(scope) | Kind::Columns(scope)) = self.kind else {
            return false;
        };
        self.push(
            preview,
            Some(Selection {
                scope,
                index,
                interval,
            }),
            metric,
        )
    }

    fn push(&mut self, preview: &mut String, selection: Option<Selection>, metric: &str) -> bool {
        let number = self.rows.len() + 1;
        let line = format!("[triage:{number}] {}", display_safe(metric));
        if preview.len() + line.len() + 1 > openrouter::MAX_INPUT - 112 {
            return false;
        }
        self.rows.push(Row {
            selection,
            digest: Sha256::digest(line.as_bytes()).into(),
            approved: false,
        });
        let _ = writeln!(preview, "{line}");
        true
    }

    pub(super) fn retain_reviewed(&mut self, text: &str) {
        if matches!(self.kind, Kind::Columns(_)) {
            let row = &mut self.rows[0];
            row.approved = row.digest == table_digest(text);
            return;
        }
        for row in &mut self.rows {
            row.approved = false;
        }
        let mut seen = BTreeSet::new();
        for line in text.split(['\n', '\r']) {
            if let Some(number) = number(line)
                && let Some(row) = self.rows.get_mut(number - 1)
            {
                row.approved = seen.insert(number)
                    && row.digest == <[u8; 32]>::from(Sha256::digest(line.as_bytes()));
            }
        }
    }

    fn cited(&self, answer: &str) -> Vec<usize> {
        let mut seen = BTreeSet::new();
        answer
            .match_indices("[triage:")
            .filter_map(|(offset, _)| number(&answer[offset..]))
            .filter(|&n| {
                self.rows
                    .get(n - 1)
                    .is_some_and(|row| row.approved && row.selection.is_some())
                    && seen.insert(n)
            })
            .take(8)
            .collect()
    }
}

fn number(text: &str) -> Option<usize> {
    citations::number(clip(text.strip_prefix("[triage:")?, 24).split_once(']')?.0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    number: usize,
    selection: Selection,
    kind: Kind,
    extra: bool,
}

impl Citation {
    pub(super) fn label(self) -> String {
        if self.kind == Kind::Budget && !self.extra {
            return format!("budget limit {}", self.number);
        }
        let probe = match self.selection.scope {
            Scope::Processes => "pidstat",
            Scope::Cpus => "mpstat",
            Scope::Interfaces => "sar-dev",
            Scope::Disks => "iostat",
            Scope::Summary | Scope::Overview => "triage",
        };
        match (self.extra, self.selection.interval) {
            (true, Some(n)) => format!("attached {probe} interval {n} · change {}", self.number),
            (true, None) => format!("attached triage change {}", self.number),
            (false, Some(n)) => format!("{probe} interval {n}"),
            (false, None) => format!("triage change {}", self.number),
        }
    }
}

impl PageState {
    pub(super) fn linked_pair(&self, app: &TerminalApp) -> Option<&Source> {
        self.triage_changes.as_ref().filter(|source| {
            self.task == Some(Task::TriageComparison)
                && self.conversation_visible()
                && app.triage.matches_pair(source)
        })
    }

    pub(super) fn triage_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Citation> {
        let (Some(source), Some(last)) = (self.linked_pair(app), self.turns.last()) else {
            return Vec::new();
        };
        let answer = &last.reply.text;
        let link = |number, selection, extra| Citation {
            tab,
            sequence: self.sequence,
            turns: self.turns.len(),
            number,
            selection,
            kind: source.kind,
            extra,
        };
        let mut links = source
            .cited(answer)
            .into_iter()
            .filter_map(|n| Some(link(n, source.rows[n - 1].selection?, false)))
            .collect::<Vec<_>>();
        for extra in self.triage_extras() {
            if extra.approved && answer.contains(&format!("[triage-extra:{}]", extra.number)) {
                links.push(link(extra.number, extra.selection, true));
            }
        }
        links.sort_by_cached_key(|item| {
            let tag = if item.extra { "triage-extra" } else { "triage" };
            answer.find(&format!("[{tag}:{}]", item.number))
        });
        links.truncate(8);
        links
    }
}

impl TerminalApp {
    pub(super) fn inspect_triage_change(&mut self, citation: Citation) {
        if self.tabs.active_id() == Some(citation.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page
                .triage_citations(citation.tab, self)
                .contains(&citation)
        {
            let selection = citation.selection;
            if citation.kind == Kind::Budget && !citation.extra {
                self.triage.inspect_budget(citation.number - 1);
            } else {
                self.triage.focus_change(
                    selection.scope,
                    selection.index,
                    selection.interval,
                    matches!(citation.kind, Kind::Columns(_)),
                );
            }
            if !self.triage.open {
                self.reveal_report();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_citations_require_the_whole_reviewed_table_in_the_original_order() {
        let visit = Arc::new(());
        let (text, mut source) = Source::columns(
            &visit,
            false,
            Scope::Summary,
            8,
            Some(3),
            "vmstat\n| us | 3 | 9 | +6 pp |",
        )
        .unwrap();
        source.retain_reviewed(&text.replace('\n', "\r"));
        assert_eq!(source.cited("[triage:1] [triage:2]"), [1]);
        assert_eq!(source.rows[0].selection.unwrap().interval, Some(3));
        assert!(!source.matches(&visit, true));
        source.retain_reviewed(&text.replace("9", "[redacted]"));
        assert!(source.cited("[triage:1]").is_empty());
        source.retain_reviewed(&format!("{text}{text}"));
        assert!(source.cited("[triage:1]").is_empty());
    }

    #[test]
    fn budget_citations_preserve_scopes_holes_and_fresh_approval() {
        let token = Arc::new(());
        let mut text = String::new();
        let mut source = Source::budget(&token, false, &mut text, &[]);
        let target = |scope| {
            Some(Selection {
                scope,
                index: 0,
                interval: None,
            })
        };
        assert!(source.push(&mut text, target(Scope::Overview), "Overall"));
        assert!(source.push(&mut text, None, "No data"));
        assert!(source.push(&mut text, target(Scope::Disks), "Disk 1"));
        assert!(source.is_budget() && source.matches(&token, false));
        assert!(!source.matches(&Arc::new(()), false));
        source.retain_reviewed(&text);
        assert_eq!(source.cited("[triage:2] [triage:3] [triage:1]"), [3, 1]);
        assert!(source.rows[2].selection == target(Scope::Disks));
        assert!(source.rows[0].selection == target(Scope::Overview));
        source.retain_reviewed("[triage:3] Edited");
        assert!(source.cited(&text).is_empty());
    }

    #[test]
    fn links_require_complete_unique_rows_from_the_correct_ordered_pair() {
        let visit = Arc::new(());
        let mut source = Source::new(&visit, false, Scope::Cpus);
        let mut preview = String::from("Untrusted [triage:9]\n");
        for i in 0..12 {
            assert!(source.append(&mut preview, 20 + i, None, &format!("Core {i}")));
        }
        assert!(source.matches(&visit, false));
        assert!(!source.matches(&visit, true));
        assert!(!source.matches(&Arc::new(()), false));
        assert!(source.cited(&preview).is_empty());
        let edited = preview
            .replace("[triage:2] Core 1", "[triage:2] Redacted")
            .replace("[triage:3] Core 2", "")
            .replace('\n', "\r\n");
        source.retain_reviewed(&format!("{edited}[triage:4] Core 3\n[triage:13] forged"));
        assert_eq!(source.cited("[triage:2] [triage:3] [triage:4] [triage:05] [triage:0] [triage:13] [triage:6] [triage:6] [triage:1]"), [6,1]);
        assert_eq!(source.cited(&preview), [9, 1, 5, 6, 7, 8, 10, 11]);
        assert_eq!(source.rows[5].selection.unwrap().index, 25);
        assert!(!source.append(&mut preview, 99, None, &"雪".repeat(openrouter::MAX_INPUT)));
    }
}
