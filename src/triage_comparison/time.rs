use crate::ssh::{TriageReport, health::LogRange, triage::Sample};
use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Utc};
use std::borrow::Cow;

pub fn local_window(start: Option<u64>, finish: Option<u64>) -> Option<String> {
    window_text(local_time(start), local_time(finish), false)
}

/// Keep both clocks in a comparison column without repeating the date
/// and UTC offset unless one of them changes during the capture.
pub fn compact_local_window(start: Option<u64>, finish: Option<u64>) -> Option<String> {
    window_text(local_time(start), local_time(finish), true)
}

fn local_time(millis: Option<u64>) -> Option<DateTime<FixedOffset>> {
    local_stamp(epoch_millis(millis?)?, &Local)
}

fn window_text(
    start: Option<DateTime<FixedOffset>>,
    finish: Option<DateTime<FixedOffset>>,
    compact: bool,
) -> Option<String> {
    if compact
        && let (Some(a), Some(b)) = (start, finish)
        && a.offset() == b.offset()
        && a.date_naive() == b.date_naive()
    {
        return Some(format!(
            "{} – {}",
            a.format("%Y-%m-%d %H:%M:%S%.3f"),
            b.format("%H:%M:%S%.3f %:z"),
        ));
    }
    let full = |t: DateTime<FixedOffset>| t.format("%Y-%m-%d %H:%M:%S%.3f %:z").to_string();
    match (start.map(full), finish.map(full)) {
        (Some(start), Some(finish)) => Some(format!("Started {start} · Finished {finish}")),
        (Some(start), None) => Some(format!("Started {start}")),
        (None, Some(finish)) => Some(format!("Finished {finish}")),
        (None, None) => None,
    }
}

pub fn local_sample_output<'a>(report: &TriageReport, probe: usize, text: &'a str) -> Cow<'a, str> {
    sample_output(&report.collection.samples[probe], text, &Local)
}

pub fn local_observation_time(sample: &Sample, row: &str) -> Option<String> {
    let clock = OutputClock::new(sample)?;
    let (_, _, stamp) = clock.stamp(row)?;
    format_stamp(stamp, &Local, ROW_FORMAT)
}

/// A recognized row clock identifies one instant. Untimed rows only establish
/// that a check ran during its recorded window, regardless of interval number.
pub fn journal_window(
    sample: &Sample,
    reading: Option<&str>,
) -> Option<(LogRange, Option<DateTime<Utc>>)> {
    if let Some((_, _, at)) = reading.and_then(|row| OutputClock::new(sample)?.stamp(row)) {
        return Some((LogRange::around_sample(at)?, Some(at)));
    }
    let start = sample.started_unix_ms?;
    let finish = sample.finished_unix_ms?;
    if start == 0
        || u128::from(finish.checked_sub(start)?) > crate::ssh::triage::DEADLINE.as_millis()
    {
        return None;
    }
    Some((LogRange::cover_millis(start, finish).ok()?, None))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JournalPair {
    pub ranges: [LogRange; 2],
    pub timed: bool,
}

impl JournalPair {
    // Use the clocks from the two selected cells, never an interval number or
    // a localized string. With close readings, shorten both windows equally
    // so one event cannot appear in both captures.
    pub(super) fn new(samples: [&Sample; 2], clocks: [Option<&str>; 2]) -> Option<Self> {
        let ranges = match clocks {
            [Some(a), Some(b)] => {
                let instant = |sample, value: &str| {
                    let OutputClock::Window(window) = OutputClock::new(sample)? else {
                        return None;
                    };
                    let time = NaiveTime::parse_from_str(value, "%H:%M:%S")
                        .or_else(|_| NaiveTime::parse_from_str(value, "%I:%M:%S %p"))
                        .ok()?;
                    window.resolve(time)
                };
                let a = instant(samples[0], a)?;
                let b = instant(samples[1], b)?;
                let span = a.timestamp().abs_diff(b.timestamp()).min(300);
                let ranges = [
                    LogRange::centered_on(a, span)?,
                    LogRange::centered_on(b, span)?,
                ];
                // A date at the Unix epoch can truncate only one side.
                if ranges.iter().any(|range| {
                    let (start, end) = range.bounds();
                    (end - start).num_seconds().unsigned_abs() != span
                }) {
                    return None;
                }
                ranges
            }
            [None, None] => [
                journal_window(samples[0], None)?.0,
                journal_window(samples[1], None)?.0,
            ],
            _ => return None,
        };
        (!ranges[0].overlaps(ranges[1])).then_some(Self {
            ranges,
            timed: clocks[0].is_some(),
        })
    }
}

/// Both sysstat tools print the end of a sample to whole seconds. Only join
/// them when that clock resolves to the same date inside both probe windows.
pub fn pidstat_clock_for_cpu(cpu: &Sample, row: &str, pidstat: &Sample) -> Option<NaiveTime> {
    if cpu.id != "mpstat" || pidstat.id != "pidstat" {
        return None;
    }
    let (_, _, stamp) = OutputClock::new(cpu)?.stamp(row)?;
    let OutputClock::Window(window) = OutputClock::new(pidstat)? else {
        return None;
    };
    (window.resolve(stamp.time())? == stamp).then_some(stamp.time())
}

fn sample_output<'a>(sample: &Sample, text: &'a str, zone: &impl TimeZone) -> Cow<'a, str> {
    let Some(clock) = OutputClock::new(sample) else {
        return Cow::Borrowed(text);
    };
    let mut localized = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if let Some((prefix, suffix, stamp)) = clock.stamp(line)
            && let Some(stamp) = format_stamp(stamp, zone, ROW_FORMAT)
        {
            let output = localized.get_or_insert_with(|| text[..offset].to_owned());
            output.push_str(prefix);
            output.push_str(&stamp);
            output.push_str(suffix);
        } else if let Some(output) = localized.as_mut() {
            output.push_str(line);
        }
        offset += line.len();
    }
    localized.map_or(Cow::Borrowed(text), Cow::Owned)
}

