use super::{ContainerUsage, basis_points, binary_size, io_counters};
use crate::{diagnostic_text::bytes, ssh::health::saved::docker_usage::format_percent};

impl ContainerUsage {
    // The live charts tolerate missing individual counters. For a summary-only
    // attachment require a complete row and reconstruct each figure locally.
    pub(in crate::ssh) fn scratchpad_summary(stdout: &str) -> Option<String> {
        let mut rows = stdout.split('\n');
        let cpu = basis_points(rows.next()?.strip_prefix("CPU: ")?)?;
        let (used, limit) = rows.next()?.strip_prefix("Memory: ")?.split_once('/')?;
        let used = binary_size(used)?.1;
        let limit = binary_size(limit)?.1;
        let memory = basis_points(rows.next()?.strip_prefix("Memory percent: ")?)?;
        let [rx, tx] = io_pair(rows.next()?.strip_prefix("Network I/O: ")?)?;
        let [read, written] = io_pair(rows.next()?.strip_prefix("Block I/O: ")?)?;
        let tasks = rows.next()?.strip_prefix("Tasks: ")?;
        if rows.next().is_some() || !tasks.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let tasks: u64 = tasks.parse().ok()?;
        // A stopped container can return Docker's placeholder row. Never
        // present it as an idle workload or report a percentage of zero.
        if limit == 0 {
            return [cpu, used, memory, rx, tx, read, written, tasks]
                .into_iter()
                .all(|n| n == 0)
                .then(|| "Container resource counters unavailable".to_owned());
        }
        Some(format!(
            "Container CPU {} · Memory {} of {} ({}) · Tasks {tasks} · Network totals RX {} / TX {} · Block totals read {} / written {}",
            format_percent(cpu),
            bytes(used),
            bytes(limit),
            format_percent(memory),
            bytes(rx),
            bytes(tx),
            bytes(read),
            bytes(written),
        ))
    }
}

fn io_pair(text: &str) -> Option<[u64; 2]> {
    let [Some((_, a)), Some((_, b))] = io_counters(text) else {
        return None;
    };
    (a < u64::MAX as f64 && b < u64::MAX as f64).then(|| [a.round() as u64, b.round() as u64])
}
