use super::offline;
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::Path, process::ExitCode, sync::Arc};
use w11term::ssh::health::{
    HISTORY_SLOTS,
    group::{
        comparison::{Comparison as GroupComparison, Limits as GroupLimits, VerdictComparison},
        report::Report as GroupReport,
        rollout_setup::NamedPolicy,
        watch::evidence::comparison::{
            Comparison as WatchComparison, HostEvidenceFilter, HostSelection, HostSort,
        },
    },
    memory_activity::Metric as MemoryMetric,
    saved::{Archive, Budget, Document, Metric, Outcome, StorageDirection, history},
};

#[path = "health/descriptor.rs"]
pub(super) mod descriptor;
#[path = "health/docker_usage.rs"]
pub(super) mod docker_usage;
#[path = "health/live_group.rs"]
pub(super) mod live_group;
#[path = "health/oom.rs"]
pub(super) mod oom;
#[path = "health/oom_bundle.rs"]
pub(super) mod oom_bundle;
#[path = "health/process_memory.rs"]
pub(super) mod process_memory;
#[path = "health/process_storage_history.rs"]
pub(super) mod process_storage_history;
#[path = "health/rollout.rs"]
pub(super) mod rollout;
#[path = "health/watch_evidence.rs"]
pub(super) mod watch_evidence;

