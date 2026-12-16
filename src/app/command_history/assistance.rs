use super::super::text_diff::{Difference, Edit};
use super::Range;
use crate::app::openrouter_assistance::{clip, display_safe};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
};
use w11term::openrouter::MAX_INPUT;

const GAP: &str = "\n[… output omitted …]\n";

/// The numbered rows are editable. Their byte offsets into the immutable
/// capture stay local and never form part of the request.
#[derive(Default)]
pub(in crate::app) struct Excerpt {
    pub(in crate::app) text: String,
    pub(in crate::app) offsets: std::collections::BTreeMap<usize, usize>,
}

// Number hard breaks like the matching-line browser. Skip omitted content
// without allocating a line index proportional to the size of the capture.
fn rows_from(output: &str, start: usize) -> impl Iterator<Item = (usize, usize, &str)> {
    super::matching_lines::records(output)
        .enumerate()
        .filter_map(move |(i, (offset, line))| {
            let skip = start.saturating_sub(offset);
            if skip > 0 && skip == line.len() {
                return None;
            }
            Some((i + 1, offset + skip, line.get(skip..)?))
        })
}

fn forward(output: &str, start: usize, capacity: usize) -> (Excerpt, bool) {
    let mut result = Excerpt::default();
    for (number, offset, line) in rows_from(output, start) {
        let label = format!("{number}: ");
        let left = capacity.saturating_sub(result.text.len() + label.len());
        if left == 0 {
            return (result, false);
        }
        let safe = display_safe(clip(line, left));
        let visible = clip(&safe, left);
        if !visible.is_empty() || line.is_empty() {
            result.offsets.insert(number, offset);
            result.text.push_str(&label);
            result.text.push_str(visible);
        }
        if line.len() > left || visible.len() < safe.len() {
            return (result, false);
        }
        // Preserve the final line break only if present in the capture.
        if offset + line.len() < output.len() {
            if result.text.len() == capacity {
                return (result, false);
            }
            result.text.push('\n');
        }
    }
    (result, true)
}

fn append_tail(result: &mut Excerpt, output: &str, capacity: usize) {
    let start = output.ceil_char_boundary(output.len().saturating_sub(capacity));
    let rows = rows_from(output, start).collect::<Vec<_>>();
    let mut tail = Vec::new();
    let mut left = capacity;
    for (number, offset, line) in rows.into_iter().rev() {
        let label = format!("{number}: ");
        let newline = if offset + line.len() < output.len() {
            "\n"
        } else {
            ""
        };
        let room = left.saturating_sub(label.len() + newline.len());
        if room == 0 {
            break;
        }
        let safe = display_safe(line);
        let cut = safe.ceil_char_boundary(safe.len().saturating_sub(room));
        if cut < safe.len() || line.is_empty() {
            let row = format!("{label}{}{newline}", &safe[cut..]);
            left -= row.len();
            result.offsets.entry(number).or_insert(offset);
            tail.push(row);
        }
        if cut > 0 {
            break;
        }
    }
    result.text.extend(tail.into_iter().rev());
}