const ROW_FORMAT: &str = "%Y-%m-%d %H:%M:%S %:z";

fn local_stamp(stamp: DateTime<Utc>, zone: &impl TimeZone) -> Option<DateTime<FixedOffset>> {
    let local = stamp.with_timezone(zone).fixed_offset();
    local.naive_utc().checked_add_offset(*local.offset())?;
    Some(local)
}

fn format_stamp(stamp: DateTime<Utc>, zone: &impl TimeZone, format: &str) -> Option<String> {
    Some(local_stamp(stamp, zone)?.format(format).to_string())
}

fn epoch_millis(value: u64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(value.try_into().ok()?)
}

struct SampleClock {
    prefix: &'static str,
    start: DateTime<Utc>,
    finish: DateTime<Utc>,
}

enum OutputClock {
    Window(SampleClock),
    KernelLog,
}

impl OutputClock {
    fn new(sample: &Sample) -> Option<Self> {
        if sample.fallback_source().is_some() {
            return None;
        }
        // The triage supervisor sets TZ=UTC. Interpret only known clock prefixes.
        let prefix = match sample.id.as_str() {
            "mpstat" | "pidstat" | "sar-dev" | "sar-tcp" | "uptime" => "",
            "top" => "top - ",
            "dmesg" => return Some(Self::KernelLog),
            _ => return None,
        };
        let start = epoch_millis(sample.started_unix_ms?)?;
        let finish = epoch_millis(sample.finished_unix_ms?)?;
        // Second-resolution output needs a unique UTC date within the sample window.
        let duration = finish.timestamp() - start.timestamp();
        (start <= finish && duration < TimeDelta::days(1).num_seconds()).then_some(Self::Window(
            SampleClock {
                prefix,
                start,
                finish,
            },
        ))
    }

    fn stamp<'a>(&self, line: &'a str) -> Option<(&'a str, &'a str, DateTime<Utc>)> {
        match self {
            Self::Window(clock) => clock.stamp(line),
            Self::KernelLog => {
                let body = line.trim_start_matches([' ', '\t']).strip_prefix('[')?;
                let (date, _) = body.split_once(']')?;
                let stamp = NaiveDateTime::parse_from_str(date, "%a %b %e %H:%M:%S %Y").ok()?;
                Some((
                    &line[..line.len() - body.len()],
                    &body[date.len()..],
                    stamp.and_utc(),
                ))
            }
        }
    }
}