pub(super) const COMPARE_VERB: &str = "compare-ssh-health";
pub(super) const COMPARE_HELP: &str = "w11term-cli compare-ssh-health (BEFORE AFTER | COMPARISON) [--format markdown|json] [--changes-only] [--output-file PATH]";
pub(super) const COMPARE_GROUP_VERB: &str = "compare-ssh-group-health";
pub(super) const COMPARE_GROUP_HELP: &str = "w11term-cli compare-ssh-group-health BEFORE AFTER [--format json|markdown] [--output-file PATH]";
pub(super) const COMPARE_GROUP_CHECKS_VERB: &str = "compare-ssh-group-health-checks";
pub(super) const COMPARE_GROUP_CHECKS_HELP: &str = "w11term-cli compare-ssh-group-health-checks BEFORE_CHECK AFTER_CHECK [--changes-only] [--format json|markdown] [--output-file PATH]";
pub(super) const COMPARE_GROUP_WATCHES_VERB: &str = "compare-ssh-group-health-watches";
pub(super) const COMPARE_GROUP_WATCHES_HELP: &str = concat!(
    "w11term-cli compare-ssh-group-health-watches (BEFORE_WATCH AFTER_WATCH | COMPARISON_ARCHIVE) ",
    "[--policy PATH | LIMITS | --recorded-policies] [--host USER@HOST:PORT | --require-passing-repeat | --require-no-regressions] ",
    "[--swap] [--host-query TEXT] [--host-evidence FILTER] [--sort ORDER] ",
    "[--format json|markdown|archive] [--output-file PATH]\n",
    "Apply the same policy to both watches. LIMITS: --max-cpu-increase-pp N, --max-ram-increase-mib N, --max-load-increase N, --max-root-space-drop-mib N, --max-root-inode-drop N.\n",
    "--host exports both histories for one endpoint as JSON. ",
    "--host-query matches names and SSH addresses. Host evidence filters: all, any-breach, after-only, before-only, both-breached, no-breach, regressed, recovered, either-gap, after-gap, before-gap.\n",
    "Host orders: ssh-address, host-name, after-breaches, after-gaps.\n",
    "--swap exchanges Before and After for the report, rollout gates, and any archive export.\n",
    "An archive restores its saved shared policy. Use --recorded-policies to compare the recorded verdicts.\n",
    "With a rollout gate, the full comparison determines the exit code. Exit 0 passes and exit 1 is inconclusive or an error. ",
    "--require-passing-repeat exits 2 on a comparable breach. --require-no-regressions exits 2 on a verified regression."
);
pub(super) const CHECK_GROUP_VERB: &str = "check-ssh-group-health";
pub(super) const CHECK_GROUP_HELP: &str = concat!(
    "w11term-cli check-ssh-group-health (BEFORE AFTER [--policy PATH | LIMITS] | --setup FILE AFTER) [--output-file PATH]\n",
    "LIMITS: --max-cpu-increase-pp N, --max-ram-increase-mib N, --max-load-increase N, --max-root-space-drop-mib N, --max-root-inode-drop N.\n",
    "A rollout setup supplies both the baseline and limits. Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);
pub(super) const SAVE_GROUP_POLICY_VERB: &str = "save-ssh-group-health-policy";
pub(super) const SAVE_GROUP_POLICY_HELP: &str = concat!(
    "w11term-cli save-ssh-group-health-policy --output-file PATH ",
    "[--max-cpu-increase-pp N] [--max-ram-increase-mib N] [--max-load-increase N] [--max-root-space-drop-mib N] [--max-root-inode-drop N]\n",
    "Specify at least one limit."
);
pub(super) const COMPARE_HISTORY_VERB: &str = "compare-ssh-health-history";
pub(super) const COMPARE_HISTORY_HELP: &str = "w11term-cli compare-ssh-health-history (BEFORE AFTER | ARCHIVE) [--format json|markdown] [--changes-only | --archive] [--output-file PATH]";
pub(super) const CHECK_VERB: &str = "check-ssh-health";
pub(super) const CHECK_HELP: &str = concat!(
    "w11term-cli check-ssh-health (BEFORE AFTER | COMPARISON) [--max-cpu-increase-pp N] ",
    "[--max-memory-drop-mib N] [--max-io-full-increase-pp N] ",
    "[--max-process-read-increase-bps NAME=N] [--max-process-write-increase-bps NAME=N] ",
    "[--max-process-major-fault-increase-per-second NAME=N] [--output-file PATH]\n",
    "Specify at least one limit. Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);
pub(super) const CHECK_HISTORY_VERB: &str = "check-ssh-health-history";
pub(super) const CHECK_HISTORY_HELP: &str = concat!(
    "w11term-cli check-ssh-health-history (BEFORE AFTER | ARCHIVE) [--max-cpu-peak-increase-pp N] ",
    "[--max-ram-peak-increase-pp N] [--max-io-full-peak-increase-pp N] ",
    "[--max-swap-in-increase-pages-per-second N] [--max-swap-out-increase-pages-per-second N] ",
    "[--max-major-fault-increase-per-second N] ",
    "[--disk MAJOR:MINOR] [--max-disk-read-wait-increase-ms N] ",
    "[--max-disk-write-wait-increase-ms N] [--max-disk-queue-increase N] ",
    "[--min-samples N] [--output-file PATH]\n",
    "Specify at least one limit. Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);

struct Inputs<'a> {
    before: &'a Path,
    after: Option<&'a Path>,
}

fn inputs(args: &[String]) -> Result<(Inputs<'_>, &[String])> {
    let (first, rest) = args
        .split_first()
        .filter(|(first, _)| !first.starts_with("--") && !first.is_empty())
        .context("Provide two SSH Health snapshots or a saved comparison")?;
    let (after, rest) = match rest {
        [second, flags @ ..] if !second.starts_with("--") => (Some(Path::new(second)), flags),
        _ => (None, rest),
    };
    Ok((
        Inputs {
            before: Path::new(first),
            after,
        },
        rest,
    ))
}

pub(super) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (Inputs { before, after }, flags) = inputs(args)?;
    let mut args = flags.iter().peekable();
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
        Document::compare(before, after)?
    } else {
        Document::open_archive(before)?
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

fn group_paths(args: &[String]) -> Result<(&Path, &Path, &[String])> {
    let [before, after, flags @ ..] = args else {
        bail!("Provide two saved SSH group Health reports");
    };
    ensure!(
        [before, after]
            .iter()
            .all(|path| !path.is_empty() && !path.starts_with("--")),
        "Provide two saved SSH group Health reports"
    );
    Ok((Path::new(before), Path::new(after), flags))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum WatchGate {
    PassingRepeat,
    NoRegressions,
}

struct GroupComparisonFlags<'a> {
    markdown: bool,
    archive: bool,
    output_file: Option<&'a str>,
    host: Option<&'a str>,
    host_query: Option<&'a str>,
    host_evidence: Option<HostEvidenceFilter>,
    host_sort: Option<HostSort>,
    swap: bool,
    changes_only: bool,
    gate: Option<WatchGate>,
    shared_policy: GroupLimitInput<'a>,
    recorded_policies: bool,
}

fn group_comparison_flags<'a>(flags: &'a [String], verb: &str) -> Result<GroupComparisonFlags<'a>> {
    let mut flags = flags.iter().peekable();
    let mut format = None;
    let mut output_file = None;
    let mut host = None;
    let mut host_query = None;
    let mut host_evidence = None;
    let mut host_sort = None;
    let mut swap = false;
    let mut changes_only = false;
    let mut gate = None;
    let mut shared_policy = GroupLimitInput::default();
    let mut recorded_policies = false;
    while let Some(flag) = flags.next() {
        let mut value = || {
            flags
                .next_if(|arg| !arg.is_empty() && !arg.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))
                .map(String::as_str)
        };
        let target = match flag.as_str() {
            "--format" => &mut format,
            "--output-file" => &mut output_file,
            "--host" if verb == COMPARE_GROUP_WATCHES_VERB => &mut host,
            "--host-query" if verb == COMPARE_GROUP_WATCHES_VERB => &mut host_query,
            "--host-evidence" if verb == COMPARE_GROUP_WATCHES_VERB => &mut host_evidence,
            "--sort" if verb == COMPARE_GROUP_WATCHES_VERB => &mut host_sort,
            "--swap" if verb == COMPARE_GROUP_WATCHES_VERB => {
                ensure!(!swap, "specify {flag} only once");
                swap = true;
                continue;
            }
            "--changes-only" if verb == COMPARE_GROUP_CHECKS_VERB => {
                ensure!(!changes_only, "specify {flag} only once");
                changes_only = true;
                continue;
            }
            "--require-passing-repeat" | "--require-no-regressions"
                if verb == COMPARE_GROUP_WATCHES_VERB =>
            {
                let requested = if flag == "--require-passing-repeat" {
                    WatchGate::PassingRepeat
                } else {
                    WatchGate::NoRegressions
                };
                ensure!(gate != Some(requested), "specify {flag} only once");
                ensure!(
                    gate.is_none(),
                    "--require-passing-repeat and --require-no-regressions cannot be combined"
                );
                gate = Some(requested);
                continue;
            }
            "--recorded-policies" if verb == COMPARE_GROUP_WATCHES_VERB => {
                ensure!(!recorded_policies, "specify {flag} only once");
                recorded_policies = true;
                continue;
            }
            "--policy"
            | "--max-cpu-increase-pp"
            | "--max-ram-increase-mib"
            | "--max-root-space-drop-mib"
            | "--max-root-inode-drop"
            | "--max-load-increase"
                if verb == COMPARE_GROUP_WATCHES_VERB =>
            {
                shared_policy.apply(flag, value()?, verb)?;
                continue;
            }
            _ => bail!("unknown option {flag} for {verb}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(value()?);
    }
    let (markdown, archive) = match format {
        None | Some("json") => (false, false),
        Some("markdown") => (true, false),
        Some("archive") if verb == COMPARE_GROUP_WATCHES_VERB => (false, true),
        Some(_) if verb == COMPARE_GROUP_WATCHES_VERB => {
            bail!("--format requires json, markdown, or archive")
        }
        Some(_) => bail!("--format requires json or markdown"),
    };
    Ok(GroupComparisonFlags {
        markdown,
        archive,
        output_file,
        host,
        host_query,
        host_evidence: host_evidence.map(str::parse).transpose()?,
        host_sort: host_sort.map(str::parse).transpose()?,
        swap,
        changes_only,
        gate,
        shared_policy,
        recorded_policies,
    })
}

pub(super) fn compare_group_files(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (before, after, flags) = group_paths(args)?;
    let options = group_comparison_flags(flags, COMPARE_GROUP_VERB)?;
    let comparison = GroupComparison::open(before, after)?;
    offline::write_report(stdout, options.output_file, |dest| {
        if options.markdown {
            comparison.write_markdown(dest)
        } else {
            comparison.write_json(dest)
        }
    })
}

pub(super) fn compare_group_checks(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (before, after, flags) = group_paths(args)?;
    let options = group_comparison_flags(flags, COMPARE_GROUP_CHECKS_VERB)?;
    let comparison = VerdictComparison::open(before, after)?;
    offline::write_report(stdout, options.output_file, |dest| {
        if options.markdown {
            comparison.write_markdown(dest, options.changes_only)
        } else {
            comparison.write_json(dest, options.changes_only)
        }
    })
}

pub(super) fn compare_group_watches(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (Inputs { before, after }, flags) = inputs(args)?;
    let options = group_comparison_flags(flags, COMPARE_GROUP_WATCHES_VERB)?;
    let selected = options.host_query.is_some()
        || options.host_evidence.is_some()
        || options.host_sort.is_some();
    ensure!(
        !selected || (options.host.is_none() && !options.archive),
        "--host-query, --host-evidence, and --sort require comparison JSON or Markdown without --host"
    );
    ensure!(
        options.host.is_none() || (!options.markdown && !options.archive && options.gate.is_none()),
        "--host requires JSON output and cannot be combined with a rollout gate"
    );
    ensure!(
        !options.recorded_policies
            || matches!(options.shared_policy, GroupLimitInput::Inline(limits) if limits.is_empty()),
        "--recorded-policies cannot be combined with --policy or inline limits"
    );
    let policy = options.shared_policy.resolve_override()?;
    let comparison = if let Some(after) = after {
        let (before, after) = if options.swap {
            (after, before)
        } else {
            (before, after)
        };
        WatchComparison::open_with_policy(before, after, policy)?
    } else {
        let archived = if options.recorded_policies {
            WatchComparison::open_archive_with_recorded_policies(before)?
        } else {
            WatchComparison::open_archive_with_policy(before, policy)?
        };
        if options.swap {
            archived.swapped()?
        } else {
            archived
        }
    };
    if let Some(host) = options.host {
        let report = comparison.host_history_comparison(host)?;
        offline::write_report(stdout, options.output_file, |dest| report.write(dest))?;
        return Ok(ExitCode::SUCCESS);
    }
    ensure!(
        !options.archive || comparison.can_save_archive(),
        "--format archive requires two watch files, a swapped order, or a change to the saved policy"
    );
    let query = options.host_query.unwrap_or_default();
    let evidence = options.host_evidence.unwrap_or_default();
    let sort = options.host_sort.unwrap_or_default();
    let shown = selected.then(|| comparison.selected_host_indices(query, evidence, sort));
    offline::write_report(stdout, options.output_file, |dest| {
        if let Some(shown) = shown.as_deref() {
            let selection = HostSelection {
                indices: shown,
                query,
                evidence,
                sort,
            };
            if options.markdown {
                comparison.write_shown_hosts_markdown(dest, selection)
            } else {
                comparison.write_shown_hosts_json(dest, selection)
            }
        } else if options.archive {
            comparison
                .write_archive(dest)
                .map_err(std::io::Error::other)
        } else if options.markdown {
            comparison.write_markdown(dest)
        } else {
            comparison.write_json(dest)
        }
    })?;
    Ok(match options.gate {
        Some(WatchGate::PassingRepeat) => check_exit_code(comparison.repeat_gate().outcome),
        Some(WatchGate::NoRegressions) => check_exit_code(comparison.regression_gate().outcome),
        None => ExitCode::SUCCESS,
    })
}

pub(super) fn check_group_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let mut flags = args.iter().peekable();
    let mut reports = Vec::new();
    let mut setup = None;
    let mut limits = GroupLimitInput::default();
    let mut output_file = None;
    while let Some(flag) = flags.next() {
        if !flag.starts_with("--") {
            ensure!(
                !flag.is_empty() && reports.len() < 2,
                "Provide two saved SSH group Health reports or one current report with --setup"
            );
            reports.push(Path::new(flag));
            continue;
        }
        let mut value = || {
            flags
                .next_if(|arg| !arg.is_empty() && !arg.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--setup" => {
                ensure!(
                    setup.replace(Path::new(value()?)).is_none(),
                    "specify --setup only once"
                );
            }
            "--output-file" => {
                ensure!(output_file.is_none(), "specify {flag} only once");
                output_file = Some(value()?.as_str());
            }
            _ => limits.apply(flag, value()?, CHECK_GROUP_VERB)?,
        }
    }
    let (baseline, after) = match reports.as_slice() {
        [before, after] => (Some(*before), *after),
        [after] if setup.is_some() => (None, *after),
        _ => bail!("Provide two saved SSH group Health reports or one current report with --setup"),
    };
    let inputs = GroupCheckSource::new(baseline, setup, limits)?.resolve()?;
    let current = GroupReport::load(after).context("Loading the current group Health report")?;
    if let Some(expected) = &inputs.rollout_roster {
        ensure!(
            current.rollout_roster_digest()? == *expected,
            "The saved rollout setup and the current report must have the same SSH addresses"
        );
    }
    let comparison = GroupComparison::new(&inputs.baseline, &current)?;
    let report = comparison.check(&inputs.limits)?;
    offline::write_report(stdout, output_file, |dest| report.write(dest))?;
    Ok(check_exit_code(report.outcome))
}

