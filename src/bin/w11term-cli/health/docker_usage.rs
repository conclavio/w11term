use super::offline;
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use w11term::ssh::health::saved::docker_usage::{Archive, ArchiveView, Report, Selection, Sort};

pub(crate) const VERB: &str = "compare-docker-usage";
pub(crate) const HELP: &str = concat!(
    "w11term-cli compare-docker-usage (BEFORE AFTER | ARCHIVE) ",
    "[--sort cpu|memory|memory-limit] [--filter QUERY] [--changes-only | --all] ",
    "[--archive] [--output-file PATH]"
);

pub(crate) fn compare(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [first, rest @ ..] = args else {
        bail!("Provide two Docker usage snapshots or one comparison archive");
    };
    ensure!(
        !first.is_empty() && !first.starts_with("--"),
        "Provide two Docker usage snapshots or one comparison archive"
    );
    let (after, flags) = match rest {
        [after, flags @ ..] if !after.starts_with("--") => {
            ensure!(!after.is_empty(), "Provide an After Docker usage snapshot");
            (Some(after.as_str()), flags)
        }
        _ => (None, rest),
    };
    let mut sort = None;
    let mut filter = None;
    let mut output = None;
    let mut changes_only = None;
    let mut archive = false;
    let mut flags = flags.iter().peekable();
    while let Some(flag) = flags.next() {
        let target = match flag.as_str() {
            "--sort" => &mut sort,
            "--filter" => &mut filter,
            "--output-file" => &mut output,
            "--changes-only" | "--all" => {
                ensure!(
                    changes_only.is_none(),
                    "specify only one of --changes-only or --all"
                );
                changes_only = Some(flag == "--changes-only");
                continue;
            }
            "--archive" => {
                ensure!(!archive, "specify {flag} only once");
                archive = true;
                continue;
            }
            _ => bail!("unknown option {flag} for {VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            flags
                .next_if(|value| {
                    (flag == "--filter" || !value.is_empty()) && !value.starts_with("--")
                })
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    let sort = match sort {
        None => None,
        Some("cpu") => Some(Sort::Cpu),
        Some("memory") => Some(Sort::Memory),
        Some("memory-limit") => Some(Sort::MemoryLimit),
        _ => bail!("--sort requires cpu, memory, or memory-limit"),
    };
    let Pair {
        reports: [before, after],
        paths,
        view,
    } = Pair::open(first, after)?;
    let paths = paths.each_ref().map(PathBuf::as_path);
    let selection = Selection {
        query: filter.unwrap_or(&view.query),
        sort: sort.unwrap_or(view.sort),
        changes_only: changes_only.unwrap_or(view.changes_only),
    };
    offline::write_report(stdout, output, |file| {
        if archive {
            before.write_comparison_archive(&after, paths, selection, file)
        } else {
            before.write_comparison_markdown(&after, paths, selection, file)
        }
    })
}

struct Pair {
    reports: [Report; 2],
    paths: [PathBuf; 2],
    view: ArchiveView,
}

impl Pair {
    fn open(first: &str, after: Option<&str>) -> Result<Self> {
        if let Some(after) = after {
            let paths: [PathBuf; 2] = [first.into(), after.into()];
            let before =
                Report::open(&paths[0]).context("Opening the Before Docker usage snapshot")?;
            let after =
                Report::open(&paths[1]).context("Opening the After Docker usage snapshot")?;
            return Ok(Self {
                reports: [before, after],
                paths,
                view: ArchiveView {
                    sort: Sort::Cpu,
                    query: String::new(),
                    changes_only: false,
                },
            });
        }
        let archive = Archive::open(Path::new(first))
            .context("Opening the Docker usage comparison archive")?;
        Ok(Self {
            reports: [archive.before.report, archive.after.report],
            paths: [archive.before.name.into(), archive.after.name.into()],
            view: archive.view,
        })
    }
}
