use super::*;
#[path = "attempts.rs"]
mod attempts;
use w11term::{
    control::{self, Reply, Request},
    sftp::{DEFAULT_TIMEOUT, valid_deployment_timeout},
};

pub(crate) const SNAPSHOT: &str = "ssh-group-file-snapshot";
pub(crate) const CHECK: &str = "check-live-ssh-group-files";
pub(crate) const CHECK_HELP: &str = concat!(
    "w11term-cli [--pid PID] check-live-ssh-group-files --window ID --tab ID --path /absolute/file ",
    "[--timeout SECONDS] [--expected-sha256 DIGEST | --local-file PATH | --baseline REPORT] ",
    "[--require-address USER@HOST:PORT]... [--exact-roster] [--attempts N [--interval SECONDS]] [--output-file PATH]\n",
    "Use 2 to 20 attempts with a baseline or an exact roster and build. Wait 1 to 300 seconds between checks (default 5).\n",
    "Check all shown, checked hosts. --exact-roster or a baseline requires an exact address match before SFTP reads.\n",
    "Exit 0 for a complete match, 2 for a difference, 1 for invalid or incomplete evidence."
);
pub(crate) const HELP: &str = concat!(
    "w11term-cli [--pid PID] ssh-group-file-snapshot --window ID --tab ID --path /absolute/file ",
    "[--timeout SECONDS] [--output-file PATH]\n",
    "Hash up to 64 MiB per checked, shown host over SFTP. Unavailable hosts stay in the report.\n",
    "Save the report for check-ssh-group-files or read result.snapshot in the JSON reply."
);

pub(crate) fn parse(mut args: impl Iterator<Item = String>) -> Result<Request> {
    let (mut window, mut tab, mut remote, mut timeout, mut output) = (None, None, None, None, None);
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .filter(|s| !s.is_empty() && !s.starts_with("--"))
            .with_context(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--window" if window.is_none() => {
                window = Some(value.parse().context("Invalid window ID")?)
            }
            "--tab" if tab.is_none() => {
                tab = Some(value.parse().context("Invalid SSH group tab ID")?)
            }
            "--path" if remote.is_none() => {
                ensure!(
                    value.starts_with('/'),
                    "Provide an absolute remote file path"
                );
                validate_group_upload_path(&value)?;
                remote = Some(value);
            }
            "--timeout" if timeout.is_none() => {
                let seconds = value.parse().context("Expected a timeout in seconds")?;
                ensure!(
                    valid_deployment_timeout(seconds),
                    "SFTP timeout must be 1..=3600 seconds"
                );
                timeout = Some(seconds);
            }
            "--output-file" if output.is_none() => output = Some(path::absolute(value)?),
            _ => bail!("Unknown or repeated option {flag}. {HELP}"),
        }
    }
    Ok(Request::SshGroupFileSnapshot {
        window_id: window.context("Specify --window")?,
        tab_id: tab.context("Specify --tab")?,
        path: remote.context("Specify --path")?,
        expected_addresses: None,
        timeout_seconds: timeout.unwrap_or(DEFAULT_TIMEOUT),
        output_file: output,
    })
}

fn read_snapshot(request: &Request, reply: Reply) -> Result<Report> {
    let Request::SshGroupFileSnapshot {
        window_id,
        tab_id,
        path,
        ..
    } = request
    else {
        bail!("Expected an SSH group file request");
    };
    ensure!(
        reply.ok,
        "{}",
        reply
            .error
            .as_deref()
            .unwrap_or("SSH group file capture failed")
    );
    let result = reply.result.context("Missing SSH group file result")?;
    ensure!(
        result["window_id"] == window_id.get() && result["tab_id"] == tab_id.get(),
        "The snapshot is from a different window or tab"
    );
    let snapshot = &result["snapshot"];
    ensure!(
        snapshot["mode"] == "sha256" && snapshot["remote_path"] == *path,
        "The snapshot does not match the requested file"
    );
    Report::parse(&serde_json::to_vec(snapshot)?)
}