#[derive(Clone, Copy)]
enum GroupCheckSource<'a> {
    Report(&'a Path, GroupLimitInput<'a>),
    Setup(&'a Path),
}

struct GroupCheckInputs {
    baseline: Arc<GroupReport>,
    limits: GroupLimits,
    policy_name: String,
    rollout_roster: Option<String>,
    pinned_roster: Option<String>,
}

impl GroupCheckInputs {
    fn for_setup(baseline: GroupReport, policy: NamedPolicy) -> Result<Self> {
        let roster = baseline.rollout_roster_digest()?;
        Ok(Self::with_policy(Arc::new(baseline), policy, Some(roster)))
    }

    fn with_policy(
        baseline: Arc<GroupReport>,
        policy: NamedPolicy,
        rollout_roster: Option<String>,
    ) -> Self {
        Self {
            baseline,
            limits: policy.limits,
            policy_name: policy.name,
            rollout_roster,
            pinned_roster: None,
        }
    }
}

impl<'a> GroupCheckSource<'a> {
    fn new(
        baseline: Option<&'a Path>,
        setup: Option<&'a Path>,
        limits: GroupLimitInput<'a>,
    ) -> Result<Self> {
        if let Some(setup) = setup {
            ensure!(
                baseline.is_none(),
                "--setup cannot be combined with a separate baseline"
            );
            ensure!(
                matches!(limits, GroupLimitInput::Inline(limits) if limits.is_empty()),
                "--setup cannot be combined with --policy or inline Health limits"
            );
            Ok(Self::Setup(setup))
        } else {
            Ok(Self::Report(
                baseline.context("--baseline or --setup is required")?,
                limits,
            ))
        }
    }

