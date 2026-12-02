use super::super::offline;
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::Path};
use w11term::ssh::health::process_memory::comparison::Comparison;

pub(crate) const VERB: &str = "compare-ssh-process-memory";
pub(crate) const HELP: &str = "w11term-cli compare-ssh-process-memory BEFORE AFTER [--format json|markdown] [--changes-only] [--output-file PATH]";

pub(crate) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [before, after, flags @ ..] = args else {
        bail!("Provide Before and After SSH process memory reports");
    };
    ensure!(
        [before, after]
            .into_iter()
            .all(|path| !path.is_empty() && !path.starts_with("--")),
        "Provide Before and After SSH process memory reports"
    );
    let paths = [Path::new(before), Path::new(after)];
    let mut flags = flags.iter().peekable();
    let mut format = None;
    let mut output_file = None;
    let mut changes_only = false;
    while let Some(flag) = flags.next() {
        let target = match flag.as_str() {
            "--format" => &mut format,
            "--output-file" => &mut output_file,
            "--changes-only" => {
                ensure!(!changes_only, "specify {flag} only once");
                changes_only = true;
                continue;
            }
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
    let markdown = match format {
        None | Some("json") => false,
        Some("markdown") => true,
        Some(_) => bail!("--format requires json or markdown"),
    };
    let comparison = Comparison::open(paths)?;
    offline::write_report(stdout, output_file, |output| {
        if markdown {
            comparison.write_markdown(paths, output, changes_only)
        } else {
            comparison.write_json(paths, output, changes_only)
        }
    })
}
