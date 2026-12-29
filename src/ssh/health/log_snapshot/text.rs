use crate::sftp::TransferCancel;
use anyhow::{Context, Result, ensure};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Read, Write};

pub const LINE_LIMIT: usize = 64 * 1024;
// Includes the longest supported timestamp and the delimiter that follows it.
pub(super) const TIMESTAMP_PREFIX_BYTES: usize = 64;
pub(super) const QUERY_LIMIT: usize = 4096;

use chrono::{DateTime, FixedOffset, Local, TimeZone, Utc};
use std::{borrow::Cow, fmt::Display, sync::LazyLock};

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimestampFormat {
    #[default]
    Windows,
    Server,
}

impl TimestampFormat {
    pub fn for_line(self, line: &str) -> Cow<'_, str> {
        match self {
            Self::Windows => in_zone(line, &Local),
            Self::Server => Cow::Borrowed(line),
        }
    }
}

fn in_zone<'a, T: TimeZone>(line: &'a str, zone: &T) -> Cow<'a, str>
where
    T::Offset: Display,
{
    let Some((parts, instant)) = timestamp_prefix(line) else {
        return Cow::Borrowed(line);
    };
    let stamp = parts.name("stamp").expect("timestamp prefix matched");
    let sep = &parts["sep"];
    let local = instant.with_timezone(zone);
    let fraction = parts.name("fraction").map_or("", |part| part.as_str());
    format!(
        "{}{}{sep}{}{fraction}{}{}",
        &line[..stamp.start()],
        local.format("%Y-%m-%d"),
        local.format("%H:%M:%S"),
        local.format("%:z"),
        &line[stamp.end()..],
    )
    .into()
}

pub fn without_timestamp(line: &str) -> &str {
    split_timestamp(line).0
}

/// Recognizes the same leading timestamps used for the Windows-local display.
pub fn leading_timestamp(bytes: &[u8]) -> Option<DateTime<FixedOffset>> {
    let prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(TIMESTAMP_PREFIX_BYTES)]);
    timestamp_prefix(&prefix).map(|(_, instant)| instant)
}

/// Accept a timestamp copied from a displayed log row, without its message.
pub fn exact_timestamp(text: &str) -> Option<DateTime<FixedOffset>> {
    let (message, stamp) = split_timestamp(text.trim());
    stamp.filter(|_| message.is_empty())
}

pub(super) fn split_timestamp(line: &str) -> (&str, Option<DateTime<FixedOffset>>) {
    let Some((parts, instant)) = timestamp_prefix(line) else {
        return (line, None);
    };
    let end = parts
        .name("close")
        .or_else(|| parts.name("stamp"))
        .expect("timestamp prefix matched")
        .end();
    let message = &line[end..];
    (
        message.strip_prefix([' ', '\t']).unwrap_or(message),
        Some(instant),
    )
}

pub(in crate::ssh::health) fn label_container_line(
    source: &str,
    line: &str,
) -> (Option<DateTime<Utc>>, String) {
    let (message, instant) = split_timestamp(line);
    let stamp = line[..line.len() - message.len()].trim_end();
    let labeled = if stamp.is_empty() {
        format!("[{source}] {message}")
    } else {
        format!("{stamp} [{source}] {message}")
    };
    (instant.map(|instant| instant.to_utc()), labeled)
}

fn timestamp_prefix(line: &str) -> Option<(regex::Captures<'_>, DateTime<FixedOffset>)> {
    // Convert a leading timestamp only when it specifies its time zone.
    let bracketed = line.starts_with('[');
    if !matches!(
        line.as_bytes().get(10 + usize::from(bracketed)),
        Some(b'T' | b' ')
    ) {
        return None;
    }
    static PREFIX: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^\[?(?<stamp>[0-9]{4}-[0-9]{2}-[0-9]{2}(?<sep>[T ])[0-9]{2}:[0-9]{2}:[0-9]{2}",
            r"(?<fraction>\.[0-9]{1,9})?(?:Z|[+-][0-9]{2}:?[0-9]{2}))(?<close>\])?(?:[ \t]|$)"
        ))
        .unwrap()
    });
    let parts = PREFIX.captures(line)?;
    if bracketed != parts.name("close").is_some() {
        return None;
    }
    let stamp = parts.name("stamp").expect("timestamp prefix matched");
    let sep = &parts["sep"];
    // journalctl short-iso can emit a numeric offset without a colon.
    let format = if sep == "T" {
        "%Y-%m-%dT%H:%M:%S%.f%z"
    } else {
        "%Y-%m-%d %H:%M:%S%.f%z"
    };
    let instant = DateTime::parse_from_rfc3339(stamp.as_str())
        .or_else(|_| DateTime::parse_from_str(stamp.as_str(), format))
        .ok()?;
    Some((parts, instant))
}

