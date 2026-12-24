use std::{collections::BTreeMap, num::NonZeroU32};
use w11term::ssh::{TriagePidstatRow, TriageReport};

const MAX_PROCESSES: usize = 5;

#[derive(Clone, Copy)]
enum Source {
    Pidstat { line: usize, uid: u32 },
    Paired { line: usize, start_ticks: u64 },
    Snapshot(usize),
}

pub(super) struct Process {
    pub pid: NonZeroU32,
    pub command: String,
    cpu: f64,
    source: Source,
}

pub(super) struct History {
    pub pid: NonZeroU32,
    pub uid: u32,
    pub command: String,
    pub reported: usize,
    pub complete: bool,
    pub peak: usize,
    pub selected: usize,
    pub rows: Vec<Reading>,
}

pub(super) struct Reading {
    pub interval: usize,
    pub line: usize,
    pub cpu: f64,
}

impl Process {
    pub(super) fn from_pidstat_line(report: &TriageReport, line: usize) -> Option<Self> {
        let row = report.pidstat_rows().find(|row| row.line == line)?;
        rank_pidstat(std::iter::once(row)).pop()
    }

    /// Probe ID and one-based stdout line of the displayed CPU reading.
    pub(super) fn evidence(&self) -> (&'static str, usize) {
        match self.source {
            Source::Pidstat { line, .. } | Source::Paired { line, .. } => ("pidstat", line),
            Source::Snapshot(line) => ("top", line),
        }
    }

    pub(super) fn cpu_metric(&self) -> Option<w11term::ssh::TriageMetric> {
        matches!(self.source, Source::Pidstat { .. } | Source::Snapshot(_))
            .then_some(w11term::ssh::TriageMetric::ProcessCpu)
    }

    pub(super) fn history(&self, report: &TriageReport, index: usize) -> Option<History> {
        let Source::Pidstat { line, uid } = self.source else {
            return None;
        };
        let sample = report.collection.samples.get(index)?;
        if sample.id != "pidstat" {
            return None;
        }
        let mut rows: Vec<Reading> = Vec::new();
        let (reported, intervals) = report.pidstat_intervals();
        for (interval, row) in intervals {
            if row.pid != self.pid || row.uid != uid || row.command != self.command {
                continue;
            }
            let reading = Reading {
                interval,
                line: row.line,
                cpu: row.cpu,
            };
            // Duplicate rows at a clock have the same tie rule as the ranking.
            if let Some(prev) = rows.last_mut().filter(|r| r.interval == interval) {
                if row.cpu > prev.cpu {
                    *prev = reading;
                }
            } else {
                rows.push(reading);
            }
        }
        let selected = rows.iter().position(|r| r.line == line)?;
        // A matching second can lead to a non-peak reading. Preserve the
        // chart's earliest maximum independently of the entry point.
        let peak = (0..rows.len()).reduce(|best, i| {
            if rows[i].cpu > rows[best].cpu {
                i
            } else {
                best
            }
        })?;
        (reported > 1).then(|| History {
            pid: self.pid,
            uid,
            command: self.command.clone(),
            reported,
            complete: w11term::triage_comparison::check_complete(report, index)
                && sample.exit_status == Some(0),
            peak,
            selected,
            rows,
        })
    }

    pub(super) fn start_ticks(&self) -> Option<u64> {
        match self.source {
            Source::Paired { start_ticks, .. } => Some(start_ticks),
            _ => None,
        }
    }

    pub(super) fn column(&self) -> &'static str {
        match self.source {
            Source::Pidstat { .. } => "Peak CPU",
            Source::Paired { .. } => "Interval CPU",
            Source::Snapshot(_) => "top CPU",
        }
    }

    pub(super) fn value(&self) -> String {
        format!("{:.1}%", self.cpu)
    }

    pub(super) fn cpu_label(&self) -> String {
        let measurement = match self.source {
            Source::Pidstat { .. } => "peak CPU",
            Source::Paired { .. } => "interval CPU",
            Source::Snapshot(_) => "CPU in top snapshot",
        };
        format!("{} {measurement}", self.value())
    }
}

pub(super) fn busy_processes(report: &TriageReport) -> Vec<Process> {
    let processes = rank_pidstat(report.pidstat_rows());
    if !processes.is_empty() {
        return processes;
    }
    // A valid idle interval supersedes any activity in the separate top snapshot.
    if let Some(interval) = report.process_interval() {
        return interval
            .processes
            .into_iter()
            .filter(|row| row.cpu > 0.0)
            .take(MAX_PROCESSES)
            .map(|row| Process {
                pid: row.pid,
                command: row.command.to_owned(),
                cpu: row.cpu,
                source: Source::Paired {
                    line: row.line,
                    start_ticks: row.start_ticks,
                },
            })
            .collect();
    }
    let mut processes = BTreeMap::new();
    if let Some(snapshot) = report.collection.samples.iter().find(|s| s.id == "top") {
        for row in snapshot.top_rows().filter(|r| r.cpu > 0.0) {
            record_peak(
                &mut processes,
                row.pid,
                row.cpu,
                row.command,
                Source::Snapshot(row.line),
            );
        }
    }
    rank(processes)
}

