use super::{
    GroupCheckInputs, GroupCheckSource, GroupComparison, GroupLimitInput, NamedPolicy,
    check_exit_code, offline,
};
use anyhow::{Context, Result, ensure};
use std::{
    io,
    num::{NonZeroU32, NonZeroU64},
    path::Path,
    process::ExitCode,
};
use w11term::{
    control::{self, Reply, Request},
    ssh::health::group::{
        default_snapshot_timeout,
        report::Report,
        validate_snapshot_timeout,
        watch::{DEFAULT_CONNECTION_WAIT_SECONDS, validate_connection_wait},
    },
};

#[path = "live_group/watch.rs"]
mod watch;

const CHECK_VERB: &str = "check-live-ssh-group-health";
const WATCH_VERB: &str = "watch-live-ssh-group-health";
pub(crate) const HELP: &str = concat!(
    "w11term-cli [--pid PID] check-live-ssh-group-health --window ID --tab ID ",
    "(--retained-setup | --setup FILE | --baseline FILE [--policy PATH | LIMITS]) [--timeout SECONDS] [--output-file PATH]\n",
    "LIMITS: --max-cpu-increase-pp N, --max-ram-increase-mib N, --max-load-increase N, --max-root-space-drop-mib N, --max-root-inode-drop N.\n",
    "A rollout setup requires matching checked, shown SSH addresses. Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);
pub(crate) use watch::HELP as WATCH_HELP;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Check,
    Watch,
}

impl Mode {
    pub(crate) fn from_verb(verb: &str) -> Option<Self> {
        match verb {
            CHECK_VERB => Some(Self::Check),
            WATCH_VERB => Some(Self::Watch),
            _ => None,
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Check => CHECK_VERB,
            Self::Watch => WATCH_VERB,
        }
    }
}

