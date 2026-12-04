use anyhow::{Context, Result, bail, ensure};
use std::num::{NonZeroU16, NonZeroU64};
use w11term::control::Request;

pub(super) const LIST: &str = "list-local-forwards";
pub(super) const START: &str = "start-local-forward";
pub(super) const STOP: &str = "stop-local-forward";
pub(super) const WAIT: &str = "wait-local-forward";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] list-local-forwards --pane ID [--connection-generation N]\n",
    "w11term-cli [--pid PID] start-local-forward --pane ID (--name NAME | --remote-port PORT [--local-port PORT]) [--connection-generation N]\n",
    "w11term-cli [--pid PID] stop-local-forward --pane ID --forward ID [--connection-generation N]\n",
    "w11term-cli [--pid PID] wait-local-forward --pane ID (--name NAME | --local-port PORT) [--connection-generation N] [--timeout SECONDS]",
);

pub(super) fn parse(
    verb: &str,
    mut args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
) -> Result<Request> {
    let mut connection_generation = None;
    let mut local_port = None;
    let mut remote_port = None;
    let mut name = None;
    let mut forward_id = None;
    let mut timeout_seconds = None;
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--pane" => {
                ensure!(pane.is_none(), "specify --pane only once");
                pane = Some(value()?.parse().context("--pane requires a positive ID")?);
            }
            "--connection-generation" => {
                ensure!(
                    connection_generation.is_none(),
                    "specify --connection-generation only once"
                );
                connection_generation = Some(
                    value()?
                        .parse::<NonZeroU64>()
                        .context("--connection-generation requires a positive integer")?,
                );
            }
            "--local-port" if matches!(verb, START | WAIT) => {
                ensure!(local_port.is_none(), "specify --local-port only once");
                local_port = Some(
                    value()?
                        .parse::<NonZeroU16>()
                        .context("--local-port must be 1–65535")?,
                );
            }
            "--remote-port" if verb == START => {
                ensure!(remote_port.is_none(), "specify --remote-port only once");
                remote_port = Some(
                    value()?
                        .parse::<NonZeroU16>()
                        .context("--remote-port must be 1–65535")?,
                );
            }
            "--name" if matches!(verb, START | WAIT) => {
                ensure!(name.is_none(), "specify --name only once");
                let text = value()?;
                ensure!(
                    !text.trim().is_empty(),
                    "--name requires a saved forward name"
                );
                name = Some(text.trim().to_owned());
            }
            "--forward" if verb == STOP => {
                ensure!(forward_id.is_none(), "specify --forward only once");
                forward_id = Some(
                    value()?
                        .parse::<NonZeroU64>()
                        .context("--forward requires a positive ID")?,
                );
            }
            "--timeout" if verb == WAIT => {
                ensure!(timeout_seconds.is_none(), "specify --timeout only once");
                let seconds = value()?
                    .parse()
                    .context("--timeout must be 1–3600 seconds")?;
                ensure!(
                    (1..=3600).contains(&seconds),
                    "--timeout must be 1–3600 seconds"
                );
                timeout_seconds = Some(seconds);
            }
            _ => bail!("unknown option {flag} for {verb}"),
        }
    }
    let pane = pane
        .filter(|&pane| pane > 0)
        .context("provide a positive --pane ID")?;
    Ok(match verb {
        LIST => Request::ListLocalForwards {
            pane,
            connection_generation,
        },
        START => {
            ensure!(
                (name.is_some() && local_port.is_none() && remote_port.is_none())
                    || (name.is_none() && remote_port.is_some()),
                "provide --name or --remote-port with an optional --local-port"
            );
            Request::StartLocalForward {
                pane,
                connection_generation,
                local_port,
                remote_port,
                name,
            }
        }
        STOP => Request::StopLocalForward {
            pane,
            connection_generation,
            forward_id: forward_id.context("provide --forward from list-local-forwards")?,
        },
        WAIT => {
            ensure!(
                local_port.is_some() != name.is_some(),
                "provide either --name or --local-port"
            );
            Request::WaitLocalForward {
                pane,
                connection_generation,
                local_port,
                name,
                timeout_seconds: timeout_seconds.unwrap_or(30),
            }
        }
        _ => bail!("unknown local forward command {verb}"),
    })
}

