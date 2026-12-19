//! Time stalls during a short window alongside the kernel's rolling averages.
use super::reading;
use crate::ssh::{
    health::{PressureStalls, comparable_interval},
    triage::intervals::{HealthCheckSummary, ReviewedCheck, centiseconds, clean_stdout},
};
use std::{fmt::Write, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PressureChecks {
    cpu: bool,
    memory: bool,
    io: bool,
}

impl PressureChecks {
    pub fn available(stalls: &PressureStalls) -> Option<Self> {
        let checks = Self {
            cpu: stalls.cpu_some.is_some(),
            memory: stalls.memory.some.is_some() && stalls.memory.full.is_some(),
            io: stalls.io.some.is_some() && stalls.io.full.is_some(),
        };
        (checks.cpu || checks.memory || checks.io).then_some(checks)
    }

    fn resources(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        [
            (self.cpu, "cpu", "CPU"),
            (self.memory, "memory", "Memory"),
            (self.io, "io", "I/O"),
        ]
        .into_iter()
        .filter_map(|(available, file, label)| available.then_some((file, label)))
    }

    pub fn commands(self) -> [String; 2] {
        let files: Vec<_> = self.resources().map(|(file, _)| file).collect();
        let snapshot = files
            .iter()
            .map(|name| format!("cat /proc/pressure/{name}"))
            .collect::<Vec<_>>()
            .join("\n");
        let script = format!(
            r#"# Pressure interval
set -ef
sample() {{
    read -r uptime rest < /proc/uptime
    printf "uptime=%s\n" "$uptime"
    for resource in {}; do
        printf "resource=%s\n" "$resource"
        cat "/proc/pressure/$resource"
    done
}}
sample
sleep 2
sample"#,
            files.join(" ")
        );
        [
            snapshot,
            format!("/bin/sh -c {}", crate::ssh::triage::quote(&script)),
        ]
    }

    fn from_command(command: &str) -> Option<Self> {
        let script = command.strip_prefix("/bin/sh -c '# Pressure interval\n")?;
        let files = script.split_once("for resource in ")?.1.split_once(';')?.0;
        let mut checked = Self {
            cpu: false,
            memory: false,
            io: false,
        };
        for file in files.split(' ') {
            match file {
                "cpu" => checked.cpu = true,
                "memory" => checked.memory = true,
                "io" => checked.io = true,
                _ => return None,
            }
        }
        // The list only selects a template. A modified script stays raw.
        (command == checked.commands()[1]).then_some(checked)
    }
}

struct Row {
    label: &'static str,
    scope: &'static str,
    line: usize,
    micros: u64,
}

fn sample<'a>(
    checks: PressureChecks,
    rows: &mut std::iter::Peekable<impl Iterator<Item = (usize, &'a str)>>,
) -> Option<(Duration, Vec<Row>)> {
    let clock = centiseconds(rows.next()?.1.strip_prefix("uptime=")?)?;
    let mut totals = Vec::with_capacity(5);
    for (file, label) in checks.resources() {
        if rows.next()?.1.strip_prefix("resource=")? != file {
            return None;
        }
        for scope in ["some", "full"] {
            let placeholder = file == "cpu" && scope == "full";
            if placeholder && rows.peek().is_none_or(|(_, row)| !row.starts_with("full ")) {
                continue;
            }
            let (index, row) = rows.next()?;
            let (_, micros) = reading(row, scope)?;
            if !placeholder {
                totals.push(Row {
                    label,
                    scope,
                    line: index + 1,
                    micros,
                });
            }
        }
    }
    Some((Duration::from_millis(clock.checked_mul(10)?), totals))
}

pub fn summarize_pressure_interval(
    command: &str,
    check: &ReviewedCheck,
) -> Option<HealthCheckSummary> {
    let checks = PressureChecks::from_command(command)?;
    let stdout = clean_stdout(check)?.strip_suffix('\n')?;
    if stdout.len() > 2048 || !stdout.is_ascii() {
        return None;
    }
    let mut rows = stdout.split('\n').enumerate().peekable();
    let (start, before) = sample(checks, &mut rows)?;
    let (end, after) = sample(checks, &mut rows)?;
    let elapsed = comparable_interval(end, start)?;
    if rows.next().is_some() {
        return None;
    }
    let mut summary = format!("Stall time over {:.2} s", elapsed.as_secs_f64());
    for (old, new) in before.into_iter().zip(after) {
        let delta = new.micros.checked_sub(old.micros)?;
        // Uptime has centisecond resolution and is read just before the files.
        if u128::from(delta) > elapsed.as_micros() + 10_000 {
            return None;
        }
        write!(
            summary,
            "\n{} {} · {}.{:03} ms (stdout lines {} and {})",
            new.label,
            new.scope,
            delta / 1000,
            delta % 1000,
            old.line,
            new.line
        )
        .ok()?;
    }
    let resources = checks
        .resources()
        .map(|(_, name)| name)
        .collect::<Vec<_>>()
        .join(", ");
    Some(HealthCheckSummary {
        label: format!("Pressure interval · {resources}"),
        summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::triage::intervals::tests::complete;

    const BOTH: PressureChecks = PressureChecks {
        cpu: true,
        memory: true,
        io: false,
    };
    const CPU_FULL: &str = "full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
    const WINDOW: &str = concat!(
        "uptime=100.25\nresource=cpu\n",
        "some avg10=1.25 avg60=0.75 avg300=0.50 total=810151\n",
        "full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
        "resource=memory\n",
        "some avg10=0.09 avg60=0.10 avg300=0.11 total=230412\n",
        "full avg10=0.04 avg60=0.03 avg300=0.00 total=100124\n",
        "uptime=102.50\nresource=cpu\n",
        "some avg10=1.25 avg60=0.75 avg300=0.50 total=822496\n",
        "resource=memory\n",
        "some avg10=0.09 avg60=0.10 avg300=0.11 total=234512\n",
        "full avg10=0.04 avg60=0.03 avg300=0.00 total=100124\n",
    );

    #[test]
    fn only_complete_resources_get_checks() {
        let mut stalls = PressureStalls::default();
        assert!(PressureChecks::available(&stalls).is_none());
        stalls.memory.some = Some([0.; 3]);
        stalls.io.full = Some([0.; 3]);
        assert!(PressureChecks::available(&stalls).is_none());
        stalls.cpu_some = Some([0.; 3]);
        let [snapshot, command] = PressureChecks::available(&stalls).unwrap().commands();
        assert_eq!(snapshot, "cat /proc/pressure/cpu");
        assert!(command.contains("for resource in cpu;"));
        stalls.memory.full = Some([0.; 3]);
        assert_eq!(PressureChecks::available(&stalls), Some(BOTH));
        stalls.io.some = Some([0.; 3]);
        let all = PressureChecks::available(&stalls).unwrap();
        let [snapshot, interval] = all.commands();
        assert_eq!(
            snapshot,
            "cat /proc/pressure/cpu\ncat /proc/pressure/memory\ncat /proc/pressure/io"
        );
        assert_eq!(PressureChecks::from_command(&interval), Some(all));
        ReviewedCheck::validate(&snapshot).unwrap();
        ReviewedCheck::validate(&interval).unwrap();
    }

    #[test]
    fn intervals_cite_both_readings_and_allow_an_optional_cpu_placeholder() {
        let interval = &BOTH.commands()[1];
        let result = summarize_pressure_interval(interval, &complete(WINDOW)).unwrap();
        assert_eq!(
            result.summary,
            concat!(
                "Stall time over 2.25 s\n",
                "CPU some · 12.345 ms (stdout lines 3 and 10)\n",
                "Memory some · 4.100 ms (stdout lines 6 and 12)\n",
                "Memory full · 0.000 ms (stdout lines 7 and 13)"
            )
        );
        let older = WINDOW.replace(CPU_FULL, "");
        let result = summarize_pressure_interval(interval, &complete(&older)).unwrap();
        assert!(result.summary.contains("12.345 ms (stdout lines 3 and 9)"));
    }

    #[test]
    fn edited_discontinuous_or_malformed_intervals_stay_raw() {
        let interval = &BOTH.commands()[1];
        for edited in [
            interval.replace("sleep 2", "sleep 1"),
            interval.replace("cpu memory", "memory cpu"),
            interval.replace("cpu memory", "cpu memory memory"),
            interval.replace("cpu memory", "cpu unknown"),
        ] {
            assert!(summarize_pressure_interval(&edited, &complete(WINDOW)).is_none());
        }
        for wrong in [
            WINDOW.replace("102.50", "100.25"),
            WINDOW.replace("102.50", "132.00"),
            WINDOW.replace("822496", "810150"),
            WINDOW.replace("822496", "3123456"),
            WINDOW.replace("822496", "18446744073709551616"),
            WINDOW.replace("resource=memory", "resource=io"),
            WINDOW.replace("avg10=0.09", "avg10=101.00"),
            WINDOW.replace(CPU_FULL, "full incomplete\n"),
            WINDOW.trim_end().to_owned(),
            format!("{WINDOW}extra\n"),
        ] {
            assert!(summarize_pressure_interval(interval, &complete(&wrong)).is_none());
        }
        for check in [
            ReviewedCheck {
                partial: true,
                ..complete(WINDOW)
            },
            ReviewedCheck {
                stdout_truncated: true,
                ..complete(WINDOW)
            },
            ReviewedCheck {
                stderr: "warning".into(),
                ..complete(WINDOW)
            },
            ReviewedCheck {
                exit_status: Some(1),
                ..complete(WINDOW)
            },
        ] {
            assert!(summarize_pressure_interval(interval, &check).is_none());
        }
    }
}
