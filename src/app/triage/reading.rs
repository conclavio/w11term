use super::*;
use w11term::{
    ssh::{TriageMetric, TriageSample},
    triage_comparison::local_observation_time,
};

mod guide;
use guide::guide;

pub(super) fn inputs(metric: Option<TriageMetric>, fields: &[(&str, &str)]) -> Vec<&'static str> {
    metric
        .and_then(|m| guide(m, fields))
        .map(|g| g.inputs)
        .unwrap_or_default()
}

pub(in crate::app) fn explanation(
    report: &TriageReport,
    probe: usize,
    line: usize,
    metric: Option<TriageMetric>,
) -> Option<String> {
    let metric = metric?;
    let fields = report
        .collection
        .samples
        .get(probe)?
        .reading_columns(line)?;
    Some(guide(metric, &fields)?.note)
}

// A nearby header can be hundreds of lines outside a scoped quote. Keep
// only the highlighted values, named by our guide, from the visible row.
pub(super) fn interval_summary(
    interval: usize,
    metric: TriageMetric,
    fields: &[(&str, &str)],
) -> Option<String> {
    let guide = guide(metric, fields)?;
    let mut note = format!("Interval {interval} · {}", guide.note);
    for name in guide.inputs {
        let mut matches = fields.iter().filter(|(key, _)| *key == name);
        let (_, value) = *matches.next()?;
        if matches.next().is_some() || value.len() > 32 || !value.parse::<f64>().ok()?.is_finite() {
            return None;
        }
        note.push_str(&format!(" · {name}={value}"));
    }
    Some(note)
}

#[derive(Default)]
struct Table {
    text: String,
    runs: Vec<RichTextInline>,
}

impl Table {
    // Keep selection, accessibility text and styled runs in lockstep.
    fn line(&mut self, cells: impl IntoIterator<Item = RichTextRun>) {
        if !self.runs.is_empty() {
            self.text.push('\n');
            self.runs.push(RichTextInline::LineBreak);
        }
        for cell in cells {
            self.text.push_str(&cell.text);
            self.runs.push(RichTextInline::Run(cell));
        }
    }
}

/// Wrap between whole columns. Mark inputs by header name before padding,
/// since a new version of a utility can move fields between the two runs.
fn aligned(fields: &[(&str, &str)], time: Option<&str>, inputs: &[&str]) -> Table {
    const WIDTH: usize = 68;
    let mut result = Table::default();
    if let Some(stamp) = time {
        result.line([RichTextRun {
            text: format!("Time  {}", display_output(stamp)),
            ..Default::default()
        }]);
    }
    let mut names = Vec::new();
    let mut values = Vec::new();
    let mut used = 0;
    for &(name, value) in fields {
        let selected = inputs.contains(&name);
        let name = display_output(name);
        let value = display_output(value);
        let width = name.chars().count().max(value.chars().count());
        if used > 0 && used + 1 + width > WIDTH {
            result.line(names.drain(..));
            result.line(values.drain(..));
            result.line([]);
            used = 0;
        }
        let gap = if used == 0 { "" } else { " " };
        let accent = Color::rgb(145, 207, 255);
        names.push(RichTextRun {
            text: format!("{gap}{name:>width$}"),
            is_bold: true,
            foreground: (selected || inputs.is_empty()).then_some(accent),
            ..Default::default()
        });
        values.push(RichTextRun {
            text: format!("{gap}{value:>width$}"),
            is_bold: selected,
            foreground: selected.then_some(accent),
            ..Default::default()
        });
        used += gap.len() + width;
    }
    result.line(names);
    result.line(values);
    result
}

pub(super) fn view(
    key: &str,
    report: &TriageReport,
    probe: usize,
    line: usize,
    local_time_row: Option<&str>,
    metric: Option<TriageMetric>,
) -> Option<KeyedView> {
    let sample = report.collection.samples.get(probe)?;
    let fields = sample.reading_columns(line)?;
    Some(table(key, sample, &fields, local_time_row, metric))
}

