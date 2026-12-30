//! Search the captured streams in their original order, before display-time
//! timestamp localization. Offsets refer to the decoded UTF-8 text.
use crate::{diagnostic_text::approval_text, ssh::TriageReport};
use anyhow::{Result, ensure};
use regex::{Regex, RegexBuilder};
use std::num::NonZeroUsize;

pub const QUERY_BYTES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

impl Stream {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        }
    }
}

/// A location in the original capture, independent of paging and local time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub check: String,
    pub stream: Stream,
    pub line: Option<NonZeroUsize>,
}

impl Location {
    pub fn new(check: &str, stream: Option<&str>, line: Option<NonZeroUsize>) -> Result<Self> {
        ensure!(
            crate::ssh::triage::PROBES
                .iter()
                .any(|&(id, _, _)| id == check),
            "Unknown --check ID. Choose a Linux triage check such as pidstat or dmesg."
        );
        ensure!(
            stream.is_none() || line.is_some(),
            "--stream requires --line"
        );
        let stream = match stream {
            Some("stdout") | None => Stream::Stdout,
            Some("stderr") => Stream::Stderr,
            _ => anyhow::bail!("Use --stream stdout or --stream stderr"),
        };
        Ok(Self {
            check: check.to_owned(),
            stream,
            line,
        })
    }

    /// Resolve before publishing a new report or acknowledging a pipe request.
    pub fn resolve(&self, report: &TriageReport) -> Result<usize> {
        let (index, sample) = report
            .collection
            .samples
            .iter()
            .enumerate()
            .find(|(_, sample)| sample.id == self.check)
            .ok_or_else(|| anyhow::anyhow!("The requested check is missing from the report"))?;
        if let Some(line) = self.line {
            let output = match self.stream {
                Stream::Stdout => &sample.stdout,
                Stream::Stderr => &sample.stderr,
            };
            ensure!(
                line.get() <= output.text.len()
                    && output.text.lines().nth(line.get() - 1).is_some(),
                "{} {} has no line {line}",
                self.check,
                self.stream.as_str()
            );
        }
        Ok(index)
    }
}

// A report holds ten small streams of each kind. Keep just the first match
// per physical line, even when a search for a digit hits every reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    sample: u8,
    stderr: bool,
    length: u16,
    offset: u32,
    line: u32,
}

impl Hit {
    pub fn sample(self) -> usize {
        self.sample.into()
    }

    pub fn stream(self) -> &'static str {
        if self.stderr { "stderr" } else { "stdout" }
    }

    pub fn line(self) -> usize {
        self.line as usize
    }

    pub fn offset(self) -> usize {
        self.offset as usize
    }

    /// Keep the match in view even for a single very long line. No output
    /// from adjacent lines or other probes should appear in this excerpt.
    pub fn excerpt(self, report: &TriageReport) -> String {
        let Some(sample) = report.collection.samples.get(self.sample()) else {
            return String::new();
        };
        let output = if self.stderr {
            &sample.stderr
        } else {
            &sample.stdout
        };
        self.preview(&output.text)
    }

    fn preview(self, text: &str) -> String {
        const CONTEXT: usize = 80;
        let start = self.offset();
        let end = start + usize::from(self.length);
        if text.get(start..end).is_none() {
            return String::new();
        }
        let left = text[..start].rsplit('\n').next().unwrap_or_default();
        let right = text[end..].split('\n').next().unwrap_or_default();
        let right = right.strip_suffix('\r').unwrap_or(right);
        let first = left.ceil_char_boundary(left.len().saturating_sub(CONTEXT));
        let last = right.floor_char_boundary(CONTEXT);
        let snippet = &text[start - (left.len() - first)..end + last];
        format!(
            "{}{}{}",
            if first > 0 { "…" } else { "" },
            approval_text(snippet),
            if last < right.len() { "…" } else { "" },
        )
    }
}

