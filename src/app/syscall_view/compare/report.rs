use super::{
    Comparison, ComparisonKind, ComparisonRow, ComparisonScope, ComparisonTimingAnchor, ViewState,
    delta, evidence_text, limit_notice, process_scope, safe_text, time_window, timing_text,
};
use crate::app::openrouter_assistance::{clip, syscalls};
use std::{
    fmt::Write as _,
    io::{self, BufWriter, Write},
    path::Path,
    sync::Arc,
};

const SIDES: [&str; 2] = ["Working", "Failing"];
const REVIEW_OTHER_ROWS: usize = 12;

impl ViewState {
    pub(super) fn openrouter_preview(
        &self,
        use_aliases: bool,
    ) -> Option<(String, syscalls::Source)> {
        let selected = self.selected?;
        let (comparison, _) = self.current()?;
        let mut source = syscalls::Source::new(self.compare.as_ref()?, use_aliases);
        let first = comparison.first_divergence();
        let mut preview = String::from("Syscall trace comparison\n");
        if use_aliases {
            preview.push_str("Local aliases replace resource names (R), executable names (E) and PIDs in the working (W) and failing (F) runs. Repeated labels refer to the same normalized value within this comparison. PID labels are separate for each run.\n");
        }
        for (label, trace) in SIDES.into_iter().zip(comparison.traces()) {
            let _ = writeln!(
                preview,
                "{label} · {} source files · {} calls",
                trace.file_count(),
                trace.events().len(),
            );
        }
        if let Some(notice) = super::coverage::preset_notice(comparison) {
            let _ = writeln!(preview, "{notice}");
        }
        if let Some(kind) = self.change_kind {
            let _ = writeln!(preview, "Change type · {}", kind.label());
        }
        if let Some(alignment) = self.alignment {
            let _ = writeln!(preview, "Alignment · {}", alignment.label());
        }
        let pids = self.scope().pids();
        if use_aliases {
            match pids {
                [Some(_), Some(_)] => preview.push_str("Process filter · Both runs\n"),
                [Some(_), None] => preview.push_str("Process filter · Working run\n"),
                [None, Some(_)] => preview.push_str("Process filter · Failing run\n"),
                _ => {}
            }
        } else if let Some(label) = process_scope::label(pids) {
            let _ = writeln!(preview, "Process filter · {label}");
        }
        if let Some(window) = self.scope().time_window() {
            let _ = writeln!(
                preview,
                "Time window · {}",
                time_window::label(window, self.anchor)
            );
        }
        let unplaced = self.unplaced_time_changes();
        if unplaced != 0 {
            let _ = writeln!(preview, "{}", time_window::unplaced_notice(unplaced));
        }
        let scope = if self.filter_active() {
            "match the applied filter"
        } else {
            "are shown"
        };
        let timing_rows = self.scope().includes(ComparisonKind::Timing);
        let timing = if timing_rows { "included" } else { "hidden" };
        let _ = writeln!(
            preview,
            "{} of {} change rows {scope}. Timing-only changes are {timing}.",
            self.visible.len(),
            comparison.rows().len(),
        );
        if self.timing {
            let _ = writeln!(
                preview,
                "Timing thresholds · {}",
                comparison.timing_thresholds()
            );
        }
        if let Some(notice) = limit_notice(comparison, timing_rows) {
            let _ = writeln!(preview, "{notice}");
        }
        preview.push_str("\nSelected change\n");
        self.selected_pair_preview(&mut preview, &mut source, true)?;
        if self.visible.len() > 1 {
            preview.push_str("\nOther matching changes\n");
            for &index in self
                .visible
                .iter()
                .filter(|&&index| index != selected)
                .take(REVIEW_OTHER_ROWS)
            {
                let sample = self
                    .match_sample(index)
                    .unwrap_or(comparison.rows()[index].sample);
                preview.push_str(&source.tag(index, sample, false));
                review_row(
                    &mut preview,
                    &comparison.rows()[index],
                    first == Some(index),
                    &identity_fields(&mut source, comparison, index, true),
                );
            }
            let omitted = self.visible.len().saturating_sub(REVIEW_OTHER_ROWS + 1);
            if omitted != 0 {
                let _ = writeln!(preview, "{omitted} additional matching changes omitted.");
            }
        }
        Some((preview, source))
    }
}

