use anyhow::{Context, Result, bail, ensure};
use std::collections::HashSet;
use w11term::{control::Request, ssh::health::TimerUnit};

pub(super) const LIST_VERB: &str = "ssh-health-timers";
pub(super) const INSPECT_VERB: &str = "ssh-health-timer";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] ssh-health-timers --pane ID [--connection-generation N] [--loaded-only]\n",
    "w11term-cli [--pid PID] ssh-health-timer --pane ID --timer UNIT [--connection-generation N] [--calendar-rule NUMBER]",
);

pub(super) fn parse(
    verb: &str,
    args: impl Iterator<Item = String>,
    mut pane: Option<u64>,
) -> Result<Request> {
    let mut args = args.peekable();
    let mut seen = HashSet::new();
    let mut generation = None;
    let mut timer = None;
    let mut calendar_rule = None;
    let mut loaded_only = false;
    while let Some(flag) = args.next() {
        ensure!(seen.insert(flag.clone()), "specify {flag} only once");
        let mut value = || {
            args.next_if(|value| !value.starts_with("--") && !value.is_empty())
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--pane" => {
                ensure!(pane.is_none(), "specify --pane only once");
                pane = Some(value()?.parse().context("invalid --pane")?);
            }
            "--connection-generation" => {
                generation = Some(value()?.parse().context("invalid connection generation")?);
            }
            "--loaded-only" if verb == LIST_VERB => loaded_only = true,
            "--timer" if verb == INSPECT_VERB => {
                let name = value()?;
                TimerUnit::parse_instance(&name)?;
                timer = Some(name);
            }
            "--calendar-rule" if verb == INSPECT_VERB => {
                calendar_rule = Some(value()?.parse().context("invalid --calendar-rule number")?);
            }
            _ => bail!("Unknown option {flag} for {verb}"),
        }
    }
    let pane = pane
        .filter(|&pane| pane > 0)
        .context("provide a positive --pane ID")?;
    if verb == LIST_VERB {
        Ok(Request::SshHealthTimers {
            pane,
            connection_generation: generation,
            loaded_only,
        })
    } else {
        Ok(Request::SshHealthTimer {
            pane,
            connection_generation: generation,
            unit: timer.context("--timer UNIT is required")?,
            calendar_rule,
        })
    }
}
