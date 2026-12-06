use super::offline;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, BufWriter, Write},
    path::{self, Path},
    process::ExitCode,
};
use w11term::{
    sftp::TransferCancel,
    ssh::health::{
        group::watch::evidence::JournalSourceEvidence,
        log_snapshot::{Header, archive, file::open_snapshot_file},
    },
    transcript,
};

pub(crate) const VERB: &str = "verify-ssh-watch-journals";
pub(crate) const HELP: &str = concat!(
    "w11term-cli verify-ssh-watch-journals (ARCHIVE | BEFORE_LOG AFTER_LOG) ",
    "[--watch PATH | --before-watch PATH --after-watch PATH] [--output-file PATH]\n",
    "Uses the archive's attached watches if no watch files are specified.\n",
    "Writes a JSON report. Exit 0 verifies both sides. Exit 1 indicates a mismatch or error."
);

pub(crate) const PACK_VERB: &str = "pack-ssh-watch-journals";
pub(crate) const PACK_HELP: &str = concat!(
    "w11term-cli pack-ssh-watch-journals (ARCHIVE | BEFORE_LOG AFTER_LOG) ",
    "(--watch PATH | --before-watch PATH --after-watch PATH) --output-file PATH"
);

enum Sources<'a> {
    Shared(&'a Path),
    Separate([&'a Path; 2]),
}

struct Options<'a> {
    snapshots: (&'a Path, Option<&'a Path>),
    sources: Option<Sources<'a>>,
    output: Option<&'a str>,
}

fn parse<'a>(args: &'a [String], verb: &str) -> Result<Options<'a>> {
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
            _ => bail!("Unknown option for {verb}: {flag}"),
        };
        let value = args
            .next()
            .filter(|arg| is_path(arg))
            .with_context(|| format!("Provide a path for {flag}"))?;
        ensure!(slot.replace(value).is_none(), "Specify {flag} only once");
    }
    let sources = match (shared, before, after) {
        (Some(path), None, None) => Some(Sources::Shared(Path::new(path))),
        (None, Some(before), Some(after)) => {
            Some(Sources::Separate([before, after].map(Path::new)))
        }
        (None, None, None) => None,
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
    snapshot: Snapshot,
    path: &Path,
    source: &Result<JournalSourceEvidence>,
) -> (bool, Value) {
    let result = (|| -> Result<()> {
        let provenance = snapshot
            .1
            .watch_round
            .as_ref()
            .context("The snapshot has no source watch provenance")?;
        match source {
            Ok(evidence) => evidence.verify(provenance, &snapshot.1.endpoint),
            Err(error) => bail!("{error:#}"),
        }
    })();
    side_report(snapshot, path, false, result)
}

fn side_report(
    (name, header): Snapshot,
    path: &Path,
    attached: bool,
    result: Result<()>,
) -> (bool, Value) {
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
        "watch_attached": attached,
        "watch_round": provenance,
        "verified": verified,
        "error": result.err().map(|error| format!("{error:#}")),
    });
    (verified, report)
}

pub(crate) fn verify(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let options = parse(args, VERB)?;
    let [(before_ok, before), (after_ok, after)] = match options.sources {
        Some(sources) => verify_external(options.snapshots, sources)?,
        None => {
            let (bundle, second) = options.snapshots;
            ensure!(
                second.is_none(),
                "Provide source watches when verifying individual snapshots"
            );
            let bundle = path::absolute(bundle)?;
            archive::verify_attached_watches(&bundle)?
                .map(|(name, header, result)| side_report((name, header), &bundle, true, result))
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

fn verify_external(
    snapshots: (&Path, Option<&Path>),
    sources: Sources<'_>,
) -> Result<[(bool, Value); 2]> {
    let [before, after] = match snapshots {
        (bundle, None) => archive::snapshot_headers(bundle)?,
        (before, Some(after)) => [
            snapshot(before).context("Reading the Before log header")?,
            snapshot(after).context("Reading the After log header")?,
        ],
    };
    Ok(match sources {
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
    })
}

pub(crate) fn pack(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let options = parse(args, PACK_VERB)?;
    let watches = match options
        .sources
        .context("Provide --watch PATH or both --before-watch PATH and --after-watch PATH")?
    {
        Sources::Shared(path) => [path; 2],
        Sources::Separate(paths) => paths,
    };
    let source = match options.snapshots {
        (bundle, None) => archive::PackInput::Bundle(bundle),
        (before, Some(after)) => archive::PackInput::Snapshots([before, after]),
    };
    let destination = path::absolute(
        options
            .output
            .context("Specify --output-file for the comparison")?,
    )?;
    transcript::save_with(&destination, false, |file| {
        archive::attach_watches(
            &mut BufWriter::new(file),
            source,
            watches,
            &TransferCancel::default(),
        )
        .map_err(io::Error::other)
    })?;
    offline::write_reply(stdout, json!({"path": destination}))
}
