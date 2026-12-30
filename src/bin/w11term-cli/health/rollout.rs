use super::{GroupLimitInput, GroupReport, NamedPolicy, offline};
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::Path};
use w11term::{control::Request, ssh::health::group::rollout_setup};

pub(crate) const SAVE_VERB: &str = "save-ssh-group-health-rollout-setup";
pub(crate) const SAVE_HELP: &str = concat!(
    "w11term-cli save-ssh-group-health-rollout-setup --baseline FILE ",
    "(--policy FILE | LIMITS) --output-file PATH\n",
    "LIMITS: --max-cpu-increase-pp N, --max-ram-increase-mib N, --max-load-increase N, --max-root-space-drop-mib N, --max-root-inode-drop N."
);
pub(crate) const INSPECT_VERB: &str = "inspect-ssh-group-health-rollout-setup";
pub(crate) const INSPECT_HELP: &str = "w11term-cli inspect-ssh-group-health-rollout-setup FILE";
pub(crate) const OPEN_VERB: &str = "open-ssh-group-health-rollout-setup";
pub(crate) const OPEN_HELP: &str = concat!(
    "w11term-cli [--pid PID] open-ssh-group-health-rollout-setup --window ID ",
    "--setup FILE [--profile NAME ...] [--dry-run]\n",
    "Preview matching local profiles or open the setup in a new background SSH group."
);

pub(crate) fn parse_open(args: impl IntoIterator<Item = String>) -> Result<Request> {
    let mut args = args.into_iter().peekable();
    let mut window = None;
    let mut setup = None;
    let mut profiles = Vec::new();
    let mut dry_run = false;
    while let Some(flag) = args.next() {
        if flag == "--dry-run" {
            ensure!(!dry_run, "specify --dry-run only once");
            dry_run = true;
            continue;
        }
        ensure!(
            matches!(flag.as_str(), "--window" | "--setup" | "--profile"),
            "unknown option {flag} for {OPEN_VERB}"
        );
        let value = args
            .next_if(|value| !value.trim().is_empty() && !value.starts_with("--"))
            .with_context(|| format!("{flag} requires a value"))?;
        match flag.as_str() {
            "--window" => {
                ensure!(window.is_none(), "specify --window only once");
                window = Some(
                    value
                        .parse::<std::num::NonZeroU64>()
                        .context("--window requires a positive window ID")?
                        .get(),
                );
            }
            "--setup" => {
                ensure!(setup.is_none(), "specify --setup only once");
                setup = Some(std::path::absolute(value)?);
            }
            _ => profiles.push(value),
        }
    }
    Ok(Request::OpenSshGroupHealthRolloutSetup {
        window_id: window.context("--window is required (from list-ssh-groups)")?,
        setup: setup.context("--setup is required")?,
        profiles,
        dry_run,
    })
}

pub(super) fn load(path: &Path) -> Result<(GroupReport, NamedPolicy)> {
    rollout_setup::load_setup(path).context("Loading the SSH group Health rollout setup")
}

pub(crate) fn save(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let mut baseline = None;
    let mut output = None;
    let mut limits = GroupLimitInput::default();
    let mut flags = args.iter().peekable();
    while let Some(flag) = flags.next() {
        let value = flags
            .next_if(|value| !value.is_empty() && !value.starts_with("--"))
            .with_context(|| format!("{flag} requires a value"))?;
        let destination = match flag.as_str() {
            "--baseline" => &mut baseline,
            "--output-file" => &mut output,
            _ => {
                limits.apply(flag, value, SAVE_VERB)?;
                continue;
            }
        };
        ensure!(
            destination.replace(value.as_str()).is_none(),
            "specify {flag} only once"
        );
    }
    let baseline = baseline.context("--baseline is required")?;
    let output = output.context("--output-file is required")?;
    let policy = limits.resolve_policy()?;
    let baseline = GroupReport::load(Path::new(baseline))
        .context("Loading the baseline group Health report")?;
    offline::write_report(stdout, Some(output), |file| {
        rollout_setup::write(&baseline, policy, file)
    })
}

pub(crate) fn inspect(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [file] = args else {
        bail!("{INSPECT_HELP}");
    };
    ensure!(
        !file.is_empty() && !file.starts_with("--"),
        "{INSPECT_HELP}"
    );
    let (baseline, policy) = load(Path::new(file))?;
    offline::write_reply(stdout, rollout_setup::summarize(&baseline, &policy)?)
}
