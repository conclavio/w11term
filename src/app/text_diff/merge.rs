use super::{ChangedSections, Edit, LineFormat};
use anyhow::{Result, ensure};
use std::{convert::Infallible, ops::Range};

struct FileEdit<'a> {
    before: Range<usize>,
    after: Vec<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Draft,
    Remote,
}

pub struct Conflict {
    pub original_lines: Range<usize>,
    pub original: String,
    pub draft: String,
    pub remote: String,
}

#[derive(Default)]
pub struct MergePlan {
    parts: Vec<Part>,
    pub conflicts: Vec<Conflict>,
}

enum Part {
    Text(String),
    Conflict(usize),
}

impl MergePlan {
    fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.parts.last_mut() {
            Some(Part::Text(previous)) => previous.push_str(text),
            _ => self.parts.push(Part::Text(text.into())),
        }
    }

    pub(in crate::app) fn render(&self, choices: &[Option<Side>]) -> Result<String> {
        ensure!(
            choices.len() == self.conflicts.len() && choices.iter().all(Option::is_some),
            "Choose a version for every conflicting section"
        );
        let mut merged = String::new();
        for part in &self.parts {
            let text = match part {
                Part::Text(text) => text,
                Part::Conflict(index) => match choices[*index] {
                    Some(Side::Draft) => &self.conflicts[*index].draft,
                    Some(Side::Remote) => &self.conflicts[*index].remote,
                    None => unreachable!("all conflict choices were checked before rendering"),
                },
            };
            merged.push_str(text);
        }
        Ok(merged)
    }
}

/// Merge two sets of line edits against a common baseline. The caller
/// normalizes the saved copy with the editor's existing line ending rules.
pub(in crate::app) fn plan_file_merge(
    original: &str,
    remote: &str,
    saved: &str,
) -> Result<MergePlan> {
    const BOM: char = '\u{feff}';
    let base = original.strip_prefix(BOM).unwrap_or(original);
    let current = remote.strip_prefix(BOM).unwrap_or(remote);
    let local = saved.strip_prefix(BOM).unwrap_or(saved);
    let mut plan = MergePlan::default();
    // Merge the BOM independently so a formatting-only change can be
    // applied without undoing unrelated text edits.
    let local_changed_bom = saved.starts_with(BOM) != original.starts_with(BOM);
    let use_bom = if local_changed_bom {
        saved.starts_with(BOM)
    } else {
        remote.starts_with(BOM)
    };
    if use_bom {
        plan.push("\u{feff}");
    }
    if local == base || local == current {
        plan.push(current);
        return Ok(plan);
    }
    if current == base {
        plan.push(local);
        return Ok(plan);
    }
    let mut edits: Vec<_> = file_edits(base, current)?
        .into_iter()
        .map(|edit| (Side::Remote, edit))
        .chain(
            file_edits(base, local)?
                .into_iter()
                .map(|edit| (Side::Draft, edit)),
        )
        .collect();
    edits.sort_unstable_by_key(|(_, edit)| (edit.before.start, edit.before.end));

    let lines = LineFormat::File.lines(base);
    let mut cursor = 0;
    let mut edits = edits.into_iter().peekable();
    while let Some(first) = edits.next() {
        let mut range = first.1.before.clone();
        let mut section = vec![first];
        // Join transitive overlaps. Insertions at the same gap conflict with
        // each other, while insertions at the boundary of a change compose.
        while let Some((_, edit)) = edits.peek() {
            if edit.before.start >= range.end && !(range.is_empty() && edit.before == range) {
                break;
            }
            range.end = range.end.max(edit.before.end);
            section.push(edits.next().unwrap());
        }
        for line in &lines[cursor..range.start] {
            plan.push(line);
        }
        let original = lines[range.clone()].concat();
        let remote = project(&lines, &range, &section, Side::Remote);
        let draft = project(&lines, &range, &section, Side::Draft);
        if remote == original {
            plan.push(&draft);
        } else if draft == original || draft == remote {
            plan.push(&remote);
        } else {
            plan.parts.push(Part::Conflict(plan.conflicts.len()));
            plan.conflicts.push(Conflict {
                original_lines: range.clone(),
                original,
                draft,
                remote,
            });
        }
        cursor = range.end;
    }
    for line in &lines[cursor..] {
        plan.push(line);
    }
    Ok(plan)
}

