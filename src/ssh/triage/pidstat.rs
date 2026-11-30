use super::{Sample, SampleStatus, findings::clock_prefix};
use chrono::NaiveTime;
use std::num::NonZeroU32;

pub struct PidstatRow<'a> {
    pub uid: u32,
    pub pid: NonZeroU32,
    pub command: &'a str,
    pub cpu: f64,
    pub line: usize,
    pub clock: NaiveTime,
}

pub fn parse(output: &str) -> impl Iterator<Item = PidstatRow<'_>> {
    let mut layout = None;
    output.lines().enumerate().filter_map(move |(line, text)| {
        let words: Vec<_> = text.split_ascii_whitespace().collect();
        let fields = clock_prefix(&words)?;
        if fields.starts_with(&["UID", "PID"]) {
            layout = fields
                .iter()
                .position(|&field| field == "%CPU")
                .zip(fields.iter().position(|&field| field == "Command"))
                .filter(|&(cpu, command)| (2..command).contains(&cpu));
            return None;
        }
        let (cpu, command) = layout?;
        let uid = fields.first()?.parse().ok()?;
        let pid: NonZeroU32 = fields.get(1)?.parse().ok()?;
        let cpu: f64 = fields.get(cpu)?.parse().ok()?;
        if !cpu.is_finite() || cpu < 0.0 || i32::try_from(pid.get()).is_err() {
            return None;
        }
        fields.get(command)?;
        // Strip only fixed columns so spaces inside the recorded command name survive.
        let prefix = words.len() - fields.len() + command;
        let clock = if words.len() - fields.len() == 2 {
            NaiveTime::parse_from_str(&format!("{} {}", words[0], words[1]), "%I:%M:%S %p")
        } else {
            NaiveTime::parse_from_str(words[0], "%H:%M:%S")
        }
        .ok()?;
        let command = words[..prefix]
            .iter()
            .try_fold(text, |rest, &word| {
                rest.trim_ascii_start().strip_prefix(word)
            })?
            .trim_ascii();
        Some(PidstatRow {
            uid,
            pid,
            command,
            cpu,
            line: line + 1,
            clock,
        })
    })
}

pub(super) fn complete_stdout(sample: &Sample) -> &str {
    let text = sample.stdout.text.as_str();
    if (sample.stdout.at_byte_limit
        || matches!(
            sample.status,
            SampleStatus::Incomplete
                | SampleStatus::TimedOut
                | SampleStatus::OutputLimit
                | SampleStatus::Failed
        ))
        && !text.ends_with('\n')
    {
        text.rsplit_once('\n').map_or("", |(complete, _)| complete)
    } else {
        text
    }
}
