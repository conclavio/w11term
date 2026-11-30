use anyhow::{Context, Result, bail, ensure};
use std::{collections::HashSet, path};
use w11term::{
    control::Request,
    ssh::health::{
        JournalSeverity,
        log_snapshot::capture::{Bounds, Options, Source},
    },
};

pub(super) const VERB: &str = "ssh-health-log";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] ssh-health-log --pane ID --output-file PATH ",
    "[--connection-generation N] [--journal | --service UNIT | --container FULL_ID] ",
    "[--severity all|notice|warning|error|critical] [--boot BOOT_ID] ",
    "[--from TIME --before TIME | --command-id ID] [--original-timestamps]"
);

pub(super) fn parse(args: impl Iterator<Item = String>, mut pane: Option<u64>) -> Result<Request> {
    let mut args = args.peekable();
    let mut seen = HashSet::new();
    let mut generation = None;
    let mut output_file = None;
    let mut source = None;
    let mut severity = None;
    let mut boot = None;
    let mut from = None;
    let mut before = None;
    let mut command_id = None;
    let mut original_timestamps = false;
    while let Some(flag) = args.next() {
        ensure!(seen.insert(flag.clone()), "Specify {flag} only once");
        let mut value = || {
            args.next_if(|value| !value.starts_with("--") && !value.is_empty())
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--pane" => {
                ensure!(pane.is_none(), "Specify --pane only once");
                pane = Some(value()?.parse()?);
            }
            "--connection-generation" => {
                generation = Some(
                    value()?
                        .parse()
                        .context("--connection-generation requires a positive integer")?,
                );
            }
            "--output-file" => output_file = Some(path::absolute(value()?)?),
            "--journal" | "--service" | "--container" => {
                ensure!(source.is_none(), "Choose one SSH log source");
                source = Some(match flag.as_str() {
                    "--service" => Source::Service { unit: value()? },
                    "--container" => Source::Container { id: value()? },
                    _ => Source::Journal {
                        severity: JournalSeverity::All,
                        boot: None,
                    },
                });
            }
            "--severity" => {
                severity = Some(
                    serde_json::from_value::<JournalSeverity>(value()?.into())
                        .context("--severity requires all, notice, warning, error, or critical")?,
                );
            }
            "--boot" => boot = Some(value()?),
            "--from" => from = Some(value()?),
            "--before" => before = Some(value()?),
            "--command-id" => {
                command_id = Some(
                    value()?
                        .parse()
                        .context("--command-id requires a positive integer")?,
                );
            }
            "--original-timestamps" => original_timestamps = true,
            _ => bail!("Unknown option {flag} for {VERB}"),
        }
    }
    let source = match source {
        None | Some(Source::Journal { .. }) => Source::Journal {
            severity: severity.unwrap_or_default(),
            boot,
        },
        Some(source) => {
            ensure!(
                severity.is_none() && boot.is_none(),
                "--severity and --boot require the system journal"
            );
            source
        }
    };
    let range = match (from, before) {
        (None, None) => None,
        (Some(from), Some(before)) => Some(Bounds::parse(&from, &before)?),
        _ => bail!("Specify --from and --before together"),
    };
    if command_id.is_some() {
        ensure!(
            generation.is_some(),
            "--command-id requires --connection-generation"
        );
        ensure!(
            range.is_none(),
            "--command-id cannot be combined with --from or --before"
        );
    }
    let options = Options {
        source,
        range,
        original_timestamps,
    };
    options.validate()?;
    Ok(Request::SshHealthLog {
        pane: pane
            .filter(|&pane| pane != 0)
            .context("Provide a positive --pane ID")?,
        connection_generation: generation,
        command_id,
        options,
        output_file: output_file.context("Specify --output-file for the SSH log snapshot")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_validated_source_and_absolute_bounds() -> Result<()> {
        let request = parse(
            [
                "--pane",
                "8",
                "--connection-generation",
                "7",
                "--output-file",
                "log.txt",
                "--service",
                "worker@demo.service",
                "--from",
                "2026-11-01 01:30:00 -07:00",
                "--before",
                "2026-11-01 01:30:00 -08:00",
                "--original-timestamps",
            ]
            .into_iter()
            .map(str::to_owned),
            None,
        )?;
        let value = serde_json::to_value(request)?;
        assert_eq!(value["verb"], "ssh-health-log");
        assert_eq!(value["pane"], 8);
        assert_eq!(value["connection_generation"], 7);
        assert_eq!(value["options"]["source"]["unit"], "worker@demo.service");
        assert_eq!(value["options"]["original_timestamps"], true);
        let range = &value["options"]["range"];
        assert_eq!(
            range["before"].as_i64().unwrap() - range["from"].as_i64().unwrap(),
            3600
        );
        Ok(())
    }

    #[test]
    fn rejects_invalid_sources_and_partial_ranges() {
        for extra in [
            vec!["--service", "worker;other.service"],
            vec!["--container", "aabbcc"],
            vec!["--service", "worker@.service"],
            vec!["--journal", "--container", "aabbcc"],
            vec!["--service", "worker.service", "--severity", "warning"],
            vec!["--from", "2026-11-01T08:30:00Z"],
        ] {
            let args = ["--output-file", "log.txt"]
                .into_iter()
                .chain(extra)
                .map(str::to_owned);
            assert!(parse(args, Some(1)).is_err());
        }
    }

    #[test]
    fn scopes_timed_command_capture_to_its_listed_generation() -> Result<()> {
        let base = ["--output-file", "log.txt", "--command-id", "37"];
        let parse_args = |extra: &[&str]| {
            parse(
                base.into_iter()
                    .chain(extra.iter().copied())
                    .map(str::to_owned),
                Some(4),
            )
        };
        assert!(
            parse_args(&[])
                .unwrap_err()
                .to_string()
                .contains("--connection-generation")
        );
        assert!(
            parse_args(&[
                "--connection-generation",
                "5",
                "--from",
                "2026-01-01T00:01:00Z",
                "--before",
                "2026-01-01T00:02:00Z"
            ])
            .is_err()
        );
        let value = serde_json::to_value(parse_args(&["--connection-generation", "5"])?)?;
        assert_eq!(value["pane"], 4);
        assert_eq!(value["connection_generation"], 5);
        assert_eq!(value["command_id"], 37);
        assert!(value["options"].get("range").is_none());
        Ok(())
    }
}