    fn resolve(self) -> Result<GroupCheckInputs> {
        match self {
            Self::Report(path, source) => {
                let policy = source.resolve_policy()?;
                let baseline =
                    GroupReport::load(path).context("Loading the baseline group Health report")?;
                Ok(GroupCheckInputs::with_policy(
                    Arc::new(baseline),
                    policy,
                    None,
                ))
            }
            Self::Setup(path) => {
                let (baseline, policy) = rollout::load(path)?;
                GroupCheckInputs::for_setup(baseline, policy)
            }
        }
    }
}

#[derive(Clone, Copy)]
enum GroupLimitInput<'a> {
    Inline(GroupLimits),
    Policy(&'a Path),
}

impl Default for GroupLimitInput<'_> {
    fn default() -> Self {
        Self::Inline(GroupLimits::default())
    }
}

impl<'a> GroupLimitInput<'a> {
    fn apply(&mut self, flag: &str, value: &'a str, verb: &str) -> Result<()> {
        const MIXED: &str = "--policy cannot be combined with inline Health limits";
        if let Self::Inline(limits) = self
            && flag == "--policy"
        {
            ensure!(limits.is_empty(), "{MIXED}");
            *self = Self::Policy(Path::new(value));
            return Ok(());
        }
        match (self, flag) {
            (Self::Policy(_), "--policy") => bail!("specify --policy only once"),
            (Self::Inline(limits), _) => group_limit(limits, flag, value, verb),
            (
                Self::Policy(_),
                "--max-cpu-increase-pp"
                | "--max-ram-increase-mib"
                | "--max-load-increase"
                | "--max-root-space-drop-mib"
                | "--max-root-inode-drop",
            ) => bail!("{MIXED}"),
            (Self::Policy(_), _) => bail!("unknown option {flag} for {verb}"),
        }
    }

