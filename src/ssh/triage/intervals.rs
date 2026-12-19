//! Derive observations only from complete Linux readings.
//! The capture worker and scratchpad both preserve the raw lines used here.
use super::reviewed::ReviewedCheck;

mod block;
mod container;
mod cpu;
mod disk;
mod inspected;
mod interface;
mod memory;
mod network;
mod pressure;
pub mod process;
mod service;
pub use block::summarize_block_check;
pub use container::summarize_container_check;
pub use inspected::summarize_process_check;
pub use interface::summarize_interface_check;
pub use pressure::{PressureChecks, PressureSnapshot, summarize_pressure_interval};
pub use service::summarize_service_check;

/// The local label can name the inspected service, process, device or container.
/// Summary-only attachments carry only the observation.
pub struct HealthCheckSummary {
    pub label: String,
    pub summary: String,
}

/// Keep the local observation distinct from the measurement that can be
/// attached to a follow-up without identifying the process or device.
pub(super) struct Observation {
    pub value: String,
    pub line: Option<usize>,
    pub subject: Option<Subject>,
    pub pairs: Vec<[usize; 2]>,
}

pub(super) enum Subject {
    Interface(Box<network::InterfaceInterval>),
    Withheld { measurement: String },
}

impl Observation {
    pub(super) fn plain(line: Option<usize>, value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            line,
            subject: None,
            pairs: Vec::new(),
        }
    }

    pub(super) fn named(line: Option<usize>, value: String, measurement: String) -> Self {
        Self {
            value,
            line,
            subject: Some(Subject::Withheld { measurement }),
            pairs: Vec::new(),
        }
    }

    fn paired(mut self, pairs: impl Into<Vec<[usize; 2]>>) -> Self {
        self.pairs = pairs.into();
        self
    }
}

pub const CPU: &str = "grep '^cpu' /proc/stat && sleep 2 && grep '^cpu' /proc/stat";
pub const DISK: &str = "cat /proc/diskstats && sleep 2 && cat /proc/diskstats";
pub const MEMORY: &str = "grep -E '^(pswpin|pswpout|pgmajfault|pgpgin|pgpgout) ' /proc/vmstat && sleep 2 && grep -E '^(pswpin|pswpout|pgmajfault|pgpgin|pgpgout) ' /proc/vmstat";
pub const INTERFACE: &str = "cat /proc/net/dev && sleep 2 && cat /proc/net/dev";
pub const TCP: &str = "grep '^Tcp:' /proc/net/snmp && sleep 2 && grep '^Tcp:' /proc/net/snmp";
pub const MEMINFO: &str = "cat /proc/meminfo";
pub const LOADAVG: &str = "cat /proc/loadavg";

fn counter(value: &str) -> Option<u64> {
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn centiseconds(value: &str) -> Option<u64> {
    let (seconds, fraction) = value.split_once('.')?;
    if fraction.len() != 2 {
        return None;
    }
    counter(seconds)?
        .checked_mul(100)?
        .checked_add(counter(fraction)?)
}

fn clean_stdout(check: &ReviewedCheck) -> Option<&str> {
    (check.exit_status == Some(0)
        && !check.partial
        && !check.stdout_truncated
        && !check.stderr_truncated
        && check.stderr.is_empty())
    .then_some(check.stdout.as_str())
}

// The interface and disk scripts emit fixed-order, newline-terminated
// key=value records. Both also use the kernel uptime for elapsed time.
struct Fields<'a>(std::str::Split<'a, char>);

impl<'a> Fields<'a> {
    fn new(check: &'a ReviewedCheck) -> Option<Self> {
        let stdout = clean_stdout(check)?.strip_suffix('\n')?;
        (stdout.len() <= 1024 && stdout.is_ascii()).then(|| Self(stdout.split('\n')))
    }

    fn next(&mut self, key: &str) -> Option<&'a str> {
        let (field, value) = self.0.next()?.split_once('=')?;
        (field == key).then_some(value)
    }

    fn sample<const N: usize>(
        &mut self,
        fields: [&str; N],
    ) -> Option<(std::time::Duration, [u64; N])> {
        let uptime = centiseconds(self.next("uptime")?)?;
        let mut values = [0; N];
        for (value, key) in values.iter_mut().zip(fields) {
            *value = counter(self.next(key)?)?;
        }
        Some((
            std::time::Duration::from_millis(uptime.checked_mul(10)?),
            values,
        ))
    }

    fn finish(mut self, name: &str, title: &str, summary: String) -> Option<HealthCheckSummary> {
        self.0.next().is_none().then(|| HealthCheckSummary {
            label: format!("{name} · {title}"),
            summary,
        })
    }
}

/// A command block can contain several distinct pressure files. Only
/// summarize it if every requested resource has a complete reading.
pub fn summarize_pressure(command: &str, check: &ReviewedCheck) -> Option<PressureSnapshot> {
    pressure::summarize(command, clean_stdout(check)?)
}

/// A single reading can describe current state but cannot measure a delta.
pub fn summarize_snapshot(command: &str, check: &ReviewedCheck) -> Option<(usize, String)> {
    let source = match command {
        MEMINFO => "/proc/meminfo",
        LOADAVG => "/proc/loadavg",
        _ => return None,
    };
    super::snapshots::observation(source, clean_stdout(check)?)
}

/// Only the exact built-in checks have known snapshot boundaries and units.
pub fn summarize(command: &str, check: &ReviewedCheck) -> Option<String> {
    let source = match command {
        CPU => "/proc/stat",
        DISK => "/proc/diskstats",
        MEMORY => "/proc/vmstat",
        INTERFACE => "/proc/net/dev",
        TCP => "/proc/net/snmp",
        _ => return None,
    };
    observation(source, clean_stdout(check)?).map(|reading| reading.value)
}

