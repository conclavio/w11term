use super::*;
use std::num::NonZeroU64;
use w11term::{
    control::{PaneTextComparison, PaneTextReference},
    session::TextView,
};

pub(super) const VERB: &str = "compare-pane-text";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] compare-pane-text --pane ID [--connection-generation N] ",
    "(--against-pane ID [--against-connection-generation N] | --against-file PATH) ",
    "[--screen | --viewport] [--ignore-line-endings] [--save-comparison PATH] [--require-match]\n",
    "Compare live screens by default. With --require-match a difference exits 2. Errors exit 1."
);

pub(super) fn parse(
    mut pid: Option<u32>,
    mut args: impl Iterator<Item = String>,
) -> Result<Invocation> {
    let mut pane = None;
    let mut reference = None;
    let mut file = None;
    let mut connection_generation = None;
    let mut login = None;
    let mut view = None;
    let mut save_comparison = None;
    let mut ignore_line_endings = false;
    let mut require_match = false;
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .filter(|v| !v.is_empty() && !v.starts_with("--"))
                .with_context(|| format!("{arg} requires a value"))
        };
        let mut id = || {
            value()?
                .parse::<NonZeroU64>()
                .with_context(|| format!("{arg} requires a positive integer"))
        };
        match arg.as_str() {
            "--pid" if pid.is_none() => pid = Some(u32::try_from(id()?.get())?),
            "--pane" if pane.is_none() => pane = Some(id()?),
            "--against-pane" if reference.is_none() => reference = Some(id()?),
            "--against-file" if file.is_none() => file = Some(std::path::absolute(value()?)?),
            "--connection-generation" if connection_generation.is_none() => {
                connection_generation = Some(id()?)
            }
            "--against-connection-generation" if login.is_none() => login = Some(id()?),
            "--screen" if view.is_none() => view = Some(TextView::Screen),
            "--viewport" if view.is_none() => view = Some(TextView::Viewport),
            "--save-comparison" if save_comparison.is_none() => {
                save_comparison = Some(std::path::absolute(value()?)?)
            }
            "--ignore-line-endings" if !ignore_line_endings => ignore_line_endings = true,
            "--require-match" if !require_match => require_match = true,
            _ => bail!("Unknown or duplicate {VERB} option {arg}"),
        }
    }
    let pane = pane.context("--pane is required")?;
    let against = match (reference, file) {
        (Some(id), None) => {
            ensure!(id != pane, "Choose two different panes");
            PaneTextReference::Pane {
                pane: id,
                connection_generation: login,
            }
        }
        (None, Some(path)) => {
            ensure!(
                login.is_none(),
                "--against-connection-generation requires --against-pane"
            );
            PaneTextReference::File { path }
        }
        _ => bail!("Choose exactly one of --against-pane or --against-file"),
    };
    let request = Request::ComparePaneText(PaneTextComparison {
        pane,
        connection_generation,
        against,
        view: view.unwrap_or_default(),
        ignore_line_endings,
        save_comparison,
    });
    let mut invocation = Invocation::new(pid, request);
    invocation.success_check = require_match.then_some(SuccessCheck::PaneText);
    Ok(invocation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn invoke(args: &[&str]) -> Result<Invocation> {
        parse_invocation(
            ["--pid", "32", VERB, "--pane", "7"]
                .into_iter()
                .chain(args.iter().copied())
                .map(str::to_owned),
        )
    }

    #[test]
    fn resolves_one_reference_and_checks_both_login_guards_on_the_wire() {
        let call = invoke(&[
            "--against-pane",
            "8",
            "--connection-generation",
            "3",
            "--against-connection-generation",
            "2",
            "--viewport",
            "--ignore-line-endings",
            "--require-match",
        ])
        .unwrap();
        assert_eq!(call.pid, Some(32));
        assert_eq!(call.success_check, Some(SuccessCheck::PaneText));
        let wire = serde_json::to_value(call.request).unwrap();
        assert_eq!(
            wire,
            json!({
                "verb":"compare-pane-text","pane":7,"connection_generation":3,"view":"viewport",
                "against":{"kind":"pane","pane":8,"connection_generation":2},"ignore_line_endings":true,
            })
        );
        assert!(serde_json::from_value::<Request>(wire).is_ok());
        let call = invoke(&[
            "--against-file",
            "expected text.txt",
            "--save-comparison",
            "check.w11diff",
        ])
        .unwrap();
        assert!(call.success_check.is_none());
        let Request::ComparePaneText(request) = call.request else {
            panic!()
        };
        assert_eq!(request.view, TextView::Screen);
        assert!(request.save_comparison.unwrap().is_absolute());
        assert!(matches!(request.against, PaneTextReference::File { path } if path.is_absolute()));
        for args in [
            &[][..],
            &["--against-pane", "7"],
            &["--against-pane", "0"],
            &["--against-file", "f", "--against-pane", "8"],
            &[
                "--against-file",
                "f",
                "--against-connection-generation",
                "1",
            ],
            &["--against-pane", "8", "--connection-generation", "0"],
            &["--against-pane", "8", "--screen", "--viewport"],
            &["--against-file", "--require-match"],
            &["--against-file", "f", "--save-comparison", ""],
        ] {
            assert!(invoke(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn a_difference_is_distinct_from_an_unavailable_comparison() {
        let gate = Some(SuccessCheck::PaneText);
        let mismatch = Reply::from_result(Ok(json!({"matches":false})));
        assert_eq!(cli_exit_code(&mismatch, None), ExitCode::SUCCESS);
        assert_eq!(cli_exit_code(&mismatch, gate), ExitCode::from(2));
        assert_eq!(
            cli_exit_code(&Reply::from_result(Ok(json!({"matches":true}))), gate),
            ExitCode::SUCCESS
        );
        assert_eq!(
            cli_exit_code(&Reply::from_result(Ok(json!({}))), gate),
            ExitCode::FAILURE
        );
        assert_eq!(
            cli_exit_code(&Reply::from_result(Err(anyhow::anyhow!("closed"))), gate),
            ExitCode::FAILURE
        );
    }
}