pub(super) struct AtSecond {
    pub sample: usize,
    pub clock: String,
    pub complete: bool,
    pub rows: Vec<Process>,
}

pub(super) fn at_cpu_reading(
    report: &TriageReport,
    index: usize,
    line: usize,
) -> Result<AtSecond, &'static str> {
    const NO_CLOCK: &str = "Could not match this second within both recorded time windows.";
    const NO_DATA: &str = "No timed pidstat output was recorded.";
    let cpu = report.collection.samples.get(index).ok_or(NO_CLOCK)?;
    let text = cpu
        .stdout
        .text
        .lines()
        .nth(line.checked_sub(1).ok_or(NO_CLOCK)?)
        .ok_or(NO_CLOCK)?;
    let (sample, tasks) = report
        .collection
        .samples
        .iter()
        .enumerate()
        .find(|(_, s)| {
            s.id == "pidstat" && s.fallback_source().is_none() && !s.stdout.text.is_empty()
        })
        .ok_or(NO_DATA)?;
    let clock =
        w11term::triage_comparison::pidstat_clock_for_cpu(cpu, text, tasks).ok_or(NO_CLOCK)?;
    let (_, observations) = report.pidstat_intervals();
    let Some((interval, _)) = observations.iter().find(|(_, row)| row.clock == clock) else {
        return Err("No pidstat rows were recorded at this second.");
    };
    let interval = *interval;
    if observations
        .iter()
        .any(|(n, row)| row.clock == clock && *n != interval)
    {
        return Err("This clock reading occurred in multiple pidstat intervals.");
    }
    let rows = rank_pidstat(
        observations
            .into_iter()
            .filter_map(|(n, row)| (n == interval && row.clock == clock).then_some(row)),
    );
    Ok(AtSecond {
        sample,
        clock: clock.to_string(),
        complete: w11term::triage_comparison::check_complete(report, sample)
            && tasks.exit_status == Some(0),
        rows,
    })
}

fn rank_pidstat<'a>(rows: impl Iterator<Item = TriagePidstatRow<'a>>) -> Vec<Process> {
    let mut processes = BTreeMap::new();
    for row in rows.filter(|row| row.cpu > 0.0) {
        record_peak(
            &mut processes,
            row.pid,
            row.cpu,
            row.command,
            Source::Pidstat {
                line: row.line,
                uid: row.uid,
            },
        );
    }
    rank(processes)
}

fn record_peak(
    processes: &mut BTreeMap<NonZeroU32, Process>,
    pid: NonZeroU32,
    cpu: f64,
    command: impl Into<String>,
    source: Source,
) {
    if processes.get(&pid).is_none_or(|process| cpu > process.cpu) {
        processes.insert(
            pid,
            Process {
                pid,
                command: command.into(),
                cpu,
                source,
            },
        );
    }
}

