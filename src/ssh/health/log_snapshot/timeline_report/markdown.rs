use super::{Report, Source};
use crate::diagnostic_text::{markdown_literal, safe_text};
use chrono::{DateTime, Local};
use std::{
    borrow::Cow,
    io::{self, Write},
};

#[derive(Clone, Copy)]
enum Scope<'a> {
    All,
    Matching {
        query: &'a str,
        entries: &'a [usize],
    },
}

impl<'a> Scope<'a> {
    fn indices(self, total: usize) -> impl Iterator<Item = usize> + 'a {
        let (end, selected) = match self {
            Self::All => (total, &[][..]),
            Self::Matching { entries, .. } => (0, entries),
        };
        (0..end).chain(selected.iter().copied())
    }
}

impl Report {
    /// Export the entries and context already recorded in this timeline.
    pub fn write_markdown(&self, output: impl Write) -> io::Result<()> {
        self.write_markdown_scope(output, Scope::All)
    }

    /// Export selected entries and their source references. Indices are zero-based
    /// offsets into this report and must be unique and in report order.
    pub fn write_filtered_markdown(
        &self,
        output: impl Write,
        query: &str,
        entries: &[usize],
    ) -> io::Result<()> {
        if entries
            .last()
            .is_some_and(|&last| last >= self.timeline.len())
            || entries.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Filtered timeline entries must be valid and in report order",
            ));
        }
        self.write_markdown_scope(output, Scope::Matching { query, entries })
    }

    fn write_markdown_scope(&self, mut output: impl Write, scope: Scope<'_>) -> io::Result<()> {
        self.validate().map_err(io::Error::other)?;
        let title = if self.is_bookmark_timeline() {
            "SSH log bookmark timeline"
        } else {
            "SSH log timeline"
        };
        writeln!(output, "# {title}\n")?;
        writeln!(
            output,
            "Entry times use the viewing machine's Windows time zone.\n"
        )?;
        self.write_markdown_summary(&mut output, scope)?;
        writeln!(output, "\n## Sources\n")?;
        let mut sources = vec![matches!(scope, Scope::All); self.files.len()];
        if let Scope::Matching { entries, .. } = scope {
            for &index in entries {
                sources[self.timeline[index].file_index] = true;
            }
        }
        for (index, (source, included)) in self.files.iter().zip(sources).enumerate() {
            if included {
                write_source(&mut output, index + 1, source)?;
            }
        }
        writeln!(output, "\n## Entries\n")?;
        match scope {
            Scope::All if self.timeline.is_empty() => {
                writeln!(output, "No entries in this report.")?
            }
            Scope::Matching { entries: [], .. } => {
                writeln!(output, "No entries match this filter.")?
            }
            _ => {}
        }
        for index in scope.indices(self.timeline.len()) {
            let hit = &self.timeline[index];
            let timestamp = hit.timestamp.as_deref().map_or_else(
                || "No timestamp".into(),
                |timestamp| literal(&local_timestamp(timestamp)),
            );
            write!(
                output,
                "- **Entry {}** · {timestamp} · Source {} · Line {}",
                self.entry_offset + index + 1,
                hit.file_index + 1,
                hit.line,
            )?;
            if let Some(label) = &hit.bookmark_label {
                write!(output, " · {}", literal(label))?;
            }
            writeln!(output, "  \n  {}", literal(&hit.text))?;
        }
        if matches!(scope, Scope::All) {
            self.write_markdown_context(&mut output)?;
        }
        output.flush()
    }

    fn write_markdown_summary(&self, output: &mut impl Write, scope: Scope<'_>) -> io::Result<()> {
        if !self.is_bookmark_timeline() {
            writeln!(output, "- Search {}", literal(&self.query))?;
            if let Some(search) = &self.search {
                let kind = if search.regex {
                    "Regular expression"
                } else {
                    "Literal"
                };
                let case = if search.match_case {
                    "case-sensitive"
                } else {
                    "case-insensitive"
                };
                let boundary = if search.whole_word {
                    " · whole word"
                } else {
                    ""
                };
                writeln!(output, "- {kind} · {case}{boundary}")?;
                if let Some(from) = &search.from {
                    writeln!(
                        output,
                        "- From {} inclusive",
                        literal(&local_timestamp(from))
                    )?;
                }
                if let Some(before) = &search.before {
                    writeln!(
                        output,
                        "- Before {} exclusive",
                        literal(&local_timestamp(before))
                    )?;
                }
            }
        }
        match scope {
            Scope::All if !self.timeline.is_empty() => {
                writeln!(
                    output,
                    "- Entries {}–{} in this report",
                    self.entry_offset + 1,
                    self.entry_offset + self.timeline.len(),
                )?;
            }
            Scope::Matching { query, entries } => {
                writeln!(output, "- Timeline filter {}", literal(query))?;
                writeln!(
                    output,
                    "- Exported {} of {} saved entries",
                    entries.len(),
                    self.timeline.len(),
                )?;
            }
            Scope::All => {}
        }
        if self.next_after_entry.is_some() {
            writeln!(
                output,
                "- More matching entries are available in the saved search."
            )?;
        }
        if self.failed_files > 0 {
            writeln!(output, "- Unavailable sources {}", self.failed_files)?;
        }
        Ok(())
    }

    fn write_markdown_context(&self, output: &mut impl Write) -> io::Result<()> {
        if self.files.iter().all(|source| source.context().is_empty()) {
            return Ok(());
        }
        writeln!(output, "\n## Saved context")?;
        for (index, source) in self.files.iter().enumerate() {
            for block in source.context() {
                writeln!(
                    output,
                    "\n### Source {} · Lines {}–{}\n",
                    index + 1,
                    block.first_line,
                    block.last_line,
                )?;
                for line in &block.lines {
                    let matched = if line.matched { " · Match" } else { "" };
                    let shortened = if line.shortened { " *(shortened)*" } else { "" };
                    writeln!(
                        output,
                        "- Line {}{matched} · {}{shortened}",
                        line.line,
                        literal(&line.text),
                    )?;
                }
            }
        }
        Ok(())
    }
}

