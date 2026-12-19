//! Summaries for the two built-in checks of a selected Linux block device.
use super::{Fields, HealthCheckSummary, ReviewedCheck, counter};
use crate::{
    diagnostic_text::bytes,
    ssh::health::{BlockIoUsage, NamedBlockDevice, comparable_interval},
};

pub fn summarize_block_check(command: &str, check: &ReviewedCheck) -> Option<HealthCheckSummary> {
    let (name, header) = command
        .strip_prefix("/bin/sh -c '# Block device ")?
        .split_once(" (")?;
    let (number, sequence) = header.split_once(") sequence ")?;
    let (major, minor) = number.split_once(':')?;
    let device = NamedBlockDevice::new(
        name,
        (major.parse().ok()?, minor.parse().ok()?),
        sequence.split_once(" - ")?.0.parse().ok()?,
    )?;
    let [settings, counters] = device.scratchpad_checks();
    let mut fields = Fields::new(check)?;
    let (title, summary) = if command == settings {
        ("Queue settings", queue(&mut fields)?)
    } else if command == counters {
        ("I/O counters", activity(&mut fields)?)
    } else {
        return None;
    };
    fields.finish(name, title, summary)
}

fn queue(fields: &mut Fields<'_>) -> Option<String> {
    let size = match fields.next("size")? {
        "unavailable" => "unavailable".into(),
        n => bytes(counter(n)?.checked_mul(512)?),
    };
    let access = match fields.next("ro")? {
        "0" => "read-write",
        "1" => "read-only",
        "unavailable" => "access unavailable",
        _ => return None,
    };
    let block_size = |value: &str| match value {
        "unavailable" => Some(value.to_owned()),
        n => {
            let size = u32::try_from(counter(n)?).ok()?;
            (size >= 512 && size.is_power_of_two()).then(|| bytes(size.into()))
        }
    };
    let logical = block_size(fields.next("logical_block_size")?)?;
    let physical = block_size(fields.next("physical_block_size")?)?;
    let rotation = match fields.next("rotational")? {
        "0" => "non-rotational",
        "1" => "rotational",
        "unavailable" => "rotation unavailable",
        _ => return None,
    };
    let ahead = match fields.next("read_ahead_kb")? {
        "unavailable" => "unavailable".into(),
        value => bytes(counter(value)?.checked_mul(1024)?),
    };
    Some(format!(
        "Size {size} · {access} · {rotation} · Logical block {logical} · Physical block {physical} · Read ahead {ahead}"
    ))
}

