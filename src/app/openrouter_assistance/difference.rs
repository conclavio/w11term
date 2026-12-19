//! Line comparison for explicitly selected, edited analysis evidence.
pub(super) use crate::app::text_diff::ReviewMode;
use crate::app::text_diff::{Difference, Edit as Change};
use std::fmt::Write;
use w11term::openrouter;

mod filter;

pub(super) fn normalized(text: &str) -> Result<String, &'static str> {
    // A user can paste much more text than SSH can supply. Bound both the
    // UTF-8 conversion and the diff engine's vector of borrowed lines.
    if text.len() > 3 * openrouter::HARD_INPUT {
        return Err("Shorten each result to 3 MiB to compare them.");
    }
    if text.trim().is_empty() {
        return Err("A selected result is empty. Edit it or choose another result.");
    }
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.matches('\n').take(200_001).count() > 200_000 {
        return Err("Shorten each result to 200,000 line breaks to compare them.");
    }
    Ok(text.replace('\n', "\r\n"))
}

pub(super) fn pattern(query: &str) -> Result<Option<regex::Regex>, &'static str> {
    if query.contains(['\r', '\n']) {
        return Err("Filter by text on one line.");
    }
    (!query.is_empty())
        .then(|| super::literal_search(query))
        .transpose()
}

pub(super) fn compare(
    first: &str,
    second: &str,
    pattern: Option<&regex::Regex>,
    mode: ReviewMode,
    header: &mut String,
) -> Result<Difference, &'static str> {
    if mode != ReviewMode::Exact {
        header.push_str("\nLeading timestamps ignored for comparison.");
    }
    if let Some(pattern) = pattern {
        let (diff, [left, right]) = filter::compare(first, second, pattern, mode)?;
        let _ = write!(
            header,
            "\nMatching lines only · {left} before · {right} after"
        );
        Ok(diff)
    } else {
        Ok(Difference::review_output(
            &normalized(first)?,
            &normalized(second)?,
            mode,
        ))
    }
}

pub(super) fn append_changes(text: &mut String, diff: Difference) {
    if diff.unaligned {
        text.push_str(
            "\nLarge unmatched sections shown by source. These can include unchanged lines.",
        );
    }
    if diff.limited {
        text.push_str("\nSome changed lines were omitted.");
    }
    if diff.changes.iter().any(|line| line.text.contains('\\')) {
        text.push_str("\nControls are escaped. A double backslash represents a literal backslash.");
    }
    for change in diff.changes {
        let sign = match change.edit {
            Change::Removed => '-',
            Change::Added => '+',
        };
        let _ = write!(text, "\n{sign} {}: {}", change.line, change.text);
        if change.omitted_bytes != 0 {
            let _ = write!(text, " [{} bytes omitted]", change.omitted_bytes);
        }
    }
}