/// Show columns that were already read, for a timeline of many rows.
pub(super) fn table(
    key: &str,
    sample: &TriageSample,
    fields: &[(&str, &str)],
    local_time_row: Option<&str>,
    metric: Option<TriageMetric>,
) -> KeyedView {
    let local_time = local_time_row.and_then(|raw| local_observation_time(sample, raw));
    let (time, fields) = match fields {
        // A column that top itself calls "Time" is ordinary captured text.
        [("Time", clock), rest @ ..] if sample.id != "top" => {
            (Some(local_time.as_deref().unwrap_or(clock)), rest)
        }
        rest => (None, rest),
    };
    let guide = metric.and_then(|metric| guide(metric, fields));
    let inputs = guide.as_ref().map_or(&[][..], |g| g.inputs.as_slice());
    let Table { text, runs } = aligned(fields, time, inputs);
    let table = ScrollViewer::new()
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
        );
    if let Some(guide) = guide {
        KeyedView::new(
            key,
            StackPanel::new().spacing(4.0).children((
                TextBlock::new()
                    .text(guide.note)
                    .text_wrapping(TextWrapping::Wrap),
                table,
            )),
        )
    } else {
        KeyedView::new(key, table)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analysis_uses_only_recognized_numeric_inputs_in_formula_order() {
        let fields = [
            ("sy", "2.00"),
            ("unknown header", "not for the guide"),
            ("us", "7"),
        ];
        assert_eq!(
            interval_summary(4, TriageMetric::CpuBusy, &fields).unwrap(),
            "Interval 4 · CPU busy = us (user) + sy (system) · us=7 · sy=2.00"
        );
        let fields = [("w_await", "0"), ("await", "5.42"), ("Device", "private")];
        assert_eq!(
            interval_summary(7, TriageMetric::IoLatency, &fields).unwrap(),
            "Interval 7 · I/O latency = max(await, w_await) (ms) · await=5.42 · w_await=0"
        );
    }

    #[test]
    fn analysis_omits_ambiguous_missing_and_invalid_inputs() {
        for fields in [
            vec![("us", "9")],
            vec![("us", "9"), ("sy", "1"), ("sy", "2")],
            vec![("us", "9"), ("sy", "unexpected")],
            vec![("us", "9"), ("sy", "NaN")],
            vec![("us", "9"), ("sy", "100000000000000000000000000000000")],
        ] {
            assert!(interval_summary(1, TriageMetric::CpuBusy, &fields).is_none());
        }
    }

    #[test]
    fn captured_text_is_escaped_in_every_cell() {
        let hostile = "\u{202e}evil\u{1b}[2J";
        let text = aligned(&[("PID", "42"), (hostile, hostile)], Some(hostile), &[]).text;
        assert!(text.starts_with("Time  "));
        assert!(!text.contains(['\u{202e}', '\u{1b}']), "{text:?}");
    }

    #[test]
    fn labels_and_values_share_columns_after_a_local_date_change() {
        assert_eq!(
            aligned(
                &[("CPU", "2"), ("%usr", "100.0"), ("%idle", "0")],
                Some("2026-12-19 23:59:59 -08:00"),
                &["%usr"]
            )
            .text,
            "Time  2026-12-19 23:59:59 -08:00\nCPU  %usr %idle\n  2 100.0     0"
        );
    }

    #[test]
    fn a_wide_table_breaks_between_whole_columns() {
        let fields = [("Device", "nvme0n1"), ("await", "1.00"), ("other", "7")];
        let pairs = fields.repeat(8);
        let output = aligned(&pairs, None, &["await"]).text;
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

    #[test]
    fn only_the_selected_inputs_are_accented_across_wrapped_groups() {
        let fields = [("sy", "12"), ("other", "77"), ("us", "40")].repeat(6);
        let result = aligned(&fields, Some("12:00:00"), &["us", "sy"]);
        assert!(result.text.contains("\n\n"));
        let marked: Vec<_> = result
            .runs
            .iter()
            .filter_map(|part| match part {
                RichTextInline::Run(run) if run.is_bold && run.foreground.is_some() => {
                    Some(run.text.trim())
                }
                _ => None,
            })
            .collect();
        for name in ["us", "sy", "12", "40"] {
            assert_eq!(marked.iter().filter(|&&part| part == name).count(), 6);
        }
        assert_eq!(marked.len(), 24);
    }
}
