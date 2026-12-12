use super::{Change, ChangedSections, Edit, LineFormat, MAX_CHANGED_LINES, file_lines};

/// Consecutive edits on one side share a run. A wholesale replacement of
/// two large files needs just two runs, even for hundreds of thousands of lines.
struct Run {
    edit: Edit,
    line: usize,
    len: usize,
}

pub(in crate::app) struct FileChanges {
    runs: Vec<Run>,
    total: usize,
    pub(in crate::app) unaligned: bool,
}

impl FileChanges {
    pub(in crate::app) fn compare(before: &str, after: &str) -> Self {
        let sections = ChangedSections::new(before, after, LineFormat::File);
        let mut changes = Self {
            runs: Vec::new(),
            total: 0,
            unaligned: sections.unaligned(),
        };
        // Use the same traversal and order as the complete text export.
        let _: Result<(), ()> = sections.visit(|edit, line, _| {
            if let Some(run) = changes.runs.last_mut()
                && run.edit == edit
                && run.line + run.len == line
            {
                run.len += 1;
            } else {
                changes.runs.push(Run { edit, line, len: 1 });
            }
            changes.total += 1;
            Ok(())
        });
        changes
    }

    pub(in crate::app) fn len(&self) -> usize {
        self.total
    }
    pub(in crate::app) fn is_empty(&self) -> bool {
        self.total == 0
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
        let mut removed = file_lines(before);
        let mut added = file_lines(after);
        let (mut old_line, mut new_line) = (0, 0);
        let mut skip = start;
        self.runs
            .iter()
            .flat_map(|run| {
                let offset = skip.min(run.len);
                skip -= offset;
                (run.line + offset..run.line + run.len).map(move |line| (run.edit, line))
            })
            .take(count)
            .map_while(|(edit, line)| {
                let (lines, previous) = match edit {
                    Edit::Removed => (&mut removed, &mut old_line),
                    Edit::Added => (&mut added, &mut new_line),
                };
                let raw = lines.nth(line - *previous - 1)?;
                *previous = line;
                let (text, omitted_bytes) = LineFormat::File.preview_line(line, raw);
                Some(Change {
                    edit,
                    line,
                    text,
                    omitted_bytes,
                })
            })
            .collect()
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
