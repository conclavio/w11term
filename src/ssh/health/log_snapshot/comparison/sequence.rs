//! Scan normalized messages in capture order, including duplicate occurrences.
use super::*;
use crate::ssh::health::log_snapshot::archive::{Grouping, PackInput, Side};
use chrono::{DateTime, FixedOffset};
use std::io::{Read, Take};

#[derive(Serialize)]
pub struct FirstDifference {
    pub matched_pairs: usize,
    pub equal: bool,
    pub before: SequenceSide,
    pub after: SequenceSide,
    pub step_timing: StepTiming,
    pub grouping_regex: Option<String>,
    filter: Option<Filter>,
}

/// Durations between consecutive matching pairs, up to the first divergence.
/// The clocks of the two machines are never compared to one another.
#[derive(Default, Serialize)]
pub struct StepTiming {
    pub comparable_steps: usize,
    pub missing_timestamps: usize,
    pub reversed_timestamps: usize,
    pub largest_delay: Option<StepChange>,
    pub largest_speedup: Option<StepChange>,
}

#[derive(Serialize)]
pub struct StepChange {
    pub step: usize,
    pub from_message: String,
    pub to_message: String,
    pub before: StepSpan,
    pub after: StepSpan,
    pub delta_ms: i64,
}

#[derive(Serialize)]
pub struct StepSpan {
    pub from_line: usize,
    pub to_line: usize,
    pub elapsed_ms: i64,
}

struct Pair {
    message: String,
    lines: [usize; 2],
    times: [Option<DateTime<FixedOffset>>; 2],
}

impl StepTiming {
    fn record(&mut self, step: usize, from: &Pair, to: &Pair) {
        let ([Some(a), Some(b)], [Some(c), Some(d)]) = (from.times, to.times) else {
            self.missing_timestamps += 1;
            return;
        };
        if c < a || d < b {
            self.reversed_timestamps += 1;
            return;
        }
        self.comparable_steps += 1;
        let before_ms = (c - a).num_milliseconds();
        let after_ms = (d - b).num_milliseconds();
        let delta_ms = after_ms - before_ms;
        let best = if delta_ms > 0 {
            &mut self.largest_delay
        } else if delta_ms < 0 {
            &mut self.largest_speedup
        } else {
            return;
        };
        // Keep the earliest occurrence on a tie, including repeated steps.
        if best
            .as_ref()
            .is_some_and(|old| old.delta_ms.abs() >= delta_ms.abs())
        {
            return;
        }
        let span = |side: usize, elapsed_ms| StepSpan {
            from_line: from.lines[side],
            to_line: to.lines[side],
            elapsed_ms,
        };
        *best = Some(StepChange {
            step,
            from_message: from.message.clone(),
            to_message: to.message.clone(),
            before: span(0, before_ms),
            after: span(1, after_ms),
            delta_ms,
        });
    }
}

#[derive(Serialize)]
struct Filter {
    text: String,
    regex: bool,
    match_case: bool,
}

#[derive(Serialize)]
pub struct SequenceSide {
    pub file_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archive_side: Option<Side>,
    pub dropped: usize,
    pub previous_line: Option<usize>,
    pub entry: Option<SequenceEntry>,
}

#[derive(Serialize)]
pub struct SequenceEntry {
    pub line: usize,
    pub message: String,
    pub text: String,
}

struct Reader {
    input: BufReader<Take<File>>,
    number: usize,
    line: Vec<u8>,
    key: String,
    time: Option<DateTime<FixedOffset>>,
    side: SequenceSide,
}

impl Reader {
    fn new(
        mut file: File,
        name: String,
        header: Header,
        member: Option<(Side, std::ops::Range<u64>)>,
    ) -> Result<Self> {
        let (role, body) = match member {
            Some((side, body)) => (Some(side), body),
            None => (None, header.body_offset..file.metadata()?.len()),
        };
        file.seek(SeekFrom::Start(body.start))?;
        let len = body
            .end
            .checked_sub(body.start)
            .context("Invalid SSH log bounds")?;
        Ok(Self {
            input: BufReader::new(file.take(len)),
            number: header.dropped,
            line: Vec::new(),
            key: String::new(),
            time: None,
            side: SequenceSide {
                file_name: name,
                archive_side: role,
                dropped: header.dropped,
                previous_line: None,
                entry: None,
            },
        })
    }

    fn snapshot(path: &Path) -> Result<Self> {
        let (file, header) = open_snapshot_file(path)?;
        Self::new(file, archive::snapshot_name(path), header, None)
    }

    fn archived(input: archive::MemberInput) -> Result<Self> {
        Self::new(
            input.file,
            input.member.file_name,
            input.header,
            Some((input.member.side, input.body)),
        )
    }

    fn advance(
        &mut self,
        grouping: Option<&regex::Regex>,
        filter: Option<&regex::Regex>,
        cancel: &TransferCancel,
    ) -> Result<bool> {
        check_cancel(cancel)?;
        while !self.input.fill_buf()?.is_empty() {
            self.number = self
                .number
                .checked_add(1)
                .context("Log line number is out of range")?;
            ensure!(
                !read_line(&mut self.input, &mut self.line, LINE_LIMIT, cancel)?,
                "Line {} exceeds the 64 KiB comparison limit",
                self.number
            );
            let decoded = String::from_utf8_lossy(&self.line);
            let (key, time) = message_key(&decoded, grouping);
            if filter.is_some_and(|filter| !filter.is_match(&key)) {
                continue;
            }
            self.key.clear();
            self.key.push_str(&key);
            self.time = time;
            return Ok(true);
        }
        ensure!(
            self.input.get_ref().limit() == 0,
            "The SSH log became shorter while comparing"
        );
        Ok(false)
    }