#[derive(Clone, Default, Eq, PartialEq)]
pub struct Query {
    pub text: String,
    pub regex: bool,
    pub match_case: bool,
    pub whole_word: bool,
}

impl Query {
    pub fn mode_label(&self) -> &'static str {
        match (self.regex, self.whole_word) {
            (false, false) => "Literal",
            (true, false) => "Regex",
            (false, true) => "Literal · Whole word",
            (true, true) => "Regex · Whole word",
        }
    }

    pub fn case_label(&self) -> &'static str {
        if self.match_case {
            "Match case"
        } else {
            "Ignore case"
        }
    }

    pub fn compile(&self) -> Result<Regex> {
        ensure!(!self.text.is_empty(), "Enter text to find");
        ensure!(self.text.len() <= QUERY_LIMIT, "Search is limited to 4 KiB");
        let pattern = if self.regex {
            self.text.clone()
        } else {
            regex::escape(&self.text)
        };
        let pattern = if self.whole_word {
            crate::search::whole_word_pattern(&pattern).map_err(anyhow::Error::msg)?
        } else {
            pattern
        };
        Ok(RegexBuilder::new(&pattern)
            .case_insensitive(!self.match_case)
            .size_limit(1024 * 1024)
            .build()?)
    }
}

// Drain even an arbitrarily long line with a fixed-size working buffer.
pub fn read_line(
    reader: &mut impl BufRead,
    output: &mut Vec<u8>,
    limit: usize,
    cancel: &TransferCancel,
) -> Result<bool> {
    output.clear();
    let mut length = 0usize;
    loop {
        ensure!(!cancel.is_cancelled(), "Log request cancelled");
        let buffer = reader
            .fill_buf()
            .context("Could not read the log snapshot")?;
        if buffer.is_empty() {
            break;
        }
        let end = buffer.iter().position(|byte| *byte == b'\n');
        let chunk = end.unwrap_or(buffer.len());
        let copy = chunk.min(limit.saturating_sub(output.len()));
        output.extend_from_slice(&buffer[..copy]);
        length += chunk;
        reader.consume(chunk + usize::from(end.is_some()));
        if end.is_some() {
            break;
        }
    }
    if length <= limit && output.last() == Some(&b'\r') {
        output.pop();
    }
    Ok(length > limit)
}

pub fn log_line(bytes: &[u8]) -> Cow<'_, str> {
    let text = String::from_utf8_lossy(bytes);
    if bytes
        .iter()
        .all(|&byte| matches!(byte, b'\t' | b' '..=b'~'))
    {
        text
    } else {
        Cow::Owned(crate::triage_comparison::display_output(&text))
    }
}

pub fn write_log(
    mut input: impl BufRead,
    output: &mut impl Write,
    timestamps: TimestampFormat,
) -> io::Result<()> {
    let mut chunk = Vec::with_capacity(LINE_LIMIT);
    let mut first = true;
    loop {
        let allowance = (LINE_LIMIT - chunk.len()) as u64;
        let read = (&mut input).take(allowance).read_until(b'\n', &mut chunk)?;
        if read == 0 {
            if !chunk.is_empty() {
                write_segment(output, &chunk, timestamps, first)?;
            }
            if !first || !chunk.is_empty() {
                output.write_all(b"\n")?;
            }
            return Ok(());
        }
        if chunk.last() == Some(&b'\n') {
            chunk.pop();
            if chunk.last() == Some(&b'\r') {
                chunk.pop();
            }
            write_segment(output, &chunk, timestamps, first)?;
            output.write_all(b"\n")?;
            chunk.clear();
            first = true;
        } else {
            let end = complete_segment(&chunk);
            write_segment(output, &chunk[..end], timestamps, first)?;
            chunk.drain(..end);
            first = false;
        }
    }
}

