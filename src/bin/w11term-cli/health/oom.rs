use super::{check_exit_code, history, offline};
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::Path, process::ExitCode};

pub(crate) const VERB: &str = "check-ssh-health-oom";
pub(crate) const HELP: &str = concat!(
    "w11term-cli check-ssh-health-oom HISTORY --max-kills N [--output-file PATH]\n",
    "Check OOM kills from the first through the last retained sample. ",
    "Exit 0 passes, exit 2 exceeds the limit, and exit 1 is inconclusive or an error."
);

pub(crate) fn check_file(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (path, flags) = args
        .split_first()
        .filter(|(path, _)| !path.is_empty() && !path.starts_with("--"))
        .context("Provide an exported SSH Health history")?;
    let (mut kills, mut output_file) = (None, None);
    let mut flags = flags.iter().peekable();
    while let Some(flag) = flags.next() {
        let target = match flag.as_str() {
            "--max-kills" => &mut kills,
            "--output-file" => &mut output_file,
            _ => bail!("unknown option {flag} for {VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            flags
                .next_if(|value| !value.is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    let maximum_kills = kills
        .context("Specify --max-kills")?
        .parse::<u64>()
        .context("--max-kills requires a nonnegative integer")?;
    let history = history::SavedHistory::open(Path::new(path))?;
    let report = history::oom::Report::new(&history, maximum_kills);
    offline::write_report(stdout, output_file, |output| report.write(output))?;
    Ok(check_exit_code(report.outcome))
}
