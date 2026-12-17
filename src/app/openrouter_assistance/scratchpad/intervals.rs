pub(super) use triage_intervals::{CPU, DISK, INTERFACE, LOADAVG, MEMINFO, MEMORY, TCP};
use w11term::ssh::triage_intervals;

pub(super) fn summarize(command: &str, check: &super::ReviewedCheck) -> Option<String> {
    if let Some((line, summary)) = triage_intervals::summarize_snapshot(command, check) {
        return Some(format!("Local snapshot · {summary} (stdout line {line})"));
    }
    triage_intervals::summarize(command, check).map(|summary| format!("Local interval · {summary}"))
}
