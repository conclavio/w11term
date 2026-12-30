//! A verdict file can contain host paths, commands, process IDs and raw stdout.
//! Project the checked operands directly rather than parsing that file or a UI label.
use super::*;
use std::fmt::Write as _;

#[derive(Default)]
pub(super) struct Aliases<'a> {
    disks: HashMap<&'a str, usize>,
    interfaces: HashMap<&'a str, usize>,
    cpus: HashMap<u32, usize>,
    processes: HashMap<&'a ProcessTarget, usize>,
}

fn ordinal<K: Eq + std::hash::Hash>(map: &mut HashMap<K, usize>, key: K) -> usize {
    let next = map.len() + 1;
    *map.entry(key).or_insert(next)
}

fn value(amount: u64, unit: &str) -> String {
    format!("{}.{:02} {unit}", amount / 100, amount % 100)
}

impl<'a> Aliases<'a> {
    pub(super) fn line(&mut self, limit: &Limit<'a>) -> String {
        let subject = if let Some(device) = limit.device {
            format!("Disk {}", ordinal(&mut self.disks, device))
        } else if let Some(cpu) = limit.cpu {
            format!("Logical CPU {}", ordinal(&mut self.cpus, cpu))
        } else if let Some(interface) = limit.interface {
            format!("Interface {}", ordinal(&mut self.interfaces, interface))
        } else if let Some(process) = limit.process {
            format!("Process group {}", ordinal(&mut self.processes, process))
        } else {
            "Report summary".into()
        };
        let metric = limit_label(limit.metric, None, None, None, None);
        let unit = limit.unit_label();
        let reading_unit = if limit.unit == Unit::Percent {
            "%"
        } else {
            unit
        };
        let mut line = format!(
            "{} · {subject} · {metric} · {}",
            limit.probe,
            limit.outcome.label()
        );
        for (side, reading) in [("Before", &limit.before), ("After", &limit.after)] {
            let text = reading.as_ref().map_or_else(
                || "unavailable".to_owned(),
                |r| value(r.hundredths, reading_unit),
            );
            let _ = write!(line, " · {side} {text}");
        }
        if let Some(observed) = limit.observed_hundredths {
            let _ = write!(line, " · Observed {}", value(observed, unit));
        }
        let _ = write!(line, " · Limit {}", value(limit.maximum_hundredths, unit));
        if let Some(reason) = limit.coverage_reason() {
            let _ = write!(line, " · {reason}");
        }
        line
    }
}
