//! The busy-process list and source inspector share the same top snapshot.
//! Only COMMAND may contain spaces, even when it precedes other columns.
use super::{MAX_FIELDS, Sample, numeric};
use std::num::NonZeroU32;

pub struct TopRow<'a> {
    pub pid: NonZeroU32,
    pub cpu: f64,
    pub command: &'a str,
    pub line: usize,
    pub(super) columns: Vec<(&'a str, &'a str)>,
}

struct Layout<'a> {
    names: Vec<&'a str>,
    pid: usize,
    cpu: usize,
    command: usize,
}

impl<'a> Layout<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        if text.len() > 2048 {
            return None;
        }
        let names: Vec<_> = text.split_ascii_whitespace().take(MAX_FIELDS + 1).collect();
        if names.len() > MAX_FIELDS {
            return None;
        }
        let index = |name: &str| {
            let mut positions = names.iter().enumerate().filter(|(_, n)| **n == name);
            let (i, _) = positions.next()?;
            positions.next().is_none().then_some(i)
        };
        Some(Self {
            pid: index("PID")?,
            cpu: index("%CPU")?,
            command: index("COMMAND")?,
            names,
        })
    }

    fn row(&self, line: usize, text: &'a str) -> Option<TopRow<'a>> {
        if text.len() > 2048 {
            return None;
        }
        let mut columns: Vec<_> = self.names.iter().map(|&name| (name, "")).collect();
        let mut rest = text.trim_ascii();
        for (_, value) in &mut columns[..self.command] {
            *value = rest.split_ascii_whitespace().next()?;
            rest = rest.strip_prefix(*value)?.trim_ascii_start();
        }
        for (_, value) in columns[self.command + 1..].iter_mut().rev() {
            *value = rest.split_ascii_whitespace().next_back()?;
            rest = rest.strip_suffix(*value)?.trim_ascii_end();
        }
        if rest.is_empty() {
            return None;
        }
        columns[self.command].1 = rest;
        let pid = columns[self.pid].1.parse::<NonZeroU32>().ok()?;
        i32::try_from(pid.get()).ok()?;
        Some(TopRow {
            pid,
            cpu: numeric(columns[self.cpu].1)?,
            command: rest,
            line,
            columns,
        })
    }
}

impl Sample {
    /// Read one captured task table, excluding any partially written final row.
    pub fn top_rows(&self) -> impl Iterator<Item = TopRow<'_>> {
        let output = if self.id == "top" {
            self.complete_stdout()
        } else {
            ""
        };
        let mut lines = output.lines().enumerate();
        let layout = lines.find_map(|(_, text)| Layout::parse(text));
        lines
            .take_while(|(_, text)| !text.trim_ascii().is_empty())
            .filter_map(move |(index, text)| layout.as_ref()?.row(index + 1, text))
    }
}
