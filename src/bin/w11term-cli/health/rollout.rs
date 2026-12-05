use super::{GroupLimitInput, GroupReport, NamedPolicy, offline};
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, path::Path};
use w11term::ssh::health::group::rollout_setup;

pub(crate) const SAVE_VERB: &str = "save-ssh-group-health-rollout-setup";
pub(crate) const SAVE_HELP: &str = concat!(
    "w11term-cli save-ssh-group-health-rollout-setup --baseline FILE ",
    "(--policy FILE | LIMITS) --output-file PATH\n",
    "LIMITS: --max-cpu-increase-pp N, --max-ram-increase-mib N, --max-load-increase N."
);
pub(crate) const INSPECT_VERB: &str = "inspect-ssh-group-health-rollout-setup";
pub(crate) const INSPECT_HELP: &str = "w11term-cli inspect-ssh-group-health-rollout-setup FILE";

pub(super) fn load(path: &Path) -> Result<(GroupReport, NamedPolicy)> {
    let (baseline, policy) =
        rollout_setup::load(path).context("Loading the SSH group Health rollout setup")?;
    let policy =
        policy.context("This command requires a saved rollout setup with an embedded policy")?;
    Ok((baseline, policy))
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