    fn finish(mut self, present: bool) -> SequenceSide {
        self.side.entry = present.then(|| SequenceEntry {
            line: self.number,
            message: self.key,
            text: String::from_utf8_lossy(&self.line).into_owned(),
        });
        self.side
    }
}

impl FirstDifference {
    /// Reuse the exact files behind the comparison, including temporary live captures.
    pub fn from_comparison(
        model: &Comparison,
        query: &Query,
        swapped: bool,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let reader = |capture: &Capture| {
            Reader::new(
                reopen_snapshot_source(&capture.file)?,
                capture.name(),
                capture.header.clone(),
                None,
            )
        };
        let [before, after] = &model.captures;
        let mut readers = [reader(before)?, reader(after)?];
        if model.archive_path().is_some() {
            readers[0].side.archive_side = Some(Side::Before);
            readers[1].side.archive_side = Some(Side::After);
        }
        Self::scan(readers, model.grouping.as_deref(), query, swapped, cancel)
    }

    pub fn open(
        inputs: PackInput<'_>,
        grouping: Grouping<'_>,
        filter: &Query,
        swapped: bool,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        check_cancel(cancel)?;
        let (readers, stored) = match inputs {
            PackInput::Snapshots([before, after]) => (
                [
                    Reader::snapshot(before).context("Reading the Before log")?,
                    Reader::snapshot(after).context("Reading the After log")?,
                ],
                None,
            ),
            PackInput::Bundle(path) => {
                let before = archive::open_member(path, Side::Before)?;
                // Pin both cursors to the same archive even if its path is replaced.
                let after =
                    archive::read_member(reopen_snapshot_source(&before.file)?, Side::After)?;
                let saved = before.member.grouping_regex.clone();
                ([Reader::archived(before)?, Reader::archived(after)?], saved)
            }
        };
        let pattern = match grouping {
            Grouping::Keep => stored.as_deref(),
            Grouping::Replace(pattern) => pattern,
        };
        Self::scan(readers, pattern, filter, swapped, cancel)
    }

    fn scan(
        mut readers: [Reader; 2],
        pattern: Option<&str>,
        query: &Query,
        swapped: bool,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let grouping = pattern.map(grouping::compile).transpose()?;
        let filter = (!query.text.is_empty())
            .then(|| query.compile().context("Invalid message filter"))
            .transpose()?;
        if swapped {
            readers.swap(0, 1);
        }
        let [mut before, mut after] = readers;
        let mut matched_pairs = 0;
        let mut previous: Option<Pair> = None;
        let mut step_timing = StepTiming::default();
        loop {
            let left = before
                .advance(grouping.as_ref(), filter.as_ref(), cancel)
                .context("Reading the Before log")?;
            let right = after
                .advance(grouping.as_ref(), filter.as_ref(), cancel)
                .context("Reading the After log")?;
            if !left || !right || before.key != after.key {
                return Ok(Self {
                    equal: !left && !right,
                    matched_pairs,
                    step_timing,
                    before: before.finish(left),
                    after: after.finish(right),
                    grouping_regex: pattern.map(str::to_owned),
                    filter: filter.map(|_| Filter {
                        text: query.text.clone(),
                        regex: query.regex,
                        match_case: query.match_case,
                    }),
                });
            }
            let current = Pair {
                message: std::mem::take(&mut before.key),
                lines: [before.number, after.number],
                times: [before.time, after.time],
            };
            if let Some(last) = previous {
                step_timing.record(matched_pairs, &last, &current);
                before.key = last.message; // Reuse the buffer on the next read.
            }
            previous = Some(current);
            before.side.previous_line = Some(before.number);
            after.side.previous_line = Some(after.number);
            matched_pairs += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn difference_uses_the_compared_files_and_honors_cancellation() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = ["a", "b"].map(|name| directory.path().join(name));
        let header = "w11term SSH log snapshot\nSSH app@example:22\nSystem journal\nRecent entries\nOriginal log timestamps\n\n";
        fs::write(&paths[0], format!("{header}step 1\nalpha\n"))?;
        fs::write(&paths[1], format!("{header}step 2\nbeta\n"))?;
        let cancel = TransferCancel::default();
        let model = Comparison::open_grouped(paths.clone(), Some("[0-9]".into()), &cancel)?;
        fs::rename(&paths[1], directory.path().join("old"))?;
        fs::copy(&paths[0], &paths[1])?;
        let report = FirstDifference::from_comparison(&model, &Query::default(), true, &cancel)?;
        assert_eq!(report.matched_pairs, 1);
        assert_eq!(report.before.entry.unwrap().text, "beta");
        assert_eq!(report.after.entry.unwrap().text, "alpha");
        cancel.cancel();
        assert!(
            FirstDifference::from_comparison(&model, &Query::default(), false, &cancel).is_err()
        );
        Ok(())
    }
}
