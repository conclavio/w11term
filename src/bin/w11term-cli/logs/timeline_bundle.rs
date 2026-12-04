use super::offline;
use anyhow::{Result, bail, ensure};
use std::{
    io::{self, BufWriter, Write},
    path::{self, Path, PathBuf},
};
use w11term::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        bookmarks::Store,
        timeline_report::{Report, bundle},
    },
    transcript,
};

pub(crate) const PACK_VERB: &str = "pack-ssh-log-timeline";
pub(crate) const PACK_HELP: &str = concat!(
    "w11term-cli pack-ssh-log-timeline REPORT --output-file BUNDLE [--include-bookmarks]\n",
    "Packages a saved timeline with its verified snapshots and optionally their saved bookmarks."
);
pub(crate) const UNPACK_VERB: &str = "unpack-ssh-log-timeline";
pub(crate) const UNPACK_HELP: &str = concat!(
    "w11term-cli unpack-ssh-log-timeline BUNDLE --output-dir NEW_DIRECTORY\n",
    "Verifies and restores a ready-to-open timeline and its original snapshots into a new directory."
);

pub(crate) fn pack(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let include_bookmarks = args
        .last()
        .is_some_and(|flag| flag == "--include-bookmarks");
    let args = &args[..args.len() - usize::from(include_bookmarks)];
    let (report, destination) = arguments(args, "--output-file", PACK_HELP)?;
    let report = Report::open(report)?;
    let source_count = report.files.len();
    let store = include_bookmarks.then(Store::user).transpose()?;
    transcript::save_with(&destination, false, |file| {
        bundle::pack_reporting_with_bookmarks(
            &mut BufWriter::new(file),
            report,
            &TransferCancel::default(),
            store.as_ref(),
            |_| Ok(()),
        )
        .map_err(|error| io::Error::other(format!("{error:#}")))
    })?;
    offline::write_reply(
        stdout,
        serde_json::json!({"path": destination, "source_count": source_count}),
    )
}

pub(crate) fn unpack(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (archive, destination) = arguments(args, "--output-dir", UNPACK_HELP)?;
    let restored = bundle::unpack(archive, &destination, &TransferCancel::default())?;
    offline::write_reply(stdout, restored)
}

fn arguments<'a>(args: &'a [String], flag: &str, help: &str) -> Result<(&'a Path, PathBuf)> {
    let [input, option, output] = args else {
        bail!("{help}");
    };
    ensure!(
        option == flag
            && !input.is_empty()
            && !output.is_empty()
            && !input.starts_with("--")
            && !output.starts_with("--"),
        "{help}"
    );
    Ok((Path::new(input), path::absolute(output)?))
}
