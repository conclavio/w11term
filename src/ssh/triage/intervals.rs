//! Derive observations only from complete, paired Linux counter snapshots.
//! The capture worker and scratchpad both preserve the raw lines used here.
use super::reviewed::ReviewedCheck;

mod cpu;
mod disk;
mod memory;
mod network;
pub mod process;

pub const CPU: &str = "grep '^cpu' /proc/stat && sleep 2 && grep '^cpu' /proc/stat";
pub const DISK: &str = "cat /proc/diskstats && sleep 2 && cat /proc/diskstats";
pub const MEMORY: &str = "grep -E '^(pswpin|pswpout|pgmajfault|pgpgin|pgpgout) ' /proc/vmstat && sleep 2 && grep -E '^(pswpin|pswpout|pgmajfault|pgpgin|pgpgout) ' /proc/vmstat";
pub const INTERFACE: &str = "cat /proc/net/dev && sleep 2 && cat /proc/net/dev";
pub const TCP: &str = "grep '^Tcp:' /proc/net/snmp && sleep 2 && grep '^Tcp:' /proc/net/snmp";

fn counter(value: &str) -> Option<u64> {
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

/// Only the exact built-in checks have known snapshot boundaries and units.
pub fn summarize(command: &str, check: &ReviewedCheck) -> Option<String> {
    if check.exit_status != Some(0)
        || check.partial
        || check.stdout_truncated
        || check.stderr_truncated
        || !check.stderr.is_empty()
    {
        return None;
    }
    let source = match command {
        CPU => "/proc/stat",
        DISK => "/proc/diskstats",
        MEMORY => "/proc/vmstat",
        INTERFACE => "/proc/net/dev",
        TCP => "/proc/net/snmp",
        _ => return None,
    };
    observation(source, &check.stdout)
}

pub(super) fn observation(source: &str, stdout: &str) -> Option<String> {
    if !stdout.ends_with('\n') {
        return None;
    }
    match source {
        "/proc/stat" => cpu::summarize(stdout),
        "/proc/diskstats" => disk::summarize(stdout),
        "/proc/vmstat" => memory::summarize(stdout),
        "/proc/net/dev" => network::interface(stdout),
        "/proc/net/snmp" => network::tcp(stdout),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(stdout: &str) -> ReviewedCheck {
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
            let summary = observation(source, &text).unwrap();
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
