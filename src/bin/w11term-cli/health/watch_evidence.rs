use super::{GroupReport, Outcome, offline};
use crate::diagnostics::read_capture_flags;
use anyhow::{Context, Result, bail, ensure};
use std::{io::Write, num::NonZeroUsize, path::Path, sync::Arc};
use w11term::ssh::health::group::{
    rollout_setup,
    watch::evidence::{
        Evidence,
        comparison::{ArchiveSide, Comparison},
    },
};

pub(crate) const SUMMARY_VERB: &str = "summarize-ssh-group-health-watch";
pub(crate) const SUMMARY_HELP: &str = "w11term-cli summarize-ssh-group-health-watch EVIDENCE";
pub(crate) const EXTRACT_VERB: &str = "extract-ssh-group-health-watch-round";
pub(crate) const EXTRACT_HELP: &str =
    "w11term-cli extract-ssh-group-health-watch-round EVIDENCE --round N [--output-file PATH]";
pub(crate) const EXTRACT_SETUP_VERB: &str = "extract-ssh-group-health-watch-setup";
pub(crate) const EXTRACT_SETUP_HELP: &str = "w11term-cli extract-ssh-group-health-watch-setup EVIDENCE [--baseline FILE] [--output-file PATH]";
pub(crate) const EXTRACT_ARCHIVE_VERB: &str = "extract-ssh-group-health-watch";
pub(crate) const EXTRACT_ARCHIVE_HELP: &str = "w11term-cli extract-ssh-group-health-watch COMPARISON_ARCHIVE --side before|after [--output-file PATH]";

fn path_argument(value: &str) -> bool {
    !value.is_empty() && !value.starts_with("--")
}

pub(crate) fn summarize(args: &[String], output: &mut dyn Write) -> Result<()> {
    let [file] = args else {
        bail!("{SUMMARY_HELP}");
    };
    ensure!(path_argument(file), "{SUMMARY_HELP}");
    let evidence = Evidence::load(Path::new(file))?;
    let rounds = evidence
        .rounds
        .iter()
        .enumerate()
        .map(|(index, round)| {
            let hosts = round.hosts();
            let count = |outcome| hosts.iter().filter(|host| host.outcome == outcome).count();
            serde_json::json!({
                "round": index + 1,
                "completed_at": round.current_completed_at(),
                "outcome": round.outcome,
                "passed_hosts": count(Outcome::Passed),
                "exceeded_hosts": count(Outcome::Exceeded),
                "inconclusive_hosts": count(Outcome::Inconclusive),
            })
        })
        .collect::<Vec<_>>();
    offline::write_reply(
        output,
        serde_json::json!({
            "watch": evidence.summary,
            "baseline_embedded": evidence.baseline_report().is_some(),
            "samples_completed": rounds.len(),
            "rounds": rounds,
        }),
    )
}

pub(crate) fn extract_setup(args: &[String], output: &mut dyn Write) -> Result<()> {
    let [file, flags @ ..] = args else {
        bail!("{EXTRACT_SETUP_HELP}");
    };
    ensure!(path_argument(file), "{EXTRACT_SETUP_HELP}");
    let mut options = read_capture_flags(EXTRACT_SETUP_VERB, flags.iter().cloned(), |flag| {
        matches!(flag, "--baseline" | "--output-file")
    })?
    .flags;
    let destination = options.remove("--output-file");
    ensure!(
        destination.as_deref().is_none_or(path_argument),
        "--output-file requires a path"
    );
    let evidence = Evidence::load(Path::new(file))?;
    let original = options.remove("--baseline");
    ensure!(
        original.as_deref().is_none_or(path_argument),
        "--baseline requires a path"
    );
    let baseline = load_baseline(&evidence, original.as_deref().map(Path::new))?;
    offline::write_report(output, destination.as_deref(), |output| {
        rollout_setup::write(&baseline, evidence.rollout_policy(), output)
    })
}

pub(super) fn load_baseline(
    evidence: &Evidence,
    original: Option<&Path>,
) -> Result<Arc<GroupReport>> {
    if let Some(original) = original {
        let report = GroupReport::load(original)?;
        evidence.verify_baseline_report(&report)?;
        return Ok(Arc::new(report));
    }
    evidence
        .baseline_report()
        .cloned()
        .context("This watch stores a baseline digest. Supply its original report with --baseline")
}

pub(crate) fn extract(args: &[String], output: &mut dyn Write) -> Result<()> {
    let [file, flags @ ..] = args else {
        bail!("{EXTRACT_HELP}");
    };
    ensure!(path_argument(file), "{EXTRACT_HELP}");
    let mut options = read_capture_flags(EXTRACT_VERB, flags.iter().cloned(), |flag| {
        matches!(flag, "--round" | "--output-file")
    })?
    .flags;
    let round = options
        .remove("--round")
        .context("--round is required")?
        .parse::<NonZeroUsize>()
        .context("--round requires a positive integer")?;
    let destination = options.remove("--output-file");
    ensure!(
        destination.as_deref().is_none_or(path_argument),
        "--output-file requires a path"
    );
    let report = Evidence::read_round(Path::new(file), round)?;
    offline::write_report(output, destination.as_deref(), |output| {
        output.write_all(report.get().as_bytes())?;
        writeln!(output)
    })
}

pub(crate) fn extract_archive(args: &[String], output: &mut dyn Write) -> Result<()> {
    let [file, flags @ ..] = args else {
        bail!("{EXTRACT_ARCHIVE_HELP}");
    };
    ensure!(path_argument(file), "{EXTRACT_ARCHIVE_HELP}");
    let mut options = read_capture_flags(EXTRACT_ARCHIVE_VERB, flags.iter().cloned(), |flag| {
        matches!(flag, "--side" | "--output-file")
    })?
    .flags;
    let side = match options.remove("--side").as_deref() {
        Some("before") => ArchiveSide::Before,
        Some("after") => ArchiveSide::After,
        _ => bail!("--side requires before or after"),
    };
    let destination = options.remove("--output-file");
    ensure!(
        destination.as_deref().is_none_or(path_argument),
        "--output-file requires a path"
    );
    let watch = Comparison::read_archive_watch(Path::new(file), side)?;
    offline::write_report(output, destination.as_deref(), |output| {
        output.write_all(watch.get().as_bytes())?;
        writeln!(output)
    })
}
