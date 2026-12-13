use super::*;
use crate::app::text_diff::{write_file_changes, write_snapshot_changes};
use std::io::{BufWriter, Write};
use w11term::sftp::ComparisonArchive;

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
    ignore_endings: bool,
) -> Result<Option<PathBuf>> {
    match format {
        Format::TextReport => save(owner, |output| {
            write_preview_report(output, before, after, ignore_endings)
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
    ignore_endings: bool,
) -> Result<()> {
    if ignore_endings {
        write_heading(
            &mut output,
            "File comparison · Line endings ignored",
            before.0,
            after.0,
        )?;
        write_snapshot_changes(output, before.1, after.1, true)?;
    } else {
        write_heading(&mut output, "File comparison", before.0, after.0)?;
        write_file_changes(output, before.1, after.1)?;
    }
    Ok(())
}

pub(super) fn save_review(
    owner: usize,
    format: Format,
    archive: &ComparisonArchive,
    ignore_endings: bool,
) -> Result<Option<PathBuf>> {
    match format {
        Format::Archive => save_as(
            owner,
            file_picker::Purpose::FileComparisonArchive { save: true },
            |output| archive.write(output),
        ),
        Format::TextReport if archive.is_pane_text() => {
            save_as(owner, file_picker::Purpose::SavePaneComparison, |output| {
                write_pane_report(output, archive, ignore_endings)
            })
        }
        Format::TextReport => save_snapshots(
            owner,
            format,
            archive.before(),
            archive.after(),
            ignore_endings,
        ),
    }
}

fn write_pane_report(
    mut output: impl Write,
    archive: &ComparisonArchive,
    ignore_endings: bool,
) -> Result<()> {
    let title = if ignore_endings {
        "Pane text comparison · Line endings ignored"
    } else {
        "Pane text comparison"
    };
    let (before, after) = (archive.before(), archive.after());
    write_heading(&mut output, title, before.0, after.0)?;
    write_snapshot_changes(output, before.1, after.1, ignore_endings)?;
    Ok(())
}

fn write_heading(
    mut output: impl Write,
    title: &str,
    before_label: &str,
    after_label: &str,
) -> Result<()> {
    writeln!(
        output,
        "{title}\r\nRemoved lines: {before_label:?}\r\nAdded lines: {after_label:?}\r\n\r"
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
            write_preview_report(&mut output, before, after, ignore).unwrap();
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
        write_pane_report(&mut output, &archive, true).unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("Line endings ignored"));
        assert!(text.contains("Removed line 2 · old [LF]"));
        assert!(text.contains("Added line 2 · new [CRLF]"));
        assert!(text.contains("Removed line 4 · last  [CR]"));
        assert!(text.contains("Added line 4 · last [CRLF]"));
        assert!(!text.contains("middle"));
        assert!(!text.contains("final"));
        let mut exact = Vec::new();
        write_pane_report(&mut exact, &archive, false).unwrap();
        assert!(String::from_utf8(exact).unwrap().contains("middle [LF]"));
    }
}
