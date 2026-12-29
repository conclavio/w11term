use super::{Change, ChangedSections, Edit, LineFormat, MAX_CHANGED_LINES, file_lines};
use w11term::sftp::TextComparison;

/// Consecutive edits on one side share a run. A wholesale replacement of
/// two large files needs just two runs, even for hundreds of thousands of lines.
#[derive(PartialEq, Eq)]
struct Run {
    edit: Edit,
    line: usize,
    len: usize,
}

#[derive(PartialEq, Eq)]
pub(in crate::app) struct FileChanges {
    runs: Vec<Run>,
    total: usize,
    pub(in crate::app) unaligned: bool,
}

impl FileChanges {
    pub(in crate::app) fn compare(before: &str, after: &str) -> Self {
        Self::from_sections(ChangedSections::new(before, after, LineFormat::File))
    }

    pub(in crate::app) fn with_options(before: &str, after: &str, options: TextComparison) -> Self {
        Self::from_sections(ChangedSections::new(
            before,
            after,
            LineFormat::Normalized(options),
        ))
    }

    fn from_sections(sections: ChangedSections<'_>) -> Self {
        let mut changes = Self {
            runs: Vec::new(),
            total: 0,
            unaligned: sections.unaligned(),
        };
        // Use the same traversal and order as the complete text export.
        let _: Result<(), ()> = sections.visit(|edit, line, _| {
            changes.push(edit, line);
            Ok(())
        });
        changes
    }

    fn push(&mut self, edit: Edit, line: usize) {
        if let Some(run) = self.runs.last_mut()
            && run.edit == edit
            && run.line + run.len == line
        {
            run.len += 1;
        } else {
            self.runs.push(Run { edit, line, len: 1 });
        }
        self.total += 1;
    }

