//! Recognize only the exact paired checks built by the scratchpad. A single
//! editable observation goes into the result, ahead of both original streams.
use super::ReviewedCheck;

mod cpu;
mod disk;
mod memory;
mod network;

pub(super) const CPU: &str = "grep '^cpu' /proc/stat && sleep 2 && grep '^cpu' /proc/stat";
pub(super) const DISK: &str = "cat /proc/diskstats && sleep 2 && cat /proc/diskstats";
pub(super) const MEMORY: &str = "grep -E '^(pswpin|pswpout|pgmajfault|pgpgin|pgpgout) ' /proc/vmstat && sleep 2 && grep -E '^(pswpin|pswpout|pgmajfault|pgpgin|pgpgout) ' /proc/vmstat";
pub(super) const INTERFACE: &str = "cat /proc/net/dev && sleep 2 && cat /proc/net/dev";
pub(super) const TCP: &str =
    "grep '^Tcp:' /proc/net/snmp && sleep 2 && grep '^Tcp:' /proc/net/snmp";

fn counter(value: &str) -> Option<u64> {
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

pub(super) fn summarize(command: &str, check: &ReviewedCheck) -> Option<String> {
    if check.exit_status != Some(0)
        || check.partial
        || check.stdout_truncated
        || check.stderr_truncated
        || !check.stderr.is_empty()
        || !check.stdout.ends_with('\n')
    {
        return None;
    }
    match command {
        CPU => cpu::summarize(&check.stdout),
        DISK => disk::summarize(&check.stdout),
        MEMORY => memory::summarize(&check.stdout),
        INTERFACE => network::interface(&check.stdout),
        TCP => network::tcp(&check.stdout),
        _ => None,
    }
}
