use anyhow::{Context, Result, bail, ensure};
use std::{collections::HashSet, path};
use w11term::control::{Request, WaitForSshHealth};
use w11term::ssh::health::{
    DiskUnit,
    spike::{parse_activity_limit, parse_free_limit, parse_rate_limit, parse_wait_limit},
};

pub(super) const VERB: &str = "wait-for-ssh-health";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] wait-for-ssh-health --pane ID [--connection-generation N] ",
    "--metric METRIC [--mount PATH | --interface NAME | --device NAME] [--at-least THRESHOLD | --at-most AMOUNT] [--consecutive N] [--timeout SECONDS] [--output-file PATH [--processes] [--process-io]]\n",
    "  --consecutive N requires N matching samples in a row, about 5 s apart (default 1). Timeout defaults to 30 seconds.\n",
    "  With a file, --processes samples processes on every probe. --process-io also collects storage counters.\n",
    "  cpu, core, ram, swap, root, root-inodes, mount, mount-inodes require whole percentages (1-100).\n",
    "  ram-available waits for available RAM at or below --at-most AMOUNT (whole bytes or binary units, e.g. 1GiB).\n",
    "  swap-in, swap-out (pages/s) and major-page-faults (faults/s) require --at-least RATE (positive, up to three decimal places, e.g. 0.2).\n",
    "  disk-busy checks the busiest block device each interval (1-100 whole percent). Use --device NAME to follow one Linux device, e.g. vda.\n",
    "  disk-read-wait and disk-write-wait check the average wait per completed request. Use --device NAME and --at-least in milliseconds, e.g. 2.125ms.\n",
    "  root checks disk space on /. root-inodes checks inode usage on / (100 means none free).\n",
    "  All mount metrics require --mount with the exact Linux mount path. Use --at-least for mount and mount-inodes usage.\n",
    "  mount-free waits for available bytes at or below --at-most AMOUNT (whole bytes or binary units KiB through EiB, e.g. 5GiB).\n",
    "  mount-free-inodes waits for --at-most COUNT free inodes. Use 0 with either free metric to wait for exhaustion.\n",
    "  cpu-some, memory-some, memory-full, io-some, io-full use 10 s PSI (0.01-100).\n",
    "  network-rx and network-tx require --interface NAME and --at-least RATE in bytes per second (positive whole bytes or binary units, e.g. 10MiB).\n",
    "  oom waits for a new OOM kill. packet-problems requires --interface NAME and waits for a new RX or TX error or drop.\n",
    "  Omit thresholds and --consecutive for oom and packet-problems."
);

fn basis_points(input: &str) -> Result<u16> {
    let value = input.strip_suffix('%').unwrap_or(input);
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    ensure!(
        !whole.is_empty()
            && whole.bytes().all(|b| b.is_ascii_digit())
            && !value.ends_with('.')
            && fraction.len() <= 2
            && fraction.bytes().all(|b| b.is_ascii_digit()),
        "Provide --at-least as a percentage with at most two decimal places"
    );
    format!("{whole}{fraction:0<2}")
        .parse()
        .context("Percentage is too large")
}

