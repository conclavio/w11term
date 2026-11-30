use super::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn caption(
    text: &str,
    ranges: Vec<Range<usize>>,
    column: i32,
    trimming: TextTrimming,
) -> View {
    if ranges.is_empty() {
        return TextBlock::new()
            .grid_column(column)
            .horizontal_alignment(HorizontalAlignment::Left)
            .text(text)
            .text_trimming(trimming)
            .into();
    }
    RichTextBlock::new()
        .grid_column(column)
        .horizontal_alignment(HorizontalAlignment::Left)
        .automation_id(if column == 0 {
            "palette-matched-label"
        } else {
            "palette-matched-shortcut"
        })
        .text_wrapping(TextWrapping::NoWrap)
        .is_text_selection_enabled(false)
        .paragraphs(RichText::single_paragraph(
            runs(text, ranges).into_iter().map(RichTextInline::Run),
        ))
        .into()
}

fn runs(text: &str, mut ranges: Vec<Range<usize>>) -> Vec<RichTextRun> {
    ranges.sort_unstable_by_key(|range| range.start);
    let mut spans = ranges.into_iter().peekable();
    let mut runs = Vec::new();
    let mut start = 0;
    let mut bold = None;
    let run = |text: &str, is_bold| RichTextRun {
        text: text.to_owned(),
        is_bold,
        ..Default::default()
    };
    for (index, grapheme) in text.grapheme_indices(true) {
        while spans.peek().is_some_and(|span| span.end <= index) {
            spans.next();
        }
        let matched = spans
            .peek()
            .is_some_and(|span| span.start < index + grapheme.len());
        if let Some(previous) = bold
            && previous != matched
        {
            runs.push(run(&text[start..index], previous));
            start = index;
        }
        bold = Some(matched);
    }
    if let Some(bold) = bold {
        runs.push(run(&text[start..], bold));
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::super::query::Query;
    use super::*;

    fn matched_text(text: &str, spans: Vec<Range<usize>>) -> Vec<String> {
        runs(text, spans)
            .into_iter()
            .filter_map(|run| run.is_bold.then_some(run.text))
            .collect()
    }

    #[test]
    fn highlights_the_scored_subsequence_and_the_literal_shortcut() {
        let label = "process PowerShell history";
        let chord = "Ctrl+Shift+F";
        let [label_spans, chord_spans] = Query::new("psh shift+f").highlights(label, chord);
        assert_eq!(matched_text(label, label_spans), ["P", "Sh"]);
        assert_eq!(matched_text(chord, chord_spans), ["Shift+F"]);
    }

    #[test]
    fn keeps_clusters_intact_when_folding_or_matching_literal_words() {
        let label = "İ Cafe\u{301} 🦀";
        let [label_spans, chord_spans] = Query::new("i e 🦀").highlights(label, "F7");
        assert_eq!(matched_text(label, label_spans), ["İ", "e\u{301}", "🦀"]);
        assert!(chord_spans.is_empty());
    }

    #[test]
    fn large_queries_highlight_the_greedy_matches() {
        let prefix = "a".repeat(1100);
        let text = format!("{prefix} PowerShell");
        let term = format!("{}psh", "a".repeat(70));
        let [label_spans, _] = Query::new(&term).highlights(&text, "");
        assert_eq!(
            matched_text(&text, label_spans).concat(),
            format!("{}PSh", "a".repeat(70))
        );
    }
}