    fn resolve_policy(self) -> Result<NamedPolicy> {
        match self {
            Self::Inline(limits) => {
                limits.validate()?;
                Ok(NamedPolicy {
                    name: "Inline limits".into(),
                    limits,
                })
            }
            Self::Policy(path) => {
                NamedPolicy::load(path).context("Loading the SSH group Health policy")
            }
        }
    }

    fn resolve_override(self) -> Result<Option<NamedPolicy>> {
        match self {
            Self::Inline(limits) if limits.is_empty() => Ok(None),
            input => input.resolve_policy().map(Some),
        }
    }
}

pub(super) fn save_group_policy(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let mut flags = args.iter().peekable();
    let mut limits = GroupLimits::default();
    let mut output_file = None;
    while let Some(flag) = flags.next() {
        let value = flags
            .next_if(|arg| !arg.is_empty() && !arg.starts_with("--"))
            .with_context(|| format!("{flag} requires a value"))?;
        if flag == "--output-file" {
            ensure!(output_file.is_none(), "specify --output-file only once");
            output_file = Some(value.as_str());
        } else {
            group_limit(&mut limits, flag, value, SAVE_GROUP_POLICY_VERB)?;
        }
    }
    let output_file = output_file.context("--output-file is required")?;
    limits.validate()?;
    offline::write_report(stdout, Some(output_file), |dest| limits.write_policy(dest))
}