fn complete_segment(bytes: &[u8]) -> usize {
    // Carry an incomplete UTF-8 character or a possible CRLF into the next read.
    if bytes.last() == Some(&b'\r') {
        return bytes.len() - 1;
    }
    let suffix = bytes
        .utf8_chunks()
        .last()
        .map_or(&[][..], |chunk| chunk.invalid());
    if matches!(std::str::from_utf8(suffix), Err(error) if error.error_len().is_none()) {
        bytes.len() - suffix.len()
    } else {
        bytes.len()
    }
}

fn write_segment(
    output: &mut impl Write,
    bytes: &[u8],
    timestamps: TimestampFormat,
    first: bool,
) -> io::Result<()> {
    let text = log_line(bytes);
    if first {
        output.write_all(timestamps.for_line(&text).as_bytes())
    } else {
        output.write_all(text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn log_whole_words_keep_punctuation_case_and_unicode_boundaries() -> Result<()> {
        let mut q = Query {
            text: "--pid".into(),
            whole_word: true,
            ..Query::default()
        };
        let text = "a--pid --PID: --pid2 --pid_ --pid雪 --pid";
        let hits = |q: &Query| -> Result<Vec<&str>> {
            Ok(q.compile()?.find_iter(text).map(|m| m.as_str()).collect())
        };
        assert_eq!(hits(&q)?, ["--PID", "--pid"]);
        q.match_case = true;
        assert_eq!(hits(&q)?, ["--pid"]);
        q.text = "a.b".into();
        assert!(!q.compile()?.is_match("axb"));
        assert!(q.compile()?.is_match("(a.b)"));
        assert_eq!(q.mode_label(), "Literal · Whole word");
        q.regex = true;
        q.text = "(?x) err|error # final comment".into();
        assert_eq!(q.compile()?.find("errors error").unwrap().as_str(), "error");
        assert_eq!(q.mode_label(), "Regex · Whole word");
        q.text = "broken)|(".into();
        assert!(q.compile().is_err());
        Ok(())
    }

    #[test]
    fn converts_a_zulu_docker_prefix_and_preserves_nanoseconds_and_message() {
        let zone = FixedOffset::west_opt(8 * 3600).unwrap();
        let original = "2026-01-01T00:05:00.001020300Z    INFO at 2026-01-01T00:00:00Z 雪";
        assert_eq!(
            in_zone(original, &zone),
            "2025-12-31T16:05:00.001020300-08:00    INFO at 2026-01-01T00:00:00Z 雪"
        );
        assert_eq!(TimestampFormat::Server.for_line(original), original);
    }

    #[test]
    fn accepts_the_journal_offset_and_preserves_unparseable_or_embedded_text() {
        let zone = FixedOffset::west_opt(7 * 3600).unwrap();
        assert_eq!(
            in_zone("2026-07-01T02:30:00+0200\tgateway under load", &zone),
            "2026-06-30T17:30:00-07:00\tgateway under load"
        );
        for text in [
            "2026-07-01T02:30:00 worker",
            " 2026-07-01T02:30:00Z",
            "see 2026-07-01T02:30:00Z",
            "2026-07-01T02:30:00Zsuffix",
            "[2026-07-01T02:30:00Z trailing",
            "2026-07-01T02:30:00Z] trailing",
            "[2026-07-01 02:30:00] local to an unspecified host",
            "2026-07-01T02:30:00+9900 worker",
            "2026-02-31T02:30:00Z worker",
            " \u{96ea}",
        ] {
            assert!(matches!(in_zone(text, &zone), Cow::Borrowed(original) if original == text));
        }
    }

    #[test]
    fn preserves_brackets_spacing_and_precision_across_midnight() {
        let zone = FixedOffset::west_opt(7 * 3600).unwrap();
        assert_eq!(
            in_zone("[2026-07-01 00:05:00.01200+0000]  INFO started", &zone),
            "[2026-06-30 17:05:00.01200-07:00]  INFO started",
        );
    }

    #[test]
    fn comparison_strips_a_valid_prefix_and_preserves_the_rest_of_the_message() {
        assert_eq!(
            without_timestamp("[2026-07-01 00:05:00.01200+0000]\t INFO started"),
            " INFO started"
        );
        assert_eq!(
            without_timestamp("2026-07-01T00:05:00Z event at 2026-06-30T23:00:00Z"),
            "event at 2026-06-30T23:00:00Z"
        );
        for message in [
            "2026-02-31T00:05:00Z invalid date",
            "2026-07-01T00:05:00 warning",
            "  no timestamp prefix",
        ] {
            assert_eq!(without_timestamp(message), message);
        }
    }
}