fn rank(processes: BTreeMap<NonZeroU32, Process>) -> Vec<Process> {
    let mut processes: Vec<_> = processes.into_values().collect();
    processes.sort_unstable_by(|left, right| {
        right
            .cpu
            .total_cmp(&left.cpu)
            .then(left.pid.cmp(&right.pid))
    });
    processes.truncate(MAX_PROCESSES);
    processes
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::{TriageSampleStatus, parse_triage_pidstat};

    fn paired_report(output: &str) -> TriageReport {
        process_report(output, Some("/proc/PID/stat"))
    }

    fn process_report(output: &str, fallback: Option<&str>) -> TriageReport {
        let probe = serde_json::json!({"id":"uptime", "command":"uptime", "sampling":""});
        serde_json::from_value(serde_json::json!({
            "version": 1,
            "target": {
                "connection_generation": 1, "host": "example", "user": "test", "port": 22,
                "host_key_fingerprint": "SHA256:fixture", "deadline_seconds": 60,
                "max_bytes_per_stream": 16384, "probes": vec![probe; 10]
            },
            "collection": {
                "started_unix_ms": 1000, "finished_unix_ms": 3000, "supervisor_status": 0,
                "samples": [{
                    "id": "pidstat", "status": "missing", "exit_status": 127,
                    "started_unix_ms": 1000, "finished_unix_ms": 3000,
                    "fallback_source": fallback,
                    "stdout": {"text": output, "at_byte_limit": false},
                    "stderr": {"text": "pidstat unavailable", "at_byte_limit": false}
                }, {
                    "id": "top", "status": "ok", "exit_status": 0,
                    "stdout": {"text": "PID %CPU COMMAND\n13 240 stale\n", "at_byte_limit": false},
                    "stderr": {"text": "", "at_byte_limit": false}
                }]
            }
        }))
        .unwrap()
    }

    const HEADER: &str = "proc-cpu-v1\t100\t310.00\t312.00\t42\n";

    #[test]
    fn process_interval_beats_top_and_retains_identity_and_original_lines() {
        let mut output = format!("{HEADER}77\t2000\t80\t10\t300\t40\trender worker\n");
        for pid in 1..=6 {
            output.push_str(&format!("{pid}\t123\t0\t0\t{pid}\t0\thelper\n"));
        }
        let rows = busy_processes(&paired_report(&output));
        assert_eq!(
            rows.iter().map(|r| r.pid.get()).collect::<Vec<_>>(),
            [77, 6, 5, 4, 3]
        );
        assert_eq!(rows[0].command, "render worker");
        assert_eq!(rows[0].start_ticks(), Some(2000));
        assert_eq!(rows[0].column(), "Interval CPU");
        assert_eq!(rows[0].cpu_label(), "125.0% interval CPU");
        assert_eq!(rows[0].evidence(), ("pidstat", 2));
        assert_eq!(rows[1].evidence(), ("pidstat", 8));
    }

    #[test]
    fn idle_interval_hides_top_but_an_incomplete_pair_still_uses_the_snapshot() {
        let mut report = paired_report(HEADER);
        assert!(busy_processes(&report).is_empty());
        report.collection.samples[0].stdout.at_byte_limit = true;
        let rows = busy_processes(&report);
        assert_eq!(rows[0].evidence(), ("top", 2));
        assert_eq!(rows[0].start_ticks(), None);
    }

    #[test]
    fn selects_peaks_by_pid_from_interval_rows_and_excludes_averages() {
        let processes = rank_pidstat(parse_triage_pidstat(concat!(
            "Linux 6.8 x86_64 (8 CPU)\n",
            "06:30:00 AM UID PID %usr %system %guest %wait %CPU CPU Command\n",
            "06:30:01 AM 1000 42 60.0 20.0 0.0 0.0 80.0 3 two words\n",
            "06:30:01 AM 1000 80 3.0 0.0 0.0 0.0 3.0 3 helper\n",
            "06:30:02 AM 1000 42 90.0 20.0 0.0 0.0 110.0 3 two words\n",
            "06:30:02 AM 1000 99 0.0 0.0 0.0 0.0 0.0 3 idle\n",
            "06:30:03 AM 1000 42 90.0 20.0 0.0 0.0 110.0 3 tied later\n",
            "Average: 1000 80 200.0 0.0 0.0 0.0 200.0 - helper\n",
        )));
        assert_eq!(processes.len(), 2);
        assert_eq!(processes[0].pid.get(), 42);
        assert_eq!(processes[0].command, "two words");
        assert_eq!(processes[0].cpu_label(), "110.0% peak CPU");
        assert_eq!(processes[0].column(), "Peak CPU");
        assert_eq!(processes[0].start_ticks(), None);
        assert_eq!(processes[0].value(), "110.0%");
        assert_eq!(processes[0].evidence(), ("pidstat", 5));
        assert_eq!(processes[1].cpu_label(), "3.0% peak CPU");
        assert_eq!(processes[1].evidence(), ("pidstat", 4));
    }

    #[test]
    fn history_tracks_only_the_peak_identity_and_keeps_gaps_zeroes_and_first_ties() {
        let mut report = process_report("", None);
        let sample = &mut report.collection.samples[0];
        sample.status = TriageSampleStatus::OutputLimit;
        sample.stdout.at_byte_limit = true;
        sample.stdout.text = concat!(
            "23:59:58 UID PID %CPU Command\n",
            "23:59:59 1000 42 0.0 two words\n",
            "00:00:00 1000 43 200.0 two words\n",
            "00:00:01 1001 42 50.0 two words\n",
            "00:00:02 1000 42 30.0 other\n",
            "00:00:03 1000 42 5.0 two words\n",
            "00:00:03 1000 42 125.0 two words\n",
            "00:00:04 1000 42 125.0 two words\n",
            "Average: 1000 42 200.0 two words\n",
            "00:00:05 1000 42 220.0 two words"
        )
        .into();
        let processes = busy_processes(&report);
        let worker = processes.iter().find(|r| r.pid.get() == 42).unwrap();
        let history = worker.history(&report, 0).unwrap();
        assert!(!history.complete);
        assert_eq!(history.reported, 6);
        assert_eq!(history.peak, 1);
        assert_eq!(
            history
                .rows
                .iter()
                .map(|r| (r.interval, r.line, r.cpu))
                .collect::<Vec<_>>(),
            [(1, 2, 0.0), (5, 7, 125.0), (6, 8, 125.0)]
        );
        assert!(worker.history(&report, 1).is_none());
    }

    #[test]
    fn cpu_drilldown_matches_the_second_and_keeps_the_actual_process_peak() {
        let mut report = process_report(
            concat!(
                "12:00:00 AM UID PID %CPU Command\n",
                "12:00:01 AM 0 5 400 earlier\n",
                "12:00:01 AM 0 7 220 worker thread\n",
                "12:00:02 AM 1 7 300 other-user\n",
                "12:00:03 AM 0 7 120 worker thread\n",
                "12:00:03 AM 0 3 120 also active\n",
                "12:00:03 AM 0 9 0 idle\n",
                "12:00:03 AM 0 8 500 partial",
            ),
            None,
        );
        let tasks = &mut report.collection.samples[0];
        tasks.status = TriageSampleStatus::OutputLimit;
        tasks.stdout.at_byte_limit = true;
        let cpu = &mut report.collection.samples[1];
        cpu.id = "mpstat".into();
        cpu.started_unix_ms = Some(2000);
        cpu.finished_unix_ms = Some(4000);
        cpu.stdout.text = "00:00:02 CPU %idle\n00:00:03 0 1\n00:00:04 0 0\n".into();
        let matches = at_cpu_reading(&report, 1, 2).unwrap();
        assert!(!matches.complete);
        assert_eq!(matches.clock, "00:00:03");
        assert_eq!(
            matches.rows.iter().map(|r| r.pid.get()).collect::<Vec<_>>(),
            [3, 7]
        );
        let worker = &matches.rows[1];
        assert_eq!(worker.evidence(), ("pidstat", 5));
        let history = worker.history(&report, matches.sample).unwrap();
        assert_eq!(history.rows[history.selected].line, 5);
        assert_eq!(history.rows[history.peak].line, 3);
        let restored = Process::from_pidstat_line(&report, 3).unwrap();
        assert_eq!(restored.command, "worker thread");
        assert!(at_cpu_reading(&report, 1, 3).is_err());
        let sample = &mut report.collection.samples[0];
        sample.stdout.text = "00:00:00 UID PID %CPU Command\n00:00:03 0 1 0 idle\n".into();
        assert!(at_cpu_reading(&report, 1, 2).unwrap().rows.is_empty());
        report.collection.samples[0]
            .stdout
            .text
            .push_str("00:00:02 0 5 2 app\n00:00:03 0 2 1 app\n");
        assert!(at_cpu_reading(&report, 1, 2).is_err());
    }

    #[test]
    fn ranks_observed_top_rows_and_skips_a_truncated_command() {
        let output = concat!(
            "top - 09:40:00 up 13 days,  1 user\n",
            "%Cpu(s): 50.0 us, 50.0 id\n",
            "\n",
            "COMMAND USER %CPU PID %MEM\n",
            "two words root 120.3 42 1.0\n",
            "idle root 0.0 55 1.0\n",
            "bad root NaN 56 1.0\n",
            "too large root 200.0 4294967295 1.0\n",
            "helper test 9.1 80 0.1\n",
            "later tie root 120.3 42 1.0\n",
            "truncated test 500.0 33 0.1",
        );
        let mut report = paired_report("");
        report.collection.samples[1].stdout.text = output.into();
        report.collection.samples[1].status = TriageSampleStatus::OutputLimit;
        let processes = busy_processes(&report);
        assert_eq!(processes.len(), 2);
        assert_eq!(processes[0].pid.get(), 42);
        assert_eq!(processes[0].command, "two words");
        assert_eq!(processes[0].cpu_label(), "120.3% CPU in top snapshot");
        assert_eq!(processes[0].column(), "top CPU");
        assert_eq!(processes[0].value(), "120.3%");
        assert_eq!(processes[0].evidence(), ("top", 5));
        assert_eq!(processes[1].pid.get(), 80);
        assert_eq!(processes[1].evidence(), ("top", 9));
        report.collection.samples[1].status = TriageSampleStatus::Ok;
        report.collection.samples[1].stdout.at_byte_limit = true;
        assert_eq!(busy_processes(&report).len(), 2);
        report.collection.samples[1].stdout.at_byte_limit = false;
        let full = busy_processes(&report);
        assert_eq!(full[0].pid.get(), 33);
        assert_eq!(full[0].evidence(), ("top", 11));
    }
}
