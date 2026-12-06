use super::offline;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{self, Path},
    process::ExitCode,
};
use w11term::ssh::health::{
    group::watch::evidence::JournalSourceEvidence,
    log_snapshot::{Header, archive, file::open_snapshot_file},
};

pub(crate) const VERB: &str = "verify-ssh-watch-journals";
pub(crate) const HELP: &str = concat!(
    "w11term-cli verify-ssh-watch-journals (ARCHIVE | BEFORE_LOG AFTER_LOG) ",
    "(--watch PATH | --before-watch PATH --after-watch PATH) [--output-file PATH]\n",
    "Writes a JSON report. Exit 0 verifies both sides. Exit 1 indicates a mismatch or error."
);

enum Sources<'a> {
    Shared(&'a Path),
    Separate([&'a Path; 2]),
}

struct Options<'a> {
    snapshots: (&'a Path, Option<&'a Path>),
    sources: Sources<'a>,
    output: Option<&'a str>,
}

fn parse(args: &[String]) -> Result<Options<'_>> {
    let mut args = args.iter().map(String::as_str).peekable();
    let is_path = |arg: &str| !arg.is_empty() && !arg.starts_with("--");
    let first = args
        .next()
        .filter(|arg| is_path(arg))
        .context("Provide an SSH log comparison or two snapshots")?;
    let second = args.next_if(|arg| is_path(arg));

    let (mut shared, mut before, mut after, mut output) = (None, None, None, None);
    while let Some(flag) = args.next() {
        let slot = match flag {
            "--watch" => &mut shared,
            "--before-watch" => &mut before,
            "--after-watch" => &mut after,
            "--output-file" => &mut output,
            _ => bail!("Unknown option for {VERB}: {flag}"),
        };
        let value = args
            .next()
            .filter(|arg| is_path(arg))
            .with_context(|| format!("Provide a path for {flag}"))?;
        ensure!(slot.replace(value).is_none(), "Specify {flag} only once");
    }
    let sources = match (shared, before, after) {
        (Some(path), None, None) => Sources::Shared(Path::new(path)),
        (None, Some(before), Some(after)) => Sources::Separate([before, after].map(Path::new)),
        _ => bail!("Provide --watch PATH or both --before-watch PATH and --after-watch PATH"),
    };
    Ok(Options {
        snapshots: (Path::new(first), second.map(Path::new)),
        sources,
        output,
    })
}

type Snapshot = (String, Header);

fn snapshot(path: &Path) -> Result<Snapshot> {
    let (_, header) = open_snapshot_file(path)?;
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    Ok((name.into_owned(), header))
}

fn verify_side(
    (name, header): Snapshot,
    path: &Path,
    source: &Result<JournalSourceEvidence>,
) -> (bool, Value) {
    let result = (|| -> Result<()> {
        let provenance = header
            .watch_round
            .as_ref()
            .context("The snapshot has no source watch provenance")?;
        match source {
            Ok(evidence) => evidence.verify(provenance, &header.endpoint),
            Err(error) => bail!("{error:#}"),
        }
    })();
    let provenance = header.watch_round.map(|round| {
        json!({
            "completed_at": round.local_completion(),
            "watch_name": round.watch_name,
            "watch_sha256": round.watch_sha256,
            "round": round.round,
        })
    });
    let verified = result.is_ok();
    let report = json!({
        "snapshot_name": name,
        "ssh_endpoint": header.endpoint,
        "watch_path": path,
        "watch_round": provenance,
        "verified": verified,
        "error": result.err().map(|error| format!("{error:#}")),
    });
    (verified, report)
}

pub(crate) fn verify(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let options = parse(args)?;
    let [before, after] = match options.snapshots {
        (bundle, None) => archive::snapshot_headers(bundle)?,
        (before, Some(after)) => [
            snapshot(before).context("Reading the Before log header")?,
            snapshot(after).context("Reading the After log header")?,
        ],
    };
    let [(before_ok, before), (after_ok, after)] = match options.sources {
        Sources::Shared(path) => {
            let path = path::absolute(path)?;
            let source = JournalSourceEvidence::load(&path);
            [
                verify_side(before, &path, &source),
                verify_side(after, &path, &source),
            ]
        }
        Sources::Separate(paths) => {
            let [before_path, after_path] = paths;
            let check = |snapshot, path| -> Result<_> {
                let path = path::absolute(path)?;
                Ok(verify_side(
                    snapshot,
                    &path,
                    &JournalSourceEvidence::load(&path),
                ))
            };
            [check(before, before_path)?, check(after, after_path)?]
        }
    };
    let verified = before_ok && after_ok;
    let report = json!({
        "kind": "w11term-ssh-watch-journal-verification",
        "version": 1,
        "verified": verified,
        "before": before,
        "after": after,
    });
    offline::write_report(stdout, options.output, |output| {
        serde_json::to_writer(&mut *output, &report)?;
        writeln!(output)
    })?;
    Ok(if verified {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
