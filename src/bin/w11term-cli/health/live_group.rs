use super::{GroupComparison, GroupLimitInput, GroupLimits, check_exit_code, offline};
use anyhow::{Context, Result, ensure};
use std::{
    io,
    num::{NonZeroU32, NonZeroU64},
    path::Path,
    process::ExitCode,
};
use w11term::{
    control::{self, Reply, Request},
    ssh::health::group::{default_snapshot_timeout, report::Report, validate_snapshot_timeout},
};

pub(crate) const VERB: &str = "check-live-ssh-group-health";
pub(crate) const HELP: &str = concat!(
    "w11term-cli [--pid PID] check-live-ssh-group-health --window ID --tab ID --baseline FILE ",
    "[--timeout SECONDS] [--policy PATH | LIMITS] [--output-file PATH]\n",
    "LIMITS: --max-cpu-increase-pp N, --max-ram-increase-mib N, --max-load-increase N.\n",
    "Specify a policy or at least one limit. Exit 0 passes, exit 2 exceeds a limit, and exit 1 is inconclusive or an error."
);

struct LiveCheck<'a> {
    pid: Option<u32>,
    baseline: &'a Path,
    request: Request,
    limits: GroupLimits,
    output_file: Option<&'a str>,
}

impl<'a> LiveCheck<'a> {
    fn parse(prefix_pid: Option<&str>, args: &'a [String]) -> Result<Self> {
        let mut pid = prefix_pid
            .map(str::parse::<NonZeroU32>)
            .transpose()
            .context("--pid requires a positive PID")?;
        let mut baseline = None;
        let mut window_id = None;
        let mut tab_id = None;
        let mut timeout = None;
        let mut output_file = None;
        let mut limits = GroupLimitInput::default();
        let mut flags = args.iter().peekable();
        while let Some(flag) = flags.next() {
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
                "--baseline" => {
                    ensure!(
                        baseline.replace(Path::new(value)).is_none(),
                        "specify --baseline only once"
                    );
                }
                "--timeout" => {
                    ensure!(timeout.is_none(), "specify --timeout only once");
                    timeout = Some(
                        value
                            .parse()
                            .context("--timeout requires an integer number of seconds")?,
                    );
                }
                "--output-file" => {
                    ensure!(
                        output_file.replace(value.as_str()).is_none(),
                        "specify --output-file only once"
                    );
                }
                _ => limits.apply(flag, value, VERB)?,
            }
        }
        let baseline = baseline.context("--baseline is required")?;
        let timeout_seconds = timeout.unwrap_or_else(default_snapshot_timeout);
        validate_snapshot_timeout(timeout_seconds)?;
        Ok(Self {
            pid: pid.map(NonZeroU32::get),
            baseline,
            request: Request::SshGroupHealthSnapshot {
                window_id: window_id.context("--window is required (from list-ssh-groups)")?,
                tab_id: tab_id.context("--tab is required (from list-ssh-groups)")?,
                timeout_seconds,
                output_file: None,
            },
            limits: limits.resolve()?,
            output_file,
        })
    }

    async fn run(self) -> Result<ExitCode> {
        let baseline =
            Report::load(self.baseline).context("Loading the baseline group Health report")?;
        if let Some(path) = self.output_file {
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
        let reply = control::call(self.pid, &self.request).await?;
        ensure!(
            reply.ok,
            "{}",
            reply
                .error
                .as_deref()
                .unwrap_or("The live SSH group snapshot failed")
        );
        let current = reply
            .result
            .and_then(|mut result| result.get_mut("snapshot").map(serde_json::Value::take))
            .context("The live SSH group Health reply is missing its snapshot")?;
        let current =
            Report::from_document(current).context("Reading the live SSH group Health snapshot")?;
        let comparison = GroupComparison::new(&baseline, &current)?;
        let report = comparison.check(&self.limits)?;
        offline::write_report(&mut io::stdout().lock(), self.output_file, |dest| {
            report.write(dest)
        })?;
        Ok(check_exit_code(report.outcome))
    }
}

pub(crate) async fn run(prefix_pid: Option<&str>, args: &[String]) -> ExitCode {
    if args == ["--help"] || args == ["-h"] {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let result = match LiveCheck::parse(prefix_pid, args) {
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