enum Output<'a> {
    Check(Option<&'a str>),
    Watch(watch::Options<'a>),
}

enum Source<'a> {
    File(GroupCheckSource<'a>),
    Retained,
    Archived(GroupCheckInputs),
}

enum LiveCheck<'a> {
    Existing {
        source: Source<'a>,
        target: GroupTarget,
        output: Output<'a>,
    },
    NewGroup(watch::NewGroup<'a>),
}

struct GroupTarget {
    pid: Option<u32>,
    window_id: NonZeroU64,
    tab_id: NonZeroU64,
    timeout_seconds: u64,
    connect_timeout_seconds: Option<u64>,
}

struct Snapshot {
    report: Report,
    roster_token: Option<String>,
}

#[derive(serde::Deserialize)]
struct RetainedSetup {
    baseline: serde_json::Value,
    policy: NamedPolicy,
    roster_token: String,
}

impl<'a> LiveCheck<'a> {
    fn parse(mode: Mode, prefix_pid: Option<&str>, args: &'a [String]) -> Result<Self> {
        let mut pid = prefix_pid
            .map(str::parse::<NonZeroU32>)
            .transpose()
            .context("--pid requires a positive PID")?;
        let mut baseline = None;
        let mut setup = None;
        let mut retained = false;
        let mut repeat_watch = None;
        let mut repeat_side = None;
        let mut repeat_policy = None;
        let mut use_shared_policy = false;
        let mut open_group = false;
        let mut dry_run = false;
        let mut profiles = Vec::new();
        let mut connect_timeout = None;
        let mut window_id = None;
        let mut tab_id = None;
        let mut timeout = None;
        let mut output_file = None;
        let mut output_directory = None;
        let mut evidence_file = None;
        let mut comparison_file = None;
        let mut samples = None;
        let mut interval = None;
        let mut limits = GroupLimitInput::default();
        let mut flags = args.iter().peekable();
        while let Some(flag) = flags.next() {
            if flag == "--retained-setup" {
                ensure!(!retained, "specify --retained-setup only once");
                retained = true;
                continue;
            }
            if mode == Mode::Watch
                && matches!(
                    flag.as_str(),
                    "--open-group" | "--dry-run" | "--use-shared-policy"
                )
            {
                let offered = match flag.as_str() {
                    "--open-group" => &mut open_group,
                    "--dry-run" => &mut dry_run,
                    _ => &mut use_shared_policy,
                };
                ensure!(
                    !std::mem::replace(offered, true),
                    "specify {flag} only once"
                );
                continue;
            }
            let value = flags
                .next_if(|arg| !arg.is_empty() && !arg.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?;
            match flag.as_str() {
                "--pid" => {
                    ensure!(pid.is_none(), "specify --pid only once");
                    pid = Some(value.parse().context("--pid requires a positive PID")?);
                }
                "--window" | "--tab" => {
                    let slot = if flag == "--window" {
                        &mut window_id
                    } else {
                        &mut tab_id
                    };
                    ensure!(slot.is_none(), "specify {flag} only once");
                    *slot = Some(
                        value
                            .parse::<NonZeroU64>()
                            .with_context(|| format!("{flag} requires a positive ID"))?,
                    );
                }
                "--baseline" | "--setup" => {
                    let destination = if flag == "--baseline" {
                        &mut baseline
                    } else {
                        &mut setup
                    };
                    ensure!(
                        destination.replace(Path::new(value)).is_none(),
                        "specify {flag} only once"
                    );
                }
                "--repeat-watch" if mode == Mode::Watch => {
                    ensure!(
                        repeat_watch.replace(Path::new(value)).is_none(),
                        "specify --repeat-watch only once"
                    );
                }
                "--side" if mode == Mode::Watch => {
                    ensure!(repeat_side.is_none(), "specify --side only once");
                    repeat_side = Some(super::watch_evidence::archive_side(value)?);
                }
                "--repeat-policy" if mode == Mode::Watch => {
                    ensure!(
                        repeat_policy.replace(Path::new(value)).is_none(),
                        "specify --repeat-policy only once"
                    );
                }
                "--profile" if mode == Mode::Watch => profiles.push(value.clone()),
                "--connect-timeout" if mode == Mode::Watch => {
                    ensure!(
                        connect_timeout.is_none(),
                        "specify --connect-timeout only once"
                    );
                    let seconds = value
                        .parse()
                        .context("--connect-timeout requires an integer number of seconds")?;
                    validate_connection_wait(seconds)?;
                    connect_timeout = Some(seconds);
                }
                "--timeout" => {
                    ensure!(timeout.is_none(), "specify --timeout only once");
                    timeout = Some(
                        value
                            .parse()
                            .context("--timeout requires an integer number of seconds")?,
                    );
                }
                "--output-file" if mode == Mode::Check => {
                    ensure!(
                        output_file.replace(value.as_str()).is_none(),
                        "specify --output-file only once"
                    );
                }
                "--output-directory" | "--evidence-file" | "--comparison-file"
                    if mode == Mode::Watch =>
                {
                    let target = match flag.as_str() {
                        "--output-directory" => &mut output_directory,
                        "--evidence-file" => &mut evidence_file,
                        _ => &mut comparison_file,
                    };
                    ensure!(
                        target.replace(Path::new(value)).is_none(),
                        "specify {flag} only once"
                    );
                }
                "--samples" | "--interval" if mode == Mode::Watch => {
                    let slot = if flag == "--samples" {
                        &mut samples
                    } else {
                        &mut interval
                    };
                    ensure!(slot.is_none(), "specify {flag} only once");
                    *slot = Some(
                        value
                            .parse()
                            .with_context(|| format!("{flag} requires a whole number"))?,
                    );
                }
                _ => limits.apply(flag, value, mode.verb())?,
            }
        }
        ensure!(
            !open_group || (repeat_watch.is_some() && tab_id.is_none()),
            "--open-group requires --repeat-watch and cannot be combined with --tab"
        );
        ensure!(
            open_group || (profiles.is_empty() && connect_timeout.is_none() && !dry_run),
            "--profile, --connect-timeout, and --dry-run require --open-group"
        );
        ensure!(
            comparison_file.is_none() || repeat_watch.is_some(),
            "--comparison-file requires --repeat-watch"
        );
        ensure!(
            repeat_policy.is_none() || repeat_watch.is_some(),
            "--repeat-policy requires --repeat-watch"
        );
        ensure!(
            repeat_side.is_none() || repeat_watch.is_some(),
            "--side requires --repeat-watch"
        );
        ensure!(
            !use_shared_policy || repeat_side.is_some(),
            "--use-shared-policy requires --repeat-watch FILE --side before|after"
        );
        ensure!(
            !use_shared_policy || repeat_policy.is_none(),
            "--use-shared-policy cannot be combined with --repeat-policy"
        );
        let pid = pid.map(NonZeroU32::get);
        let window_id = window_id.context("--window is required (from list-ssh-groups)")?;
        let (source, output, timeout_seconds) = if let Some(archive) = repeat_watch {
            ensure!(
                !retained
                    && setup.is_none()
                    && timeout.is_none()
                    && samples.is_none()
                    && interval.is_none()
                    && matches!(limits, GroupLimitInput::Inline(limits) if limits.is_empty()),
                "--repeat-watch uses the archived policy and schedule by default. Use --repeat-policy to replace the policy. Choose an existing tab or --open-group and supply the original baseline if needed"
            );
            let repeat = watch::Repeat::load(
                watch::RepeatSource {
                    path: archive,
                    side: repeat_side,
                    policy_file: repeat_policy,
                    use_shared_policy,
                },
                baseline,
                output_directory,
                evidence_file,
                comparison_file,
            )?;
            if open_group {
                return Ok(Self::NewGroup(watch::NewGroup {
                    pid,
                    window_id,
                    profiles,
                    dry_run,
                    connect_timeout: connect_timeout.unwrap_or(DEFAULT_CONNECTION_WAIT_SECONDS),
                    repeat,
                }));
            }
            (
                Source::Archived(repeat.inputs),
                Output::Watch(repeat.options),
                repeat.timeout_seconds,
            )
        } else {
            let source = if retained {
                ensure!(
                    baseline.is_none()
                        && setup.is_none()
                        && matches!(limits, GroupLimitInput::Inline(limits) if limits.is_empty()),
                    "--retained-setup cannot be combined with --setup, --baseline, --policy, or inline Health limits"
                );
                Source::Retained
            } else {
                let missing = match mode {
                    Mode::Check => "--retained-setup, --setup, or --baseline is required",
                    Mode::Watch => {
                        "--repeat-watch, --retained-setup, --setup, or --baseline is required"
                    }
                };
                ensure!(setup.is_some() || baseline.is_some(), "{missing}");
                Source::File(GroupCheckSource::new(baseline, setup, limits)?)
            };
            let timeout_seconds = timeout.unwrap_or_else(default_snapshot_timeout);
            validate_snapshot_timeout(timeout_seconds)?;
            let output = match mode {
                Mode::Check => Output::Check(output_file),
                Mode::Watch => Output::Watch(watch::Options::new(
                    samples.context("--samples is required")?,
                    interval,
                    output_directory,
                    evidence_file,
                )?),
            };
            (source, output, timeout_seconds)
        };
        Ok(Self::Existing {
            source,
            target: GroupTarget {
                pid,
                window_id,
                tab_id: tab_id.context("--tab is required (from list-ssh-groups)")?,
                timeout_seconds,
                connect_timeout_seconds: None,
            },
            output,
        })
    }

    async fn run(self) -> Result<ExitCode> {
        let (source, target, output) = match self {
            Self::Existing {
                source,
                target,
                output,
            } => (source, target, output),
            Self::NewGroup(launch) => return launch.run().await,
        };
        let (inputs, pid) = match source {
            Source::File(source) => (source.resolve()?, target.pid),
            Source::Retained => {
                let pid = control::resolve_pid(target.pid).await?;
                (target.retained_setup(pid).await?, Some(pid))
            }
            Source::Archived(inputs) => (inputs, target.pid),
        };
        let output_file = match output {
            Output::Check(output_file) => output_file,
            Output::Watch(options) => return options.run(&target, &inputs, pid).await,
        };
        if let Some(path) = output_file {
            let path = std::path::absolute(path)?;
            ensure!(
                path.file_name().is_some() && path.parent().is_some_and(Path::is_dir),
                "Choose an existing directory for a new group Health check report"
            );
            ensure!(
                !path.try_exists()?,
                "The group Health check destination already exists"
            );
        }
        let current = target
            .snapshot(
                pid,
                inputs.pinned_roster,
                inputs.rollout_roster.as_deref(),
                None,
            )
            .await?
            .report;
        let comparison = GroupComparison::new(&inputs.baseline, &current)?;
        let report = comparison.check(&inputs.limits)?;
        offline::write_report(&mut io::stdout().lock(), output_file, |dest| {
            report.write(dest)
        })?;
        Ok(check_exit_code(report.outcome))
    }
}

impl GroupTarget {
    async fn retained_setup(&self, pid: u32) -> Result<GroupCheckInputs> {
        let request = Request::GetRetainedSshGroupHealthRolloutSetup {
            window_id: self.window_id,
            tab_id: self.tab_id,
        };
        let reply = control::call(Some(pid), &request).await?;
        ensure!(
            reply.ok,
            "{}",
            reply
                .error
                .as_deref()
                .unwrap_or("Could not read the retained rollout setup")
        );
        let setup: RetainedSetup = serde_json::from_value(
            reply
                .result
                .context("The retained rollout reply is missing its result")?,
        )
        .context("Reading the retained SSH group Health rollout setup")?;
        ensure!(
            setup.roster_token.len() == 64
                && setup
                    .roster_token
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit()),
            "The retained rollout reply has an invalid roster token"
        );
        setup.policy.limits.validate()?;
        let baseline = Report::from_document(setup.baseline)?;
        let mut inputs = GroupCheckInputs::for_setup(baseline, setup.policy)?;
        inputs.pinned_roster = Some(setup.roster_token);
        Ok(inputs)
    }

    async fn snapshot(
        &self,
        pid: Option<u32>,
        expected_roster: Option<String>,
        expected_rollout_roster: Option<&str>,
        wait_connected_seconds: Option<u64>,
    ) -> Result<Snapshot> {
        let request = Request::SshGroupHealthSnapshot {
            window_id: self.window_id,
            tab_id: self.tab_id,
            timeout_seconds: self.timeout_seconds,
            output_file: None,
            expected_roster,
            expected_rollout_roster: expected_rollout_roster.map(str::to_owned),
            wait_connected_seconds,
        };
        let reply = control::call(pid, &request).await?;
        ensure!(
            reply.ok,
            "{}",
            reply
                .error
                .as_deref()
                .unwrap_or("The live SSH group snapshot failed")
        );
        let mut result = reply
            .result
            .context("The live SSH group Health reply is missing its result")?;
        let current = result
            .get_mut("snapshot")
            .map(serde_json::Value::take)
            .context("The live SSH group Health reply is missing its snapshot")?;
        Ok(Snapshot {
            report: Report::from_document(current)
                .context("Reading the live SSH group Health snapshot")?,
            roster_token: result
                .get("roster_token")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
        })
    }
}

pub(crate) async fn run(mode: Mode, prefix_pid: Option<&str>, args: &[String]) -> ExitCode {
    if args == ["--help"] || args == ["-h"] {
        println!(
            "{}",
            match mode {
                Mode::Check => HELP,
                Mode::Watch => WATCH_HELP,
            }
        );
        return ExitCode::SUCCESS;
    }
    let result = match LiveCheck::parse(mode, prefix_pid, args) {
        Ok(check) => check.run().await,
        Err(error) => Err(error),
    };
    match result {
        Ok(exit) => exit,
        Err(error) => {
            let reply = Reply::from_result(Err(error));
            eprintln!("{}", serde_json::to_string(&reply).unwrap());
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_watch_launch_flags_require_a_repeat_and_a_new_group() {
        for (flags, expected) in [
            (
                &["--open-group"][..],
                "--open-group requires --repeat-watch",
            ),
            (
                &["--repeat-watch", "watch.json", "--open-group", "--tab", "2"][..],
                "cannot be combined with --tab",
            ),
            (
                &["--repeat-watch", "watch.json", "--dry-run"][..],
                "require --open-group",
            ),
            (
                &["--repeat-watch", "watch.json", "--profile", "East"][..],
                "require --open-group",
            ),
            (
                &[
                    "--repeat-watch",
                    "watch.json",
                    "--open-group",
                    "--connect-timeout",
                    "0",
                ][..],
                "SSH Health connection wait must be",
            ),
        ] {
            let args = ["--window", "1"]
                .into_iter()
                .chain(flags.iter().copied())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            let error = LiveCheck::parse(Mode::Watch, None, &args).err().unwrap();
            assert!(error.to_string().contains(expected), "{error:#}");
        }
    }

    #[test]
    fn parses_retained_setup_for_live_check_and_watch() {
        for (mode, suffix) in [
            (Mode::Check, &[][..]),
            (Mode::Watch, &["--samples", "2"][..]),
        ] {
            let parse = |extra: &[&str]| {
                ["--window", "2", "--tab", "9", "--retained-setup"]
                    .into_iter()
                    .chain(suffix.iter().copied())
                    .chain(extra.iter().copied())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            };
            let args = parse(&[]);
            let check = LiveCheck::parse(mode, Some("12"), &args).unwrap();
            let LiveCheck::Existing { source, target, .. } = check else {
                panic!("expected an existing group")
            };
            assert!(matches!(source, Source::Retained));
            assert_eq!(target.pid, Some(12));
            assert_eq!((target.window_id.get(), target.tab_id.get()), (2, 9));
            for extra in [
                &["--retained-setup"][..],
                &["--setup", "setup.json"][..],
                &["--baseline", "before.json"][..],
                &["--policy", "policy.json"][..],
                &["--max-load-increase", "0.125"][..],
            ] {
                assert!(
                    LiveCheck::parse(mode, None, &parse(extra)).is_err(),
                    "{extra:?}"
                );
            }
        }
    }
}