fn literal(query: &str) -> Result<Regex> {
    ensure!(!query.trim().is_empty(), "Enter text to find in the report");
    ensure!(
        query.len() <= QUERY_BYTES,
        "Use at most {QUERY_BYTES} UTF-8 bytes"
    );
    ensure!(
        !query.contains(['\r', '\n']),
        "Search for a single line of text"
    );
    Ok(RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()?)
}

fn lines<'a>(
    pattern: Regex,
    sample: u8,
    stderr: bool,
    text: &'a str,
) -> impl Iterator<Item = Hit> + 'a {
    let mut offset = 0;
    text.split_inclusive('\n')
        .enumerate()
        .filter_map(move |(i, row)| {
            let start = offset;
            offset += row.len();
            let found = pattern.find(row)?;
            Some(Hit {
                sample,
                stderr,
                length: found.len() as u16,
                offset: (start + found.start()) as u32,
                line: (i + 1) as u32,
            })
        })
}

/// Search a validated report in probe order, stdout before stderr. Line
/// numbers restart at one in each stream. The iterator owns the query.
pub fn search<'a>(
    report: &'a TriageReport,
    query: &str,
) -> Result<impl Iterator<Item = Hit> + use<'a>> {
    search_in(report, query, Scope::default())
}

/// Optional filters refer to the original report, independent of the
/// selected match. Skipped streams need no regex scan or match storage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    pub sample: Option<usize>,
    pub stream: Option<Stream>,
}

pub fn search_in<'a>(
    report: &'a TriageReport,
    query: &str,
    scope: Scope,
) -> Result<impl Iterator<Item = Hit> + use<'a>> {
    ensure!(
        scope
            .sample
            .is_none_or(|i| i < report.collection.samples.len()),
        "Unknown check in this report"
    );
    let pattern = literal(query)?;
    Ok(report
        .collection
        .samples
        .iter()
        .enumerate()
        .filter(move |(i, _)| scope.sample.is_none_or(|sample| sample == *i))
        .flat_map(|(i, sample)| {
            [
                (i, Stream::Stdout, sample.stdout.text.as_str()),
                (i, Stream::Stderr, sample.stderr.text.as_str()),
            ]
        })
        .filter(move |(_, stream, _)| scope.stream.is_none_or(|s| s == *stream))
        .flat_map(move |(i, stream, text)| {
            lines(pattern.clone(), i as u8, stream == Stream::Stderr, text)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_follow_physical_lines_and_preserve_literal_spaces_and_case_folding() {
        let text = "前置\r\n\r\n [ä.*]  [ä.*] \r\n[Ä.*]\n [Ä.*] ";
        let hits: Vec<_> = lines(literal(" [Ä.*] ").unwrap(), 3, true, text).collect();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].sample(), 3);
        assert_eq!(hits[0].stream(), "stderr");
        assert_eq!(hits[0].line(), 3);
        assert_eq!(hits[0].offset(), "前置\r\n\r\n".len());
        assert_eq!(hits[1].line(), 5);
        assert_eq!(hits[0].preview(text), " [ä.*]  [ä.*] ");
        assert_eq!(hits[1].preview(text), " [Ä.*] ");
    }

    #[test]
    fn long_rows_show_the_match_and_expose_controls_without_disclosing_neighbors() {
        let text = format!(
            "hidden\n{}\x1b[0mNeedle\u{202e}{}\nhidden",
            "前".repeat(70000),
            "α".repeat(8000)
        );
        let hit = lines(literal("needle").unwrap(), 0, false, &text)
            .next()
            .unwrap();
        let excerpt = hit.preview(&text);
        assert!(excerpt.starts_with('…') && excerpt.ends_with('…'));
        assert!(excerpt.contains(r"\u{1b}[0mNeedle\u{202e}"));
        assert!(!excerpt.contains("hidden"));
        assert!(excerpt.len() < 256);
        assert_eq!(hit.preview("wrong report"), "");
    }

    #[test]
    fn query_limits_apply_to_original_utf8_before_regex_escaping() {
        assert!(literal(&"[".repeat(256)).is_ok());
        for invalid in ["", "\t ", "\nabc", "a\rb", &"中".repeat(86)] {
            assert!(literal(invalid).is_err());
        }
    }
}
