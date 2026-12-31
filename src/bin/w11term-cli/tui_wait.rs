use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::HashSet;
use w11term::control::{Request, WaitForRustmushTui};

pub(super) const VERB: &str = "wait-for-rustmush-tui";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] wait-for-rustmush-tui --pane ID [--connection-generation N] ",
    "--pointer /PATH (--equals TEXT | --equals-json SCALAR) [--timeout SECONDS]\n",
    "  Connect a character first. Return the first matching RustMUSH TUI snapshot on the same SSH connection.\n",
    "  Use a JSON Pointer inside the snapshot, e.g. /hud/locationText. ",
    "--equals matches a literal string. --equals-json matches a JSON number, boolean, string or null.\n",
    "  Missing fields never match. Timeout is 1 to 3600 seconds (default 30)."
);

pub(super) fn parse(
    mut args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
) -> Result<Request> {
    let mut seen = HashSet::new();
    let mut connection_generation = None;
    let mut pointer = None;
    let mut equals = None;
    let mut timeout_seconds = 30;
    while let Some(flag) = args.next() {
        ensure!(seen.insert(flag.clone()), "Specify {flag} only once");
        let mut value = || {
            args.next()
                .filter(|s| !s.starts_with("--"))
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
            "--pointer" => pointer = Some(value()?),
            "--equals" | "--equals-json" => {
                ensure!(equals.is_none(), "Choose either --equals or --equals-json");
                equals = Some(if flag == "--equals" {
                    Value::String(value()?)
                } else {
                    serde_json::from_str(&value()?)
                        .context("--equals-json requires a JSON scalar")?
                });
            }
            "--timeout" => {
                timeout_seconds = value()?.parse().context("--timeout requires seconds")?
            }
            _ => bail!("Unknown option {flag} for {VERB}"),
        }
    }
    let request = WaitForRustmushTui {
        pane: pane.context("Provide --pane ID")?,
        connection_generation,
        pointer: pointer.context("Provide --pointer /PATH")?,
        equals: equals.context("Provide --equals TEXT or --equals-json SCALAR")?,
        timeout_seconds,
    };
    request.validate()?;
    Ok(Request::WaitForRustmushTui(request))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rustmush_tui_wait_serializes_the_pointer_and_typed_value() -> Result<()> {
        let invocation = crate::parse_invocation(
            [
                "--pid",
                "17",
                VERB,
                "--pane",
                "4",
                "--connection-generation",
                "2",
                "--pointer",
                "/panels/0/a~1b~0",
                "--equals-json",
                "true",
                "--timeout",
                "6",
            ]
            .map(String::from),
        )?;
        assert_eq!(invocation.pid, Some(17));
        let wire = serde_json::to_value(invocation.request)?;
        assert_eq!(
            wire,
            json!({
                "verb": VERB, "pane": 4, "connection_generation": 2, "pointer": "/panels/0/a~1b~0",
                "equals": true, "timeout_seconds": 6
            })
        );
        serde_json::from_value::<Request>(wire)?;
        Ok(())
    }

    #[test]
    fn rustmush_tui_wait_keeps_literal_strings_distinct_from_json() -> Result<()> {
        for (flag, value, expected) in [
            ("--equals", "true", json!("true")),
            ("--equals", "  ", json!("  ")),
            ("--equals", "", json!("")),
            ("--equals-json", "null", Value::Null),
            ("--equals-json", "-2", json!(-2)),
            ("--equals-json", r#""ready""#, json!("ready")),
        ] {
            let invocation = crate::parse_invocation(
                ["--pane", "5", VERB, "--pointer", "/state", flag, value].map(String::from),
            )?;
            let wire = serde_json::to_value(invocation.request)?;
            assert_eq!(wire["timeout_seconds"], 30);
            assert_eq!(wire.get("equals"), Some(&expected));
            serde_json::from_value::<Request>(wire)?;
        }
        Ok(())
    }

    #[test]
    fn rustmush_tui_wait_rejects_ambiguous_or_incomplete_arguments() {
        for args in [
            "--equals x",
            "--pointer /a",
            "--pointer /a --equals",
            "--pointer /a --equals --timeout 10",
            "--pointer /a --equals x --equals y",
            "--pointer /a --equals x --equals-json true",
            "--pointer /a --equals-json null --equals x",
            "--pointer /a --equals-json unquoted",
            "--pointer /a --equals-json []",
            "--pointer /a --equals-json {}",
            "--pointer /a --equals x --pointer /b",
            "--pointer invalid --equals x",
            "--pointer /a --equals x --connection-generation 0",
            "--pointer /a --equals x --timeout 0",
            "--pointer /a --equals x --timeout 3601",
            "--pointer /a --equals x --pane 2",
            "--pointer /a --equals x --unknown",
        ] {
            assert!(
                parse(args.split_whitespace().map(String::from), Some(1)).is_err(),
                "{args}"
            );
        }
        for prefix in [
            "",
            "--pane 0",
            "--pid 1 --pid 2 --pane 5",
            "--no-paste --pane 1",
        ] {
            let args = format!("{prefix} {VERB} --pointer /a --equals x");
            assert!(
                crate::parse_invocation(args.split_whitespace().map(String::from)).is_err(),
                "{args}"
            );
        }
    }
}
