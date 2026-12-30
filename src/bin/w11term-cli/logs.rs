use super::{health::check_exit_code, offline};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashSet,
    io::{self, BufWriter, Write},
    path::{self, Path, PathBuf},
    process::ExitCode,
};
use w11term::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        archive::{self, Grouping, PackInput},
        comparison::{Category, Comparison, FirstDifference, Group, JsonRows, Limits, Sort},
        text::Query,
    },
};

#[path = "logs/bookmarks.rs"]
pub(super) mod bookmarks;
#[path = "logs/search.rs"]
pub(super) mod search;
#[path = "logs/timeline_bundle.rs"]
pub(super) mod timeline_bundle;
#[path = "logs/watch_verification.rs"]
pub(super) mod watch_verification;

pub(super) const VERB: &str = "compare-ssh-logs";
pub(super) const HELP: &str = concat!(
    "w11term-cli compare-ssh-logs (BEFORE AFTER | ARCHIVE) ",
    "[--category all|new|missing|frequency|timing] [--sort message|change|last] ",
    "[--filter TEXT [--regex] [--match-case] [--whole-word]] ",
    "[--group-regex PATTERN | --clear-grouping] [--swap] [--output-file PATH]\n",
    "Writes JSON. With --output-file, writes a JSON receipt to stdout.\n",
    "Use --first-difference to compare elapsed steps and find the first mismatch in file order. Supports filters, grouping and --swap.\n",
    "Use --archive --output-file PATH to save a reopenable .w11log bundle. ",
    "Archive export accepts grouping and swap options."
);
pub(super) const CHECK_VERB: &str = "check-ssh-logs";
pub(super) const CHECK_HELP: &str = concat!(
    "w11term-cli check-ssh-logs (BEFORE AFTER | ARCHIVE) ",
    "[--max-new N] [--max-increase N] [--max-missing N] [--max-decrease N] ",
    "[--max-delay-ms N] [--max-step-delay-ms N] [--require-same-order] ",
    "[--filter TEXT [--regex] [--match-case] [--whole-word]] ",
    "[--group-regex PATTERN | --clear-grouping] [--swap] [--allow-partial] [--output-file PATH]\n",
    "Specify at least one limit or --require-same-order. Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);
pub(super) const UNPACK_VERB: &str = "unpack-ssh-logs";
pub(super) const UNPACK_HELP: &str =
    "w11term-cli unpack-ssh-logs ARCHIVE --output-dir NEW_DIRECTORY";

pub(super) fn unpack(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [bundle, option, folder] = args else {
        bail!("Provide an SSH log comparison and --output-dir NEW_DIRECTORY");
    };
    ensure!(
        !bundle.is_empty()
            && !bundle.starts_with("--")
            && option == "--output-dir"
            && !folder.is_empty()
            && !folder.starts_with("--"),
        "Provide an SSH log comparison and --output-dir NEW_DIRECTORY"
    );
    let destination = path::absolute(folder)?;
    let unpacked = archive::unpack(Path::new(bundle), &destination, &TransferCancel::default())?;
    offline::write_reply(stdout, unpacked)
}

struct Inputs<'a> {
    first: &'a str,
    second: Option<&'a str>,
    filter: Query,
    grouping: Option<&'a str>,
    clear_grouping: bool,
    swapped: bool,
    output: Option<&'a str>,
}

fn parse<'a>(
    args: &'a [String],
    verb: &str,
    mut command_option: impl FnMut(&str, &mut dyn FnMut() -> Result<&'a str>) -> Result<bool>,
) -> Result<Inputs<'a>> {
    let (first, rest) = args
        .split_first()
        .filter(|(first, _)| !first.starts_with("--") && !first.is_empty())
        .context("Provide two SSH log snapshots or a saved comparison")?;
    let (second, flags) = match rest {
        [second, flags @ ..] if !second.starts_with("--") && !second.is_empty() => {
            (Some(second.as_str()), flags)
        }
        _ => (None, rest),
    };
    let mut flags = flags.iter().map(String::as_str).peekable();
    let mut seen = HashSet::new();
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
            "--filter" => filter.text = value()?.into(),
            "--regex" => filter.regex = true,
            "--match-case" => filter.match_case = true,
            "--whole-word" => filter.whole_word = true,
            "--group-regex" => grouping = Some(value()?),
            "--clear-grouping" => clear_grouping = true,
            "--swap" => swapped = true,
            "--output-file" => output = Some(value()?),
            _ => ensure!(
                command_option(flag, &mut value)?,
                "Unknown option {flag} for {verb}"
            ),
        }
    }
    ensure!(
        !filter.text.is_empty() || !(filter.regex || filter.match_case || filter.whole_word),
        "--regex, --match-case and --whole-word require --filter"
    );
    ensure!(
        !clear_grouping || (second.is_none() && grouping.is_none()),
        "--clear-grouping requires an archive and cannot be combined with --group-regex"
    );

    Ok(Inputs {
        first,
        second,
        filter,
        grouping,
        clear_grouping,
        swapped,
        output,
    })
}