pub(super) fn parse(
    mut args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
) -> Result<Request> {
    let mut seen = HashSet::new();
    let mut connection_generation = None;
    let mut metric = None;
    let mut mount = None;
    let mut interface = None;
    let mut device = None;
    let mut at_least = None;
    let mut at_most = None;
    let mut consecutive = None;
    let mut processes = false;
    let mut process_io = false;
    let mut timeout_seconds = 30;
    let mut output_file = None;
    while let Some(flag) = args.next() {
        ensure!(seen.insert(flag.clone()), "Specify {flag} only once");
        let mut value = || {
            args.next()
                .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--pane" => {
                ensure!(pane.is_none(), "Specify --pane only once");
                pane = Some(value()?.parse().context("Invalid --pane")?);
            }
            "--connection-generation" => {
                connection_generation =
                    Some(value()?.parse().context("Invalid connection generation")?);
            }
            "--metric" => metric = Some(value()?),
            "--mount" => mount = Some(value()?),
            "--interface" => interface = Some(value()?),
            "--device" => device = Some(value()?),
            "--processes" => processes = true,
            "--process-io" => process_io = true,
            "--at-least" => at_least = Some(value()?),
            "--at-most" => at_most = Some(value()?),
            "--consecutive" => {
                consecutive = Some(
                    value()?
                        .parse()
                        .context("--consecutive requires a positive integer")?,
                )
            }
            "--timeout" => {
                timeout_seconds = value()?.parse().context("--timeout requires seconds")?
            }
            "--output-file" => output_file = Some(path::absolute(value()?)?),
            _ => bail!("Unknown option {flag} for {VERB}"),
        }
    }
    let metric = metric.context("Provide --metric")?;
    // The metric determines which units are legal, regardless of flag order.
    let mut limit_basis_points = None;
    let mut limit_bytes_per_second = None;
    let mut limit_micros = None;
    let mut limit_thousandths = None;
    if let Some(text) = at_least.as_deref() {
        match metric.as_str() {
            "swap-in" | "swap-out" | "major-page-faults" => {
                limit_thousandths =
                    Some(parse_activity_limit(text).context("Invalid --at-least activity rate")?);
            }
            "network-rx" | "network-tx" => {
                limit_bytes_per_second =
                    Some(parse_rate_limit(text).context("Invalid --at-least rate")?);
            }
            "disk-read-wait" | "disk-write-wait" => {
                limit_micros =
                    Some(parse_wait_limit(text).context("Invalid --at-least wait time")?);
            }
            _ => limit_basis_points = Some(basis_points(text)?),
        }
    }
    let at_most = if let Some(text) = at_most {
        let unit = match metric.as_str() {
            "ram-available" | "mount-free" => DiskUnit::Space,
            "mount-free-inodes" => DiskUnit::Inodes,
            _ => {
                bail!("--at-most requires --metric ram-available, mount-free or mount-free-inodes")
            }
        };
        Some(parse_free_limit(unit, &text).context("Invalid --at-most")?)
    } else {
        None
    };
    let request = WaitForSshHealth {
        pane: pane.context("Provide --pane ID")?,
        connection_generation,
        metric,
        mount,
        interface,
        device,
        limit_basis_points,
        limit_bytes_per_second,
        limit_micros,
        limit_thousandths,
        at_most,
        consecutive,
        processes,
        process_io,
        timeout_seconds,
        output_file,
    };
    request.validate()?;
    Ok(Request::WaitForSshHealth(request))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pressure_wait_uses_exact_hundredths_on_the_pipe() -> Result<()> {
        let invocation = crate::parse_invocation(
            [
                "--pid",
                "17",
                VERB,
                "--pane",
                "9",
                "--connection-generation",
                "2",
                "--metric",
                "io-full",
                "--at-least",
                "0.5%",
                "--timeout",
                "80",
            ]
            .map(String::from),
        )?;
        assert_eq!(invocation.pid, Some(17));
        assert_eq!(
            serde_json::to_value(invocation.request)?,
            json!({
                "verb": VERB, "pane": 9, "connection_generation": 2, "metric": "io-full",
                "limit_basis_points": 50, "timeout_seconds": 80
            })
        );
        assert_eq!(basis_points("0.01")?, 1);
        assert_eq!(basis_points("100")?, 10000);
        for bad in [
            "-1", "NaN", "1e2", "0.001", "1.", ".5", "10%%", "1. 0", "99999",
        ] {
            assert!(basis_points(bad).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn consecutive_waits_allow_time_for_the_baseline_and_validate_pipe_requests() -> Result<()> {
        let wait = |args: &str| parse(args.split_whitespace().map(String::from), Some(1));
        let request = wait("--metric ram --at-least 1 --consecutive 3 --timeout 11")?;
        assert_eq!(serde_json::to_value(request)?["consecutive"], 3);
        for invalid in [
            "--metric ram --at-least 1 --consecutive 3 --timeout 10",
            "--metric core --at-least 1 --consecutive 3 --timeout 15",
            "--metric oom --consecutive 2",
            "--metric ram --at-least 25 --consecutive 0",
            "--metric ram --at-least 25 --consecutive 2 --consecutive 2",
            "--metric ram --at-least 25 --consecutive 1.5",
        ] {
            assert!(wait(invalid).is_err(), "{invalid}");
        }
        let mut pipe: WaitForSshHealth = serde_json::from_value(json!({
            "pane": 1, "metric": "cpu", "limit_basis_points": 5000, "consecutive": 3, "timeout_seconds": 16
        }))?;
        pipe.validate()?;
        for count in [0, 4, u16::MAX] {
            pipe.consecutive = Some(count);
            assert!(pipe.validate().is_err());
        }
        Ok(())
    }

    #[test]
    fn disk_busy_waits_send_whole_percentages_and_an_optional_kernel_name() -> Result<()> {
        let wait = |args: &str| parse(args.split_whitespace().map(String::from), Some(4));
        assert_eq!(
            serde_json::to_value(wait("--metric disk-busy --at-least 100")?)?,
            json!({
                "verb": VERB, "pane": 4, "metric": "disk-busy",
                "limit_basis_points": 10000, "timeout_seconds": 30
            })
        );
        let selected =
            wait("--device vda --metric disk-busy --at-least 75% --consecutive 3 --timeout 16")?;
        assert_eq!(
            serde_json::to_value(selected)?,
            json!({
                "verb": VERB, "pane": 4, "metric": "disk-busy", "device": "vda",
                "limit_basis_points": 7500, "consecutive": 3, "timeout_seconds": 16
            })
        );
        for invalid in [
            "--metric disk-busy",
            "--metric disk-busy --at-least 0",
            "--metric disk-busy --at-least 101",
            "--metric disk-busy --at-least 75.5",
            "--metric disk-busy --at-least 10MiB",
            "--metric disk-busy --at-least 50 --at-most 5",
            "--metric disk-busy --at-least 50 --interface eth0",
            "--metric disk-busy --at-least 50 --device vda --mount /",
            "--metric disk-busy --at-least 50 --device vda --device vdb",
            "--metric disk-busy --at-least 50 --device",
            "--metric disk-busy --at-least 50 --device /dev/vda",
            "--metric disk-busy --at-least 50 --consecutive 3 --timeout 15",
            "--metric disk-busy --at-least 50 --device vda --consecutive 3 --timeout 15",
            "--metric root --at-least 50 --device vda",
        ] {
            assert!(wait(invalid).is_err(), "{invalid}");
        }
        Ok(())
    }

    #[test]
    fn disk_waits_convert_milliseconds_and_require_time_for_a_baseline() -> Result<()> {
        let wait = |args: &str| parse(args.split_whitespace().map(String::from), Some(4));
        for (metric, threshold, micros) in [
            ("disk-read-wait", "2.125ms", 2125),
            ("disk-write-wait", "10", 10000),
        ] {
            let args =
                format!("--at-least {threshold} --device vda --metric {metric} --consecutive 3");
            let request = wait(&format!("{args} --timeout 16"))?;
            assert_eq!(
                serde_json::to_value(request)?,
                json!({
                    "verb": VERB, "pane": 4, "metric": metric, "device": "vda",
                    "limit_micros": micros, "consecutive": 3, "timeout_seconds": 16
                })
            );
            assert!(wait(&format!("{args} --timeout 15")).is_err());
        }
        for invalid in [
            "--metric disk-read-wait --at-least 10",
            "--metric disk-write-wait --device vda",
            "--metric disk-read-wait --device vda --at-least 0",
            "--metric disk-read-wait --device vda --at-least 10%",
            "--metric disk-write-wait --device vda --at-least 10MiB",
            "--metric disk-write-wait --device vda --at-least 0.0001ms",
            "--metric disk-read-wait --device vda --at-least 1 --at-most 2",
        ] {
            assert!(wait(invalid).is_err(), "{invalid}");
        }
        Ok(())
    }

    #[test]
    fn throughput_waits_use_bytes_per_second_and_allow_flags_in_either_order() -> Result<()> {
        for (metric, input, expected) in [
            ("network-rx", "10MiB", 10_u64 << 20),
            ("network-tx", "10 MiB/s", 10_u64 << 20),
            ("network-tx", "11", 11),
            ("network-rx", "18446744073709551615", u64::MAX),
        ] {
            let invocation = crate::parse_invocation(
                [
                    VERB,
                    "--pane",
                    "9",
                    "--at-least",
                    input,
                    "--metric",
                    metric,
                    "--interface",
                    "Bond0.42",
                    "--consecutive",
                    "3",
                    "--timeout",
                    "16",
                ]
                .map(String::from),
            )?;
            let request = serde_json::to_value(invocation.request)?;
            assert_eq!(
                request,
                json!({
                    "verb": VERB, "pane": 9, "metric": metric, "interface": "Bond0.42",
                    "limit_bytes_per_second": expected, "consecutive": 3, "timeout_seconds": 16
                })
            );
            let Request::WaitForSshHealth(wait) = serde_json::from_value(request)? else {
                unreachable!()
            };
            wait.validate()?;
        }
        let wait = |args: &str| parse(args.split_whitespace().map(String::from), Some(1));
        wait("--metric network-rx --interface eth0 --at-least 1KiB")?;
        for invalid in [
            "--metric network-rx --at-least 10MiB",
            "--metric network-tx --interface eth0",
            "--metric network-tx --interface eth0 --at-least 0",
            "--metric network-rx --interface eth0 --at-least 10%",
            "--metric network-rx --interface eth0 --at-least 16EiB",
            "--metric network-rx --interface eth0 --at-least 1.5MiB",
            "--metric network-rx --interface eth0 --at-least 2 --at-most 5",
            "--metric network-rx --interface eth0 --at-least 2 --at-least 3",
            "--metric network-tx --interface eth0 --at-least 1 --consecutive 3 --timeout 15",
            "--metric cpu --at-least 1KiB",
        ] {
            assert!(wait(invalid).is_err(), "{invalid}");
        }
        Ok(())
    }

    #[test]
    fn pipe_throughput_waits_require_one_rate_and_one_valid_interface() -> Result<()> {
        let mut request: WaitForSshHealth = serde_json::from_value(json!({
            "pane": 4, "metric": "network-rx", "interface": "eth0", "limit_bytes_per_second": 1
        }))?;
        request.validate()?;
        for invalid in [
            json!({"interface": null}),
            json!({"interface": "/eth0"}),
            json!({"mount": "/"}),
            json!({"limit_bytes_per_second": 0}),
            json!({"limit_bytes_per_second": null}),
            json!({"limit_basis_points": 100}),
            json!({"at_most": 0}),
            json!({"metric": "packet-problems"}),
            json!({"metric": "oom", "interface": null}),
            json!({"metric": "cpu", "interface": null, "limit_basis_points": 100}),
            json!({"metric": "mount-free", "interface": null, "mount": "/", "at_most": 0}),
        ] {
            let mut modified = serde_json::to_value(&request)?;
            modified
                .as_object_mut()
                .unwrap()
                .extend(invalid.as_object().unwrap().clone());
            let wait: WaitForSshHealth = serde_json::from_value(modified)?;
            assert!(wait.validate().is_err(), "{invalid}");
        }
        request.metric = "network-tx".into();
        request.consecutive = Some(3);
        request.timeout_seconds = 15;
        assert!(request.validate().is_err());
        request.timeout_seconds = 16;
        request.validate()
    }

    #[test]
    fn packet_waits_send_the_exact_interface_and_reject_unrelated_options() -> Result<()> {
        let invocation = crate::parse_invocation(
            [
                VERB,
                "--pane",
                "9",
                "--interface",
                "Bond0.42",
                "--metric",
                "packet-problems",
                "--connection-generation",
                "7",
            ]
            .map(String::from),
        )?;
        assert_eq!(
            serde_json::to_value(invocation.request)?,
            json!({
                "verb": VERB, "pane": 9, "metric": "packet-problems",
                "interface": "Bond0.42", "connection_generation": 7, "timeout_seconds": 30
            })
        );
        for args in [
            "--metric packet-problems",
            "--metric packet-problems --interface",
            "--metric packet-problems --interface eth0 --interface eth1",
            "--metric packet-problems --interface eth0 --at-least 1",
            "--metric packet-problems --interface eth0 --at-most 0",
            "--metric packet-problems --interface eth0 --consecutive 2",
            "--metric packet-problems --interface eth0 --mount /",
            "--metric packet-problems --interface /sys/class/net",
            "--metric ram --at-least 50 --interface eth0",
            "--metric oom --interface eth0",
            "--metric mount --mount / --at-least 50 --interface eth0",
        ] {
            assert!(
                parse(args.split_whitespace().map(String::from), Some(2)).is_err(),
                "{args}"
            );
        }
        Ok(())
    }

    #[test]
    fn pipe_packet_waits_validate_names_and_event_options_without_the_cli() -> Result<()> {
        let Request::WaitForSshHealth(mut wait) = serde_json::from_value(json!({
            "verb": VERB, "pane": 2, "metric": "packet-problems"
        }))?
        else {
            unreachable!()
        };
        assert!(wait.validate().is_err());
        for name in [
            "",
            ".",
            "..",
            "/eth0",
            "eth0:1",
            "eth 0",
            "eth\t0",
            "eth\0",
            "eth\u{7f}",
            "abcdefghijklmnop",
            "雪雪雪雪雪a",
        ] {
            wait.interface = Some(name.into());
            assert!(wait.validate().is_err(), "{name:?}");
        }
        for name in ["any", "42", "lo", "雪雪雪雪雪", "abcdefghijklmno"] {
            wait.interface = Some(name.into());
            wait.validate()?;
        }
        wait.consecutive = Some(1);
        wait.validate()?;
        for count in [0, 2] {
            wait.consecutive = Some(count);
            assert!(wait.validate().is_err());
        }
        wait.consecutive = None;
        wait.limit_basis_points = Some(0);
        assert!(wait.validate().is_err());
        wait.limit_basis_points = None;
        wait.at_most = Some(0);
        assert!(wait.validate().is_err());
        wait.at_most = None;
        wait.mount = Some("/".into());
        assert!(wait.validate().is_err());
        wait.mount = None;
        wait.metric = "oom".into();
        assert!(wait.validate().is_err());
        Ok(())
    }

    #[test]
    fn process_details_require_an_explicit_snapshot_destination() -> Result<()> {
        for flag in ["--processes", "--process-io"] {
            let args = ["--metric", "oom", flag];
            assert!(parse(args.map(String::from).into_iter(), Some(3)).is_err());
            let Request::WaitForSshHealth(wait) = parse(
                args.into_iter()
                    .chain(["--output-file", "hit.json"])
                    .map(String::from),
                Some(3),
            )?
            else {
                unreachable!()
            };
            assert_eq!(wait.processes, flag == "--processes");
            assert_eq!(wait.process_io, flag == "--process-io");
            assert_eq!(wait.output_file, Some(path::absolute("hit.json")?));
        }
        let request: WaitForSshHealth = serde_json::from_value(json!({
            "pane":3,"metric":"oom","process_io":true
        }))?;
        assert!(request.validate().is_err());
        Ok(())
    }

    #[test]
    fn mount_waits_preserve_exact_linux_paths_on_the_pipe() -> Result<()> {
        for (metric, path) in [
            ("mount", "/"),
            ("mount-inodes", "/data archive/日本語"),
            ("mount", r"/dev/backup\jobs $HOME"),
        ] {
            let invocation = crate::parse_invocation(
                [
                    VERB,
                    "--pane",
                    "9",
                    "--mount",
                    path,
                    "--metric",
                    metric,
                    "--at-least",
                    "95%",
                    "--consecutive",
                    "2",
                ]
                .map(String::from),
            )?;
            assert_eq!(
                serde_json::to_value(invocation.request)?,
                json!({
                    "verb": VERB, "pane": 9, "metric": metric, "mount": path,
                    "limit_basis_points": 9500, "consecutive": 2, "timeout_seconds": 30
                })
            );
        }
        Ok(())
    }

    #[test]
    fn memory_activity_waits_send_exact_thousandths_without_a_target() -> Result<()> {
        let wait = |args: &str| parse(args.split_whitespace().map(String::from), Some(4));
        for (metric, input, limit) in [
            ("swap-in", "0.2", 200),
            ("swap-out", "0.001", 1),
            ("major-page-faults", "123.045", 123045),
        ] {
            let request = wait(&format!(
                "--at-least {input} --metric {metric} --consecutive 3 --timeout 16"
            ))?;
            assert_eq!(
                serde_json::to_value(request)?,
                json!({
                    "verb": VERB, "pane": 4, "metric": metric, "limit_thousandths": limit,
                    "consecutive": 3, "timeout_seconds": 16
                })
            );
        }
        for invalid in [
            "--metric swap-in",
            "--metric swap-out --at-least 0",
            "--metric major-page-faults --at-least -1",
            "--metric swap-in --at-least 0.0001",
            "--metric swap-out --at-least 1%",
            "--metric major-page-faults --at-least 1KiB",
            "--metric swap-in --at-least 1 --at-most 0",
            "--metric swap-in --at-least 1 --interface eth0",
            "--metric swap-out --at-least 1 --mount /",
            "--metric major-page-faults --at-least 1 --device vda",
            "--metric swap-in --at-least 0.2 --consecutive 3 --timeout 15",
        ] {
            assert!(wait(invalid).is_err(), "{invalid}");
        }
        Ok(())
    }

    #[test]
    fn available_ram_waits_send_exact_bytes_without_a_target() -> Result<()> {
        let wait = |args: &str| parse(args.split_whitespace().map(String::from), Some(4));
        for (input, bytes) in [
            ("0", 0),
            ("1025", 1025),
            ("1GiB", 1u64 << 30),
            ("18446744073709551615", u64::MAX),
        ] {
            let request = wait(&format!("--at-most {input} --metric ram-available"))?;
            assert_eq!(
                serde_json::to_value(request)?,
                json!({
                    "verb": VERB, "pane": 4, "metric": "ram-available",
                    "at_most": bytes, "timeout_seconds": 30
                })
            );
        }
        for invalid in [
            "--metric ram-available",
            "--metric ram-available --at-least 50",
            "--metric ram-available --at-most 1GiB --at-least 50",
            "--metric ram-available --at-most 0 --at-most 1",
            "--metric ram-available --at-most -1",
            "--metric ram-available --at-most 1.5GiB",
            "--metric ram-available --at-most 16EiB",
            "--metric ram-available --at-most 10%",
            "--metric ram-available --at-most 1GiB --mount /",
            "--metric ram-available --at-most 1GiB --device vda",
            "--metric ram-available --at-most 1GiB --interface eth0",
        ] {
            assert!(wait(invalid).is_err(), "{invalid}");
        }
        Ok(())
    }

    #[test]
    fn free_mount_waits_convert_binary_units_and_keep_exact_counts() -> Result<()> {
        for (metric, input, amount) in [
            ("mount-free", "5GiB", 5u64 << 30),
            ("mount-free", "1 KiB", 1024),
            ("mount-free", "1EiB", 1u64 << 60),
            ("mount-free", "4097", 4097),
            ("mount-free", "0", 0),
            ("mount-free-inodes", "0", 0),
            ("mount-free-inodes", "18446744073709551615", u64::MAX),
        ] {
            let invocation = crate::parse_invocation(
                [
                    VERB,
                    "--pane",
                    "9",
                    "--at-most",
                    input,
                    "--mount",
                    "/data archive",
                    "--metric",
                    metric,
                    "--consecutive",
                    "2",
                ]
                .map(String::from),
            )?;
            let request = serde_json::to_value(invocation.request)?;
            assert_eq!(
                request,
                json!({
                    "verb": VERB, "pane": 9, "metric": metric, "mount": "/data archive",
                    "at_most": amount, "consecutive": 2, "timeout_seconds": 30
                })
            );
            let Request::WaitForSshHealth(wait) = serde_json::from_value(request)? else {
                unreachable!()
            };
            wait.validate()?;
        }
        Ok(())
    }

    #[test]
    fn both_clients_require_one_limit_in_the_correct_units() -> Result<()> {
        for args in [
            "--metric mount-free --at-most 0",
            "--metric mount-free --mount /var",
            "--metric mount-free --mount /var --at-least 10",
            "--metric mount-free --mount /var --at-most 0 --at-least 10",
            "--metric mount-free --mount /var --at-most 0 --at-most 1",
            "--metric mount-free --mount /var --at-most 16EiB",
            "--metric mount-free --mount /var --at-most 10%",
            "--metric mount-free-inodes --mount /var --at-most -1",
            "--metric mount-free-inodes --mount /var --at-most 1KiB",
            "--metric mount-free-inodes --mount /var --at-most 0.5",
            "--metric mount --mount /var --at-most 10",
            "--metric ram --at-most 1",
            "--metric oom --at-most 0",
        ] {
            assert!(
                parse(args.split_whitespace().map(String::from), Some(2)).is_err(),
                "{args}"
            );
        }
        for metric in ["mount-free", "mount-free-inodes"] {
            let mut pipe: WaitForSshHealth = serde_json::from_value(json!({
                "pane": 1, "metric": metric, "mount": "/var"
            }))?;
            assert!(pipe.validate().is_err());
            pipe.limit_basis_points = Some(100);
            assert!(pipe.validate().is_err());
            pipe.at_most = Some(0);
            assert!(pipe.validate().is_err());
            pipe.limit_basis_points = None;
            pipe.validate()?;
            pipe.metric = "mount".into();
            pipe.limit_basis_points = Some(100);
            assert!(pipe.validate().is_err());
            pipe.mount = None;
            pipe.limit_basis_points = None;
            pipe.metric = "oom".into();
            assert!(pipe.validate().is_err());
        }
        Ok(())
    }

    #[test]
    fn mount_waits_reject_invalid_paths_and_metric_combinations() -> Result<()> {
        for args in [
            "--metric mount --at-least 90",
            "--metric mount-inodes --at-least 90",
            "--metric mount --mount /var --at-least 90 --mount /tmp",
            "--metric mount --mount /var",
            "--metric mount-inodes --mount /var --at-least 99.99",
            "--metric root --mount / --at-least 90",
            "--metric root-inodes --mount /var --at-least 90",
            "--metric cpu --mount /var --at-least 90",
            "--metric oom --mount /var",
        ] {
            assert!(
                parse(args.split_whitespace().map(String::from), Some(2)).is_err(),
                "{args}"
            );
        }
        let mut pipe: WaitForSshHealth = serde_json::from_value(json!({
            "pane": 1, "metric": "mount-inodes", "limit_basis_points": 10000
        }))?;
        assert!(pipe.validate().is_err());
        for bad in [
            "",
            "var",
            "//var",
            "/var/",
            "/var//log",
            "/a/./b",
            "/var/..",
            "/a\0b",
            "/a\nb",
            "/a\u{7f}b",
        ] {
            pipe.mount = Some(bad.into());
            assert!(pipe.validate().is_err(), "{bad:?}");
        }
        pipe.mount = Some(format!("/{}", "é".repeat(2047)));
        pipe.validate()?;
        pipe.mount.as_mut().unwrap().push('x');
        assert!(pipe.validate().is_err());
        pipe.mount = Some("/var".into());
        pipe.metric = "ram".into();
        assert!(pipe.validate().is_err());
        Ok(())
    }

    #[test]
    fn both_clients_validate_metric_threshold_and_time_bounds() -> Result<()> {
        for metric in [
            "cpu",
            "core",
            "ram",
            "swap",
            "root",
            "root-inodes",
            "cpu-some",
            "memory-some",
            "memory-full",
            "io-some",
            "io-full",
        ] {
            parse(
                ["--metric", metric, "--at-least", "100"]
                    .map(String::from)
                    .into_iter(),
                Some(2),
            )?;
        }
        for args in [
            "--metric oom --at-least 5",
            "--metric oom --metric oom",
            "--metric oom --timeout 0",
            "--metric cpu",
            "--metric cpu --at-least 2.5",
            "--metric root-inodes",
            "--metric root-inodes --at-least 0",
            "--metric root-inodes --at-least 99.99",
            "--metric root-inodes --at-least 101",
            "--metric io-full --at-least 100.01",
            "--metric io-some --at-least 0",
            "--metric ram --at-least 25 --pane 2",
            "--metric unknown",
            "--metric oom --connection-generation 0",
            "--metric oom --output-file",
        ] {
            assert!(
                parse(args.split_whitespace().map(String::from), Some(2)).is_err(),
                "{args}"
            );
        }
        let mut request: WaitForSshHealth =
            serde_json::from_value(json!({"pane": 3,"metric":"oom"}))?;
        assert_eq!(request.timeout_seconds, 30);
        request.validate()?;
        request.limit_basis_points = Some(100);
        assert!(request.validate().is_err());
        request.metric = "cpu".into();
        request.validate()?;
        request.timeout_seconds = 3601;
        assert!(request.validate().is_err());
        request.timeout_seconds = 1;
        request.pane = 0;
        assert!(request.validate().is_err());
        Ok(())
    }
}
