use super::{TimestampFormat, disk, export::clock_label, log_text};
use chrono::Local;
use std::{
    io::{self, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};
use w11term::{
    diagnostic_text::{markdown_literal, safe_text},
    ssh::health::log_snapshot::{
        Header, Scope,
        archive::Side,
        bookmarks::{Digest, Entries, digest_hex},
        context::{REPORT_CONTEXT_LINES, excerpt_text},
    },
};

pub(super) struct Capture {
    pub path: PathBuf,
    pub archive: Option<(PathBuf, Side)>,
    pub header: Header,
    pub digest: Digest,
    pub entries: Entries,
    pub timestamps: TimestampFormat,
    pub log: Arc<disk::Snapshot>,
}

impl Capture {
    pub(super) fn write(&self, mut output: impl Write) -> io::Result<()> {
        let excerpts = ranges(&self.entries, self.header.dropped, self.log.len)?;
        let title = snapshot_name(&self.path);
        writeln!(output, "# Bookmarked SSH log excerpts\n")?;
        writeln!(
            output,
            "- Source file {}\n- Log snapshot SHA-256 {}\n- SSH {}\n- Log {}\n- {}",
            literal(&title),
            literal(&digest_hex(&self.digest)),
            literal(&self.header.endpoint),
            literal(&self.header.source),
            clock_label(self.timestamps, Some(self.header.clock)),
        )?;
        if let Some((path, side)) = &self.archive {
            writeln!(
                output,
                "- Comparison archive {}\n- Saved side {}",
                literal(&snapshot_name(path)),
                side.label()
            )?;
        }
        if let Some(id) = &self.header.container_id {
            writeln!(output, "- Container ID {}", literal(id))?;
        }
        if let Some(boot) = &self.header.boot {
            writeln!(output, "- Journal boot {}", literal(boot.as_str()))?;
        }
        if let Scope::Range(range) = self.header.scope {
            let (from, before) = range.bounds();
            writeln!(
                output,
                "- Captured from {} through {} exclusive",
                literal(&from.with_timezone(&Local).to_rfc3339()),
                literal(&before.with_timezone(&Local).to_rfc3339()),
            )?;
        }
        if self.header.dropped > 0 {
            writeln!(
                output,
                "- {} earlier lines were dropped",
                self.header.dropped
            )?;
        }
        if self.header.shortened {
            writeln!(output, "- Some lines were shortened in the saved snapshot")?;
        }
        let count = self.entries.len();
        writeln!(
            output,
            "\n{count} {} with up to {REPORT_CONTEXT_LINES} lines before and after.",
            if count == 1 { "bookmark" } else { "bookmarks" },
        )?;
        for range in excerpts {
            writeln!(
                output,
                "\n## Lines {}–{}\n",
                self.header.dropped + range.start + 1,
                self.header.dropped + range.end,
            )?;
            self.log.visit_lines(range, |index, line, clipped| {
                let number = self.header.dropped + index + 1;
                let line = self.timestamps.for_line(line);
                if let Some(label) = self.entries.get(&number) {
                    write_row(&mut output, number, Some(label), &line, clipped)
                } else {
                    let (excerpt, shortened) = excerpt_text(&line, clipped);
                    write_row(&mut output, number, None, &excerpt, shortened)
                }
            })?;
        }
        output.flush()
    }
}

fn ranges(entries: &Entries, dropped: usize, len: usize) -> io::Result<Vec<Range<usize>>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for &number in entries.keys() {
        let line =
            log_text::original_line_index(Some(number), dropped, len).map_err(io::Error::other)?;
        let from = line.saturating_sub(REPORT_CONTEXT_LINES);
        let end = line.saturating_add(REPORT_CONTEXT_LINES + 1).min(len);
        if let Some(previous) = ranges.last_mut().filter(|previous| from <= previous.end) {
            previous.end = previous.end.max(end);
        } else {
            ranges.push(from..end);
        }
    }
    Ok(ranges)
}

fn snapshot_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}

fn literal(text: &str) -> String {
    if text.is_empty() {
        "*(empty line)*".into()
    } else {
        markdown_literal(&safe_text(text).replace('\t', "\\t"))
    }
}

fn write_row(
    output: &mut impl Write,
    number: usize,
    label: Option<&str>,
    text: &str,
    shortened: bool,
) -> io::Result<()> {
    if let Some(label) = label {
        write!(output, "- **Line {number}** · {} · ", literal(label))?;
    } else {
        write!(output, "- Line {number} · ")?;
    }
    let suffix = if shortened { " *(shortened)*" } else { "" };
    writeln!(output, "{}{suffix}", literal(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Seek};
    use w11term::sftp::TransferCancel;

    #[test]
    fn keeps_named_entries_and_merges_only_their_retained_context() -> anyhow::Result<()> {
        let mut file = tempfile::tempfile()?;
        write!(
            file,
            "w11term SSH log snapshot\nSSH test@example:22\nSystem journal\nRetained live output\nOriginal log timestamps\n1000 earlier live lines dropped\n\n",
        )?;
        let full_marked_text = "long bookmarked snow 雪 ".repeat(200);
        let long_context = "large context ".repeat(500);
        let long_marked_line = "clipped line ".repeat(6000);
        for number in 1001..=1020 {
            match number {
                1001 => writeln!(file, "2026-01-01T00:00:00Z initial event")?,
                1005 => writeln!(file, "{full_marked_text}")?,
                1018 => writeln!(file, "{long_context}")?,
                1020 => writeln!(file, "{long_marked_line}")?,
                _ => writeln!(file, "record {number}")?,
            }
        }
        file.rewind()?;
        let header = Header::read(&mut BufReader::new(&file))?;
        let (log, _, digest) = disk::Snapshot::reopen(
            file,
            header.body_offset,
            header.dropped,
            None,
            None,
            &TransferCancel::default(),
        )?;
        let mut report = Capture {
            path: std::path::absolute("private/incident.txt")?,
            archive: None,
            header,
            digest,
            entries: [
                (1001, "First ``<script>".into()),
                (1005, "Started".into()),
                (1020, "Last".into()),
            ]
            .into(),
            timestamps: TimestampFormat::Server,
            log: Arc::new(log),
        };
        let mut output = Vec::new();
        report.write(&mut output)?;
        let output = String::from_utf8(output)?;
        assert!(output.contains("- Source file ` incident.txt `"));
        assert!(!output.contains("Comparison archive"));
        report.archive = Some((std::path::absolute("private/pair.w11log")?, Side::After));
        let mut archived = Vec::new();
        report.write(&mut archived)?;
        let archived = String::from_utf8(archived)?;
        assert!(archived.contains("- Comparison archive ` pair.w11log `\n- Saved side After"));
        assert!(!archived.contains("private"));
        assert!(!output.contains("private"));
        assert!(output.contains(&digest_hex(&digest)));
        assert!(output.contains("1000 earlier lines were dropped"));
        assert!(output.contains("## Lines 1001–1008"));
        assert!(output.contains("## Lines 1017–1020"));
        assert_eq!(output.matches("- Line 1004 ·").count(), 1);
        assert!(!output.contains("record 1009"));
        assert!(output.contains(
            "- **Line 1001** · ``` First ``<script> ``` · ` 2026-01-01T00:00:00Z initial event `"
        ));
        assert!(output.contains(&full_marked_text));
        assert!(!output.contains(&long_context));
        for line in ["- Line 1018", "- **Line 1020**"] {
            assert!(
                output
                    .lines()
                    .any(|row| row.starts_with(line) && row.ends_with("*(shortened)*"))
            );
        }
        Ok(())
    }
}