fn activity(fields: &mut Fields<'_>) -> Option<String> {
    let keys = [
        "reads",
        "read_sectors",
        "read_ms",
        "writes",
        "write_sectors",
        "write_ms",
        "in_flight",
        "busy_ms",
        "weighted_ms",
    ];
    let (start, before) = fields.sample(keys)?;
    let (end, after) = fields.sample(keys)?;
    let elapsed = comparable_interval(end, start)?;
    let (io, active) = BlockIoUsage::from_sysfs_pair(before, after, elapsed)?;
    Some(format!(
        "Disk I/O over {:.2} s · Read {}/s · Write {}/s · {}% busy · In flight {active} · {}",
        elapsed.as_secs_f64(),
        bytes(io.read_bytes_per_second),
        bytes(io.write_bytes_per_second),
        io.busy_percent,
        io.timing.summary(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::triage::intervals::tests::complete;

    const SETTINGS: &str = "size=2097152\nro=0\nlogical_block_size=512\nphysical_block_size=4096\nrotational=0\nread_ahead_kb=128\n";
    const FIRST: &str = "uptime=100.25\nreads=20\nread_sectors=100\nread_ms=90\nwrites=5\nwrite_sectors=200\nwrite_ms=50\nin_flight=7\nbusy_ms=8000\nweighted_ms=10000\n";
    const SECOND: &str = "uptime=101.50\nreads=22\nread_sectors=110\nread_ms=95\nwrites=9\nwrite_sectors=220\nwrite_ms=62\nin_flight=2\nbusy_ms=8750\nweighted_ms=13125\n";

    fn commands() -> [String; 2] {
        NamedBlockDevice::new("nvme0n1p1", (259, 1), 7319)
            .unwrap()
            .scratchpad_checks()
    }

    #[test]
    fn the_queue_summary_keeps_device_identity_in_the_local_label() {
        let [command, _] = commands();
        let reading = summarize_block_check(&command, &complete(SETTINGS)).unwrap();
        assert_eq!(reading.label, "nvme0n1p1 · Queue settings");
        assert_eq!(
            reading.summary,
            "Size 1.0 GiB · read-write · non-rotational · Logical block 512 B · Physical block 4.0 KiB · Read ahead 128.0 KiB"
        );
        let output = SETTINGS
            .replace("ro=0", "ro=1")
            .replace("rotational=0", "rotational=unavailable")
            .replace("512", "unavailable");
        let summary = summarize_block_check(&command, &complete(&output))
            .unwrap()
            .summary;
        assert!(summary.contains("read-only · rotation unavailable · Logical block unavailable"));
        for bad in [
            SETTINGS.replace("512", "513"),
            SETTINGS.replace("ro=0", "ro=2"),
            SETTINGS.replace("4096", "private"),
            SETTINGS.replace("2097152", "18446744073709551615"),
            SETTINGS.replace("read_ahead_kb", "physical_block_size"),
        ] {
            assert!(summarize_block_check(&command, &complete(&bad)).is_none());
        }
    }

    #[test]
    fn reports_measured_rates_and_waits_even_when_requests_in_flight_fall() {
        let [_, command] = commands();
        let reading =
            summarize_block_check(&command, &complete(&format!("{FIRST}{SECOND}"))).unwrap();
        assert_eq!(reading.label, "nvme0n1p1 · I/O counters");
        assert_eq!(
            reading.summary,
            "Disk I/O over 1.25 s · Read 4.0 KiB/s · Write 8.0 KiB/s · 60% busy · In flight 2 · Read wait 2.500 ms · Write wait 3.000 ms · Avg queue 2.500"
        );
        let idle = format!(
            "{FIRST}{}",
            FIRST
                .replace("100.25", "101.25")
                .replace("in_flight=7", "in_flight=0")
        );
        let summary = summarize_block_check(&command, &complete(&idle))
            .unwrap()
            .summary;
        assert!(summary.contains("Read 0 B/s · Write 0 B/s · 0% busy"));
        assert!(summary.contains("Read wait — · Write wait — · Avg queue 0.000"));
        let no_wait = format!("{FIRST}{}", SECOND.replace("read_ms=95", "read_ms=90"));
        assert!(
            summarize_block_check(&command, &complete(&no_wait))
                .unwrap()
                .summary
                .contains("Read wait 0.000 ms")
        );
    }

    #[test]
    fn resets_and_invalid_intervals_keep_the_raw_result_only() {
        let [_, command] = commands();
        for bad in [
            SECOND.replace("101.50", "100.25"),
            SECOND.replace("101.50", "131.25"),
            SECOND.replace("101.50", "80.25"),
            SECOND.replace("in_flight=2", "in_flight=4294967296"),
            SECOND.replace("read_sectors=110", "read_sectors=99"),
            SECOND.replace("reads=22", "reads=19"),
            SECOND.replace("write_ms=62", "write_ms=49"),
            SECOND.replace("weighted_ms=13125", "weighted_ms=9999"),
            SECOND.replace("busy_ms=8750", "busy_ms=0"),
        ] {
            assert!(summarize_block_check(&command, &complete(&format!("{FIRST}{bad}"))).is_none());
        }
    }

    #[test]
    fn requires_clean_complete_output_and_the_unmodified_command() {
        let [queue, counters] = commands();
        for (command, output) in [
            (queue, SETTINGS.into()),
            (counters, format!("{FIRST}{SECOND}")),
        ] {
            let mut check = complete(&output);
            for changed in [
                command.replace("cat dev", "echo 259:1"),
                command.replacen("7319", "7320", 1),
                format!("{command} "),
            ] {
                assert!(summarize_block_check(&changed, &check).is_none());
            }
            for bad in [
                output.trim_end().to_owned(),
                format!("{output}name=private\n"),
                output.replacen('=', "==", 1),
            ] {
                assert!(summarize_block_check(&command, &complete(&bad)).is_none());
            }
            check.exit_status = Some(82);
            assert!(summarize_block_check(&command, &check).is_none());
            check.exit_status = Some(0);
            check.stdout_truncated = true;
            assert!(summarize_block_check(&command, &check).is_none());
            check.stdout_truncated = false;
            check.stderr = "warning".into();
            assert!(summarize_block_check(&command, &check).is_none());
        }
    }
}
