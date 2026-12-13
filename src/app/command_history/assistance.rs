use super::Range;
use crate::app::openrouter_assistance::{clip, display_safe};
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

#[cfg(test)]
mod tests {
    use super::*;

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