fn write_source(output: &mut impl Write, number: usize, source: &Source) -> io::Result<()> {
    let name = source
        .path
        .file_name()
        .map_or(Cow::Borrowed("Unnamed snapshot"), |name| {
            name.to_string_lossy()
        });
    write!(output, "- **Source {number}** · {}", literal(&name))?;
    if let Some(endpoint) = &source.endpoint {
        write!(output, " · SSH {}", literal(endpoint))?;
    }
    if let Some(log) = &source.source {
        write!(output, " · {}", literal(log))?;
    }
    writeln!(output)?;
    if let Some(error) = &source.error {
        let path = source.path.to_string_lossy();
        let error = error.replace(path.as_ref(), &name);
        writeln!(output, "  - Unavailable · {}", literal(&error))?;
    }
    if let Some(digest) = source.snapshot_digest() {
        writeln!(
            output,
            "  - Snapshot SHA-256 {}",
            literal(&super::bookmarks::digest_hex(&digest)),
        )?;
    }
    if let Some(dropped) = source.dropped_lines.filter(|&count| count > 0) {
        writeln!(output, "  - Earlier lines dropped {dropped}")?;
    }
    if source.shortened == Some(true) {
        writeln!(output, "  - Some lines were shortened in the snapshot.")?;
    }
    Ok(())
}

fn local_timestamp(timestamp: &str) -> String {
    DateTime::parse_from_rfc3339(timestamp).map_or_else(
        |_| timestamp.to_owned(),
        |time| time.with_timezone(&Local).to_rfc3339(),
    )
}

pub(super) fn literal(text: &str) -> String {
    let text = safe_text(text).replace('\t', "\\t");
    if text.is_empty() {
        "*(empty line)*".into()
    } else {
        markdown_literal(&text)
    }
}