impl ViewState {
    pub(super) fn pair_attachment(
        &self,
        earlier: &syscalls::Source,
    ) -> Option<(String, syscalls::Source)> {
        let comparison = self.compare.as_ref()?;
        let mut source = earlier.attachment(comparison)?;
        let mut preview = String::from("Syscall comparison · Selected pair\n");
        if let Some(notice) = super::coverage::preset_notice(comparison) {
            let _ = writeln!(preview, "{notice}");
        }
        if let Some(notice) = limit_notice(comparison, self.timing) {
            let _ = writeln!(preview, "{notice}");
        }
        self.selected_pair_preview(&mut preview, &mut source, false)?;
        Some((preview, source))
    }

    fn selected_pair_preview(
        &self,
        preview: &mut String,
        source: &mut syscalls::Source,
        include_identity: bool,
    ) -> Option<()> {
        let selected = self.selected?;
        let (comparison, row) = self.current()?;
        let first = comparison.first_divergence();
        preview.push_str(&source.tag(selected, self.sample, true));
        review_row(
            preview,
            row,
            first == Some(selected),
            &identity_fields(source, comparison, selected, include_identity),
        );
        let _ = writeln!(
            preview,
            "Evidence pair {} of {}",
            self.sample + 1,
            row.evidence_count(),
        );
        if !self.selected_pair_matches_window() {
            preview.push_str("The selected pair falls outside the applied change filters.\n");
        }
        for (side, label) in SIDES.into_iter().enumerate() {
            let Some(index) = comparison.event(row, side, self.sample) else {
                let _ = writeln!(preview, "{label} · No corresponding call");
                continue;
            };
            let trace = &comparison.traces()[side];
            let event = &trace.events()[index];
            let outcome = event
                .error
                .as_deref()
                .unwrap_or_else(|| event.outcome.label());
            let _ = write!(preview, "{label} · {}", review_field(outcome));
            for raw in event.originals() {
                let _ = write!(
                    preview,
                    " · Source {} line {}",
                    raw.source_number(),
                    raw.line
                );
            }
            if let Some(elapsed) = trace.relative_start(index) {
                let _ = write!(
                    preview,
                    " · +{:.3} ms from run start",
                    elapsed as f64 / 1_000_000.0
                );
            }
            if let Some(duration) = event.duration {
                let _ = write!(
                    preview,
                    " · {:.3} ms duration",
                    duration as f64 / 1_000_000.0
                );
            }
            if event.later_success {
                preview.push_str(" · Later success on the same resource");
            }
            preview.push('\n');
        }
        Some(())
    }
}

fn identity_fields(
    source: &mut syscalls::Source,
    comparison: &Comparison,
    index: usize,
    include_names: bool,
) -> String {
    if let Some(aliases) = source.aliased_identity(comparison, index) {
        return aliases;
    }
    let row = &comparison.rows()[index];
    let mut output = String::new();
    if include_names {
        if !row.resource.is_empty() {
            let _ = write!(output, " · Resource {}", review_field(&row.resource));
        }
        if !row.process.is_empty() {
            let _ = write!(output, " · Executable {}", review_field(&row.process));
        }
        if let Some(pids) = process_scope::label(row.pids) {
            let _ = write!(output, " · {pids}");
        }
    }
    output
}

fn review_row(output: &mut String, row: &ComparisonRow, first_divergence: bool, identity: &str) {
    let _ = write!(
        output,
        "{} · {}{identity}",
        row.kind.label(),
        review_field(&row.call)
    );
    let [working, failing] = row.counts();
    let _ = write!(output, " · Working {working}, failing {failing}");
    if let [Some(before), Some(after)] = row.durations {
        let _ = write!(
            output,
            " · Total duration delta {:+.3} ms",
            delta(before, after)
        );
    }
    if first_divergence {
        output.push_str(" · First observed divergence");
    }
    if row.uncertain {
        output.push_str(" · Uncertain alignment");
    }
    output.push('\n');
}

