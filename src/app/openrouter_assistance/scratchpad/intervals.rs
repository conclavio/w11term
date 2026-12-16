//! Recognize only the exact paired checks built by the scratchpad. A single
//! editable observation goes into the result, ahead of both original streams.
use super::ReviewedCheck;

mod cpu;

pub(super) const CPU: &str = "grep '^cpu' /proc/stat && sleep 2 && grep '^cpu' /proc/stat";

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
        _ => None,
    }
}