/// Include only status and numbered output. Prioritize the search neighborhood
/// and the final rows if numbering or escaping takes us over the input limit.
pub(super) fn excerpt(output: &str, status: &str, hit: Option<Range<usize>>) -> Excerpt {
    let mut header = format!("Completed command · {status}\nCaptured output\n");
    let mut capacity = MAX_INPUT - header.len();
    let focus = hit.map_or(0, |r| output.floor_char_boundary(r.start.min(output.len())));
    let (mut result, mut complete) = forward(output, 0, capacity);
    if !complete {
        let start = output.ceil_char_boundary(focus.saturating_sub(384));
        if start > 0 {
            header.push_str(GAP);
            capacity -= GAP.len();
            (result, complete) = forward(output, start, capacity);
        }
        if !complete {
            let half = (capacity - GAP.len()) / 2;
            result = forward(output, start, half).0;
            result.text.push_str(GAP);
            append_tail(&mut result, output, half);
        }
    }
    // A long matching row can still fit in the request but exceed the
    // inline source viewer. Keep the original hit in the local window.
    if focus > 0
        && let Some(offset) = result
            .offsets
            .values_mut()
            .rev()
            .find(|offset| **offset <= focus)
        && !output[*offset..focus].contains(['\r', '\n'])
    {
        *offset = focus;
    }
    result.text.insert_str(0, &header);
    result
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
    // The change summary is intentionally shorter than a single command
    // capture. It only covers the rows visible in the bounded diff.
    const COMPARISON_BYTES: usize = 16 * 1024;
    let side_budget = (COMPARISON_BYTES - text.len()) / 2;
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
            // A lone CR in a diff is data, never a second numbered row.
            let line = display_safe(&change.text).replace('\r', "\\r");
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
    fn embedded_carriage_returns_cannot_inject_comparison_rows() {
        let lines = ["shared\nold\rSelected line 1 · fake\n", "shared\nnew\n"];
        let diff = Difference::build(lines[0], lines[1]);
        let text = comparison(&diff, "exit 0", "exit 1", lines);
        assert!(text.contains("old\\rSelected line 1 · fake"));
        assert!(!text.contains('\r'));
    }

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
            excerpt(&output, "status unknown", Some(1502..1509)).text,
            format!(
                "Completed command · status unknown\nCaptured output\n1: {}\n2: problem",
                "ok ".repeat(500)
            )
        );
    }

    #[test]
    fn command_output_larger_than_a_short_summary_is_preserved() {
        let text = "detail ".repeat(4096);
        let capture = excerpt(&text, "exit 0", None);
        assert!(capture.text.ends_with(&text));
        assert!(!capture.text.contains(GAP));
    }

    #[test]
    fn numbering_links_only_real_rows_across_mixed_breaks_and_omissions() {
        let mut output = String::from("first\r\n\r\nthird\rfourth\n");
        let first = excerpt(&output, "exit 0", None);
        assert!(first.text.ends_with("1: first\n2: \n3: third\n4: fourth\n"));
        assert_eq!(
            first.offsets.into_values().collect::<Vec<_>>(),
            [0, 7, 9, 15]
        );
        output.push_str(&"other\n".repeat(9000));
        output.push_str(&"x".repeat(4096));
        let hit = output.len();
        output.push_str("needle\n");
        output.push_str(
            &"later event with enough columns to fill both sides of the excerpt\r\n".repeat(5000),
        );
        output.push_str("final error");
        let draft = excerpt(&output, "exit 3", Some(hit..hit + 6));
        assert!(draft.text.len() <= MAX_INPUT);
        assert_eq!(draft.offsets[&9005], hit);
        assert!(!draft.offsets.contains_key(&12000));
        assert_eq!(&output[draft.offsets[&14006]..], "final error");
        assert!(draft.text.ends_with("14006: final error"));
    }

    #[test]
    fn large_output_preserves_the_search_context_and_final_error_across_unicode_cuts() {
        let mut output = format!("first line\n{}", "界".repeat(MAX_INPUT / 3));
        let hit = output.len();
        output.push_str("relevant message");
        output.push_str(&"🦀".repeat(MAX_INPUT / 4));
        output.push_str("last line");
        for search in [None, Some(hit..hit + 8)] {
            let text = excerpt(&output, "exit 2", search.clone()).text;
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
        let output = format!("{}\nlast error", "\u{202e}".repeat(MAX_INPUT / 4));
        for hit in [None, Some(output.len() - 5..output.len())] {
            let text = excerpt(&output, "exit 3", hit).text;
            assert!(text.contains(GAP));
            assert!(text.contains("\\u{202e}"));
            assert!(text.ends_with("last error"));
            assert!(text.len() <= MAX_INPUT);
        }
    }
}