fn review_field(text: &str) -> String {
    let safe = safe_text(text);
    let clipped = clip(&safe, 192);
    if clipped.len() < safe.len() {
        format!("{clipped}…")
    } else {
        safe
    }
}

pub(super) struct Snapshot {
    comparison: Arc<Comparison>,
    rows: Vec<(usize, usize)>,
    selected: Option<(usize, usize)>,
    query: Option<String>,
    scope: ComparisonScope,
    anchor: Option<ComparisonTimingAnchor>,
    unplaced: usize,
}

impl Snapshot {
    pub(super) fn capture(state: &ViewState) -> Option<Self> {
        let comparison = state.compare.clone()?;
        let rows = state
            .visible
            .iter()
            .map(|&index| {
                let sample = state
                    .match_sample(index)
                    .unwrap_or(comparison.rows()[index].sample);
                (index, sample)
            })
            .collect();
        Some(Self {
            comparison,
            rows,
            selected: state.selected.map(|index| {
                let sample = if state.selected_pair_matches_window() {
                    state.sample
                } else {
                    state.match_sample(index).unwrap_or(state.sample)
                };
                (index, sample)
            }),
            query: state
                .applied
                .as_ref()
                .filter(|filter| !filter.spec.query.is_empty())
                .map(|filter| filter.spec.query.clone()),
            scope: state.scope(),
            anchor: state.anchor,
            unplaced: state.unplaced_time_changes(),
        })
    }

    pub(super) fn write_json(mut self, output: impl Write) -> io::Result<()> {
        if let Some((index, sample)) = self.selected
            && let Ok(offset) = self.rows.binary_search_by_key(&index, |&(index, _)| index)
        {
            self.rows[offset].1 = sample;
        }
        self.comparison.write_visible_scoped_json(
            self.query.as_deref().unwrap_or_default(),
            self.scope,
            &self.rows,
            self.anchor,
            output,
        )
    }