fn project(
    lines: &[&str],
    range: &Range<usize>,
    edits: &[(Side, FileEdit<'_>)],
    side: Side,
) -> String {
    let mut cursor = range.start;
    let mut text = String::new();
    for (_, edit) in edits.iter().filter(|(source, _)| *source == side) {
        text.extend(lines[cursor..edit.before.start].iter().copied());
        text.extend(edit.after.iter().copied());
        cursor = edit.before.end;
    }
    text.extend(lines[cursor..range.end].iter().copied());
    text
}

fn file_edits<'a>(base: &'a str, after: &'a str) -> Result<Vec<FileEdit<'a>>> {
    let sections = ChangedSections::new(base, after, LineFormat::File);
    ensure!(
        !sections.unaligned(),
        "The changed sections are too large to merge automatically"
    );
    let mut edits = Vec::new();
    let mut finish = |start: (usize, usize), end: (usize, usize)| {
        if start == end {
            return;
        }
        let before = start.0..end.0;
        let after = &sections.after[start.1..end.1];
        if before.len() > 1 && before.len() == after.len() {
            // Equal-length replacements let adjacent lines be resolved
            // independently without guessing the pairing of added lines.
            edits.extend(before.zip(after).map(|(line, &text)| FileEdit {
                before: line..line + 1,
                after: vec![text],
            }));
        } else {
            edits.push(FileEdit {
                before,
                after: after.to_vec(),
            });
        }
    };
    let mut cursor = (sections.prefix, sections.prefix);
    let mut start = cursor;
    let _: Result<(), Infallible> = sections.visit(|edit, line, _| {
        let next = line - 1;
        let skipped = next
            - match edit {
                Edit::Removed => cursor.0,
                Edit::Added => cursor.1,
            };
        if skipped > 0 {
            // The visitor skips equal lines. A gap in either coordinate ends
            // the current edit and advances both sides together.
            finish(start, cursor);
            cursor.0 += skipped;
            cursor.1 += skipped;
            start = cursor;
        }
        match edit {
            Edit::Removed => cursor.0 += 1,
            Edit::Added => cursor.1 += 1,
        }
        Ok(())
    });
    finish(start, cursor);
    Ok(edits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merge_file(original: &str, remote: &str, saved: &str) -> Result<String> {
        plan_file_merge(original, remote, saved)?.render(&[])
    }

    #[test]
    fn merges_multiple_disjoint_edits_and_preserves_current_remote_format() -> Result<()> {
        assert_eq!(
            merge_file(
                "\u{feff}start\r\nfirst\nsecond\rthird\r\nlast",
                "start\r\nremote\nsecond\rthird\r\nlast",
                "\u{feff}local\nstart\r\nfirst\nsecond\rlocal third\r\nlast",
            )?,
            "local\nstart\r\nremote\nsecond\rlocal third\r\nlast"
        );
        assert_eq!(
            merge_file("a\nb\nc\n", "a\nc\n", "a\ninserted\nb\nc\n")?,
            "a\ninserted\nc\n"
        );
        Ok(())
    }

    #[test]
    fn deduplicates_shared_changes_and_rejects_conflicting_lines_and_insertions() -> Result<()> {
        assert_eq!(
            merge_file("a\nb\nc\n", "same\nb\nc\n", "same\nb\nnew\nc\n")?,
            "same\nb\nnew\nc\n"
        );
        assert!(merge_file("a\nb\n", "remote\nb\n", "local\nb\n").is_err());
        assert!(merge_file("a\nb\n", "a\nremote\nb\n", "a\nlocal\nb\n").is_err());
        assert!(merge_file("a\nb\nc\nd\n", "a\nd\n", "a\nb\ninserted\nc\nd\n").is_err());
        Ok(())
    }

    #[test]
    fn range_edits_recreate_the_source_even_with_repeated_lines_and_mixed_endings() -> Result<()> {
        let files = ["", "a", "a\n", "a\nb\na\n", "b\na\n", "a\ra\r\nb\r"];
        for before in files {
            for after in files {
                let lines = LineFormat::File.lines(before);
                let mut text = String::new();
                let mut cursor = 0;
                for edit in file_edits(before, after)? {
                    text.extend(lines[cursor..edit.before.start].iter().copied());
                    text.extend(edit.after.iter().copied());
                    cursor = edit.before.end;
                }
                text.extend(lines[cursor..].iter().copied());
                assert_eq!(text, after, "from {before:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn resolves_sections_independently_and_keeps_adjacent_uncontested_edits() -> Result<()> {
        let original = "one\r\nadjacent\nmiddle\rtwo\nend";
        let remote = "remote one\r\nremote adjacent\nmiddle\rremote two\nend";
        let draft = "draft one\r\nadjacent\nmiddle\rdraft two\nend";
        let plan = plan_file_merge(original, remote, draft)?;
        assert_eq!(plan.conflicts.len(), 2);
        assert_eq!(plan.conflicts[0].original_lines, 0..1);
        assert_eq!(plan.conflicts[0].original, "one\r\n");
        assert_eq!(plan.conflicts[1].original_lines, 3..4);
        assert!(plan.render(&[Some(Side::Draft), None]).is_err());
        assert_eq!(
            plan.render(&[Some(Side::Draft), Some(Side::Remote)])?,
            "draft one\r\nremote adjacent\nmiddle\rremote two\nend"
        );
        Ok(())
    }

    #[test]
    fn joins_transitive_conflicts_and_handles_insertions_and_deletions() -> Result<()> {
        let original = "a\nb\nc\nd\ne\nf\n";
        let remote = "a\nremote first\nd\nremote final\nf\n";
        let draft = "a\nb\ndraft\nf\n";
        let plan = plan_file_merge(original, remote, draft)?;
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(plan.conflicts[0].original_lines, 1..5);
        assert_eq!(plan.render(&[Some(Side::Remote)])?, remote);
        assert_eq!(plan.render(&[Some(Side::Draft)])?, draft);
        let plan = plan_file_merge("a\nb\n", "a\n", "a\nreplacement\n")?;
        assert!(plan.conflicts[0].remote.is_empty());
        assert_eq!(plan.render(&[Some(Side::Remote)])?, "a\n");
        let plan = plan_file_merge("a\nb\n", "a\nR\nb\n", "a\nD\nb\n")?;
        assert_eq!(plan.conflicts[0].original_lines, 1..1);
        assert_eq!(plan.render(&[Some(Side::Draft)])?, "a\nD\nb\n");
        Ok(())
    }
}
