use super::super::text_diff::{Difference, Edit};
use super::Range;
use crate::app::openrouter_assistance::{clip, display_safe};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
};
use w11term::openrouter::MAX_INPUT;

const GAP: &str = "\n[… output omitted …]\n";

/// Only the exit status and output enter the draft. In particular, command
/// arguments, directory reports and connection labels may contain credentials.
pub(super) fn excerpt(output: &str, status: &str, hit: Option<Range<usize>>) -> String {
    let mut text = format!("Completed command · {status}\nCaptured output\n");
    let budget = MAX_INPUT - text.len();
    if output.len() <= budget {
        let safe = display_safe(output);
        if safe.len() <= budget {
            text.push_str(&safe);
            return text;
        }
    }

    // Process a bounded neighborhood even for a 1 MiB capture. If the user
    // searched output, prioritize that location before the command's tail.
    let focus = hit.map_or(0, |r| r.start.min(output.len()));
    let start = output.ceil_char_boundary(focus.saturating_sub(384));
    if start > 0 {
        text.push_str(GAP);
    }
    let rest = &output[start..];
    let budget = MAX_INPUT - text.len();
    let first = display_safe(clip(rest, budget));
    if rest.len() <= budget && first.len() <= budget {
        text.push_str(&first);
        return text;
    }
    let half = (budget - GAP.len()) / 2;
    let end = rest.ceil_char_boundary(rest.len().saturating_sub(half));
    let last = display_safe(&rest[end..]);
    text.push_str(clip(&first, half));
    text.push_str(GAP);
    text.push_str(&last[last.ceil_char_boundary(last.len().saturating_sub(half))..]);
    text
}

// The unaligned fallback shows source sections that can still contain common
// lines. Index only the bounded preview candidates, using their full text to
// distinguish lines with identical clipped prefixes.
fn distinct_lines(diff: &Difference, edit: Edit, source: &str, other: &str) -> HashSet<usize> {
    let mut positions = diff
        .changes
        .iter()
        .filter(|c| c.edit == edit)
        .map(|c| c.line)
        .peekable();
    let mut lines = HashMap::<&str, Vec<usize>>::new();
    for (n, line) in source.split_inclusive('\n').enumerate() {
        if positions.peek().is_none() {
            break;
        }
        if let Some(number) = positions.next_if_eq(&(n + 1)) {
            lines.entry(line).or_default().push(number);
        }
    }
    for line in other.split_inclusive('\n') {
        lines.remove(line);
        if lines.is_empty() {
            break;
        }
    }
    lines.into_values().flatten().collect()
}

