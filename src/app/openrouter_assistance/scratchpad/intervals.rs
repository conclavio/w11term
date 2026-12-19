pub(super) use triage_intervals::{CPU, DISK, INTERFACE, LOADAVG, MEMINFO, MEMORY, TCP};
use w11term::ssh::triage_intervals;

pub(super) struct Observation {
    pub text: String,
    pub label: Option<String>,
}

pub(super) fn summarize(command: &str, check: &super::ReviewedCheck) -> Option<Observation> {
    if let Some(health) = triage_intervals::summarize_process_check(command, check)
        .or_else(|| triage_intervals::summarize_service_check(command, check))
        .or_else(|| triage_intervals::summarize_container_check(command, check))
        .or_else(|| triage_intervals::summarize_interface_check(command, check))
        .or_else(|| triage_intervals::summarize_block_check(command, check))
        .or_else(|| triage_intervals::summarize_pressure_interval(command, check))
    {
        return Some(Observation {
            text: format!("Local summary · {}", health.summary),
            label: Some(health.label),
        });
    }
    if let Some(pressure) = triage_intervals::summarize_pressure(command, check) {
        return Some(Observation {
            text: format!("Local snapshot · {}", pressure.summary),
            // The usual first-line preview would hide other resources in a block.
            label: Some(format!("Pressure · {}", pressure.resources)),
        });
    }
    let text = if let Some((line, summary)) = triage_intervals::summarize_snapshot(command, check) {
        format!("Local snapshot · {summary} (stdout line {line})")
    } else {
        format!(
            "Local interval · {}",
            triage_intervals::summarize(command, check)?
        )
    };
    Some(Observation { text, label: None })
}
