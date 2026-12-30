use super::*;
use crate::app::text_diff::{write_file_changes, write_snapshot_changes};
use std::io::{BufWriter, Write};
use w11term::sftp::{ComparisonArchive, TextComparison};

#[derive(Clone, Copy)]
pub enum Format {
    TextReport,
    Archive,
}

pub(super) fn save_snapshots(
    owner: usize,
    format: Format,
    before: (&str, &str),
    after: (&str, &str),
    options: TextComparison,
) -> Result<Option<PathBuf>> {
    match format {
        Format::TextReport => save(owner, |output| {
            write_preview_report(output, before, after, options)
        }),
        Format::Archive => {
            let archive = ComparisonArchive::new(
                (before.0.into(), before.1.into()),
                (after.0.into(), after.1.into()),
            )?;
            save_as(
                owner,
                file_picker::Purpose::FileComparisonArchive { save: true },
                |output| archive.write(output),
            )
        }
    }
}

pub(super) fn save(
    owner: usize,
    write: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<Option<PathBuf>> {
    save_as(owner, file_picker::Purpose::SaveEditorComparison, write)
}

pub(super) fn save_as(
    owner: usize,
    purpose: file_picker::Purpose,
    write: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<Option<PathBuf>> {
    let Some(file) = file_picker::pick(owner, purpose)? else {
        return Ok(None);
    };
    w11term::sftp::export_editor_file(&file.path, |output| {
        let mut output = BufWriter::new(output);
        write(&mut output)?;
        output.flush().context("Flushing the comparison report")
    })?;
    Ok(Some(file.path))
}

fn write_preview_report(
    mut output: impl Write,
    before: (&str, &str),
    after: (&str, &str),
    options: TextComparison,
) -> Result<()> {
    write_heading(&mut output, "File comparison", options, before.0, after.0)?;
    if options == TextComparison::default() {
        write_file_changes(output, before.1, after.1)?;
    } else {
        write_snapshot_changes(output, before.1, after.1, options)?;
    }
    Ok(())
}

pub(super) fn save_review(
    owner: usize,
    format: Format,
    archive: &ComparisonArchive,
    options: TextComparison,
) -> Result<Option<PathBuf>> {
    match format {
        Format::Archive => save_as(
            owner,
            file_picker::Purpose::FileComparisonArchive { save: true },
            |output| archive.write(output),
        ),
        Format::TextReport if archive.is_pane_text() => {
            save_as(owner, file_picker::Purpose::SavePaneComparison, |output| {
                write_pane_report(output, archive, options)
            })
        }
        Format::TextReport => {
            save_snapshots(owner, format, archive.before(), archive.after(), options)
        }
    }
}

fn write_pane_report(
    mut output: impl Write,
    archive: &ComparisonArchive,
    options: TextComparison,
) -> Result<()> {
    let (before, after) = (archive.before(), archive.after());
    write_heading(
        &mut output,
        "Pane text comparison",
        options,
        before.0,
        after.0,
    )?;
    if let Some(times) = archive.command_durations_ms() {
        let timing = crate::app::command_history::comparison_timing(times);
        writeln!(output, "{timing}\r")?;
    }
    write_snapshot_changes(output, before.1, after.1, options)?;
    Ok(())
}

fn write_heading(
    mut output: impl Write,
    title: &str,
    options: TextComparison,
    before_label: &str,
    after_label: &str,
) -> Result<()> {
    let mode = match (options.ignore_line_endings, options.ignore_timestamps) {
        (false, false) => "",
        (true, false) => " · Line endings ignored",
        (false, true) => " · Timestamps ignored",
        (true, true) => " · Timestamps and line endings ignored",
    };
    writeln!(
        output,
        "{title}{mode}\r\nRemoved lines: {before_label:?}\r\nAdded lines: {after_label:?}\r\n\r"
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_reports_follow_the_view_without_losing_actual_changed_endings() {
        let before = ("old", "header\r\nold\r\n");
        let after = ("new", "header\nnew\n");
        let report = |ignore| {
            let mut output = Vec::new();
            write_preview_report(
                &mut output,
                before,
                after,
                TextComparison {
                    ignore_line_endings: ignore,
                    ..Default::default()
                },
            )
            .unwrap();
            String::from_utf8(output).unwrap()
        };
        let exact = report(false);
        assert!(exact.contains("header [CRLF]") && exact.contains("header [LF]"));
        let normalized = report(true);
        assert!(normalized.contains("File comparison · Line endings ignored"));
        assert!(!normalized.contains("header"));
        assert!(normalized.contains("Removed line 2 · old [CRLF]"));
        assert!(normalized.contains("Added line 2 · new [LF]"));
    }

    #[test]
    fn timestamp_reports_keep_changed_lines_verbatim_and_archives_exact() {
        let archive = ComparisonArchive::pane_text(
            (
                "a".into(),
                "2026-11-01T01:00:00Z same\r\n2026-11-01T01:01:00Z old\r\n".into(),
            ),
            ("b".into(), "same\nnew\n".into()),
        )
        .unwrap();
        let options = TextComparison {
            ignore_line_endings: true,
            ignore_timestamps: true,
        };
        let mut report = Vec::new();
        write_pane_report(&mut report, &archive, options).unwrap();
        let text = String::from_utf8(report).unwrap();
        assert!(text.contains("Timestamps and line endings ignored"));
        assert!(!text.contains("same"));
        assert!(text.contains("Removed line 2 · 2026-11-01T01:01:00Z old [CRLF]"));
        assert!(text.contains("Added line 2 · new [LF]"));
        assert!(
            archive
                .before()
                .1
                .starts_with("2026-11-01T01:00:00Z same\r\n")
        );
        let mut file = Vec::new();
        write_preview_report(
            &mut file,
            ("before", "2026-11-01T01:00:00Z same"),
            ("after", "same"),
            TextComparison {
                ignore_timestamps: true,
                ..Default::default()
            },
        )
        .unwrap();
        let text = String::from_utf8(file).unwrap();
        assert!(text.contains("File comparison · Timestamps ignored"));
        assert!(text.contains("The captured text matches when timestamps are ignored."));
    }

    #[test]
    fn ignoring_endings_aligns_shared_lines_but_reports_original_changed_rows() {
        let archive = ComparisonArchive::pane_text(
            ("before".into(), "one\nold\nmiddle\nlast \rfinal\n".into()),
            (
                "after".into(),
                "one\r\nnew\r\nmiddle\r\nlast\r\nfinal".into(),
            ),
        )
        .unwrap();
        let mut output = Vec::new();
        write_pane_report(
            &mut output,
            &archive,
            TextComparison {
                ignore_line_endings: true,
                ..Default::default()
            },
        )
        .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("Line endings ignored"));
        assert!(text.contains("Removed line 2 · old [LF]"));
        assert!(text.contains("Added line 2 · new [CRLF]"));
        assert!(text.contains("Removed line 4 · last  [CR]"));
        assert!(text.contains("Added line 4 · last [CRLF]"));
        assert!(!text.contains("middle"));
        assert!(!text.contains("final"));
        let mut exact = Vec::new();
        write_pane_report(&mut exact, &archive, TextComparison::default()).unwrap();
        assert!(String::from_utf8(exact).unwrap().contains("middle [LF]"));
    }
}
