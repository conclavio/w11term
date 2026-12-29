use anyhow::{Context, Result, bail, ensure};
use std::{collections::HashSet, path};
use w11term::control::{Request, WaitForSshHealth};

pub(super) const VERB: &str = "wait-for-ssh-health";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] wait-for-ssh-health --pane ID [--connection-generation N] ",
    "--metric METRIC [--mount PATH] [--at-least PERCENT] [--consecutive N] [--timeout SECONDS] [--output-file PATH [--processes] [--process-io]]\n",
    "  --consecutive N requires N matching samples in a row, about 5 s apart (default 1). Omit for oom.\n",
    "  With a file, --processes samples processes on every probe. --process-io also collects storage counters.\n",
    "  cpu, core, ram, swap, root, root-inodes, mount, mount-inodes require whole percentages (1-100).\n",
    "  root checks disk space on /. root-inodes checks inode usage on / (100 means none free).\n",
    "  mount checks disk space and mount-inodes checks inode usage. Both require --mount with the exact Linux mount path.\n",
    "  cpu-some, memory-some, memory-full, io-some, io-full use 10 s PSI (0.01-100).\n",
    "  oom waits for a new kill and takes no percentage. Timeout defaults to 30 seconds."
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
    let mut limit_basis_points = None;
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
            "--processes" => processes = true,
            "--process-io" => process_io = true,
            "--at-least" => limit_basis_points = Some(basis_points(&value()?)?),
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
    let request = WaitForSshHealth {
        pane: pane.context("Provide --pane ID")?,
        connection_generation,
        metric: metric.context("Provide --metric")?,
        mount,
        limit_basis_points,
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
