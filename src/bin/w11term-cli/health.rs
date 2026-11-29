use super::offline;
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::Path};
use w11term::ssh::health::saved::Document;

pub(super) const COMPARE_VERB: &str = "compare-ssh-health";
pub(super) const COMPARE_HELP: &str = "w11term-cli compare-ssh-health (BEFORE AFTER | COMPARISON) [--format markdown|json] [--changes-only] [--output-file PATH]";

pub(super) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let mut args = args.iter().peekable();
    let before = args
        .next_if(|arg| !arg.starts_with("--"))
        .context("Provide two SSH Health snapshots or a saved comparison")?;
    let after = args.next_if(|arg| !arg.starts_with("--"));
    let mut format = None;
    let mut output_file = None;
    let mut changes_only = false;
    while let Some(flag) = args.next() {
        let target = match flag.as_str() {
            "--format" => &mut format,
            "--output-file" => &mut output_file,
            "--changes-only" => {
                ensure!(!changes_only, "specify --changes-only only once");
                changes_only = true;
                continue;
            }
            _ => bail!("unknown option {flag} for {COMPARE_VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            args.next_if(|arg| !arg.starts_with("--") && !arg.is_empty())
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    let markdown = match format {
        None | Some("markdown") => true,
        Some("json") => false,
        Some(_) => bail!("--format requires markdown or json"),
    };
    ensure!(
        markdown || !changes_only,
        "--changes-only requires Markdown output"
    );
    let comparison = if let Some(after) = after {
        Document::compare(Path::new(before), Path::new(after))?
    } else {
        Document::open_archive(Path::new(before))?
    };
    if markdown {
        offline::write_report(stdout, output_file, |dest| {
            comparison.write_comparison_markdown(dest, changes_only)
        })
    } else {
        let archive = comparison
            .archive
            .as_ref()
            .context("An SSH Health comparison is required")?;
        offline::write_report(stdout, output_file, |dest| archive.write(dest))
    }
}