    pub(in crate::app) fn matching(
        &self,
        before: &str,
        after: &str,
        query: &str,
    ) -> Result<Self, &'static str> {
        if query.len() > 256 || query.chars().any(char::is_control) {
            return Err("Enter up to 256 bytes of text without control characters.");
        }
        let pattern = regex::RegexBuilder::new(&regex::escape(query))
            .case_insensitive(true)
            .build()
            .map_err(|_| "Try a shorter search.")?;
        let mut matches = Self {
            runs: Vec::new(),
            total: 0,
            unaligned: self.unaligned,
        };
        for (edit, line, raw) in self.raw_lines(before, after, 0) {
            let (body, _, _) = LineFormat::File.describe(line, raw);
            if pattern.is_match(body) {
                matches.push(edit, line);
            }
        }
        Ok(matches)
    }

    pub(in crate::app) fn len(&self) -> usize {
        self.total
    }
    pub(in crate::app) fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// Locate one change without materializing a page of formatted text.
    pub(in crate::app) fn source_at(&self, mut index: usize) -> Option<(Edit, usize)> {
        for run in &self.runs {
            if index < run.len {
                return Some((run.edit, run.line + index));
            }
            index -= run.len;
        }
        None
    }

    /// Materialize at most one page of formatted lines. Each source's line
    /// numbers increase monotonically, so neither iterator needs to rewind.
    pub(in crate::app) fn lines(
        &self,
        before: &str,
        after: &str,
        position: ChangePosition,
    ) -> Vec<Change> {
        let start = position.index();
        let count = if position.is_context() {
            1
        } else {
            MAX_CHANGED_LINES
        };
        self.raw_lines(before, after, start)
            .take(count)
            .map(|(edit, line, raw)| {
                let (text, omitted_bytes) = LineFormat::File.preview_line(line, raw);
                Change {
                    edit,
                    line,
                    text,
                    omitted_bytes,
                }
            })
            .collect()
    }

    fn raw_lines<'a>(
        &'a self,
        before: &'a str,
        after: &'a str,
        start: usize,
    ) -> impl Iterator<Item = (Edit, usize, &'a str)> {
        let mut removed = file_lines(before);
        let mut added = file_lines(after);
        let (mut old_line, mut new_line) = (0, 0);
        let mut skip = start;
        self.runs
            .iter()
            .flat_map(move |run| {
                let offset = skip.min(run.len);
                skip -= offset;
                (run.line + offset..run.line + run.len).map(move |line| (run.edit, line))
            })
            .map_while(move |(edit, line)| {
                let (lines, previous) = match edit {
                    Edit::Removed => (&mut removed, &mut old_line),
                    Edit::Added => (&mut added, &mut new_line),
                };
                let raw = lines.nth(line - *previous - 1)?;
                *previous = line;
                Some((edit, line, raw))
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangePosition {
    List(usize),
    Context(usize),
}

impl ChangePosition {
    pub(in crate::app) const FIRST: Self = Self::List(0);

    pub(in crate::app) fn index(self) -> usize {
        match self {
            Self::List(index) | Self::Context(index) => index,
        }
    }

    pub(in crate::app) fn valid(self, total: usize) -> bool {
        self.index() < total
            && (self.is_context() || self.index().is_multiple_of(MAX_CHANGED_LINES))
    }

    pub(in crate::app) fn is_context(self) -> bool {
        matches!(self, Self::Context(_))
    }

    pub(in crate::app) fn toggle(self) -> (&'static str, Self) {
        match self {
            Self::Context(index) => ("All changes", Self::containing(index)),
            Self::List(index) => ("Show context", Self::Context(index)),
        }
    }

    pub(in crate::app) fn containing(index: usize) -> Self {
        Self::List(index - index % MAX_CHANGED_LINES)
    }

    pub(in crate::app) fn previous(self) -> Option<Self> {
        match self {
            Self::List(index) => index.checked_sub(MAX_CHANGED_LINES).map(Self::List),
            Self::Context(index) => index.checked_sub(1).map(Self::Context),
        }
    }

    pub(in crate::app) fn step(self, forward: bool, total: usize) -> Option<Self> {
        if !self.valid(total) {
            return None;
        }
        match self {
            Self::List(start) => Some(Self::Context(if forward {
                start
            } else {
                start.saturating_add(MAX_CHANGED_LINES - 1).min(total - 1)
            })),
            Self::Context(_) if forward => self.next(total),
            Self::Context(_) => self.previous(),
        }
    }

    pub(in crate::app) fn next(self, total: usize) -> Option<Self> {
        let next = match self {
            Self::List(index) => Self::List(index.checked_add(MAX_CHANGED_LINES)?),
            Self::Context(index) => Self::Context(index.checked_add(1)?),
        };
        next.valid(total).then_some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::text_diff::Difference;

    #[test]
    fn pane_line_matching_preserves_blank_rows_bom_spaces_and_original_numbers() {
        let before = "α\r\nnext\rthird\nlast\n";
        let after = "α\nnext\nthird\r\nlast";
        let normalized = |left, right| {
            FileChanges::with_options(
                left,
                right,
                TextComparison {
                    ignore_line_endings: true,
                    ..Default::default()
                },
            )
        };
        assert!(!FileChanges::compare(before, after).is_empty());
        assert!(normalized(before, after).is_empty());
        for changed in ["\u{feff}α", "α ", "α\n\n"] {
            assert!(!normalized("α", changed).is_empty());
        }
        let inserted = "α\nextra\nnext\nthird\r\nlast";
        let changes = normalized(before, inserted);
        assert_eq!(changes.len(), 1);
        let line = &changes.lines(before, inserted, ChangePosition::FIRST)[0];
        assert_eq!(
            (line.edit, line.line, line.text.as_str()),
            (Edit::Added, 2, "extra [LF]")
        );
    }

    #[test]
    fn filter_reads_original_changed_text_across_pages_and_skips_rendering_and_context() {
        let before = "unchanged\r\n[tést] OLD\r\n";
        let after = format!(
            "unchanged\r\n{}{}[TÉST] new\n",
            "filler\n".repeat(311),
            "雪".repeat(2000)
        );
        let all = FileChanges::compare(before, &after);
        let found = all.matching(before, &after, "[Tést]").unwrap();
        assert_eq!(found.len(), 2);
        let page = found.lines(before, &after, ChangePosition::FIRST);
        assert_eq!(page[0].line, 2);
        assert_eq!(page[0].edit, Edit::Removed);
        assert_eq!(page[1].line, 313);
        assert_eq!(page[1].edit, Edit::Added);
        assert!(page[1].omitted_bytes > 0);
        assert!(
            page[1]
                .file_context(before, &after)
                .contains("[TÉST] new [LF]")
        );
        for missing in ["[CRLF]", "unchanged", ".*", "Removed"] {
            assert!(all.matching(before, &after, missing).unwrap().is_empty());
        }
        assert!(all.matching(before, &after, &"雪".repeat(86)).is_err());
    }

    #[test]
    fn pages_keep_alignment_and_skip_unchanged_gaps() {
        let before = "prefix\r\nold\r\nkeep\n".repeat(150);
        let after = "prefix\r\nnew\nkeep\n".repeat(150);
        let all = FileChanges::compare(&before, &after);
        assert!(!all.unaligned);
        assert_eq!(all.len(), 300);
        let first = all.lines(&before, &after, ChangePosition::FIRST);
        let legacy = Difference::compare_files(&before, &after);
        assert_eq!(first.len(), MAX_CHANGED_LINES);
        for (change, old) in first.iter().zip(legacy.changes) {
            assert_eq!(
                (change.edit, change.line, &change.text),
                (old.edit, old.line, &old.text)
            );
        }
        let second = ChangePosition::FIRST.next(all.len()).unwrap();
        let tail = all.lines(&before, &after, second);
        assert_eq!(tail.len(), 44);
        assert_eq!(tail[0].line, 386);
        assert_eq!(tail[0].text, "old [CRLF]");
        assert_eq!(tail[43].line, 449);
        assert_eq!(tail[43].text, "new [LF]");
        assert_eq!(second.next(all.len()), None);
        assert_eq!(second.previous(), Some(ChangePosition::FIRST));
        assert_eq!(second.toggle().1, ChangePosition::Context(256));
        let mid = ChangePosition::Context(255).next(all.len()).unwrap();
        assert_eq!(mid.toggle().1, second);
        assert_eq!(mid.previous(), Some(ChangePosition::Context(255)));
        assert_eq!(all.lines(&before, &after, mid).len(), 1);
        assert!(!ChangePosition::List(1).valid(all.len()));
        assert!(!ChangePosition::Context(300).valid(all.len()));
        assert_eq!(ChangePosition::Context(299).next(all.len()), None);
        assert!(FileChanges::compare(&before, &before).is_empty());
    }

    #[test]
    fn large_replacements_keep_two_runs_and_reach_the_last_added_line() {
        let before = "a\n".repeat(100_000);
        let after = "b\n".repeat(100_000);
        let all = FileChanges::compare(&before, &after);
        assert!(all.unaligned);
        assert_eq!(all.runs.len(), 2);
        assert_eq!(all.len(), 200_000);
        let page = ChangePosition::containing(100_000);
        let middle = all.lines(&before, &after, page);
        assert_eq!(middle[159].edit, Edit::Removed);
        assert_eq!(middle[159].line, 100_000);
        assert_eq!(middle[160].edit, Edit::Added);
        assert_eq!(middle[160].line, 1);
        let last = ChangePosition::containing(all.len() - 1);
        let tail = all.lines(&before, &after, last);
        assert_eq!(tail.len(), 64);
        assert_eq!(tail.last().unwrap().line, 100_000);
        assert_eq!(last.next(all.len()), None);
        assert_eq!(ChangePosition::FIRST.previous(), None);
        assert_eq!(ChangePosition::Context(0).previous(), None);
    }
}
