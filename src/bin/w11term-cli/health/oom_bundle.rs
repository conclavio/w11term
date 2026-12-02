use super::offline;
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::Write,
    path::{self, Path},
};
use w11term::{sftp::TransferCancel, ssh::health::saved::history::oom_bundle};

pub(crate) const PACK_VERB: &str = "pack-ssh-oom-evidence";
pub(crate) const PACK_HELP: &str = "w11term-cli pack-ssh-oom-evidence HISTORY JOURNAL --output-file BUNDLE [--seconds-before-latest N]";
pub(crate) const UNPACK_VERB: &str = "unpack-ssh-oom-evidence";
pub(crate) const UNPACK_HELP: &str =
    "w11term-cli unpack-ssh-oom-evidence BUNDLE --output-dir NEW_DIRECTORY";
pub(crate) const SUMMARY_VERB: &str = "summarize-ssh-oom-evidence";
pub(crate) const SUMMARY_HELP: &str = "w11term-cli summarize-ssh-oom-evidence BUNDLE";
pub(crate) const COMPARE_VERB: &str = "compare-ssh-oom-evidence";
pub(crate) const COMPARE_HELP: &str = "w11term-cli compare-ssh-oom-evidence BEFORE AFTER";

fn path_argument(value: &str) -> bool {
    !value.is_empty() && !value.starts_with("--")
}

pub(crate) fn pack(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [history, journal, flags @ ..] = args else {
        bail!("{PACK_HELP}");
    };
    ensure!(
        path_argument(history) && path_argument(journal),
        "{PACK_HELP}"
    );
    let mut flags = flags.iter().peekable();
    let (mut destination, mut interval_age) = (None, None);
    while let Some(flag) = flags.next() {
        let target = match flag.as_str() {
            "--output-file" => &mut destination,
            "--seconds-before-latest" => &mut interval_age,
            _ => bail!("Unknown option {flag} for {PACK_VERB}"),
        };
        ensure!(target.is_none(), "Specify {flag} only once");
        *target = Some(
            flags
                .next_if(|value| path_argument(value))
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    let destination =
        path::absolute(destination.context("Specify --output-file for the OOM evidence bundle")?)?;
    let interval_age = interval_age
        .map(str::parse::<u64>)
        .transpose()
        .context("--seconds-before-latest requires a nonnegative integer")?;
    let evidence = oom_bundle::pack(
        Path::new(history),
        Path::new(journal),
        interval_age,
        &destination,
    )?;
    offline::write_reply(
        stdout,
        serde_json::json!({"path": destination, "evidence": evidence}),
    )
}

pub(crate) fn unpack(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [bundle, flag, output] = args else {
        bail!("{UNPACK_HELP}");
    };
    ensure!(
        flag == "--output-dir" && path_argument(bundle) && path_argument(output),
        "{UNPACK_HELP}"
    );
    let result = oom_bundle::unpack(Path::new(bundle), &path::absolute(output)?)?;
    offline::write_reply(stdout, result)
}

pub(crate) fn summarize(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [bundle] = args else {
        bail!("{SUMMARY_HELP}");
    };
    ensure!(path_argument(bundle), "{SUMMARY_HELP}");
    let summary = oom_bundle::summarize(Path::new(bundle), &TransferCancel::default())?;
    offline::write_reply(stdout, summary)
}

pub(crate) fn compare(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [before, after] = args else {
        bail!("{COMPARE_HELP}");
    };
    ensure!(
        path_argument(before) && path_argument(after),
        "{COMPARE_HELP}"
    );
    let (report, _journals) = oom_bundle::compare::Comparison::open(
        [Path::new(before), Path::new(after)],
        &TransferCancel::default(),
    )?;
    offline::write_reply(stdout, report)
}
