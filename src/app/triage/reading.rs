use super::*;
use w11term::triage_comparison::local_observation_time;

/// Keep each field name with its value even on a narrow comparison pane.
/// Break long tables between columns, never through a number or label.
fn aligned(fields: &[(&str, &str)], time: Option<&str>) -> String {
    const WIDTH: usize = 68;
    let mut output = String::new();
    if let Some(stamp) = time {
        output.push_str("Time  ");
        output.push_str(stamp);
        output.push('\n');
    }
    let mut names = String::new();
    let mut values = String::new();
    let mut used = 0;
    for &(name, value) in fields {
        let name = display_output(name);
        let value = display_output(value);
        let width = name.chars().count().max(value.chars().count());
        if used > 0 && used + 1 + width > WIDTH {
            output.push_str(&names);
            output.push('\n');
            output.push_str(&values);
            output.push_str("\n\n");
            names.clear();
            values.clear();
            used = 0;
        }
        if used != 0 {
            names.push(' ');
            values.push(' ');
            used += 1;
        }
        names.push_str(&format!("{name:>width$}"));
        values.push_str(&format!("{value:>width$}"));
        used += width;
    }
    format!("{output}{names}\n{values}")
}

pub(super) fn view(
    key: &str,
    report: &TriageReport,
    probe: usize,
    line: usize,
    raw: &str,
    local: bool,
) -> Option<KeyedView> {
    let sample = report.collection.samples.get(probe)?;
    let fields = sample.reading_columns(line)?;
    let local_time = local.then(|| local_observation_time(sample, raw)).flatten();
    let (time, fields) = match fields.as_slice() {
        [("Time", clock), rest @ ..] => (Some(local_time.as_deref().unwrap_or(clock)), rest),
        rest => (None, rest),
    };
    let text = aligned(fields, time);
    let mut runs = Vec::new();
    let mut header = time.is_none();
    for row in text.lines() {
        if !runs.is_empty() {
            runs.push(RichTextInline::LineBreak);
        }
        runs.push(RichTextInline::Run(RichTextRun {
            text: row.to_owned(),
            is_bold: header,
            foreground: header.then_some(Color::rgb(145, 207, 255)),
            ..Default::default()
        }));
        header = row.is_empty() || (time.is_some() && runs.len() == 1);
    }
    Some(KeyedView::new(
        key,
        ScrollViewer::new()
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Disabled)
            .content(
                RichTextBlock::new()
                    .automation_id("triage-reading")
                    .automation_name(text)
                    .font_family("Consolas")
                    .font_size(13.0)
                    .paragraphs(RichText::single_paragraph(runs))
                    .text_wrapping(TextWrapping::NoWrap)
                    .is_text_selection_enabled(true),
            ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_values_share_columns_after_a_local_date_change() {
        assert_eq!(
            aligned(
                &[("CPU", "2"), ("%usr", "100.0"), ("%idle", "0")],
                Some("2026-12-19 23:59:59 -08:00")
            ),
            "Time  2026-12-19 23:59:59 -08:00\nCPU  %usr %idle\n  2 100.0     0"
        );
    }

    #[test]
    fn a_wide_table_breaks_between_whole_columns() {
        let fields = [("Device", "nvme0n1"), ("await", "1.00"), ("other", "7")];
        let pairs = fields.repeat(8);
        let output = aligned(&pairs, None);
        let mut result = Vec::new();
        for group in output.split("\n\n") {
            let (names, values) = group.split_once('\n').unwrap();
            assert_eq!(names.len(), values.len());
            assert!(names.len() <= 68);
            result.extend(
                names
                    .split_ascii_whitespace()
                    .zip(values.split_ascii_whitespace()),
            );
        }
        assert_eq!(result, pairs);
    }
}
