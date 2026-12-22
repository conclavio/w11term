use super::findings::clock_prefix;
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

enum Entry<'a> {
    Header,
    Row(PidstatRow<'a>),
}

pub fn parse(output: &str) -> impl Iterator<Item = PidstatRow<'_>> {
    entries(output).filter_map(|entry| match entry {
        Entry::Header => None,
        Entry::Row(row) => Some(row),
    })
}

/// Number each reported interval, returning the total beside its rows. pidstat
/// lists active tasks only, so an idle interval can have a header and no rows.
/// When the output was cut, nothing is known about the interval after a last
/// header.
pub(super) fn intervals(output: &str, finished: bool) -> (usize, Vec<(usize, PidstatRow<'_>)>) {
    let mut reported = 0;
    let mut clock = None;
    let mut empty = false;
    let mut rows = Vec::new();
    for entry in entries(output) {
        match entry {
            Entry::Header => {
                reported += usize::from(empty);
                empty = true;
            }
            Entry::Row(row) => {
                // A header repeated within one sample does not start another.
                if clock != Some(row.clock) {
                    clock = Some(row.clock);
                    reported += 1;
                }
                empty = false;
                rows.push((reported, row));
            }
        }
    }
    (reported + usize::from(empty && finished), rows)
}

fn entries(output: &str) -> impl Iterator<Item = Entry<'_>> {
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
            return layout.is_some().then_some(Entry::Header);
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
        Some(Entry::Row(PidstatRow {
            uid,
            pid,
            command,
            cpu,
            line: line + 1,
            clock,
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::intervals;

    fn numbers(output: &str, finished: bool) -> (usize, Vec<(usize, usize)>) {
        let (reported, rows) = intervals(output, finished);
        (
            reported,
            rows.into_iter().map(|(n, row)| (n, row.line)).collect(),
        )
    }

    #[test]
    fn idle_intervals_keep_their_place() {
        let output = concat!(
            "Linux 6.8 (host)\n\n",
            "10:00:00 UID PID %CPU Command\n\n",
            "10:00:01 UID PID %CPU Command\n",
            "10:00:02 0 1 5.0 a\n\n",
            "10:00:02 UID PID %CPU Command\n\n",
            "10:00:03 UID PID %CPU Command\n",
            "10:00:04 0 1 90.0 a\n",
            "10:00:04 0 2 10.0 b\n\n",
            "10:00:04 UID PID %CPU Command\n\n",
            "Average: UID PID %CPU Command\n",
            "Average: 0 1 47.5 a\n",
        );
        assert_eq!(numbers(output, true), (5, vec![(2, 6), (4, 11), (4, 12)]));
        // Rows might have followed the last header of a cut capture.
        assert_eq!(numbers(output, false).0, 4);
    }

    #[test]
    fn one_header_can_cover_many_clocks_and_repeat_within_one() {
        let output = concat!(
            "10:00:00 UID PID %CPU Command\n",
            "10:00:01 0 1 5.0 a\n",
            "10:00:01 UID PID %CPU Command\n",
            "10:00:01 0 2 6.0 b\n",
            "10:00:02 0 1 7.0 a\n",
        );
        assert_eq!(numbers(output, true), (2, vec![(1, 2), (1, 4), (2, 5)]));
        assert_eq!(numbers("", true), (0, vec![]));
    }
}