fn group_limit(limits: &mut GroupLimits, flag: &str, value: &str, verb: &str) -> Result<()> {
    match flag {
        "--max-cpu-increase-pp" => {
            ensure!(
                limits.cpu_increase_hundredths_pp.is_none(),
                "specify {flag} only once"
            );
            limits.cpu_increase_hundredths_pp =
                Some(offline::parse_percentage_points(flag, value)?);
        }
        "--max-ram-increase-mib" | "--max-root-space-drop-mib" => {
            let slot = if flag == "--max-root-space-drop-mib" {
                &mut limits.root_available_drop_bytes
            } else {
                &mut limits.memory_used_increase_bytes
            };
            ensure!(slot.is_none(), "specify {flag} only once");
            let bytes = value
                .parse::<u64>()
                .ok()
                .and_then(|mib| mib.checked_mul(1024 * 1024))
                .with_context(|| {
                    format!("{flag} requires a nonnegative integer that fits in bytes")
                })?;
            *slot = Some(bytes);
        }
        "--max-root-inode-drop" => {
            ensure!(
                limits.root_free_drop_inodes.is_none(),
                "specify {flag} only once"
            );
            limits.root_free_drop_inodes = Some(
                value
                    .parse::<u64>()
                    .with_context(|| format!("{flag} requires a nonnegative integer"))?,
            );
        }
        "--max-load-increase" => {
            ensure!(
                limits.load_increase_thousandths.is_none(),
                "specify {flag} only once"
            );
            limits.load_increase_thousandths =
                Some(history::parse_thousandths(value).context("Invalid --max-load-increase")?);
        }
        _ => bail!("unknown option {flag} for {verb}"),
    }
    Ok(())
}

pub(super) fn check_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (Inputs { before, after }, flags) = inputs(args)?;
    let mut flags = flags.iter().peekable();
    let mut budgets = Vec::<Budget>::new();
    let mut output_file = None;
    while let Some(flag) = flags.next() {
        let direction = match flag.as_str() {
            "--max-process-read-increase-bps" => Some(StorageDirection::Read),
            "--max-process-write-increase-bps" => Some(StorageDirection::Write),
            _ => None,
        };
        if direction.is_some() || flag == "--max-process-major-fault-increase-per-second" {
            let format = if direction.is_some() {
                "NAME=BYTES"
            } else {
                "NAME=RATE"
            };
            let value = flags
                .next()
                .with_context(|| format!("{flag} requires {format}"))?;
            let (name, maximum) = value
                .rsplit_once('=')
                .filter(|(name, _)| !name.is_empty())
                .with_context(|| format!("{flag} requires {format}"))?;
            let (metric, maximum) = if let Some(direction) = direction {
                let rate = maximum
                    .parse::<u64>()
                    .with_context(|| format!("{flag} requires a nonnegative integer byte rate"))?;
                (
                    Metric::ProcessStorageIncrease {
                        name: name.into(),
                        direction,
                    },
                    rate,
                )
            } else {
                let rate = history::parse_thousandths(maximum)
                    .with_context(|| format!("Invalid {flag}"))?;
                (
                    Metric::ProcessMajorFaultIncrease { name: name.into() },
                    rate,
                )
            };
            ensure!(
                budgets.iter().all(|budget| budget.metric != metric),
                "specify {flag} only once for each process"
            );
            budgets.push(Budget { metric, maximum });
            continue;
        }
        let mut value = || {
            flags
                .next_if(|arg| !arg.starts_with("--") && !arg.is_empty())
                .with_context(|| format!("{flag} requires a value"))
        };
        let metric = match flag.as_str() {
            "--max-cpu-increase-pp" => Metric::CpuIncrease,
            "--max-memory-drop-mib" => Metric::AvailableMemoryDrop,
            "--max-io-full-increase-pp" => Metric::IoFull10sIncrease,
            "--output-file" => {
                ensure!(output_file.is_none(), "specify {flag} only once");
                output_file = Some(value()?.as_str());
                continue;
            }
            _ => bail!("unknown option {flag} for {CHECK_VERB}"),
        };
        ensure!(
            budgets.iter().all(|budget| budget.metric != metric),
            "specify {flag} only once"
        );
        let value = value()?;
        let maximum = if metric == Metric::AvailableMemoryDrop {
            value
                .parse::<u64>()
                .ok()
                .and_then(|mib| mib.checked_mul(1024 * 1024))
                .context(
                    "--max-memory-drop-mib requires a nonnegative integer that fits in bytes",
                )?
        } else {
            u64::from(offline::parse_percentage_points(flag, value)?)
        };
        budgets.push(Budget { metric, maximum });
    }
    ensure!(
        !budgets.is_empty(),
        "Specify at least one SSH Health budget"
    );
    let archive = match after {
        Some(after) => Archive::from_files(before, after)?,
        None => Archive::open(before)?,
    };
    let report = archive.check(&budgets)?;
    offline::write_report(stdout, output_file, |output| report.write(output))?;
    Ok(check_exit_code(report.outcome))
}

