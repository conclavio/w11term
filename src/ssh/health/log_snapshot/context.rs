use std::{
    collections::VecDeque,
    io::{self, Write},
};

pub const REPORT_CONTEXT_LINES: usize = 3;
pub(super) const EXCERPT_TEXT_LIMIT: usize = 2 * 1024;

pub fn excerpt_text(text: &str, clipped: bool) -> (String, bool) {
    let shortened = clipped || text.len() > EXCERPT_TEXT_LIMIT;
    let text = if shortened {
        let limit = (EXCERPT_TEXT_LIMIT - '…'.len_utf8()).min(text.len());
        format!("{}…", &text[..text.floor_char_boundary(limit)])
    } else {
        text.to_owned()
    };
    (text, shortened)
}

/// Writes one row per source line within a match's context, in original order.
/// Only the leading context needs to be buffered.
pub struct MatchContext<'a, W> {
    output: &'a mut W,
    before: VecDeque<(usize, String, bool)>,
    trailing_end: usize,
}

impl<'a, W: Write> MatchContext<'a, W> {
    pub fn new(output: &'a mut W) -> io::Result<Self> {
        writeln!(
            output,
            "Context · {REPORT_CONTEXT_LINES} lines before and after"
        )?;
        writeln!(output, "\nLine\tKind\tShortened\tText")?;
        Ok(Self {
            output,
            before: VecDeque::with_capacity(REPORT_CONTEXT_LINES),
            trailing_end: 0,
        })
    }

    /// Accepts consecutive, one-based original line numbers from the capture.
    pub fn push(
        &mut self,
        line: usize,
        text: &str,
        matched: bool,
        clipped: bool,
    ) -> io::Result<()> {
        if matched {
            for (line, text, shortened) in self.before.drain(..) {
                write_row(self.output, line, "context", shortened, &text)?;
            }
            self.trailing_end = line.saturating_add(REPORT_CONTEXT_LINES);
            return write_row(self.output, line, "match", clipped, text);
        }

        let (text, shortened) = excerpt_text(text, clipped);
        if line <= self.trailing_end {
            write_row(self.output, line, "context", shortened, &text)
        } else {
            if self.before.len() == REPORT_CONTEXT_LINES {
                self.before.pop_front();
            }
            self.before.push_back((line, text, shortened));
            Ok(())
        }
    }
}

fn write_row(
    output: &mut impl Write,
    line: usize,
    kind: &str,
    shortened: bool,
    text: &str,
) -> io::Result<()> {
    let shortened = if shortened { "yes" } else { "no" };
    writeln!(output, "{line}\t{kind}\t{shortened}\t{text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_unique_context_and_keeps_match_text_complete() -> io::Result<()> {
        let mut output = Vec::new();
        let mut report = MatchContext::new(&mut output)?;
        let long_match = "雪".repeat(EXCERPT_TEXT_LIMIT);
        for line in 11..=27 {
            match line {
                12 => report.push(line, &long_match, true, false)?,
                15 | 26 => report.push(line, "hit", true, false)?,
                25 => report.push(line, "clipped", false, true)?,
                _ => report.push(line, "neighbor", false, false)?,
            }
        }
        let output = String::from_utf8(output).unwrap();
        let (_, rows) = output.split_once("Line\tKind\tShortened\tText\n").unwrap();
        let lines: Vec<_> = rows.lines().collect();
        let numbers: Vec<_> = lines
            .iter()
            .map(|row| row.split_once('\t').unwrap().0.parse::<usize>().unwrap())
            .collect();
        assert_eq!(numbers, (11..=18).chain(23..=27).collect::<Vec<_>>());
        assert_eq!(lines[1], format!("12\tmatch\tno\t{long_match}"));
        assert!(lines.contains(&"25\tcontext\tyes\tclipped…"));
        Ok(())
    }
}
