//! Filter the edited sources before alignment and preview limits. Source
//! numbers stay outside the comparison so moved rows can still match.
use super::ReviewMode;
use crate::app::text_diff::{Difference, Edit};
use regex::Regex;
use w11term::openrouter::HARD_INPUT;

const MAX_MATCHED_ROWS: usize = 200_000;

fn matching(text: &str, pattern: &Regex) -> Result<(String, Vec<usize>), &'static str> {
    if text.len() > 3 * HARD_INPUT {
        return Err("Shorten each result to 3 MiB to compare them.");
    }
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut filtered = String::new();
    let mut numbers = Vec::new();
    for (index, row) in text.split_inclusive('\n').enumerate() {
        if !pattern.is_match(row.strip_suffix('\n').unwrap_or(row)) {
            continue;
        }
        if numbers.len() == MAX_MATCHED_ROWS {
            return Err("Narrow the filter to 200,000 matching lines per result.");
        }
        numbers.push(index + 1);
        filtered.push_str(row);
    }
    // Match the edited text before comparison or escaping.
    Ok((filtered.replace('\n', "\r\n"), numbers))
}

pub(super) fn compare(
    before: &str,
    after: &str,
    pattern: &Regex,
    mode: ReviewMode,
) -> Result<(Difference, [usize; 2]), &'static str> {
    let (before, removed) = matching(before, pattern)?;
    let (after, added) = matching(after, pattern)?;
    let mut diff = Difference::review_output(&before, &after, mode);
    for change in &mut diff.changes {
        let source = match change.edit {
            Edit::Removed => &removed,
            Edit::Added => &added,
        };
        change.line = source[change.line - 1];
    }
    Ok((diff, [removed.len(), added.len()]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_changes_survive_noise_and_keep_their_original_edited_line_numbers() {
        let pattern = Regex::new("(?i)cpu").unwrap();
        let before = format!(
            "{}CPU stable\r\ncpu old CPU\rtrailer",
            "a\r".repeat(201_000)
        );
        let after = format!("CPU stable\n{}CPU new\n", "b\n".repeat(500));
        let (diff, counts) = compare(&before, &after, &pattern, ReviewMode::Exact).unwrap();
        assert_eq!(counts, [2, 2]);
        assert!(!diff.limited && !diff.unaligned);
        assert_eq!(diff.changes.len(), 2);
        let old = &diff.changes[0];
        let new = &diff.changes[1];
        assert_eq!(
            (old.edit, old.line, old.text.as_str()),
            (Edit::Removed, 201_002, "cpu old CPU")
        );
        assert_eq!(
            (new.edit, new.line, new.text.as_str()),
            (Edit::Added, 502, "CPU new")
        );
    }

    #[test]
    fn one_sided_and_empty_matches_keep_the_final_newline_distinction() {
        let pattern = Regex::new("^hit$").unwrap();
        let (none, counts) = compare("x", "unrelated\n", &pattern, ReviewMode::Exact).unwrap();
        assert_eq!(counts, [0, 0]);
        assert!(none.changes.is_empty());
        let (only, counts) = compare("", "x\r\nhit\rhit\n", &pattern, ReviewMode::Exact).unwrap();
        assert_eq!(counts, [0, 2]);
        assert_eq!(only.changes.len(), 2);
        assert_eq!(only.changes[0].line, 2);
        assert_eq!(only.changes[1].line, 3);
        let (diff, counts) = compare("hit", "hit\n", &pattern, ReviewMode::Exact).unwrap();
        assert_eq!(counts, [1, 1]);
        assert_eq!(diff.changes[0].text, "hit [no newline]");
        assert_eq!(diff.changes[1].text, "hit");
    }

    #[test]
    fn matching_precedes_escaping_and_cannot_hide_invisible_edits() {
        let before = "noise\nkey\u{200b}\n";
        let after = "key\\u{200b}\n";
        let (diff, counts) = compare(
            before,
            after,
            &Regex::new("key").unwrap(),
            ReviewMode::Exact,
        )
        .unwrap();
        assert_eq!(counts, [1, 1]);
        assert_eq!(diff.changes[0].text, r"key\u{200b}");
        assert_eq!(diff.changes[1].text, r"key\\u{200b}");
        let (_, counts) = compare(
            before,
            after,
            &Regex::new("200b").unwrap(),
            ReviewMode::Exact,
        )
        .unwrap();
        assert_eq!(counts, [0, 1]);
    }

    #[test]
    fn filter_matches_raw_clocks_and_reindexes_only_the_compared_messages() {
        let left = "skip\n2026-11-01T10:42:00Z\tload steady\n2026-11-01T10:42:01Z load 3\n";
        let right = "2026-11-01T10:50:00Z load steady\rnoise\rnoise\r2026-11-01T10:50:01Z load 4\r";
        let (diff, counts) = compare(
            left,
            right,
            &Regex::new("load").unwrap(),
            ReviewMode::Messages,
        )
        .unwrap();
        assert_eq!(counts, [2, 2]);
        assert_eq!(diff.changes.len(), 2);
        assert_eq!(diff.changes[0].line, 3);
        assert_eq!(diff.changes[1].line, 4);
        assert_eq!(diff.changes[0].text, "2026-11-01T10:42:01Z load 3");
        let (diff, counts) = compare(
            left,
            right,
            &Regex::new("10:42").unwrap(),
            ReviewMode::Messages,
        )
        .unwrap();
        assert_eq!(counts, [2, 0]);
        assert_eq!(diff.changes.len(), 2);
        assert_eq!(diff.changes[0].text, r"2026-11-01T10:42:00Z\tload steady");
    }

    #[test]
    fn bound_raw_bytes_and_matched_rows_before_alignment() {
        let pattern = Regex::new("x").unwrap();
        let mut large = "y".repeat(3 * HARD_INPUT);
        assert!(matching(&large, &pattern).is_ok());
        large.push('y');
        assert!(compare("x", &large, &pattern, ReviewMode::Exact).is_err());
        let mut dense = "x\n".repeat(MAX_MATCHED_ROWS);
        assert_eq!(
            matching(&dense, &pattern).unwrap().1.len(),
            MAX_MATCHED_ROWS
        );
        dense.push('x');
        assert!(compare(&dense, "x", &pattern, ReviewMode::Exact).is_err());
    }
}
