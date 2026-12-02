use super::{ChangedSections, Edit, LineFormat};
use anyhow::{Result, ensure};
use std::{convert::Infallible, ops::Range};

struct FileEdit<'a> {
    before: Range<usize>,
    after: Vec<&'a str>,
}

/// Merge two sets of line edits against a common baseline. The caller
/// normalizes the saved copy with the editor's existing line ending rules.
pub(in crate::app) fn merge_file(original: &str, remote: &str, saved: &str) -> Result<String> {
    const BOM: char = '\u{feff}';
    let base = original.strip_prefix(BOM).unwrap_or(original);
    let current = remote.strip_prefix(BOM).unwrap_or(remote);
    let local = saved.strip_prefix(BOM).unwrap_or(saved);
    if local == base || local == current {
        return Ok(remote.to_owned());
    }
    let mut text = String::with_capacity(remote.len().max(saved.len()));
    if remote.starts_with(BOM) {
        text.push(BOM);
    }
    if current == base {
        text.push_str(local);
        return Ok(text);
    }
    let mut edits = file_edits(base, current)?;
    edits.extend(file_edits(base, local)?);
    edits.sort_unstable_by_key(|edit| (edit.before.start, edit.before.end));

    let lines = LineFormat::File.lines(base);
    let mut cursor = 0;
    let mut previous: Option<FileEdit<'_>> = None;
    for edit in edits {
        if let Some(prior) = &previous
            && prior.before == edit.before
            && prior.after == edit.after
        {
            continue;
        }
        ensure!(
            edit.before.start >= cursor
                && previous
                    .as_ref()
                    .is_none_or(|prior| prior.before != edit.before),
            "The remote file and saved copy overlap near original line {}. Open the local copy in VS Code to merge your edits.",
            edit.before.start + 1
        );
        text.extend(lines[cursor..edit.before.start].iter().copied());
        text.extend(edit.after.iter().copied());
        cursor = edit.before.end;
        previous = Some(edit);
    }
    text.extend(lines[cursor..].iter().copied());
    Ok(text)
}

fn file_edits<'a>(base: &'a str, after: &'a str) -> Result<Vec<FileEdit<'a>>> {
    let sections = ChangedSections::new(base, after, LineFormat::File);
    ensure!(
        !sections.unaligned(),
        "The changed sections are too large to merge automatically. Open the local copy in VS Code to merge your edits."
    );
    let mut edits = Vec::new();
    let mut finish = |start: (usize, usize), end: (usize, usize)| {
        if start != end {
            edits.push(FileEdit {
                before: start.0..end.0,
                after: sections.after[start.1..end.1].to_vec(),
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
}
