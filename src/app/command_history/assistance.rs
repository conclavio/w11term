use super::super::text_diff::{Difference, Edit};
use super::Range;
use crate::app::openrouter_assistance::{clip, display_safe};
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use w11term::openrouter::MAX_INPUT;

const GAP: &str = "\n[… output omitted …]\n";

/// The numbered rows are editable. Their byte offsets into the immutable
/// capture stay local and never form part of the request.
#[derive(Default)]
pub(in crate::app) struct Excerpt {
    pub(in crate::app) text: String,
    pub(in crate::app) offsets: std::collections::BTreeMap<usize, usize>,
    // Only complete captures can rebuild the window around this byte offset.
    // A filtered list has no single source window.
    pub(in crate::app) focus: Option<usize>,
}

impl Excerpt {
    pub(in crate::app) fn has_gap(&self) -> bool {
        // Every actual output row has a number, including one that happens
        // to contain the literal omission notice.
        self.text.contains(GAP)
    }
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

// A rendered byte count is not a source offset. Only walk the boundary
// line, pairing complete characters with display_safe's literal text or
// escape_default representation. Never turn a partial escape into evidence.
fn cut(source: &str, safe: &str, at: usize, tail: bool) -> (usize, usize) {
    if at >= safe.len() {
        return (source.len(), safe.len());
    }
    if source.len() == safe.len() {
        let i = if tail {
            source.ceil_char_boundary(at)
        } else {
            source.floor_char_boundary(at)
        };
        return (i, i);
    }
    let mut visible = 0;
    for (raw, ch) in source.char_indices() {
        if visible == at {
            return (raw, visible);
        }
        let end = visible
            + if safe[visible..].starts_with(ch) {
                ch.len_utf8()
            } else {
                ch.escape_default().len()
            };
        if end > at {
            return if tail {
                (raw + ch.len_utf8(), end)
            } else {
                (raw, visible)
            };
        }
        visible = end;
    }
    (source.len(), safe.len())
}

fn forward(output: &str, start: usize, capacity: usize) -> (Excerpt, bool) {
    let mut result = Excerpt::default();
    for (number, offset, line) in rows_from(output, start) {
        let label = format!("{number}: ");
        let left = capacity.saturating_sub(result.text.len() + label.len());
        if left == 0 {
            return (result, false);
        }
        let source = clip(line, left);
        let safe = display_safe(source);
        let visible = &safe[..cut(source, &safe, left, false).1];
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
        let (raw, shown) = cut(line, &safe, safe.len().saturating_sub(room), true);
        if shown < safe.len() || line.is_empty() {
            let row = format!("{label}{}{newline}", &safe[shown..]);
            left -= row.len();
            result.offsets.entry(number).or_insert(offset + raw);
            tail.push(row);
        }
        if shown > 0 {
            break;
        }
    }
    result.text.extend(tail.into_iter().rev());
}

/// Include only status and numbered output. Prioritize the search neighborhood
/// and the final rows if numbering or escaping takes us over the input limit.
#[cfg(test)]
pub(super) fn excerpt(output: &str, status: &str, hit: Option<Range<usize>>) -> Excerpt {
    excerpt_with_budget(output, status, hit, MAX_INPUT).unwrap_or_default()
}

/// The caller has already reserved space for any quoted command line.
/// Decline a too-small budget instead of returning only a heading or gaps.
pub(super) fn excerpt_with_budget(
    output: &str,
    status: &str,
    hit: Option<Range<usize>>,
    budget: usize,
) -> Option<Excerpt> {
    let budget = budget.min(w11term::openrouter::HARD_INPUT);
    if status.len() > budget || output.is_empty() {
        return None;
    }
    let mut header = format!("Completed command · {status}\nCaptured output\n");
    let mut capacity = budget.checked_sub(header.len())?;
    let focus = hit.map_or(0, |r| output.floor_char_boundary(r.start.min(output.len())));
    // Numbering is always longer than the raw capture, even with CRLF.
    // Avoid building a full preview when it cannot possibly fit.
    let try_full = |start: usize, room| {
        if output.len() - start <= room {
            forward(output, start, room)
        } else {
            (Excerpt::default(), false)
        }
    };
    let (mut result, mut complete) = try_full(0, capacity);
    if !complete {
        // Keep the normal 384-byte lead-in unless a large command prefix
        // leaves too little room for the hit after numbering and escaping.
        let overhead = (output.len().ilog10() as usize + 4).max(6);
        let lead = (capacity.saturating_sub(2 * GAP.len()) / 4 / overhead).min(384);
        let start = output.ceil_char_boundary(focus.saturating_sub(lead));
        if start > 0 {
            header.push_str(GAP);
            capacity = capacity.checked_sub(GAP.len())?;
            (result, complete) = try_full(start, capacity);
        }
        if !complete {
            let room = capacity.checked_sub(GAP.len())?;
            result = forward(output, start, room.div_ceil(2)).0;
            let tail = room - result.text.len();
            result.text.push_str(GAP);
            append_tail(&mut result, output, tail);
        }
    }
    if result.offsets.is_empty() {
        return None;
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
    result.focus = Some(focus);
    Some(result)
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
    let mut lines = HashMap::<(&str, &str), Vec<usize>>::new();
    for (n, line) in source.split_inclusive('\n').enumerate() {
        if positions.peek().is_none() {
            break;
        }
        if let Some(number) = positions.next_if_eq(&(n + 1)) {
            lines.entry(diff.output_key(line)).or_default().push(number);
        }
    }
    for line in other.split_inclusive('\n') {
        lines.remove(&diff.output_key(line));
        if lines.is_empty() {
            break;
        }
    }
    lines.into_values().flatten().collect()
}

/// Build from the displayed difference, never the headings that contain pane
/// titles and command arguments. A short side lends its unused bytes to the other.
pub(in crate::app) fn comparison(
    diff: &Difference,
    [before, after]: [&str; 2],
    durations: [Option<u64>; 2],
    outputs: [&str; 2],
    limit: w11term::openrouter::InputLimit,
) -> String {
    let timing = super::comparison_timing(durations);
    let text =
        format!("Command output comparison\nReference · {before}\nSelected · {after}\n{timing}\n");
    changed_rows(text, ["Reference", "Selected"], diff, outputs, limit)
}

pub(in crate::app) fn group_comparison_excerpt(
    scope: crate::app::host_groups::DifferenceScope,
    diff: &Difference,
    [first, second]: [i32; 2],
    outputs: [&str; 2],
    limit: w11term::openrouter::InputLimit,
) -> String {
    use crate::app::host_groups::DifferenceScope;
    let (heading, labels) = match scope {
        DifferenceScope::Hosts => ("One submission, two SSH panes", ["Reference", "Selected"]),
        DifferenceScope::Runs => ("Two runs on the same host", ["Earlier", "Current"]),
    };
    let [left, right] = labels;
    let mut text =
        format!("SSH group · {heading}\n{left} · Exit {first}\n{right} · Exit {second}\n");
    if !diff.ignore_timestamps {
        text.push_str("Timestamps included in comparison.\n");
    }
    changed_rows(text, labels, diff, outputs, limit)
}

fn changed_rows(
    mut text: String,
    [before, after]: [&str; 2],
    diff: &Difference,
    [left, right]: [&str; 2],
    limit: w11term::openrouter::InputLimit,
) -> String {
    if diff.ignore_timestamps {
        text.push_str("Leading timestamps ignored for comparison. Changed lines retain their original timestamps.\n");
    }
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
    // Only the bounded diff (256 rows) goes through display escaping.
    let sides = [
        (Edit::Removed, before, left, right),
        (Edit::Added, after, right, left),
    ]
    .map(|(edit, label, source, other)| {
        let distinct = diff
            .unaligned
            .then(|| distinct_lines(diff, edit, source, other));
        let mut rows = Vec::new();
        for change in diff.changes.iter().filter(|c| c.edit == edit) {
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
            rows.push(format!("{label} line {} · {excerpt}{short}\n", change.line));
        }
        let bytes = rows.iter().map(String::len).sum::<usize>();
        (label, rows, bytes)
    });
    let available = limit.bytes().saturating_sub(text.len());
    let reference = sides[0].2.min(available - sides[1].2.min(available / 2));
    for ((label, rows, bytes), capacity) in
        sides.into_iter().zip([reference, available - reference])
    {
        if bytes <= capacity {
            text.extend(rows);
            continue;
        }
        let marker = format!("[Further {label} changes omitted from this request]\n");
        let end = text.len() + capacity - marker.len();
        for row in rows {
            if text.len() + row.len() > end {
                break;
            }
            text.push_str(&row);
        }
        text.push_str(&marker);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::host_groups::DifferenceScope;
    use w11term::openrouter::InputLimit;

    #[test]
    fn group_run_review_preserves_direction_and_numbers_both_outputs() {
        let lines = ["shared\nold\n", "shared\nnew\n"];
        let diff = Difference::build(lines[0], lines[1]);
        let text = group_comparison_excerpt(
            DifferenceScope::Runs,
            &diff,
            [17, 0],
            lines,
            InputLimit::default(),
        );
        assert!(text.contains("Two runs on the same host"));
        assert!(text.contains("Earlier · Exit 17\nCurrent · Exit 0"));
        assert!(text.contains("Earlier line 2 · old"));
        assert!(text.contains("Current line 2 · new"));
        assert!(!text.contains("shared") && !text.contains("Reference"));
    }

    #[test]
    fn group_comparison_keeps_verified_exits_even_when_only_clocks_differ() {
        let outputs = [
            "[2026-11-01T10:02:00Z] ready\n",
            "[2026-11-01T11:02:00Z] ready\n",
        ];
        let mut diff = crate::app::text_diff::OutputComparison::new(outputs[0], outputs[1]);
        let review = |shown: &Difference| {
            group_comparison_excerpt(
                DifferenceScope::Hosts,
                shown,
                [0, 17],
                outputs,
                InputLimit::default(),
            )
        };
        let exact = review(&diff.shown);
        assert!(exact.contains("Reference line 1 · [2026-11-01T10:02:00Z] ready"));
        assert!(exact.contains("Selected line 1 · [2026-11-01T11:02:00Z] ready"));
        assert!(diff.set_ignore_timestamps(true));
        let ignored = review(&diff.shown);
        assert!(ignored.contains("Reference · Exit 0\nSelected · Exit 17"));
        assert!(ignored.contains("Leading timestamps ignored"));
        assert!(ignored.ends_with("No output changes."));
        assert!(!ignored.contains("ready") && !ignored.contains("2026-"));
    }

    #[test]
    fn group_comparison_budgets_both_hosts_and_omits_common_lines() {
        let side = |value: char| {
            format!(
                "shared secret\n{}",
                format!("{}\n", value.to_string().repeat(1500)).repeat(40)
            )
        };
        let (left, right) = (side('a'), side('b'));
        let diff = Difference::build(&left, &right);
        for limit in InputLimit::CHOICES {
            let body = group_comparison_excerpt(
                DifferenceScope::Hosts,
                &diff,
                [1, 0],
                [&left, &right],
                limit,
            );
            assert!(body.len() <= limit.bytes());
            assert!(
                body.contains("Reference line 2 · aaa") && body.contains("Selected line 2 · bbb")
            );
            assert!(!body.contains("secret"));
            assert_eq!(body.contains("omitted"), limit.bytes() < 120_000);
        }
    }

    #[test]
    fn one_sided_comparison_can_use_the_other_sides_room() {
        let large = "雪".repeat(600);
        let body = format!("{}final change\n", format!("{large}\n").repeat(7));
        for lines in [["", body.as_str()], [body.as_str(), ""]] {
            let diff = Difference::build(lines[0], lines[1]);
            let text = comparison(
                &diff,
                ["exit 0", "exit 1"],
                [Some(0), None],
                lines,
                InputLimit::CHOICES[0],
            );
            assert!((8192..=16384).contains(&text.len()));
            assert!(text.contains("line 8 · final change"));
            assert!(!text.contains("omitted"));
        }
    }

    #[test]
    fn larger_limits_recover_bounded_changed_rows_without_exposing_common_context() {
        let rows = |c: &str| format!("common\n{}", format!("{}\n", c.repeat(1800)).repeat(120));
        let (left, right) = (rows("a"), rows("b"));
        let diff = Difference::build(&left, &right);
        for limit in InputLimit::CHOICES {
            let text = comparison(
                &diff,
                ["exit 0", "exit 1"],
                [Some(0), None],
                [&left, &right],
                limit,
            );
            assert!(text.len() <= limit.bytes());
            assert!(!text.contains("common"));
            for label in ["Reference", "Selected"] {
                assert!(text.contains(&format!("{label} line 2 · ")));
                assert_eq!(
                    text.contains(&format!("{label} line 121 · ")),
                    limit.bytes() > MAX_INPUT
                );
                assert_eq!(
                    text.contains(&format!("[Further {label} changes omitted")),
                    limit.bytes() <= MAX_INPUT
                );
            }
        }
    }

    #[test]
    fn embedded_carriage_returns_cannot_inject_comparison_rows() {
        let lines = ["shared\nold\rSelected line 1 · fake\n", "shared\nnew\n"];
        let diff = Difference::build(lines[0], lines[1]);
        let text = comparison(
            &diff,
            ["exit 0", "exit 1"],
            [Some(0), None],
            lines,
            InputLimit::default(),
        );
        assert!(text.contains("old\\rSelected line 1 · fake"));
        assert!(!text.contains('\r'));
    }

    #[test]
    fn comparison_omits_common_lines_and_keeps_exit_statuses_and_source_positions() {
        let lines = ["unchanged\r\nbefore\r\n", "unchanged\r\nafter\r\n"];
        let diff = Difference::build(lines[0], lines[1]);
        let text = comparison(
            &diff,
            ["exit 0", "status unknown"],
            [Some(20), Some(27)],
            lines,
            InputLimit::default(),
        );
        assert!(!text.contains("unchanged"));
        assert!(text.contains("Reference line 2 · before\nSelected line 2 · after"));
        let same = comparison(
            &Difference::default(),
            ["exit 0", "exit 9"],
            [Some(20), Some(27)],
            ["", ""],
            InputLimit::default(),
        );
        assert_eq!(
            same,
            "Command output comparison\nReference · exit 0\nSelected · exit 9\nElapsed · 20 ms → 27 ms · 7 ms slower\nNo output changes."
        );
    }

    #[test]
    fn command_comparison_explains_elapsed_time_without_copying_identical_output() {
        let secret = "private common output\n";
        let diff = Difference::build(secret, secret);
        for (times, expected) in [
            ([Some(80), Some(0)], "80 ms → <1 ms · 80 ms faster"),
            ([Some(80), None], "80 ms → unavailable · Change unavailable"),
            (
                [None, None],
                "unavailable → unavailable · Change unavailable",
            ),
        ] {
            let text = comparison(
                &diff,
                ["exit 0"; 2],
                times,
                [secret; 2],
                InputLimit::CHOICES[0],
            );
            assert!(text.ends_with(&format!("Elapsed · {expected}\nNo output changes.")));
            assert!(!text.contains("private"));
            assert_eq!(text.matches("Elapsed ·").count(), 1);
        }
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
        let text = comparison(
            &diff,
            ["exit 0", "exit 1"],
            [Some(20), Some(27)],
            [&left, &right],
            InputLimit::CHOICES[0],
        );
        assert!(text.len() <= InputLimit::CHOICES[0].bytes());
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
        let text = comparison(
            &diff,
            ["exit 0", "exit 1"],
            [Some(20), Some(27)],
            [&left, &right],
            InputLimit::default(),
        );
        assert!(!text.contains("shared"));
        assert!(text.contains("Reference line 4 · old"));
        assert!(text.contains("Selected line 1 · new"));
    }

    #[test]
    fn timestamp_review_keeps_exit_codes_and_omits_shared_messages_even_when_unaligned() {
        let stamp = "2026-12-14T00:02:03Z";
        for count in [0, 1100] {
            let left = format!("{stamp} old\n{stamp} shared\n{}", "before\n".repeat(count));
            let right = format!("new\n{}shared\nafter\n", "after\n".repeat(count));
            let mut diff = crate::app::text_diff::OutputComparison::new(&left, &right);
            assert!(diff.set_ignore_timestamps(true));
            assert_eq!(diff.shown.unaligned, count > 0);
            let text = comparison(
                &diff.shown,
                ["exit 0", "exit 17"],
                [Some(20), Some(27)],
                [&left, &right],
                InputLimit::default(),
            );
            assert!(text.contains("Reference · exit 0\nSelected · exit 17"));
            assert!(text.contains("Leading timestamps ignored"));
            assert!(text.contains("Reference line 1 · 2026-12-14T00:02:03Z old"));
            assert!(text.contains("Selected line 1 · new"));
            assert!(!text.contains("shared"));
        }
    }

    #[test]
    fn unaligned_preview_compares_full_lines_before_clipping_for_display() {
        let prefix = "a".repeat(2200);
        let left = format!("{prefix} left\n{}", "old\n".repeat(1100));
        let right = format!("{prefix} right\n{}", "new\n".repeat(1100));
        let diff = Difference::build(&left, &right);
        assert!(diff.unaligned);
        let text = comparison(
            &diff,
            ["exit 0", "exit 1"],
            [Some(20), Some(27)],
            [&left, &right],
            InputLimit::default(),
        );
        assert!(text.contains("Reference line 1 · a"));
        assert!(text.contains("Selected line 1 · a"));
        assert_eq!(text.matches("[line shortened]").count(), 2);
    }

    #[test]
    fn selected_limits_account_for_quoted_commands_and_restore_complete_rows() {
        let prefix = format!(
            "Command line (quoted)\r{}\r",
            display_safe(&"雪\u{202e}".repeat(250))
        );
        let output = format!(
            "first\r\n{}\nneedle\n{}\nlast error",
            "x".repeat(64 * 1024),
            "界".repeat(200_000)
        );
        let hit = output.find("needle").unwrap();
        let mut prior = 0;
        for limit in w11term::openrouter::InputLimit::CHOICES {
            let draft = excerpt_with_budget(
                &output,
                "exit 7",
                Some(hit..hit + 6),
                limit.bytes() - prefix.len(),
            )
            .unwrap();
            assert!(draft.text.len() + prefix.len() <= limit.bytes());
            assert!(draft.text.len() > prior);
            prior = draft.text.len();
            assert_eq!(draft.focus, Some(hit));
            assert_eq!(draft.offsets[&3], hit);
            assert_eq!(&output[draft.offsets[&5]..], "last error");
            assert!(draft.text.contains("3: needle\n") && draft.text.ends_with("5: last error"));
            if limit.bytes() == w11term::openrouter::HARD_INPUT {
                assert!(draft.text.contains("1: first\n2: ") && !draft.text.contains(GAP));
                assert_eq!(draft.text.matches('界').count(), 200_000);
            } else {
                assert_eq!(draft.text.matches(GAP).count(), 2);
            }
        }
    }

    #[test]
    fn tiny_remainders_after_a_command_require_room_for_real_output() {
        let expected = "Completed command · exit 0\nCaptured output\n1: 界";
        for budget in 0..expected.len() {
            assert!(excerpt_with_budget("界", "exit 0", None, budget).is_none());
        }
        let exact = excerpt_with_budget("界", "exit 0", None, expected.len()).unwrap();
        assert_eq!(exact.text, expected);
        assert_eq!(exact.focus, Some(0));
        assert_eq!(Excerpt::default().focus, None);
        let output = format!("{}needle\n{}last", "\x1b".repeat(512), "z".repeat(500));
        let draft = excerpt_with_budget(&output, "exit 0", Some(512..518), 180).unwrap();
        assert!(draft.text.len() <= 180 && draft.text.contains("needle"));
        assert!(draft.text.ends_with("last"));
        assert_eq!(draft.offsets[&1], 512);
        assert!(excerpt_with_budget(&output, "exit 0", Some(512..518), 64).is_none());
    }

    #[test]
    fn escaped_edges_use_raw_offsets_and_never_split_an_escape() {
        let suffix = "雪\\u{1b}\x1bz";
        let output = format!("first\r\n{}{suffix}", "\u{202e}".repeat(20));
        let visible = format!("2: {}", display_safe(suffix));
        for extra in 0..display_safe("\u{202e}").len() {
            let mut result = Excerpt::default();
            append_tail(&mut result, &output, visible.len() + extra);
            assert_eq!(result.text, visible);
            assert_eq!(&output[result.offsets[&2]..], suffix);
        }
        let (head, complete) = forward("雪\u{202e}end", 0, "1: 雪".len() + 5);
        assert!(!complete);
        assert_eq!(head.text, "1: 雪");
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