#[cfg(test)]
mod tests {
    use super::super::parse_invocation;
    use serde_json::json;

    #[test]
    fn serializes_local_forward_commands_with_their_pane_and_optional_generation() {
        for (input, expected) in [
            (
                "list-local-forwards --pane 5",
                json!({"verb":"list-local-forwards","pane":5}),
            ),
            (
                "start-local-forward --pane 5 --connection-generation 2 --remote-port 3000",
                json!({
                    "verb":"start-local-forward", "pane":5, "connection_generation":2, "remote_port":3000,
                }),
            ),
            (
                "stop-local-forward --pane 5 --forward 9",
                json!({
                    "verb":"stop-local-forward", "pane":5, "forward_id":9,
                }),
            ),
            (
                "wait-local-forward --pane 5 --local-port 9000 --timeout 6 --connection-generation 2",
                json!({
                    "verb":"wait-local-forward", "pane":5, "local_port":9000,
                    "connection_generation":2, "timeout_seconds":6,
                }),
            ),
        ] {
            let call = parse_invocation(
                ["--pid", "42"]
                    .into_iter()
                    .chain(input.split_whitespace())
                    .map(str::to_owned),
            )
            .unwrap();
            assert_eq!(call.pid, Some(42));
            assert_eq!(serde_json::to_value(call.request).unwrap(), expected);
        }
    }

    #[test]
    fn rejects_invalid_ports_ids_and_options_for_other_forward_verbs() {
        for input in [
            "list-local-forwards --pane 0",
            "list-local-forwards --pane 1 --connection-generation 0",
            "list-local-forwards --pane 1 --local-port 9000",
            "start-local-forward --pane 1",
            "start-local-forward --pane 1 --remote-port 0",
            "start-local-forward --pane 1 --local-port 65536 --remote-port 9000",
            "start-local-forward --pane 1 --remote-port 9000 --remote-port 9001",
            "start-local-forward --pane 1 --remote-port 9000 --bind 0.0.0.0",
            "stop-local-forward --pane 1 --forward 0",
            "stop-local-forward --pane 1 --forward 3 --remote-port 9000",
            "wait-local-forward --pane 1 --local-port 9000 --timeout 0",
            "wait-local-forward --pane 1 --local-port 9000 --timeout 3601",
            "wait-local-forward --pane 1 --local-port 9000 --remote-port 8000",
            "wait-local-forward --pane 1 --timeout 1",
            "start-local-forward --pane 1 --remote-port 9000 --timeout 1",
            "start-local-forward --pane 1 --name Dashboard --local-port 9000",
            "start-local-forward --pane 1 --name Dashboard --remote-port 9000",
            "wait-local-forward --pane 1 --name Dashboard --local-port 9000",
            "wait-local-forward --pane 1 --name Dashboard --name Database",
        ] {
            assert!(
                parse_invocation(input.split_whitespace().map(str::to_owned)).is_err(),
                "{input}"
            );
        }
    }

    #[test]
    fn serializes_named_commands_without_inventing_ports() {
        for verb in ["start-local-forward", "wait-local-forward"] {
            let call = parse_invocation(
                [verb, "--pane", "5", "--name", "Dev dashboard"].map(str::to_owned),
            )
            .unwrap();
            let mut expected = json!({"verb": verb, "pane": 5, "name": "Dev dashboard"});
            if verb == "wait-local-forward" {
                expected["timeout_seconds"] = json!(30);
            }
            assert_eq!(serde_json::to_value(call.request).unwrap(), expected);
        }
    }
}
