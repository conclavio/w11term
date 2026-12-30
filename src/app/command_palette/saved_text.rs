//! Only search and display the contents of saved commands on an explicit request.
use super::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn pattern(input: &str) -> Option<query::Query> {
    let (prefix, terms) = input.trim_start().split_once(':')?;
    prefix
        .eq_ignore_ascii_case("text")
        .then(|| query::Query::new(terms.trim_start()))
}

pub(super) fn filter(mut rows: Vec<Row>, input: &str) -> Vec<Row> {
    let Some(query) = pattern(input) else {
        return filter_commands(rows, input);
    };
    rows.retain(|row| {
        let Some((_, entry)) = row.saved_command() else {
            return false;
        };
        query
            .rank_fields([(&entry.text, &entry.text.to_lowercase(), false)])
            .is_some()
    });
    // Keep the library's usual ordering and the original IDs for insert and Fill.
    filter_commands(rows, "")
}

pub(super) fn excerpt(text: &str, query: &query::Query) -> (String, Vec<Range<usize>>) {
    let [matches] = query.highlight_fields([(text, false)]);
    let first = matches.iter().map(|r| r.start).min().unwrap_or_default();
    // Keep the first hit near the left edge even in long pipelines. Include the
    // entire grapheme containing the hit, including any combining marks.
    let start = if text.graphemes(true).nth(84).is_none() {
        0
    } else {
        text.grapheme_indices(true)
            .rev()
            .filter(|(index, _)| *index <= first)
            .nth(8)
            .map_or(0, |(index, _)| index)
    };
    let end = text[start..]
        .grapheme_indices(true)
        .nth(84)
        .map_or(text.len(), |(index, _)| start + index);
    let lead = if start == 0 { "" } else { "…" };
    let tail = if end == text.len() { "" } else { "…" };
    let rendered = format!("{lead}{}{tail}", approval_multiline_text(&text[start..end]));
    let offset = |index| lead.len() + approval_multiline_text(&text[start..index]).len();
    let spans = matches
        .into_iter()
        .filter(|range| range.start < end)
        .map(|range| offset(range.start)..offset(range.end.min(end)))
        .collect();
    (rendered, spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(name: &str, text: &str) -> Row {
        Row {
            id: CommandId::GroupSavedCommand(
                1,
                w11term::saved_commands::Entry {
                    name: name.into(),
                    text: text.into(),
                },
            ),
            label: format!("Load group command · {name}"),
            enabled: true,
            chord: String::new(),
        }
    }

    #[test]
    fn text_search_is_explicit_and_never_changes_the_inserted_command() {
        let line = "journalctl -u {{unit}} --since yesterday";
        let rows = || {
            vec![
                command("Service logs", line),
                command("text:journalctl", "uptime"),
            ]
        };
        assert!(filter(rows(), "--since").is_empty());
        assert_eq!(filter(rows(), "^text:journalctl").len(), 1);
        assert_eq!(filter(rows(), "text:").len(), 2);
        assert!(filter(rows(), "text: jctl").is_empty());
        let hits = filter(rows(), "TEXT: ^journalctl --since !uptime");
        assert_eq!(hits.len(), 1);
        let (target, entry) = hits[0].saved_command().unwrap();
        assert_eq!(target, SavedCommandTarget::Group(1));
        assert_eq!(entry.text, line);
        assert_eq!(entry.name, "Service logs");
        assert_eq!(excerpt(line, &pattern("text: --since").unwrap()).0, line);
    }

    #[test]
    fn preview_shows_a_late_match_and_accounts_for_visible_escapes() {
        let text = format!(
            "{}e\u{301}\\\u{200b}Résumé{}",
            "界".repeat(128),
            "a".repeat(300)
        );
        let (excerpt, spans) = excerpt(&text, &pattern("text: résumé").unwrap());
        assert!(excerpt.starts_with('…') && excerpt.ends_with('…'));
        assert!(excerpt.contains(r"\\\u{200b}"));
        let hit: String = spans.into_iter().map(|range| &excerpt[range]).collect();
        assert_eq!(hit, "Résumé");
    }
}
