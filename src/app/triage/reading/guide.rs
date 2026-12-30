use w11term::ssh::TriageMetric;

pub(super) struct Guide {
    pub note: String,
    pub inputs: Vec<&'static str>,
}

/// Only use recognized field names in the explanation. In particular, never
/// copy an arbitrary remote header or a process name into an analysis draft.
pub(super) fn guide(metric: TriageMetric, fields: &[(&str, &str)]) -> Option<Guide> {
    use TriageMetric::*;
    let has = |name: &str| fields.iter().any(|&(key, _)| key == name);
    let (note, inputs): (&str, &[&'static str]) = match metric {
        Load1m => (
            "1m = load average over 1 minute (runnable or uninterruptible tasks)",
            &["1m"],
        ),
        Load5m => (
            "5m = load average over 5 minutes (runnable or uninterruptible tasks)",
            &["5m"],
        ),
        Load15m => (
            "15m = load average over 15 minutes (runnable or uninterruptible tasks)",
            &["15m"],
        ),
        CpuBusy => ("CPU busy = us (user) + sy (system)", &["us", "sy"]),
        RunnableTasks => ("r = tasks running or ready to run", &["r"]),
        BlockedTasks => ("b = tasks blocked waiting for I/O", &["b"]),
        SystemIoWait => ("wa = system-wide CPU time waiting for I/O", &["wa"]),
        SystemSteal => ("st = system-wide CPU time taken by the hypervisor", &["st"]),
        SwapIn => ("si = swap read into memory (KiB/s)", &["si"]),
        SwapOut => ("so = memory written to swap (KiB/s)", &["so"]),
        AvailableMemory => (
            "Available memory = available out of total (MiB)",
            &["available", "total"],
        ),
        DeviceBusy => ("%util = time with I/O in progress", &["%util"]),
        DiskReadIops => ("r/s = read operations per second", &["r/s"]),
        DiskWriteIops => ("w/s = write operations per second", &["w/s"]),
        DiskIops => ("Disk IOPS = r/s + w/s", &["r/s", "w/s"]),
        DiskRead | DiskWrite | DiskThroughput => {
            let mut inputs = Vec::new();
            let mut terms = Vec::new();
            for (direction, kib, mib) in
                [(DiskRead, "rkB/s", "rMB/s"), (DiskWrite, "wkB/s", "wMB/s")]
            {
                if metric != direction && metric != DiskThroughput {
                    continue;
                }
                match (has(kib), has(mib)) {
                    (true, false) => {
                        inputs.push(kib);
                        terms.push(kib.to_string());
                    }
                    (false, true) => {
                        inputs.push(mib);
                        terms.push(format!("{mib} × 1024"));
                    }
                    _ => return None,
                }
            }
            let label = match metric {
                DiskRead => "Disk read rate",
                DiskWrite => "Disk write rate",
                _ => "Disk throughput",
            };
            return Some(Guide {
                note: format!("{label} (KiB/s) = {}", terms.join(" + ")),
                inputs,
            });
        }
        DiskQueue if has("aqu-sz") => ("aqu-sz = average queue length", &["aqu-sz"]),
        DiskQueue => ("avgqu-sz = average queue length", &["avgqu-sz"]),
        IoLatency => {
            let inputs: Vec<_> = ["await", "r_await", "w_await"]
                .into_iter()
                .filter(|name| has(name))
                .collect();
            let note = match inputs.as_slice() {
                [] => return None,
                [name] => format!("I/O latency = {name} (ms)"),
                _ => format!("I/O latency = max({}) (ms)", inputs.join(", ")),
            };
            return Some(Guide { note, inputs });
        }
        InterfaceReceive => ("rxkB/s = received per second (KiB)", &["rxkB/s"]),
        InterfaceTransmit => ("txkB/s = sent per second (KiB)", &["txkB/s"]),
        InterfaceTraffic => ("Traffic = rxkB/s + txkB/s", &["rxkB/s", "txkB/s"]),
        TcpRetransmits if has("retrseg/s") => (
            "retrseg/s = TCP segments retransmitted per second",
            &["retrseg/s"],
        ),
        TcpRetransmits => (
            "retrans/s = TCP segments retransmitted per second",
            &["retrans/s"],
        ),
        TcpInputErrors => ("isegerr/s = TCP input errors per second", &["isegerr/s"]),
        LogicalCpuBusy => (
            "CPU busy = 100% - %idle - %iowait - %steal",
            &["%idle", "%iowait", "%steal"],
        ),
        LogicalCpuIoWait => ("%iowait = idle time with outstanding I/O", &["%iowait"]),
        LogicalCpuSteal => (
            "%steal = time the virtual CPU waited for the hypervisor",
            &["%steal"],
        ),
        ProcessCpu if has("COMMAND") => ("%CPU = process CPU usage in the top snapshot", &["%CPU"]),
        ProcessCpu => (
            "%CPU = process CPU usage (100% is one logical CPU)",
            &["%CPU"],
        ),
    };
    inputs.iter().all(|name| has(name)).then(|| Guide {
        note: note.to_owned(),
        inputs: inputs.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_tracks_actual_layout_and_ignores_unrelated_headers() {
        let fields = [
            ("malicious header", "1"),
            ("w_await", "2"),
            ("r_await", "4"),
        ];
        let disk = guide(TriageMetric::IoLatency, &fields).unwrap();
        assert_eq!(disk.inputs, ["r_await", "w_await"]);
        assert_eq!(disk.note, "I/O latency = max(r_await, w_await) (ms)");
        assert!(guide(TriageMetric::CpuBusy, &[("us", "10")]).is_none());
        assert!(guide(TriageMetric::DiskQueue, &fields).is_none());
        for (metric, name) in [
            (TriageMetric::DiskQueue, "aqu-sz"),
            (TriageMetric::DiskQueue, "avgqu-sz"),
            (TriageMetric::TcpRetransmits, "retrseg/s"),
            (TriageMetric::TcpRetransmits, "retrans/s"),
        ] {
            let guide = guide(metric, &[(name, "0")]).unwrap();
            assert_eq!(guide.inputs, [name]);
            assert!(guide.note.starts_with(name));
        }
    }
}
