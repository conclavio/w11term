use super::{Document, Header};
use std::io::{self, Write};

impl Document {
    pub fn write_comparison_markdown(
        &self,
        output: impl Write,
        changes_only: bool,
    ) -> io::Result<()> {
        let archive = self.archive.as_ref().ok_or_else(comparison_required)?;
        let names = archive.names();
        self.write_markdown_named(names.each_ref().map(String::as_str), output, changes_only)
    }

    fn write_markdown_named(
        &self,
        names: [&str; 2],
        mut output: impl Write,
        changes_only: bool,
    ) -> io::Result<()> {
        let after = self.after.as_ref().ok_or_else(comparison_required)?;

        writeln!(output, "# SSH Health snapshot comparison\n")?;
        writeln!(output, "Sample times use the viewer's Windows time zone.\n")?;
        if !after.same_endpoint {
            writeln!(output, "**Different SSH endpoints**\n")?;
        }
        write_sample(&mut output, "Before", names[0], &self.header)?;
        write_sample(&mut output, "After", names[1], &after.header)?;
        let mut sections_written = false;
        for section in &self.sections {
            let changes = section.changes.as_ref().filter(|_| changes_only);
            if changes_only && changes.is_none_or(|changes| !changes.any()) {
                continue;
            }
            sections_written = true;
            writeln!(output, "## {}\n", section.title)?;
            if !section.summary.is_empty() {
                writeln!(output, "{}\n", section.summary)?;
            }
            let mut rows_written = false;
            for (index, (label, reading)) in section.rows.iter().enumerate() {
                if changes.is_some_and(|changes| changes.rows.binary_search(&index).is_err()) {
                    continue;
                }
                rows_written = true;
                write!(output, "- {}", literal(label))?;
                for line in reading.lines() {
                    write!(output, "  \n  {line}")?;
                }
                writeln!(output)?;
            }
            if rows_written {
                writeln!(output)?;
            }
        }
        if changes_only && !sections_written {
            writeln!(output, "No differences in the readings.")?;
        }
        output.flush()
    }
}

fn comparison_required() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "An SSH Health comparison is required",
    )
}

fn write_sample(
    output: &mut impl Write,
    title: &str,
    name: &str,
    header: &Header,
) -> io::Result<()> {
    let stale = if header.stale { " (stale)" } else { "" };
    writeln!(output, "## {title}\n")?;
    writeln!(output, "- Snapshot {}", literal(name))?;
    writeln!(output, "- SSH endpoint {}", literal(&header.endpoint))?;
    writeln!(output, "- Sampled {}{stale}", header.sampled_at)?;
    if let Some(previous) = &header.previous_sampled_at {
        writeln!(output, "- Previous sample {previous}")?;
    }
    writeln!(output)
}

// Snapshot labels can contain Markdown punctuation. A delimiter longer than
// any backtick run keeps the entire label in a single literal code span.
fn literal(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let ticks = "`".repeat(longest + 1);
    format!("{ticks} {text} {ticks}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::saved::{ComparisonHeader, Section};
    use pulldown_cmark::{Event, Parser, Tag};

    #[test]
    fn exports_all_sections_and_keeps_snapshot_labels_literal() {
        let hostile_label = "worker 雪 `` ![x](https://example.invalid) <b>";
        let header = |endpoint: &str, sampled_at: &str, stale: bool| Header {
            endpoint: endpoint.into(),
            sampled_at: sampled_at.into(),
            previous_sampled_at: stale.then(|| "2026-07-14 23:29:00 -07:00".into()),
            stale,
            host_summary: String::new(),
        };
        let report = Document {
            archive: None,
            header: header("u@example.test:22", "2026-01-14 23:30:00 -08:00", false),
            after: Some(ComparisonHeader {
                header: header("u@other.test:22", "2026-07-14 23:30:00 -07:00", true),
                same_endpoint: false,
            }),
            sections: vec![Section::new(
                "Processes",
                "Before 1 process · Partial · After Unavailable",
                [(
                    hostile_label.into(),
                    "Combined CPU · Before 50.0% · After Unavailable\nProcesses · Before 1 · After Unavailable".into(),
                )],
            )],
        };
        let mut output = Vec::new();
        report
            .write_markdown_named(["before data.json", "after.json"], &mut output, false)
            .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.starts_with("# SSH Health snapshot comparison\n"));
        assert!(text.contains("**Different SSH endpoints**"));
        assert!(text.contains("## Before\n\n- Snapshot ` before data.json `"));
        assert!(text.contains("Sampled 2026-07-14 23:30:00 -07:00 (stale)"));
        assert!(text.contains("Previous sample 2026-07-14 23:29:00 -07:00"));
        assert!(text.contains("Before 1 process · Partial · After Unavailable"));
        assert!(text.contains("Combined CPU · Before 50.0% · After Unavailable"));
        let events: Vec<_> = Parser::new(&text).collect();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Code(label) if label.as_ref() == hostile_label))
        );
        assert!(events.iter().all(|e| !matches!(
            e,
            Event::Html(_)
                | Event::InlineHtml(_)
                | Event::Start(Tag::Link { .. } | Tag::Image { .. })
        )));
    }
}
