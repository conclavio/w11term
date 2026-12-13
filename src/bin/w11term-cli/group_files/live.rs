use super::*;
use w11term::{
    control::Request,
    sftp::{DEFAULT_TIMEOUT, valid_deployment_timeout},
};

pub(crate) const SNAPSHOT: &str = "ssh-group-file-snapshot";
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
        timeout_seconds: timeout.unwrap_or(DEFAULT_TIMEOUT),
        output_file: output,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