pub(super) fn check_exit_code(outcome: Outcome) -> ExitCode {
    match outcome {
        Outcome::Passed => ExitCode::SUCCESS,
        Outcome::Exceeded => ExitCode::from(2),
        Outcome::Inconclusive => ExitCode::FAILURE,
    }
}

fn history_inputs(args: &[String]) -> Result<(Inputs<'_>, &[String])> {
    let (before, rest) = args
        .split_first()
        .filter(|(first, _)| !first.is_empty() && !first.starts_with("--"))
        .context("Provide Before and After SSH Health histories or a comparison archive")?;
    let (after, flags) = match rest {
        [after, flags @ ..] if !after.starts_with("--") => {
            ensure!(!after.is_empty(), "Provide an After SSH Health history");
            (Some(Path::new(after)), flags)
        }
        _ => (None, rest),
    };
    Ok((
        Inputs {
            before: Path::new(before),
            after,
        },
        flags,
    ))
}

fn open_history_comparison(input: Inputs<'_>) -> Result<history::Comparison> {
    match input.after {
        Some(after) => history::Comparison::open(input.before, after),
        None => history::Comparison::open_archive(input.before),
    }
}

pub(super) fn compare_histories(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (inputs, flags) = history_inputs(args)?;
    let mut flags = flags.iter().peekable();
    let mut changes_only = false;
    let mut archive = false;
    let mut format = None;
    let mut output_file = None;
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--changes-only" => {
                ensure!(!changes_only, "specify --changes-only only once");
                changes_only = true;
            }
            "--archive" => {
                ensure!(!archive, "specify --archive only once");
                archive = true;
            }
            "--format" => {
                ensure!(format.is_none(), "specify --format only once");
                format = Some(
                    flags
                        .next_if(|arg| !arg.starts_with("--") && !arg.is_empty())
                        .context("--format requires a value")?
                        .as_str(),
                );
            }
            "--output-file" => {
                ensure!(output_file.is_none(), "specify --output-file only once");
                output_file = Some(
                    flags
                        .next_if(|arg| !arg.starts_with("--") && !arg.is_empty())
                        .context("--output-file requires a path")?
                        .as_str(),
                );
            }
            _ => bail!("unknown option {flag} for {COMPARE_HISTORY_VERB}"),
        }
    }
    ensure!(
        !archive || !changes_only,
        "Choose --archive or --changes-only"
    );
    let markdown = match format {
        None | Some("json") => false,
        Some("markdown") => true,
        Some(_) => bail!("--format requires json or markdown"),
    };
    ensure!(!archive || !markdown, "--archive requires JSON output");
    let comparison = open_history_comparison(inputs)?;
    offline::write_report(stdout, output_file, |output| {
        if archive {
            comparison.archive().write(output, false)
        } else if markdown {
            comparison.write_markdown(output, false, changes_only)
        } else {
            comparison.write(output, changes_only)
        }
    })
}

