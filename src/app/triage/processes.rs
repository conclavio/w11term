use std::{collections::BTreeMap, num::NonZeroU32};
use w11term::ssh::{TriagePidstatRow, TriageReport, TriageSampleStatus};

const MAX_PROCESSES: usize = 5;

#[derive(Clone, Copy)]
enum Source {
    Pidstat(usize),
    Paired { line: usize, start_ticks: u64 },
    Snapshot(usize),
}

pub(super) struct Process {
    pub pid: NonZeroU32,
    pub command: String,
    cpu: f64,
    source: Source,
}

impl Process {
    /// Probe ID and one-based stdout line of the displayed CPU reading.
    pub(super) fn evidence(&self) -> (&'static str, usize) {
        match self.source {
            Source::Pidstat(line) | Source::Paired { line, .. } => ("pidstat", line),
            Source::Snapshot(line) => ("top", line),
        }
    }

    pub(super) fn start_ticks(&self) -> Option<u64> {
        match self.source {
            Source::Paired { start_ticks, .. } => Some(start_ticks),
            _ => None,
        }
    }

    pub(super) fn column(&self) -> &'static str {
        match self.source {
            Source::Pidstat(_) => "Peak CPU",
            Source::Paired { .. } => "Interval CPU",
            Source::Snapshot(_) => "top CPU",
        }
    }

    pub(super) fn value(&self) -> String {
        format!("{:.1}%", self.cpu)
    }

    pub(super) fn cpu_label(&self) -> String {
        let measurement = match self.source {
            Source::Pidstat(_) => "peak CPU",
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
    parse_top(sample_text(report, "top"))
}

fn sample_text<'a>(report: &'a TriageReport, id: &str) -> &'a str {
    let Some(sample) = report
        .collection
        .samples
        .iter()
        .find(|sample| sample.id == id)
    else {
        return "";
    };
    complete_lines(
        &sample.stdout.text,
        sample.status,
        sample.stdout.at_byte_limit,
    )
}

fn complete_lines(output: &str, status: TriageSampleStatus, at_byte_limit: bool) -> &str {
    let may_end_mid_row = at_byte_limit
        || matches!(
            status,
            TriageSampleStatus::Incomplete
                | TriageSampleStatus::TimedOut
                | TriageSampleStatus::OutputLimit
                | TriageSampleStatus::Failed
        );
    if may_end_mid_row && !output.ends_with('\n') {
        output
            .rsplit_once('\n')
            .map_or("", |(complete, _)| complete)
    } else {
        output
    }
}

fn rank_pidstat<'a>(rows: impl Iterator<Item = TriagePidstatRow<'a>>) -> Vec<Process> {
    let mut processes = BTreeMap::new();
    for row in rows.filter(|row| row.cpu > 0.0) {
        record_peak(
            &mut processes,
            row.pid,
            row.cpu,
            row.command,
            Source::Pidstat(row.line),
        );
    }
    rank(processes)
}

fn parse_top(output: &str) -> Vec<Process> {
    let mut lines = output
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.split_ascii_whitespace().collect::<Vec<_>>()));
    let Some((columns, pid, cpu, command)) = lines.find_map(|(_, fields)| {
        let index = |name: &str| fields.iter().position(|field| *field == name);
        Some((
            fields.len(),
            index("PID")?,
            index("%CPU")?,
            index("COMMAND")?,
        ))
    }) else {
        return Vec::new();
    };
    let mut processes = BTreeMap::new();
    for (line, fields) in lines.take_while(|(_, fields)| !fields.is_empty()) {
        let Some(extra) = fields.len().checked_sub(columns) else {
            continue;
        };
        // COMMAND can span multiple words before the next fixed-width field.
        let field = |index: usize| {
            fields
                .get(index + if index > command { extra } else { 0 })
                .copied()
        };
        record(
            &mut processes,
            field(pid),
            field(cpu),
            &fields[command..=command + extra],
            Source::Snapshot(line),
        );
    }
    rank(processes)
}

fn record(
    processes: &mut BTreeMap<NonZeroU32, Process>,
    pid: Option<&str>,
    cpu: Option<&str>,
    command: &[&str],
    source: Source,
) {
    let Some(pid) = pid
        .and_then(|value| value.parse::<NonZeroU32>().ok())
        .filter(|pid| i32::try_from(pid.get()).is_ok())
    else {
        return;
    };
    let Some(cpu) = cpu
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
    else {
        return;
    };
    if !command.is_empty() {
        record_peak(processes, pid, cpu, command.join(" "), source);
    }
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
    use w11term::ssh::parse_triage_pidstat;

    fn paired_report(output: &str) -> TriageReport {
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
                    "fallback_source": "/proc/PID/stat",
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
        let processes = parse_top(complete_lines(
            output,
            TriageSampleStatus::OutputLimit,
            false,
        ));
        assert_eq!(processes.len(), 2);
        assert_eq!(processes[0].pid.get(), 42);
        assert_eq!(processes[0].command, "two words");
        assert_eq!(processes[0].cpu_label(), "120.3% CPU in top snapshot");
        assert_eq!(processes[0].column(), "top CPU");
        assert_eq!(processes[0].value(), "120.3%");
        assert_eq!(processes[0].evidence(), ("top", 5));
        assert_eq!(processes[1].pid.get(), 80);
        assert_eq!(processes[1].evidence(), ("top", 9));
        let capped = parse_top(complete_lines(output, TriageSampleStatus::Ok, true));
        assert_eq!(capped.len(), 2);
        let full = parse_top(complete_lines(output, TriageSampleStatus::Ok, false));
        assert_eq!(full[0].pid.get(), 33);
        assert_eq!(full[0].evidence(), ("top", 11));
    }
}
