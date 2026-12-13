use super::*;
use std::num::NonZeroU64;
use w11term::control::{CommandOutputComparison, CommandOutputReference};
use w11term::sftp::PaneTextSide;

pub(super) const VERB: &str = "compare-command-output";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] compare-command-output --pane ID --connection-generation N --id ID ",
    "(--previous | --previous-success | --against-id ID [--against-pane ID --against-connection-generation N] | --against-comparison PATH --side before|after) ",
    "[--ignore-line-endings] [--output-only] [--save-comparison PATH] [--require-match]\n",
    "Compare retained or saved captures without printing their contents. With --require-match a difference exits 2. Use --output-only to ignore exit codes."
);

pub(super) fn parse(
    mut pid: Option<u32>,
    mut pane: Option<u64>,
    mut args: impl Iterator<Item = String>,
) -> Result<Invocation> {
    let mut id = None;
    let mut generation = None;
    let mut against_pane = None;
    let mut against_generation = None;
    let mut against_id = None;
    let mut previous = None;
    let mut archive = None;
    let mut side = None;
    let mut output_only = false;
    let mut ignore_line_endings = false;
    let mut save_comparison = None;
    let mut require_match = false;
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .filter(|s| !s.starts_with("--") && !s.is_empty())
                .with_context(|| format!("{arg} requires a value"))
        };
        let mut positive = || {
            value()?
                .parse::<NonZeroU64>()
                .with_context(|| format!("{arg} requires a positive integer"))
        };
        match arg.as_str() {
            "--pid" if pid.is_none() => pid = Some(u32::try_from(positive()?.get())?),
            "--pane" if pane.is_none() => pane = Some(positive()?.get()),
            "--id" if id.is_none() => id = Some(positive()?),
            "--connection-generation" if generation.is_none() => {
                generation = Some(value()?.parse()?)
            }
            "--against-id" if against_id.is_none() => against_id = Some(positive()?),
            "--against-comparison" if archive.is_none() => {
                archive = Some(std::path::absolute(value()?)?);
            }
            "--side" if side.is_none() => {
                side = Some(match value()?.as_str() {
                    "before" => PaneTextSide::Before,
                    "after" => PaneTextSide::After,
                    _ => bail!("--side must be before or after"),
                });
            }
            "--output-only" if !output_only => output_only = true,
            "--against-pane" if against_pane.is_none() => against_pane = Some(positive()?),
            "--against-connection-generation" if against_generation.is_none() => {
                against_generation = Some(value()?.parse()?)
            }
            "--previous" if previous.is_none() => previous = Some(CommandOutputReference::Previous),
            "--previous-success" if previous.is_none() => {
                previous = Some(CommandOutputReference::PreviousSuccess)
            }
            "--ignore-line-endings" if !ignore_line_endings => ignore_line_endings = true,
            "--save-comparison" if save_comparison.is_none() => {
                save_comparison = Some(std::path::absolute(value()?)?);
            }
            "--require-match" if !require_match => require_match = true,
            _ => bail!("unexpected or repeated {VERB} option {arg}"),
        }
    }
    let pane = pane
        .and_then(NonZeroU64::new)
        .context("provide a positive --pane ID")?;
    let id = id.context("--id is required")?;
    let connection_generation =
        generation.context("--connection-generation is required (from list-commands)")?;
    ensure!(
        archive.is_some() || side.is_none(),
        "--side requires --against-comparison"
    );
    let against = match (
        previous,
        against_id,
        against_pane,
        against_generation,
        archive,
    ) {
        (Some(which), None, None, None, None) => which,
        (None, None, None, None, Some(path)) => CommandOutputReference::Comparison {
            path,
            side: side.context("--against-comparison requires --side before or after")?,
        },
        (None, Some(other), target, login, None) => {
            let (target, login) = match (target, login) {
                (None, None) => (pane, connection_generation),
                (Some(target), Some(login)) => (target, login),
                _ => bail!("provide both --against-pane and --against-connection-generation"),
            };
            ensure!(
                target != pane || other != id,
                "choose two different captures"
            );
            CommandOutputReference::Capture {
                pane: target,
                connection_generation: login,
                id: other,
            }
        }
        _ => bail!(
            "choose one of --previous, --previous-success, --against-id or --against-comparison"
        ),
    };
    let mut invocation = Invocation::new(
        pid,
        Request::CompareCommandOutput(CommandOutputComparison {
            pane,
            id,
            connection_generation,
            against,
            ignore_line_endings,
            output_only,
            save_comparison,
        }),
    );
    invocation.success_check = require_match.then_some(SuccessCheck::TextMatch);
    Ok(invocation)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(tail: &str) -> Result<Invocation> {
        parse_invocation(
            format!("--pane 7 {VERB} --id 9 --connection-generation 0 {tail}")
                .split_whitespace()
                .map(String::from),
        )
    }

    #[test]
    fn chooses_one_baseline_and_preserves_both_generations() {
        let invocation = call(
            "--against-id 9 --against-pane 2 --against-connection-generation 8 --require-match",
        )
        .unwrap();
        assert_eq!(invocation.success_check, Some(SuccessCheck::TextMatch));
        let value = serde_json::to_value(invocation.request).unwrap();
        assert_eq!(value["connection_generation"], 0);
        assert!(value.get("save_comparison").is_none());
        let save = call("--previous --save-comparison check.w11diff").unwrap();
        let Request::CompareCommandOutput(query) = save.request else {
            panic!()
        };
        assert!(query.save_comparison.unwrap().is_absolute());
        let saved = call("--against-comparison check.w11diff --side before --output-only").unwrap();
        let Request::CompareCommandOutput(query) = saved.request else {
            panic!()
        };
        assert!(query.output_only);
        assert!(
            matches!(query.against, CommandOutputReference::Comparison { path, side: PaneTextSide::Before } if path.is_absolute())
        );
        assert_eq!(
            value["against"],
            serde_json::json!({"kind":"capture","pane":2,"id":9,"connection_generation":8})
        );
        for option in ["--previous", "--previous-success", "--against-id 3"] {
            let invocation = call(option).unwrap();
            assert!(invocation.success_check.is_none());
            let value = serde_json::to_value(invocation.request).unwrap();
            assert!(serde_json::from_value::<Request>(value).is_ok());
        }
        for option in [
            "",
            "--previous --previous-success",
            "--against-id 9",
            "--against-id 0",
            "--against-id 4 --previous",
            "--against-id 4 --against-pane 2",
            "--against-id 4 --against-connection-generation 0",
            "--previous --pane 2",
            "--previous --id 4",
            "--previous --connection-generation 1",
            "--previous --require-match --require-match",
            "--previous --save-comparison",
            "--previous --save-comparison x --save-comparison y",
            "--previous --side after",
            "--against-comparison check.w11diff",
            "--against-comparison check.w11diff --side first",
            "--against-comparison x --side before --side after",
            "--against-comparison x --side after --against-id 4",
            "--against-comparison x --side before --previous",
            "--previous --output-only --output-only",
        ] {
            assert!(call(option).is_err(), "{option}");
        }
    }
}