pub(super) fn check_histories(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    use history::{Budgets, DiskBudgets, DiskPeakBudget, MemoryPeakBudget, PeakBudget, PeakMetric};

    let (inputs, flags) = history_inputs(args)?;
    let mut flags = flags.iter().peekable();
    let mut budgets = Vec::<PeakBudget>::new();
    let mut disk_number = None;
    let mut disk_budgets = Vec::<DiskPeakBudget>::new();
    let mut memory_budgets = Vec::<MemoryPeakBudget>::new();
    let mut min_samples = None;
    let mut output_file = None;
    while let Some(flag) = flags.next() {
        let mut value = || {
            flags
                .next_if(|arg| !arg.starts_with("--") && !arg.is_empty())
                .with_context(|| format!("{flag} requires a value"))
        };
        if let Some(metric) = disk_budget_metric(flag) {
            ensure!(
                disk_budgets.iter().all(|budget| budget.metric != metric),
                "specify {flag} only once"
            );
            disk_budgets.push(DiskPeakBudget {
                metric,
                maximum_increase: history::parse_thousandths(value()?)
                    .with_context(|| format!("Invalid {flag}"))?,
            });
            continue;
        }
        if let Some(metric) = memory_budget_metric(flag) {
            ensure!(
                memory_budgets.iter().all(|budget| budget.metric != metric),
                "specify {flag} only once"
            );
            memory_budgets.push(MemoryPeakBudget {
                metric,
                maximum_increase: history::parse_thousandths(value()?)
                    .with_context(|| format!("Invalid {flag}"))?,
            });
            continue;
        }
        let metric = match flag.as_str() {
            "--max-cpu-peak-increase-pp" => PeakMetric::TotalCpu,
            "--max-ram-peak-increase-pp" => PeakMetric::RamUsed,
            "--max-io-full-peak-increase-pp" => PeakMetric::IoFullStall,
            "--disk" => {
                ensure!(disk_number.is_none(), "specify {flag} only once");
                disk_number = Some(parse_disk_number(value()?)?);
                continue;
            }
            "--min-samples" => {
                ensure!(min_samples.is_none(), "specify {flag} only once");
                min_samples = Some(
                    value()?
                        .parse::<usize>()
                        .ok()
                        .filter(|count| (1..=HISTORY_SLOTS).contains(count))
                        .with_context(|| {
                            format!("{flag} requires a count from 1 to {HISTORY_SLOTS}")
                        })?,
                );
                continue;
            }
            "--output-file" => {
                ensure!(output_file.is_none(), "specify {flag} only once");
                output_file = Some(value()?.as_str());
                continue;
            }
            _ => bail!("unknown option {flag} for {CHECK_HISTORY_VERB}"),
        };
        ensure!(
            budgets.iter().all(|budget| budget.metric != metric),
            "specify {flag} only once"
        );
        budgets.push(PeakBudget {
            metric,
            maximum_basis_points: offline::parse_percentage_points(flag, value()?)?,
        });
    }
    let disk = match (disk_number, disk_budgets.is_empty()) {
        (Some(number), false) => Some(DiskBudgets {
            number,
            budgets: &disk_budgets,
        }),
        (Some(_), true) => bail!("--disk requires at least one disk timing limit"),
        (None, false) => bail!("Disk timing limits require --disk MAJOR:MINOR"),
        (None, true) => None,
    };
    ensure!(
        !budgets.is_empty() || disk.is_some() || !memory_budgets.is_empty(),
        "Specify at least one SSH Health history budget"
    );
    let comparison = open_history_comparison(inputs)?;
    let report = comparison.check_budgets(
        Budgets {
            host: &budgets,
            disk,
            memory_activity: &memory_budgets,
        },
        min_samples.unwrap_or(history::DEFAULT_MIN_SAMPLES),
        false,
    )?;
    offline::write_report(stdout, output_file, |output| report.write(output))?;
    Ok(check_exit_code(report.outcome))
}

fn memory_budget_metric(flag: &str) -> Option<MemoryMetric> {
    match flag {
        "--max-swap-in-increase-pages-per-second" => Some(MemoryMetric::SwapIn),
        "--max-swap-out-increase-pages-per-second" => Some(MemoryMetric::SwapOut),
        "--max-major-fault-increase-per-second" => Some(MemoryMetric::MajorFaults),
        _ => None,
    }
}

fn disk_budget_metric(flag: &str) -> Option<history::DiskPeakMetric> {
    use history::DiskPeakMetric;
    match flag {
        "--max-disk-read-wait-increase-ms" => Some(DiskPeakMetric::ReadWait),
        "--max-disk-write-wait-increase-ms" => Some(DiskPeakMetric::WriteWait),
        "--max-disk-queue-increase" => Some(DiskPeakMetric::AverageQueue),
        _ => None,
    }
}

fn parse_disk_number(value: &str) -> Result<(u32, u32)> {
    let parse = || {
        let (major, minor) = value.split_once(':')?;
        let component = |value: &str| {
            value
                .bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| value.parse::<u32>().ok())
                .flatten()
        };
        Some((component(major)?, component(minor)?))
    };
    parse().context("--disk requires a device number MAJOR:MINOR")
}