impl Inputs<'_> {
    fn open(&self, cancel: &TransferCancel) -> Result<Comparison> {
        let first = PathBuf::from(self.first);
        let grouping = self.grouping.map(str::to_owned);
        if let Some(second) = self.second {
            Comparison::open_grouped([first, PathBuf::from(second)], grouping, cancel)
        } else {
            let saved = Comparison::open_archive(first, cancel)?;
            if (self.clear_grouping || grouping.is_some()) && grouping != saved.grouping {
                saved.regroup(grouping, cancel)
            } else {
                Ok(saved)
            }
        }
    }
}

pub(super) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let mut group = None;
    let mut sort = None;
    let mut write_archive = false;
    let mut first_difference = false;
    let inputs = parse(args, VERB, |flag, value| {
        match flag {
            "--category" => {
                group = Some(match value()? {
                    "all" => Group::All,
                    "new" => Group::Category(Category::New),
                    "missing" => Group::Category(Category::Missing),
                    "frequency" => Group::Category(Category::Frequency),
                    "timing" => Group::Timing,
                    _ => bail!("--category requires all, new, missing, frequency, or timing"),
                });
            }
            "--sort" => {
                sort = Some(match value()? {
                    "message" => Sort::Message,
                    "change" => Sort::Largest,
                    "last" => Sort::Last,
                    _ => bail!("--sort requires message, change or last"),
                });
            }
            "--archive" => write_archive = true,
            "--first-difference" => first_difference = true,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    let cancel = TransferCancel::default();
    if write_archive || first_difference {
        let first = Path::new(inputs.first);
        let source = inputs.second.map_or(PackInput::Bundle(first), |second| {
            PackInput::Snapshots([first, Path::new(second)])
        });
        let grouping = match inputs.grouping {
            Some(pattern) => Grouping::Replace(Some(pattern)),
            None if inputs.clear_grouping => Grouping::Replace(None),
            None => Grouping::Keep,
        };
        if first_difference {
            ensure!(
                !write_archive && group.is_none() && sort.is_none(),
                "--first-difference cannot be combined with --archive, --category or --sort"
            );
            let report =
                FirstDifference::open(source, grouping, &inputs.filter, inputs.swapped, &cancel)?;
            return offline::write_report(stdout, inputs.output, |output| {
                serde_json::to_writer(&mut *output, &report)?;
                writeln!(output)
            });
        }
        ensure!(
            group.is_none() && sort.is_none() && inputs.filter.text.is_empty(),
            "--archive cannot be combined with row filters, category, or sort options"
        );
        let path = inputs.output.context("--archive requires --output-file")?;
        return offline::write_report(stdout, Some(path), |output| {
            archive::pack(
                &mut BufWriter::new(output),
                source,
                grouping,
                inputs.swapped,
                &cancel,
            )
            .map_err(io::Error::other)
        });
    }
    let model = inputs.open(&cancel)?;
    let Inputs {
        filter,
        swapped,
        output,
        ..
    } = inputs;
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

pub(super) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let mut limits = Limits::default();
    let mut allow_partial = false;
    let inputs = parse(args, CHECK_VERB, |flag, value| {
        let limit = match flag {
            "--max-new" => &mut limits.max_new,
            "--max-increase" => &mut limits.max_increase,
            "--max-missing" => &mut limits.max_missing,
            "--max-decrease" => &mut limits.max_decrease,
            "--require-same-order" => {
                limits.require_same_order = true;
                return Ok(true);
            }
            "--max-delay-ms" | "--max-step-delay-ms" => {
                let maximum = value()?
                    .parse()
                    .with_context(|| format!("{flag} requires a nonnegative integer"))?;
                if flag == "--max-step-delay-ms" {
                    limits.max_step_delay_ms = Some(maximum);
                } else {
                    limits.max_delay_ms = Some(maximum);
                }
                return Ok(true);
            }
            "--allow-partial" => {
                allow_partial = true;
                return Ok(true);
            }
            _ => return Ok(false),
        };
        *limit = Some(
            value()?
                .parse()
                .with_context(|| format!("{flag} requires a nonnegative integer"))?,
        );
        Ok(true)
    })?;
    limits.validate()?;
    let cancel = TransferCancel::default();
    let model = inputs.open(&cancel)?;
    let report = model.check(
        &inputs.filter,
        inputs.swapped,
        limits,
        allow_partial,
        &cancel,
    )?;
    offline::write_report(stdout, inputs.output, |output| {
        report.write(BufWriter::new(output))
    })?;
    Ok(check_exit_code(report.outcome))
}
