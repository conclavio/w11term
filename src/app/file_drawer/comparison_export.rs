use super::*;
use crate::app::text_diff::write_file_changes;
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
) -> Result<Option<PathBuf>> {
    match format {
        Format::TextReport => save(owner, |output| write_preview_report(output, before, after)),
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

pub(super) fn write_preview_report(
    output: impl Write,
    before: (&str, &str),
    after: (&str, &str),
) -> Result<()> {
    write_report(output, "SFTP comparison", before, after)
}

pub(super) fn save_review(
    owner: usize,
    format: Format,
    archive: &ComparisonArchive,
) -> Result<Option<PathBuf>> {
    match format {
        Format::Archive => save_as(
            owner,
            file_picker::Purpose::FileComparisonArchive { save: true },
            |output| archive.write(output),
        ),
        Format::TextReport if archive.is_pane_text() => {
            save_as(owner, file_picker::Purpose::SavePaneComparison, |output| {
                write_report(
                    output,
                    "Pane text comparison",
                    archive.before(),
                    archive.after(),
                )
            })
        }
        Format::TextReport => save_snapshots(owner, format, archive.before(), archive.after()),
    }
}

fn write_report(
    mut output: impl Write,
    title: &str,
    before: (&str, &str),
    after: (&str, &str),
) -> Result<()> {
    let (before_label, before_text) = before;
    let (after_label, after_text) = after;
    writeln!(
        output,
        "{title}\r\nRemoved lines: {before_label:?}\r\nAdded lines: {after_label:?}\r\n\r"
    )?;
    write_file_changes(output, before_text, after_text)?;
    Ok(())
}