    pub(super) fn write(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        let compare = &self.comparison;
        writeln!(output, "Syscall trace comparison")?;
        for (label, trace) in SIDES.into_iter().zip(compare.traces()) {
            let files = trace.file_count();
            let unit = if files == 1 { "file" } else { "files" };
            writeln!(
                output,
                "{label} · {} · {files} source {unit} · {} events",
                file_name(trace.first_path()),
                trace.events().len(),
            )?;
            if let Some(coverage) =
                super::super::report::coverage_label(trace, &format!("{label} capture"))
            {
                writeln!(output, "{coverage}")?;
            }
        }
        if let Some(notice) = super::coverage::preset_notice(compare) {
            writeln!(output, "{notice}")?;
        }
        if let Some(query) = &self.query {
            writeln!(output, "Applied filter · {}", field(query))?;
        }
        if let Some(kind) = self.scope.kind() {
            writeln!(output, "Change type · {}", kind.label())?;
        }
        if let Some(alignment) = self.scope.alignment() {
            writeln!(output, "Alignment · {}", alignment.label())?;
        }
        if let Some(pids) = process_scope::label(self.scope.pids()) {
            writeln!(output, "Process filter · {pids}")?;
        }
        if let Some(window) = self.scope.time_window() {
            writeln!(
                output,
                "Time window · {}",
                time_window::label(window, self.anchor)
            )?;
        }
        if self.unplaced != 0 {
            writeln!(output, "{}", time_window::unplaced_notice(self.unplaced))?;
        }
        if let Some(anchor) = self.anchor {
            writeln!(output, "{}", timing_reference(compare, anchor))?;
        }
        let timing = self.scope.includes(ComparisonKind::Timing);
        writeln!(
            output,
            "Timing-only changes · {}",
            if timing { "Included" } else { "Hidden" }
        )?;
        if timing || compare.timing_thresholds() != Default::default() {
            writeln!(
                output,
                "Timing thresholds · {}",
                compare.timing_thresholds()
            )?;
        }
        writeln!(
            output,
            "Reported changes · {} of {}",
            self.rows.len(),
            compare.rows().len()
        )?;
        if let Some(notice) = limit_notice(compare, timing) {
            writeln!(output, "{notice}")?;
        }
        let first = compare.first_divergence();
        for (offset, &(index, sample)) in self.rows.iter().enumerate() {
            let row = &compare.rows()[index];
            let divergence = if Some(index) == first {
                " · First divergence"
            } else {
                ""
            };
            let uncertain = if row.uncertain {
                " · Match uncertain"
            } else {
                ""
            };
            writeln!(
                output,
                "\n{}. {} · {} · {}{divergence}{uncertain}",
                offset + 1,
                row.kind.label(),
                field(&row.call),
                field(&row.resource),
            )?;
            writeln!(output, "   Executable · {}", field(&row.process))?;
            if let Some(pids) = process_scope::label(row.pids) {
                writeln!(output, "   {pids}")?;
            }
            let [left, right] = row.counts();
            writeln!(
                output,
                "   Working {left} · Failing {right} · Count delta {:+}",
                right as i64 - left as i64,
            )?;
            if row.result_changes != 0 {
                let [before, after] = row
                    .result
                    .each_ref()
                    .map(|value| value.as_deref().unwrap_or("Unavailable"));
                writeln!(
                    output,
                    "   Representative result · {} → {} · {} changed",
                    field(before),
                    field(after),
                    row.result_changes,
                )?;
            }
            if let [Some(before), Some(after)] = row.durations {
                writeln!(
                    output,
                    "   Total call duration delta {:+.3} ms",
                    delta(before, after),
                )?;
            }
            for (side, label) in SIDES.into_iter().enumerate() {
                write_source(&mut output, compare, row, side, sample, label, self.anchor)?;
            }
        }
        if let Some((index, sample)) = self.selected
            && let Ok(offset) = self.rows.binary_search_by_key(&index, |&(index, _)| index)
        {
            let row = &compare.rows()[index];
            writeln!(
                output,
                "\nEvidence for change {} · pair {} of {}",
                offset + 1,
                sample + 1,
                row.evidence_count(),
            )?;
            for (side, label) in SIDES.into_iter().enumerate() {
                writeln!(
                    output,
                    "\n{label}\n{}",
                    evidence_text(compare, row, side, sample, self.anchor)
                )?;
            }
        }
        output.flush()
    }
}

fn write_source(
    mut output: impl Write,
    compare: &Comparison,
    row: &ComparisonRow,
    side: usize,
    sample: usize,
    label: &str,
    anchor: Option<ComparisonTimingAnchor>,
) -> io::Result<()> {
    let Some(index) = compare.event(row, side, sample) else {
        return writeln!(output, "   {label} · No corresponding call");
    };
    let trace = &compare.traces()[side];
    let event = &trace.events()[index];
    let result = event
        .error
        .as_deref()
        .unwrap_or_else(|| event.outcome.label());
    write!(output, "   {label} · {} · ", field(result))?;
    for (offset, raw) in event.originals().enumerate() {
        if offset != 0 {
            write!(output, " + ")?;
        }
        write!(
            output,
            "{} line {}",
            file_name(trace.original(raw).0),
            raw.line
        )?;
    }
    if anchor.is_some()
        && let Some(timing) = timing_text(compare, anchor, side, index)
    {
        write!(output, " · {timing}")?;
    }
    writeln!(output)
}

pub(super) fn timing_reference(compare: &Comparison, anchor: ComparisonTimingAnchor) -> String {
    let [working, failing] = [0, 1].map(|side| {
        let trace = &compare.traces()[side];
        let raw = trace.events()[anchor.event(side)]
            .originals()
            .next()
            .unwrap();
        format!("{} line {}", file_name(trace.original(raw).0), raw.line)
    });
    let syscall = &compare.traces()[0].events()[anchor.event(0)].name;
    format!(
        "Timing reference · {} · Working {working} · Failing {failing}",
        field(syscall)
    )
}

fn file_name(path: &Path) -> String {
    field(
        &path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy(),
    )
}

