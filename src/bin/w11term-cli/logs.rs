use super::offline;
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashSet,
    io::{BufWriter, Write},
    path::PathBuf,
};
use w11term::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        comparison::{Category, Comparison, Group, JsonRows, Sort},
        text::Query,
    },
};

pub(super) const VERB: &str = "compare-ssh-logs";
pub(super) const HELP: &str = concat!(
    "w11term-cli compare-ssh-logs (BEFORE AFTER | ARCHIVE) ",
    "[--category all|new|missing|frequency] [--sort message|change] ",
    "[--filter TEXT [--regex] [--match-case]] ",
    "[--group-regex PATTERN | --clear-grouping] [--swap] [--output-file PATH]\n",
    "Writes JSON. With --output-file, writes a JSON receipt to stdout."
);

pub(super) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (first, rest) = args
        .split_first()
        .filter(|(first, _)| !first.starts_with("--") && !first.is_empty())
        .context("Provide two SSH log snapshots or a saved comparison")?;
    let (second, flags) = match rest {
        [second, flags @ ..] if !second.starts_with("--") && !second.is_empty() => {
            (Some(second), flags)
        }
        _ => (None, rest),
    };
    let mut flags = flags.iter().map(String::as_str).peekable();
    let mut seen = HashSet::new();
    let mut group = None;
    let mut sort = None;
    let mut filter = Query::default();
    let mut grouping = None;
    let mut clear_grouping = false;
    let mut swapped = false;
    let mut output = None;
    while let Some(flag) = flags.next() {
        ensure!(seen.insert(flag), "Specify {flag} only once");
        let mut value = || {
            flags
                .next_if(|value| !value.starts_with("--") && !value.is_empty())
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag {
            "--category" => {
                group = Some(match value()? {
                    "all" => Group::All,
                    "new" => Group::Category(Category::New),
                    "missing" => Group::Category(Category::Missing),
                    "frequency" => Group::Category(Category::Frequency),
                    _ => bail!("--category requires all, new, missing, or frequency"),
                });
            }
            "--sort" => {
                sort = Some(match value()? {
                    "message" => Sort::Message,
                    "change" => Sort::Largest,
                    _ => bail!("--sort requires message or change"),
                });
            }
            "--filter" => filter.text = value()?.into(),
            "--regex" => filter.regex = true,
            "--match-case" => filter.match_case = true,
            "--group-regex" => grouping = Some(value()?.to_owned()),
            "--clear-grouping" => clear_grouping = true,
            "--swap" => swapped = true,
            "--output-file" => output = Some(value()?),
            _ => bail!("Unknown option {flag} for {VERB}"),
        }
    }
    ensure!(
        !filter.text.is_empty() || !(filter.regex || filter.match_case),
        "--regex and --match-case require --filter"
    );
    ensure!(
        !clear_grouping || (second.is_none() && grouping.is_none()),
        "--clear-grouping requires an archive and cannot be combined with --group-regex"
    );

    let cancel = TransferCancel::default();
    let first = PathBuf::from(first);
    let model = if let Some(second) = second {
        Comparison::open_grouped([first, PathBuf::from(second)], grouping, &cancel)?
    } else {
        let saved = Comparison::open_archive(first, &cancel)?;
        if (clear_grouping || grouping.is_some()) && grouping != saved.grouping {
            saved.regroup(grouping, &cancel)?
        } else {
            saved
        }
    };
    let current = group.is_some() || sort.is_some() || !filter.text.is_empty();
    if !current {
        return offline::write_report(stdout, output, |file| {
            model.write_json(BufWriter::new(file), swapped, JsonRows::All)
        });
    }
    let group = group.unwrap_or(Group::All);
    let sort = sort.unwrap_or_default();
    let table = model.view_table(group, sort, &filter, swapped, &cancel)?;
    offline::write_report(stdout, output, |file| {
        model.write_json(
            BufWriter::new(file),
            swapped,
            JsonRows::Current {
                group,
                filter: &filter,
                sort,
                table: &table,
            },
        )
    })
}
