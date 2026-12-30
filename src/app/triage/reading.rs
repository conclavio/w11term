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

// Consolas at 13 DIPs uses just over 7 DIPs per cell. Allow for rounding,
// the panel padding and scrollbar. Wider glyphs still have horizontal scroll.
const CELL: f64 = 7.25;
const PANEL_INSET: f64 = 40.0;

pub(super) struct Layout<'a> {
    limit: usize,
    widths: std::collections::BTreeMap<Vec<&'a str>, Vec<usize>>,
    shared: Vec<(&'a str, usize)>,
}

impl<'a> Layout<'a> {
    pub(super) fn single(panel: f64) -> Self {
        Self::new(panel - PANEL_INSET)
    }

    pub(super) fn paired(panel: f64, expanded: bool) -> Self {
        let expander_inset = if expanded { 56.0 } else { 0.0 };
        Self::new((panel - PANEL_INSET - expander_inset - 12.0) / 2.0)
    }

    fn new(available: f64) -> Self {
        Self {
            limit: ((available / CELL) as usize).clamp(12, 160),
            widths: Default::default(),
            shared: Vec::new(),
        }
    }

    // Measure each distinct ordered header first. This is also the fallback
    // for ambiguous headers and timelines with several layout changes.
    pub(super) fn include(&mut self, fields: &[(&'a str, &str)]) {
        let names = fields.iter().map(|p| p.0).collect::<Vec<_>>();
        let widths = self
            .widths
            .entry(names)
            .or_insert_with(|| vec![0; fields.len()]);
        for (width, &(name, value)) in widths.iter_mut().zip(fields) {
            let cells = display_output(name)
                .chars()
                .count()
                .max(display_output(value).chars().count());
            // Keep oversize cells on their own line without padding every
            // other row to the length of a long command or device name.
            *width = (*width).max(cells.min(self.limit));
        }
    }

    // Match the two captured layouts once per comparison. Use Before order
    // and append the extra After fields, just like Compare columns.
    pub(super) fn match_headings(&mut self, sides: [&[(&'a str, &str)]; 2]) {
        if self.widths.len() != 2 {
            return;
        }
        let [before, after] = sides.map(|fields| fields.iter().map(|p| p.0).collect::<Vec<_>>());
        if before == after || !before.iter().any(|name| after.contains(name)) {
            return;
        }
        let mut shared: Vec<(&str, usize)> = Vec::new();
        for names in [&before, &after] {
            let Some(widths) = self.widths.get(names) else {
                return;
            };
            for (i, (&name, &width)) in names.iter().zip(widths).enumerate() {
                if names[..i].contains(&name) {
                    return;
                }
                if let Some((_, max)) = shared.iter_mut().find(|p| p.0 == name) {
                    *max = (*max).max(width);
                } else {
                    shared.push((name, width));
                }
            }
        }
        // Do not amplify unusually wide source rows into an unbounded table.
        if shared.len() <= 64 {
            self.shared = shared;
        }
    }
}

/// Wrap between whole columns. Mark inputs by name before padding.
fn aligned(
    fields: &[(&str, &str)],
    time: Option<&str>,
    inputs: &[&str],
    layout: &Layout<'_>,
) -> Table {
    let widths = if layout.widths.is_empty() || !layout.shared.is_empty() {
        None
    } else {
        let names = fields.iter().map(|p| p.0).collect::<Vec<_>>();
        layout.widths.get(&names)
    };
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
    let count = if layout.shared.is_empty() {
        fields.len()
    } else {
        layout.shared.len()
    };
    for i in 0..count {
        let (name, value, width) = if let Some(&(name, width)) = layout.shared.get(i) {
            let value = fields.iter().find(|p| p.0 == name).map(|p| p.1);
            (name, value, Some(width))
        } else {
            (fields[i].0, Some(fields[i].1), widths.map(|row| row[i]))
        };
        let selected = value.is_some() && inputs.contains(&name);
        let name = display_output(name);
        let value = display_output(value.unwrap_or("—"));
        let width = width.unwrap_or_else(|| name.chars().count().max(value.chars().count()));
        if used > 0 && used + 1 + width > layout.limit {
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
    panel: f64,
) -> Option<KeyedView> {
    let sample = report.collection.samples.get(probe)?;
    let fields = sample.reading_columns(line)?;
    let clock = local_time_row.and_then(|raw| local_observation_time(sample, raw));
    Some(table(
        key,
        sample,
        &fields,
        clock.as_deref(),
        metric,
        &Layout::single(panel),
    ))
}

pub(super) fn data_fields<'a, 'b>(
    sample: &TriageSample,
    fields: &'a [(&'b str, &'b str)],
) -> (Option<&'b str>, &'a [(&'b str, &'b str)]) {
    match fields {
        // A column that top itself calls "Time" is ordinary captured text.
        [("Time", clock), rest @ ..] if sample.id != "top" => (Some(clock), rest),
        rest => (None, rest),
    }
}

/// Show columns that were already read, for a timeline of many rows.
pub(super) fn table(
    key: &str,
    sample: &TriageSample,
    fields: &[(&str, &str)],
    local_time: Option<&str>,
    metric: Option<TriageMetric>,
    layout: &Layout<'_>,
) -> KeyedView {
    let (time, fields) = data_fields(sample, fields);
    let time = time.map(|clock| local_time.unwrap_or(clock));
    let guide = metric.and_then(|metric| guide(metric, fields));
    let inputs = guide.as_ref().map_or(&[][..], |g| g.inputs.as_slice());
    let Table { text, runs } = aligned(fields, time, inputs, layout);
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

    fn standard() -> Layout<'static> {
        Layout::new(68.0 * CELL)
    }

    #[test]
    fn different_digit_counts_share_header_positions_and_wrap_points() {
        let left = [("r", "1"), ("free", "9"), ("us", "2"), ("sy", "7")];
        let right = [("r", "12"), ("free", "802004"), ("us", "100"), ("sy", "0")];
        let mut layout = Layout::new(CELL * 12.0);
        layout.include(&left);
        layout.include(&right);
        let render = |fields: &[(&str, &str)]| aligned(fields, None, &[], &layout).text;
        assert_eq!(render(&left), " r   free\n 1      9\n\n us sy\n  2  7");
        assert_eq!(render(&right), " r   free\n12 802004\n\n us sy\n100  0");
        let reordered = [("free", "9"), ("r", "2")];
        layout.include(&reordered);
        assert_eq!(
            aligned(&reordered, None, &[], &layout).text,
            "free r\n   9 2"
        );
    }

    #[test]
    fn paired_rows_keep_each_value_under_its_name_and_leave_gaps() {
        let before = [("r", "1"), ("us", "35"), ("sy", "5"), ("id", "60")];
        let after = [("r", "12"), ("id", "99"), ("us", "0"), ("wa", "1")];
        let mut layout = Layout::new(12.0 * CELL);
        layout.include(&before);
        layout.include(&after);
        layout.match_headings([&before, &after]);
        let render = |fields: &[(&str, &str)]| aligned(fields, None, &["us", "sy"], &layout).text;
        assert_eq!(render(&before), " r us sy id\n 1 35  5 60\n\nwa\n —");
        assert_eq!(render(&after), " r us sy id\n12  0  — 99\n\nwa\n 1");
        // The source view still shows the captured row in its original order.
        assert_eq!(
            aligned(&after, None, &[], &standard()).text,
            " r id us wa\n12 99  0  1"
        );
    }

    #[test]
    fn ambiguous_or_unrelated_headings_keep_their_own_layouts() {
        let before = [("r", "3"), ("us", "70")];
        for after in [[("us", "7"), ("us", "8")], [("%usr", "7"), ("%sys", "8")]] {
            let mut layout = standard();
            layout.include(&before);
            layout.include(&after);
            layout.match_headings([&before, &after]);
            assert!(layout.shared.is_empty());
        }
    }

    #[test]
    fn panel_size_and_expander_padding_change_wrapping_without_clipping_values() {
        let fields = [
            ("CPU", "10"),
            ("%usr", "14.0"),
            ("%sys", "6.5"),
            ("%idle", "79.5"),
        ];
        let fits = |layout: Layout<'_>| !aligned(&fields, None, &[], &layout).text.contains("\n\n");
        assert!(fits(Layout::paired(360., false)));
        assert!(!fits(Layout::paired(360., true)));
        assert!(!fits(Layout::paired(265., false)));
        assert!(fits(Layout::single(265.)));
        let mut layout = Layout::paired(265., false);
        let long = "x".repeat(2048);
        let heavy = [("Command", long.as_str()), ("PID", "42")];
        layout.include(&heavy);
        let small = [("Command", "ps"), ("PID", "3")];
        let text = aligned(&small, None, &[], &layout).text;
        assert!(text.contains("\n\nPID"));
        assert!(text.len() < 60);
        assert!(aligned(&heavy, None, &[], &layout).text.contains(&long));
    }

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
        let fields = [("Device", "private"), ("wMB/s", "2"), ("rkB/s", "6")];
        assert_eq!(
            interval_summary(3, TriageMetric::DiskThroughput, &fields).unwrap(),
            "Interval 3 · Disk throughput (KiB/s) = rkB/s + wMB/s × 1024 · rkB/s=6 · wMB/s=2"
        );
        assert!(interval_summary(3, TriageMetric::DiskThroughput, &fields[..2]).is_none());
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
        let text = aligned(
            &[("PID", "42"), (hostile, hostile)],
            Some(hostile),
            &[],
            &standard(),
        )
        .text;
        assert!(text.starts_with("Time  "));
        assert!(!text.contains(['\u{202e}', '\u{1b}']), "{text:?}");
    }

    #[test]
    fn labels_and_values_share_columns_after_a_local_date_change() {
        assert_eq!(
            aligned(
                &[("CPU", "2"), ("%usr", "100.0"), ("%idle", "0")],
                Some("2026-12-19 23:59:59 -08:00"),
                &["%usr"],
                &standard()
            )
            .text,
            "Time  2026-12-19 23:59:59 -08:00\nCPU  %usr %idle\n  2 100.0     0"
        );
    }

    #[test]
    fn a_wide_table_breaks_between_whole_columns() {
        let fields = [("Device", "nvme0n1"), ("await", "1.00"), ("other", "7")];
        let pairs = fields.repeat(8);
        let output = aligned(&pairs, None, &["await"], &standard()).text;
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
        let result = aligned(&fields, Some("12:00:00"), &["us", "sy"], &standard());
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