async fn check_live(pid: Option<&str>, flags: &[String]) -> Result<ExitCode> {
    let pid = pid
        .map(str::parse::<std::num::NonZeroU32>)
        .transpose()
        .context("Invalid process ID")?
        .map(std::num::NonZeroU32::get);
    let mut capture = Vec::new();
    let mut criteria = Vec::new();
    let mut attempts = attempts::Attempts::default();
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        if flag == "--exact-roster" {
            criteria.push(flag.clone());
            continue;
        }
        let mut value = || {
            flags
                .next()
                .filter(|value| !value.starts_with("--") && !value.is_empty())
                .with_context(|| format!("{flag} requires a value. {CHECK_HELP}"))
        };
        match flag.as_str() {
            "--attempts" | "--interval" => attempts.parse(flag, value()?)?,
            "--window" | "--tab" | "--path" | "--timeout" => {
                capture.extend([flag.clone(), value()?.clone()])
            }
            "--expected-sha256" | "--local-file" | "--baseline" | "--require-address"
            | "--output-file" => criteria.extend([flag.clone(), value()?.clone()]),
            _ => bail!("Unknown live check option {flag}. {CHECK_HELP}"),
        }
    }
    let mut request = parse(capture.into_iter())?;
    let mut options = Options::parse(&criteria)?;
    // Capture the local expectation before starting any remote work. The local
    // build path, digest and verdict destination never go through the pipe.
    let expected = expectation(&options, None)?;
    attempts.validate(&options, &expected)?;
    if let Request::SshGroupFileSnapshot {
        path,
        expected_addresses,
        ..
    } = &mut request
    {
        if let Expectation::Baseline(saved) = &expected {
            options.validate_roster(saved)?;
            ensure!(
                saved.remote_path == *path,
                "The saved report is for a different remote file"
            );
            let addresses = saved
                .hosts
                .iter()
                .map(|host| host.address.clone())
                .collect::<BTreeSet<_>>();
            ensure!(
                addresses.len() == saved.hosts.len(),
                "The saved report repeats an SSH address"
            );
            *expected_addresses = Some(addresses.into_iter().collect());
        } else if options.exact_roster {
            *expected_addresses = Some(
                options
                    .required
                    .iter()
                    .map(|value| (*value).to_owned())
                    .collect(),
            );
        }
    }
    if let Request::SshGroupFileSnapshot { path, .. } = &request {
        options.remote = Some(path);
    }
    if let Some(path) = options.output {
        ensure!(
            !path::Path::new(path).try_exists()?,
            "The verdict file already exists"
        );
    }
    // Resolve once. A second GUI appearing while we wait cannot redirect the next check.
    let pid = control::resolve_pid(pid).await?;
    let (verdict, code) = attempts
        .run(|| async {
            let report = read_snapshot(&request, control::call(Some(pid), &request).await?)?;
            evaluate(report, &options, &expected)
        })
        .await?;
    write_verdict(verdict, code, options.output, &mut std::io::stdout().lock())
}

pub(crate) async fn run_check(pid: Option<&str>, flags: &[String]) -> ExitCode {
    if flags == ["--help"] || flags == ["-h"] {
        println!("{CHECK_HELP}");
        return ExitCode::SUCCESS;
    }
    match check_live(pid, flags).await {
        Ok(exit) => exit,
        Err(error) => {
            eprintln!("{}", json!(Reply::from_result(Err(error))));
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_misdirected_and_incomplete_live_snapshots() {
        let request = parse(
            "--window 1 --tab 3 --path /srv/app"
                .split_whitespace()
                .map(String::from),
        )
        .unwrap();
        for (window, tab, path, mode, expected) in [
            (2, 3, "/srv/app", "sha256", "window or tab"),
            (1, 4, "/srv/app", "sha256", "window or tab"),
            (1, 3, "/other", "sha256", "requested file"),
            (1, 3, "/srv/app", "text", "requested file"),
            (
                1,
                3,
                "/srv/app",
                "sha256",
                "Invalid SSH group file comparison",
            ),
        ] {
            let reply = Reply::from_result(Ok(json!({
                "window_id": window, "tab_id": tab, "snapshot": {"remote_path":path, "mode":mode},
            })));
            let error = read_snapshot(&request, reply).err().unwrap();
            assert!(error.to_string().contains(expected), "{error}");
        }
    }

    #[test]
    fn snapshot_pins_window_tab_and_validates_the_file_before_pipe_discovery() {
        let args = |line: &str| parse(line.split_whitespace().map(String::from));
        let base = "--window 1 --tab 3 --path /srv/app";
        assert_eq!(
            serde_json::to_value(args(base).unwrap()).unwrap(),
            json!({
                "verb": SNAPSHOT, "window_id": 1, "tab_id": 3, "path": "/srv/app",
                "timeout_seconds": DEFAULT_TIMEOUT
            })
        );
        assert!(
            matches!(args(&format!("{base} --timeout 30 --output-file capture.json")).unwrap(),
            Request::SshGroupFileSnapshot { timeout_seconds:30, output_file:Some(path), .. } if path.is_absolute())
        );
        for invalid in [
            "--window 1 --tab 3",
            "--tab 3 --path /app",
            "--window 1 --path /app",
            "--window 1 --tab 0 --path /app",
            "--window 2 --tab 3 --path /dir/../app",
            "--window 2 --tab 3 --path relative",
        ] {
            assert!(args(invalid).is_err(), "{invalid}");
        }
        for extra in [
            "--timeout 0",
            "--timeout 3601",
            "--tab 2",
            "--path /other",
            "--output-file",
            "--pane 7",
        ] {
            assert!(args(&format!("{base} {extra}")).is_err(), "{extra}");
        }
    }
}