impl SampleClock {
    fn stamp<'a>(&self, line: &'a str) -> Option<(&'a str, &'a str, DateTime<Utc>)> {
        let body = line
            .trim_start_matches([' ', '\t'])
            .strip_prefix(self.prefix)?;
        let (clock, rest) = body.split_at_checked(8)?;
        if !rest.starts_with(|ch: char| ch.is_ascii_whitespace()) {
            return None;
        }
        let (time, suffix) = match rest.split_ascii_whitespace().next() {
            Some("AM" | "PM") => {
                let next = rest.trim_start_matches([' ', '\t']);
                let time = NaiveTime::parse_from_str(
                    body.get(..body.len() - next.len() + 2)?,
                    "%I:%M:%S %p",
                )
                .ok()?;
                (time, &next[2..])
            }
            _ => (NaiveTime::parse_from_str(clock, "%H:%M:%S").ok()?, rest),
        };
        Some((
            &line[..line.len() - body.len()],
            suffix,
            self.resolve(time)?,
        ))
    }

    fn resolve(&self, time: NaiveTime) -> Option<DateTime<Utc>> {
        let mut stamp = self.start.date_naive().and_time(time).and_utc();
        if stamp.timestamp() < self.start.timestamp() {
            stamp = stamp.checked_add_signed(TimeDelta::days(1))?;
        }
        (stamp <= self.finish).then_some(stamp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_comparison_clocks_preserve_date_and_offset_changes() {
        let stamp = |s| Some(DateTime::parse_from_rfc3339(s).unwrap());
        let a = stamp("2026-11-01T01:59:59.123-07:00");
        let b = stamp("2026-11-01T01:59:59.987-07:00");
        assert_eq!(
            window_text(a, b, true).unwrap(),
            "2026-11-01 01:59:59.123 – 01:59:59.987 -07:00"
        );
        for end in [
            stamp("2026-11-01T01:00:01.250-08:00"),
            stamp("2026-11-02T00:00:01.250-07:00"),
            None,
        ] {
            let full = window_text(a, end, false).unwrap();
            assert!(full.starts_with("Started 2026-11-01 01:59:59.123 -07:00"));
            assert_eq!(window_text(a, end, true).as_deref(), Some(full.as_str()));
        }
        assert_eq!(
            window_text(None, b, true).unwrap(),
            "Finished 2026-11-01 01:59:59.987 -07:00"
        );
        assert!(compact_local_window(Some(u64::MAX), None).is_none());
    }

    fn sample(id: &str, start: &str, finish: &str) -> Sample {
        let millis = |time| {
            DateTime::parse_from_rfc3339(time)
                .unwrap()
                .timestamp_millis()
        };
        serde_json::from_value(serde_json::json!({
            "id": id, "status": "ok", "exit_status": 0,
            "started_unix_ms": millis(start), "finished_unix_ms": millis(finish),
            "stdout": {"text": "", "at_byte_limit": false},
            "stderr": {"text": "", "at_byte_limit": false},
        }))
        .unwrap()
    }

    #[test]
    fn paired_journals_respect_order_midnight_and_adjacent_samples() {
        let cpu = sample("mpstat", "2026-12-31T23:59:55Z", "2027-01-01T00:00:05Z");
        let pair = |a, b| JournalPair::new([&cpu; 2], [Some(a), Some(b)]);
        let before = pair("11:59:59 PM", "12:00:00 AM").unwrap();
        assert!(before.timed);
        let [a, b] = before.ranges;
        assert_eq!(a.bounds().0.to_rfc3339(), "2026-12-31T23:59:59+00:00");
        assert_eq!(a.bounds().1, b.bounds().0);
        assert_eq!(b.bounds().1.to_rfc3339(), "2027-01-01T00:00:01+00:00");
        assert_eq!(pair("00:00:00", "23:59:59").unwrap().ranges, [b, a]);
        let [a, b] = pair("23:59:59", "00:00:02").unwrap().ranges;
        assert_eq!(a.bounds().1, b.bounds().0);
        assert_eq!((a.bounds().1 - a.bounds().0).num_seconds(), 3);
        assert!(pair("00:00:01", "00:00:01").is_none());
        assert!(pair("00:00:01", "12:00:00").is_none());
        assert!(pair("00:00:01", "unknown").is_none());
    }

    #[test]
    fn distant_readings_keep_five_minutes_and_untimed_checks_keep_their_bounds() {
        let first = sample("sar-dev", "2026-11-01T08:00:00Z", "2026-11-01T08:00:05Z");
        let second = sample("sar-dev", "2026-11-01T09:00:00Z", "2026-11-01T09:00:05Z");
        let pair =
            JournalPair::new([&first, &second], [Some("08:00:02"), Some("09:00:02")]).unwrap();
        for range in pair.ranges {
            let (from, to) = range.bounds();
            assert_eq!((to - from).num_seconds(), 300);
        }
        assert!(JournalPair::new([&first, &second], [None, Some("09:00:02")]).is_none());
        let first = sample("vmstat", "2026-11-01T08:00:00Z", "2026-11-01T08:00:05Z");
        let overlap = sample("vmstat", "2026-11-01T08:00:05.999Z", "2026-11-01T08:00:09Z");
        let second = sample("vmstat", "2026-11-01T08:00:06Z", "2026-11-01T08:00:12Z");
        assert!(JournalPair::new([&first, &overlap], [None; 2]).is_none());
        let pair = JournalPair::new([&first, &second], [None; 2]).unwrap();
        assert!(!pair.timed);
        assert_eq!(pair.ranges[0].bounds().1, pair.ranges[1].bounds().0);
        assert_eq!(pair.ranges[1], journal_window(&second, None).unwrap().0);
    }
    #[test]
    fn journal_uses_the_selected_utc_second_or_both_check_boundary_seconds() {
        let cpu = sample("mpstat", "2026-12-31T23:59:59.400Z", "2027-01-01T00:00:02Z");
        let (range, event) = journal_window(&cpu, Some("00:00:01 2 75 25")).unwrap();
        let event = event.unwrap();
        assert_eq!(event.to_rfc3339(), "2027-01-01T00:00:01+00:00");
        assert_eq!(Some(range), LogRange::around_sample(event));
        let check = sample("vmstat", "2026-12-31T23:59:59.400Z", "2027-01-01T00:00:02Z");
        let window = journal_window(&check, Some("1 0 0 90")).unwrap();
        assert!(window.1.is_none());
        let (from, before) = window.0.bounds();
        assert_eq!(from.to_rfc3339(), "2026-12-31T23:59:59+00:00");
        assert_eq!(before.to_rfc3339(), "2027-01-01T00:00:03+00:00");
        assert_eq!(journal_window(&cpu, None), Some(window));
        assert_eq!(journal_window(&cpu, Some("12:00:03 2 75 25")), Some(window));
    }

    #[test]
    fn no_journal_for_missing_reversed_or_unbounded_check_times() {
        let mut check = sample("iostat", "2026-12-31T23:59:59Z", "2027-01-01T00:00:02Z");
        let start = check.started_unix_ms.unwrap();
        for end in [None, Some(start - 1), Some(start + 61_000), Some(u64::MAX)] {
            check.finished_unix_ms = end;
            assert!(journal_window(&check, None).is_none());
        }
        check.finished_unix_ms = Some(start);
        assert!(journal_window(&check, None).is_some());
        check.started_unix_ms = None;
        assert!(journal_window(&check, None).is_none());
    }

    #[test]
    fn cpu_and_process_rows_need_the_same_second_and_unambiguous_date() {
        let cpu = sample("mpstat", "2026-12-31T23:59:59.400Z", "2027-01-01T00:00:02Z");
        let tasks = sample(
            "pidstat",
            "2027-01-01T00:00:00.220Z",
            "2027-01-01T00:00:04Z",
        );
        let matching = |row| pidstat_clock_for_cpu(&cpu, row, &tasks);
        assert_eq!(matching("12:00:00 AM 1 30"), Some(NaiveTime::MIN));
        assert_eq!(matching("00:00:00 1 30"), Some(NaiveTime::MIN));
        assert_eq!(matching("11:59:59 PM 1 30"), None);
        assert_eq!(matching("00:00:03 1 30"), None);
        assert_eq!(matching("Average: 1 30"), None);
        let clock = "00:00:01 1 30";
        let tomorrow = sample("pidstat", "2027-01-02T00:00:00Z", "2027-01-02T00:00:03Z");
        assert_eq!(pidstat_clock_for_cpu(&cpu, clock, &tomorrow), None);
        let mut long = sample("pidstat", "2027-01-01T00:00:00Z", "2027-01-02T00:00:03Z");
        assert_eq!(pidstat_clock_for_cpu(&cpu, clock, &long), None);
        long.finished_unix_ms = None;
        assert_eq!(pidstat_clock_for_cpu(&cpu, clock, &long), None);
    }
    #[test]
    fn resolves_utc_midnight_before_applying_winter_or_summer_offsets() {
        for (start, finish, west, expected) in [
            (
                "2025-12-31T23:59:59.300Z",
                "2026-01-01T00:00:01.150Z",
                8,
                "Linux header\r\n2025-12-31 15:59:59 -08:00 IFACE\r\n  2025-12-31 16:00:00 -08:00 eth0\r\nAverage: eth0",
            ),
            (
                "2026-06-30T23:59:59.300Z",
                "2026-07-01T00:00:01.150Z",
                7,
                "Linux header\r\n2026-06-30 16:59:59 -07:00 IFACE\r\n  2026-06-30 17:00:00 -07:00 eth0\r\nAverage: eth0",
            ),
        ] {
            let sample = sample("sar-dev", start, finish);
            let zone = FixedOffset::west_opt(west * 3600).unwrap();
            let input = "Linux header\r\n11:59:59 PM IFACE\r\n  00:00:00 eth0\r\nAverage: eth0";
            assert_eq!(sample_output(&sample, input, &zone), expected);
        }
    }

    #[test]
    fn uses_the_client_zone_for_each_instant_in_a_capture() {
        let sample = sample(
            "mpstat",
            "2026-11-01T08:59:59.250Z",
            "2026-11-01T09:00:01.125Z",
        );
        let time = |stamp| {
            DateTime::parse_from_rfc3339(stamp)
                .unwrap()
                .with_timezone(&Local)
                .format(ROW_FORMAT)
                .to_string()
        };
        assert_eq!(
            sample_output(&sample, "08:59:59 CPU %idle\n09:00:00 0 50.00\n", &Local),
            format!(
                "{} CPU %idle\n{} 0 50.00\n",
                time("2026-11-01T08:59:59Z"),
                time("2026-11-01T09:00:00Z")
            )
        );
    }

    #[test]
    fn leaves_unknown_or_out_of_window_clock_text_alone() {
        let mut top = sample("top", "2026-07-01T08:59:59Z", "2026-07-01T09:00:01Z");
        let line = "top - 09:00:00 up 1 hour";
        assert_eq!(
            sample_output(&top, line, &Utc),
            "top - 2026-07-01 09:00:00 +00:00 up 1 hour"
        );
        for text in [
            "top - 09:00:02 up 1 hour",
            "09:00:00 unrelated",
            "top - 💡💡💡 unrelated",
        ] {
            assert!(matches!(sample_output(&top, text, &Utc), Cow::Borrowed(_)));
        }
        top.finished_unix_ms = None;
        assert!(matches!(sample_output(&top, line, &Utc), Cow::Borrowed(_)));
    }

    #[test]
    fn reads_dated_kernel_messages_from_before_the_probe_started() {
        let sample = sample("dmesg", "2026-11-01T10:00:00Z", "2026-11-01T10:00:01Z");
        let zone = FixedOffset::west_opt(7 * 3600).unwrap();
        let input = "[Sun Nov  1 04:01:02 2026] link up\n[123.456] no calendar date";
        assert_eq!(
            sample_output(&sample, input, &zone),
            "[2026-10-31 21:01:02 -07:00] link up\n[123.456] no calendar date",
        );
    }
}