/// Build from the displayed difference, never the headings that contain pane
/// titles and command arguments. Reserve space for each side independently.
pub(super) fn comparison(
    diff: &Difference,
    before: &str,
    after: &str,
    [left, right]: [&str; 2],
) -> String {
    let mut text = format!("Command output comparison\nReference · {before}\nSelected · {after}\n");
    if diff.changes.is_empty() {
        text.push_str("No output changes.");
        return text;
    }
    if diff.unaligned {
        text.push_str("Changed sections are too large to align. Lines found on both sides are omitted, including repeats and moves.\n");
    }
    if diff.limited {
        text.push_str("The comparison shows only part of the changes.\n");
    }
    let side_budget = (MAX_INPUT - text.len()) / 2;
    for (edit, label, source, other) in [
        (Edit::Removed, "Reference", left, right),
        (Edit::Added, "Selected", right, left),
    ] {
        let distinct = diff
            .unaligned
            .then(|| distinct_lines(diff, edit, source, other));
        let end = text.len() + side_budget;
        let rows = diff.changes.iter().filter(|c| c.edit == edit);
        for change in rows {
            if distinct
                .as_ref()
                .is_some_and(|lines| !lines.contains(&change.line))
            {
                continue;
            }
            let line = display_safe(&change.text);
            let excerpt = clip(&line, 2048);
            let short = if change.omitted_bytes > 0 || excerpt.len() < line.len() {
                " [line shortened]"
            } else {
                ""
            };
            let row = format!("{label} line {} · {excerpt}{short}\n", change.line);
            if text.len() + row.len() + 64 > end {
                let _ = writeln!(text, "[Further {label} changes omitted from this request]");
                break;
            }
            text.push_str(&row);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_omits_common_lines_and_keeps_exit_statuses_and_source_positions() {
        let lines = ["unchanged\r\nbefore\r\n", "unchanged\r\nafter\r\n"];
        let diff = Difference::build(lines[0], lines[1]);
        let text = comparison(&diff, "exit 0", "status unknown", lines);
        assert!(!text.contains("unchanged"));
        assert!(text.contains("Reference line 2 · before\nSelected line 2 · after"));
        let same = comparison(&Difference::default(), "exit 0", "exit 9", ["", ""]);
        assert!(same.contains("Reference · exit 0\nSelected · exit 9\nNo output changes."));
    }

    #[test]
    fn large_unaligned_sections_keep_both_sides_and_explain_missing_evidence() {
        let left = format!(
            "{}\n{}",
            "雪".repeat(1500),
            "baseline: abcdefghijklmnopqrstuvwxyz\n".repeat(1200)
        );
        let right = format!(
            "{}\n{}",
            "\u{202e}".repeat(700),
            "selected: abcdefghijklmnopqrstuvwxyz\n".repeat(1200)
        );
        let diff = Difference::build(&left, &right);
        let text = comparison(&diff, "exit 0", "exit 1", [&left, &right]);
        assert!(text.len() <= MAX_INPUT);
        assert!(text.contains("too large to align"));
        assert!(text.contains("only part of the changes"));
        assert!(text.contains("Reference line 1 · 雪"));
        assert!(text.contains("Selected line 1 · \\u{202e}"));
        assert_eq!(text.matches("[line shortened]").count(), 2);
        assert_eq!(text.matches("omitted from this request").count(), 2);
    }

    #[test]
    fn unaligned_preview_omits_shared_lines_even_when_the_other_occurrence_is_offscreen() {
        let left = format!("old\nshared\nshared\n{}", "old\n".repeat(1100));
        let right = format!("new\n{}shared\nnew\n", "new\n".repeat(1100));
        let diff = Difference::build(&left, &right);
        assert!(diff.unaligned);
        let text = comparison(&diff, "exit 0", "exit 1", [&left, &right]);
        assert!(!text.contains("shared"));
        assert!(text.contains("Reference line 4 · old"));
        assert!(text.contains("Selected line 1 · new"));
    }

    #[test]
    fn unaligned_preview_compares_full_lines_before_clipping_for_display() {
        let prefix = "a".repeat(2200);
        let left = format!("{prefix} left\n{}", "old\n".repeat(1100));
        let right = format!("{prefix} right\n{}", "new\n".repeat(1100));
        let diff = Difference::build(&left, &right);
        assert!(diff.unaligned);
        let text = comparison(&diff, "exit 0", "exit 1", [&left, &right]);
        assert!(text.contains("Reference line 1 · a"));
        assert!(text.contains("Selected line 1 · a"));
        assert_eq!(text.matches("[line shortened]").count(), 2);
    }

    #[test]
    fn short_output_is_complete_even_with_a_late_search_match() {
        let output = format!("{}\r\nproblem", "ok ".repeat(500));
        assert_eq!(
            excerpt(&output, "status unknown", Some(1502..1509)),
            format!("Completed command · status unknown\nCaptured output\n{output}")
        );
    }

    #[test]
    fn large_output_preserves_the_search_context_and_final_error_across_unicode_cuts() {
        let mut output = format!("first line\n{}", "界".repeat(20_000));
        let hit = output.len();
        output.push_str("relevant message");
        output.push_str(&"🦀".repeat(20_000));
        output.push_str("last line");
        for search in [None, Some(hit..hit + 8)] {
            let text = excerpt(&output, "exit 2", search.clone());
            assert!(text.len() <= MAX_INPUT);
            assert_eq!(text.contains("first line"), search.is_none());
            assert_eq!(text.contains("relevant message"), search.is_some());
            assert_eq!(
                text.matches(GAP).count(),
                if search.is_some() { 2 } else { 1 }
            );
            assert!(text.ends_with("last line"));
        }
    }

    #[test]
    fn late_hits_and_invisible_formatting_cannot_push_the_tail_over_budget() {
        let output = format!("{}\nlast error", "\u{202e}".repeat(4000));
        for hit in [None, Some(output.len() - 5..output.len())] {
            let text = excerpt(&output, "exit 3", hit);
            assert!(text.contains(GAP));
            assert!(text.contains("\\u{202e}"));
            assert!(text.ends_with("last error"));
            assert!(text.len() <= MAX_INPUT);
        }
    }
}
