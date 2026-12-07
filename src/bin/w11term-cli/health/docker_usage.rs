use super::offline;
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::Path};
use w11term::ssh::health::saved::docker_usage::{Report, Selection, Sort};

pub(crate) const VERB: &str = "compare-docker-usage";
pub(crate) const HELP: &str = concat!(
    "w11term-cli compare-docker-usage BEFORE AFTER ",
    "[--sort cpu|memory|memory-limit] [--filter QUERY] [--changes-only] [--output-file PATH]"
);

pub(crate) fn compare(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [before, after, flags @ ..] = args else {
        bail!("Provide a Before and After Docker usage snapshot");
    };
    for input in [before, after] {
        ensure!(
            !input.is_empty() && !input.starts_with("--"),
            "Provide a Before and After Docker usage snapshot"
        );
    }
    let mut sort = None;
    let mut filter = None;
    let mut output = None;
    let mut changes_only = false;
    let mut flags = flags.iter().peekable();
    while let Some(flag) = flags.next() {
        let target = match flag.as_str() {
            "--sort" => &mut sort,
            "--filter" => &mut filter,
            "--output-file" => &mut output,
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
    let sort = match sort {
        None | Some("cpu") => Sort::Cpu,
        Some("memory") => Sort::Memory,
        Some("memory-limit") => Sort::MemoryLimit,
        _ => bail!("--sort requires cpu, memory, or memory-limit"),
    };
    let (before_path, after_path) = (Path::new(before), Path::new(after));
    let before = Report::open(before_path).context("Opening the Before Docker usage snapshot")?;
    let after = Report::open(after_path).context("Opening the After Docker usage snapshot")?;
    offline::write_report(stdout, output, |file| {
        before.write_comparison_markdown(
            &after,
            [before_path, after_path],
            Selection {
                query: filter.unwrap_or_default(),
                sort,
                changes_only,
            },
            file,
        )
    })
}