pub(super) fn observation(source: &str, stdout: &str) -> Option<Observation> {
    if !stdout.ends_with('\n') {
        return None;
    }
    match source {
        "/proc/stat" => cpu::summarize(stdout),
        "/proc/diskstats" => disk::summarize(stdout),
        "/proc/vmstat" => memory::summarize(stdout),
        "/proc/net/dev" => network::interface(stdout).map(|pair| Observation {
            line: Some(pair.last),
            pairs: vec![[pair.first, pair.last]],
            value: pair.description(),
            subject: Some(Subject::Interface(Box::new(pair))),
        }),
        // Each TCP reading has its own header. Columns can move between snapshots.
        "/proc/net/snmp" => network::tcp(stdout)
            .map(|value| Observation::plain(None, value).paired([[1, 3], [2, 4]])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn complete(stdout: &str) -> ReviewedCheck {
        ReviewedCheck {
            collected_unix_ms: 0,
            elapsed_ms: 2000,
            stdout: stdout.into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            partial: false,
            exit_status: Some(0),
        }
    }

    #[test]
    fn pressure_requires_a_clean_successful_capture() {
        let command = "cat /proc/pressure/cpu";
        let ok = || complete("some avg10=1.00 avg60=0.50 avg300=0.13 total=104283\n");
        assert!(summarize_pressure(command, &ok()).is_some());
        for check in [
            ReviewedCheck {
                exit_status: None,
                ..ok()
            },
            ReviewedCheck {
                exit_status: Some(1),
                ..ok()
            },
            ReviewedCheck {
                partial: true,
                ..ok()
            },
            ReviewedCheck {
                stdout_truncated: true,
                ..ok()
            },
            ReviewedCheck {
                stderr_truncated: true,
                ..ok()
            },
            ReviewedCheck {
                stderr: "warning".into(),
                ..ok()
            },
        ] {
            assert!(summarize_pressure(command, &check).is_none());
        }
    }

    #[test]
    fn snapshots_require_exact_commands_and_a_complete_clean_read() {
        for (command, stdout, line) in [
            (LOADAVG, "0.40 0.15 0.20 1/200 379\n", 1),
            (MEMINFO, "MemTotal: 4096 kB\nMemAvailable: 1024 kB\n", 2),
        ] {
            let ok = || complete(stdout);
            assert_eq!(summarize_snapshot(command, &ok()).unwrap().0, line);
            assert!(summarize(command, &ok()).is_none());
            assert!(summarize_snapshot(&format!("{command} | head"), &ok()).is_none());
            for check in [
                complete(stdout.trim_end()),
                ReviewedCheck {
                    exit_status: None,
                    ..ok()
                },
                ReviewedCheck {
                    exit_status: Some(1),
                    ..ok()
                },
                ReviewedCheck {
                    partial: true,
                    ..ok()
                },
                ReviewedCheck {
                    stdout_truncated: true,
                    ..ok()
                },
                ReviewedCheck {
                    stderr_truncated: true,
                    ..ok()
                },
                ReviewedCheck {
                    stderr: "warning".into(),
                    ..ok()
                },
            ] {
                assert!(summarize_snapshot(command, &check).is_none());
            }
        }
    }

    #[test]
    fn triage_and_reviewed_checks_use_the_same_complete_pair() {
        let cases = [
            (
                CPU,
                "/proc/stat",
                "cpu 0 0 0 0 0 0 0 0 0 0\ncpu0 0 0 0 0 0 0 0 0 0 0\n",
                "cpu 1 0 0 1 0 0 0 0 0 0\ncpu0 1 0 0 1 0 0 0 0 0 0\n",
                "CPU busy 50.0%",
            ),
            (
                DISK,
                "/proc/diskstats",
                "8 0 sda 0 0 0 0 0 0 0 0 0 0 0\n",
                "8 0 sda 1 0 8 1 0 0 0 0 0 1 1\n",
                "Read sectors 8",
            ),
            (
                MEMORY,
                "/proc/vmstat",
                "pgpgin 1\npgpgout 2\npswpin 3\npswpout 4\npgmajfault 5\n",
                "pgpgin 1\npgpgout 2\npswpin 3\npswpout 4\npgmajfault 7\n",
                "Major faults 2",
            ),
            (
                INTERFACE,
                "/proc/net/dev",
                concat!(
                    "Inter-| Receive | Transmit\n",
                    "face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n",
                    "eth0: 1 0 0 0 0 0 0 0 1 0 0 0 0 0 0 0\n",
                ),
                concat!(
                    "Inter-| Receive | Transmit\n",
                    "face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n",
                    "eth0: 9 0 0 0 0 0 0 0 1 0 0 0 0 0 0 0\n",
                ),
                "RX 8 B",
            ),
            (
                TCP,
                "/proc/net/snmp",
                "Tcp: InSegs OutSegs RetransSegs InErrs\nTcp: 1 2 3 4\n",
                "Tcp: InSegs OutSegs RetransSegs InErrs\nTcp: 5 6 7 8\n",
                "Retransmitted 4",
            ),
        ];
        for (command, source, first, last, expected) in cases {
            let text = format!("{first}{last}");
            let summary = observation(source, &text).unwrap().value;
            assert!(summary.contains(expected));
            assert_eq!(summarize(command, &complete(&text)), Some(summary));
            assert!(observation(source, first).is_none());
            assert!(observation(source, text.trim_end()).is_none());
            assert!(observation(source, &text.repeat(2)).is_none());
            assert!(observation(command, &text).is_none());
            assert!(summarize(source, &complete(&text)).is_none());
        }
    }
}