fn field(text: &str) -> String {
    match text.char_indices().nth(512) {
        Some((end, _)) => format!("{}…", safe_text(&text[..end])),
        None => safe_text(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::syscall_view::{Trace, compare::ROWS};

    #[test]
    fn snapshot_writes_changes_from_every_page() {
        let directory = tempfile::tempdir().unwrap();
        let working = directory.path().join("working.strace");
        let failing = directory.path().join("failing.strace");
        let start = "5 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n";
        std::fs::write(&working, start).unwrap();
        let mut after = start.to_owned();
        for i in 0..ROWS + 5 {
            after.push_str(&format!("5 stat(\"/tmp/setting-{i}\", {{}}) = 0\n"));
        }
        std::fs::write(&failing, after).unwrap();
        let comparison = Comparison::build(
            Arc::new(Trace::open(vec![working]).unwrap()),
            Arc::new(Trace::open(vec![failing]).unwrap()),
        );
        let mut state = ViewState {
            compare: Some(Arc::new(comparison)),
            ..ViewState::default()
        };
        state.filter(false);
        assert_eq!(state.page_rows().len(), ROWS);
        let report = Snapshot::capture(&state).unwrap();
        let mut bytes = Vec::new();
        report.write(&mut bytes).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("Reported changes · 45 of 45"));
        assert!(text.contains("45. Added call · stat · \"/tmp/setting-44\""));
        assert!(text.contains("Failing · OK · failing.strace line 46"));
        assert!(text.contains("Evidence for change 1 · pair 1 of 1"));

        let (preview, source) = state.openrouter_preview(false).unwrap();
        assert!(preview.contains("[change:1:1] Added call"));
        assert!(preview.contains("[change:13] Added call"));
        assert!(!preview.contains("[change:14]"));
        assert!(preview.len() < w11term::openrouter::MAX_INPUT);
        assert!(preview.contains("45 of 45 change rows are shown"));
        assert!(preview.contains("32 additional matching changes omitted"));
        assert!(preview.contains("Failing · OK · Source 1 line 2"));
        assert!(!preview.contains("working.strace"));
        assert!(!preview.contains("failing.strace"));
        assert!(!preview.contains("/tmp/setting-44"));
        assert!(!preview.contains("stat("));

        let (pair, _) = state.pair_attachment(&source).unwrap();
        assert!(pair.contains("[change:1:1] Added call · stat"));
        assert!(pair.contains("Working · No corresponding call"));
        assert!(pair.contains("Failing · OK · Source 1 line 2"));
        for hidden in [
            "[change:2]",
            "Executable",
            "PID",
            "setting-",
            "diag",
            "Resource",
            "stat(",
        ] {
            assert!(!pair.contains(hidden), "{pair}");
        }

        state
            .process_filter
            .restore([None, std::num::NonZeroU32::new(5)]);
        state.filter(false);
        let (masked, initial) = state.openrouter_preview(true).unwrap();
        assert!(masked.contains("Process filter · Failing run"), "{masked}");
        assert!(
            masked
                .contains("Resource R1 · Executable E1 · Working process W1 · Failing process F1"),
            "{masked}"
        );
        assert!(
            masked
                .contains("Resource R13 · Executable E1 · Working process W1 · Failing process F1")
        );
        for hidden in ["PID 5", "setting-", "diag", "/tmp/", "/bin/"] {
            assert!(!masked.contains(hidden), "{masked}");
        }
        state.selected = Some(13);
        let (next, committed) = state.pair_attachment(&initial).unwrap();
        assert!(
            next.contains("Resource R14 · Executable E1 · Working process W1 · Failing process F1")
        );
        state.selected = Some(14);
        let (after_discard, _) = state.pair_attachment(&initial).unwrap();
        assert!(after_discard.contains("Resource R14 ·"));
        let (after_send, _) = state.pair_attachment(&committed).unwrap();
        assert!(after_send.contains("Resource R15 ·"));
        state.selected = Some(0);
        let (repeat, _) = state.pair_attachment(&committed).unwrap();
        assert!(repeat.contains("Resource R1 ·"));
        assert!(
            state
                .pair_attachment(&syscalls::Source::default())
                .is_none()
        );
    }
}
