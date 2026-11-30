//! Shared search options and rendering for captured SSH log text.
use anyhow::{Result, ensure};
use regex::{Regex, RegexBuilder};
use std::sync::LazyLock;
use windows_reactor::{
    AutomationExt, Color, RichText, RichTextBlock, RichTextInline, RichTextRun, TextWrapping,
};

mod time;
pub(super) use time::{TimestampFormat, without_timestamp};

const QUERY_LIMIT: usize = 4096;
const LOG_FONT: &str = "Consolas";
const MUTED: Color = Color::rgb(160, 175, 190);
const MATCH: Color = Color::rgb(134, 199, 255);
const ERROR: Color = Color::rgb(255, 157, 161);
const WARNING: Color = Color::rgb(247, 203, 119);
const INFO: Color = Color::rgb(131, 211, 181);

#[derive(Clone, Default, Eq, PartialEq)]
pub(super) struct Query {
    pub(super) text: String,
    pub(super) regex: bool,
    pub(super) match_case: bool,
}

impl Query {
    pub(super) fn mode_label(&self) -> &'static str {
        if self.regex { "Regex" } else { "Literal" }
    }

    pub(super) fn case_label(&self) -> &'static str {
        if self.match_case {
            "Match case"
        } else {
            "Ignore case"
        }
    }

    pub(super) fn compile(&self) -> Result<Regex> {
        ensure!(!self.text.is_empty(), "Enter text to find");
        ensure!(self.text.len() <= QUERY_LIMIT, "Search is limited to 4 KiB");
        let pattern = if self.regex {
            self.text.clone()
        } else {
            regex::escape(&self.text)
        };
        Ok(RegexBuilder::new(&pattern)
            .case_insensitive(!self.match_case)
            .size_limit(1024 * 1024)
            .build()?)
    }
}

pub(super) fn view(
    name: &str,
    id: &str,
    first: usize,
    lines: impl IntoIterator<Item = impl AsRef<str>>,
    matched_line: Option<usize>,
) -> RichTextBlock {
    let mut text = Vec::new();
    for (offset, line) in lines.into_iter().enumerate() {
        if offset != 0 {
            text.push(RichTextInline::LineBreak);
        }
        let number = first + offset;
        let matched = matched_line == Some(number);
        text.push(RichTextInline::Run(RichTextRun {
            text: format!("{:>7}  ", number + 1),
            is_bold: matched,
            foreground: Some(if matched { MATCH } else { MUTED }),
            ..Default::default()
        }));
        text.extend(
            line_runs(line.as_ref(), matched)
                .into_iter()
                .map(RichTextInline::Run),
        );
    }
    RichTextBlock::new()
        .automation_id(id)
        .automation_name(name)
        .font_family(LOG_FONT)
        .font_size(13.0)
        .text_wrapping(TextWrapping::NoWrap)
        .is_text_selection_enabled(true)
        .paragraphs(RichText::single_paragraph(text))
}

fn line_runs(line: &str, matched: bool) -> Vec<RichTextRun> {
    static TIMESTAMP: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^\[?(?:\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}",
            r"(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?",
            r"|[A-Z][a-z]{2}\s+\d{1,2}\s+\d{2}:\d{2}:\d{2})\]?"
        ))
        .unwrap()
    });
    static SEVERITY: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(trace|debug|info|warn(?:ing)?|error|critical|fatal)\b").unwrap()
    });
    let time_end = TIMESTAMP.find(line).map_or(0, |timestamp| timestamp.end());
    let body = &line[time_end..];
    let mut runs = Vec::with_capacity(4);
    if time_end != 0 {
        runs.push(RichTextRun {
            text: line[..time_end].to_owned(),
            is_bold: matched,
            is_italic: true,
            foreground: Some(MUTED),
        });
    }
    let header = body
        .char_indices()
        .nth(80)
        .map_or(body, |(end, _)| &body[..end]);
    let tail = if let Some(severity) = SEVERITY.find(header) {
        runs.push(run(&body[..severity.start()], matched));
        let label = severity.as_str();
        let color = match label.to_ascii_lowercase().as_str() {
            "error" | "critical" | "fatal" => ERROR,
            "warning" | "warn" => WARNING,
            "info" => INFO,
            _ => MUTED,
        };
        runs.push(RichTextRun {
            foreground: Some(color),
            ..run(label, true)
        });
        &body[severity.end()..]
    } else {
        body
    };
    runs.push(run(tail, matched));
    runs
}

fn run(text: &str, is_bold: bool) -> RichTextRun {
    RichTextRun {
        text: text.to_owned(),
        is_bold,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_timestamps_and_log_levels_and_preserves_the_original_text() {
        let line = "2026-11-29T18:12:14Z gateway ERROR client timed out";
        let runs = line_runs(line, true);
        assert_eq!(
            runs.iter().map(|run| run.text.as_str()).collect::<String>(),
            line
        );
        assert_eq!(runs[0].text, "2026-11-29T18:12:14Z");
        assert_eq!(runs[0].foreground, Some(MUTED));
        assert_eq!(runs[2].text, "ERROR");
        assert_eq!(runs[2].foreground, Some(ERROR));
        assert!(runs.iter().all(|run| run.is_bold));

        for (label, color) in [("Warning", WARNING), ("INFO", INFO), ("TRACE", MUTED)] {
            let line = format!("{label} report");
            let runs = line_runs(&line, false);
            assert!(
                runs.iter()
                    .any(|run| run.text == label && run.foreground == Some(color))
            );
            assert!(
                runs.iter()
                    .any(|run| run.text == " report" && run.foreground.is_none())
            );
        }
    }
}
