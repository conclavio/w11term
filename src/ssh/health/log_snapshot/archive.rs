//! A versioned container for two SSH log snapshots and their optional source watches.
use super::{
    Header, MAX_BYTES,
    file::{open_read_only, open_snapshot_file},
    grouping,
};
use crate::{sftp::TransferCancel, ssh::health::diagnostic_scratch};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use tempfile::TempDir;

mod watch_evidence;

const MAGIC: &[u8] = b"w11term SSH log comparison\n";
const HEADER_LIMIT: u64 = 8192;
const NAME_LIMIT: usize = 1024;
const NAMES: [&str; 2] = ["before.txt", "after.txt"];
const STAGING_PREFIX: &str = ".w11term-log-comparison-";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    sources: [Source; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grouping: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    watch_bytes: Option<[u64; 2]>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    name: String,
    bytes: u64,
}

impl Manifest {
    fn validate(&self) -> Result<()> {
        ensure!(
            matches!(
                (self.version, self.grouping.as_ref(), self.watch_bytes),
                (1, None, None) | (2, Some(_), None) | (3, _, Some(_))
            ),
            "Unsupported SSH log comparison version"
        );
        if let Some(pattern) = &self.grouping {
            grouping::compile(pattern)?;
        }
        if let Some(lengths) = self.watch_bytes {
            watch_evidence::validate_lengths(lengths)?;
        }
        for source in &self.sources {
            ensure!(
                !source.name.is_empty()
                    && source.name.len() <= NAME_LIMIT
                    && !matches!(source.name.as_str(), "." | "..")
                    && !source.name.contains(['/', '\\', ':'])
                    && !source.name.chars().any(char::is_control),
                "Invalid SSH log comparison source name"
            );
            ensure!(
                (1..=MAX_BYTES).contains(&source.bytes),
                "An archived SSH log snapshot exceeds its size limit or is empty"
            );
        }
        Ok(())
    }
}

pub struct Contents {
    pub names: [String; 2],
    pub files: [PathBuf; 2],
    pub directory: TempDir,
    pub grouping: Option<String>,
    pub watches: Option<[PathBuf; 2]>,
}

#[derive(Serialize)]
pub struct UnpackedBundle {
    path: PathBuf,
    before: UnpackedSnapshot,
    after: UnpackedSnapshot,
    grouping_regex: Option<String>,
}

#[derive(Serialize)]
struct UnpackedSnapshot {
    name: String,
    path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    watch_path: Option<PathBuf>,
}

/// Publishes both validated snapshots in a new directory on the destination volume.
pub fn unpack(
    bundle: &Path,
    destination: &Path,
    cancel: &TransferCancel,
) -> Result<UnpackedBundle> {
    ensure!(
        destination.is_absolute() && destination.file_name().is_some(),
        "Choose an absolute path for a new SSH log snapshot folder"
    );
    let parent = destination
        .parent()
        .context("The export folder has no parent directory")?;
    ensure!(
        parent.is_dir(),
        "The export folder's parent directory does not exist"
    );
    ensure!(
        !destination.try_exists()?,
        "The export destination already exists"
    );
    let archive = open_read_only(bundle).context("Opening the SSH log comparison file")?;
    let stage = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir_in(parent)?;
    let Contents {
        names,
        files,
        directory,
        grouping,
        watches,
    } = extract_into(archive, cancel, stage)?;
    for (path, side) in files.iter().zip(["Before", "After"]) {
        open_snapshot_file(path).with_context(|| format!("Validating the {side} log"))?;
    }
    ensure!(
        !cancel.is_cancelled(),
        "Unpacking the SSH log comparison was canceled"
    );
    crate::local_files::publish_new_directory(directory.path(), destination, || {
        cancel.is_cancelled()
    })
    .with_context(|| format!("Publishing SSH log snapshots in {}", destination.display()))?;
    // The old staging name is free after the move.
    let _ = directory.keep();
    let [before, after] = std::array::from_fn(|side| UnpackedSnapshot {
        path: destination.join(NAMES[side]),
        name: names[side].clone(),
        watch_path: watches
            .as_ref()
            .and_then(|files| files[side].file_name())
            .map(|name| destination.join(name)),
    });
    Ok(UnpackedBundle {
        path: destination.to_owned(),
        before,
        after,
        grouping_regex: grouping,
    })
}

pub enum PackInput<'a> {
    Snapshots([&'a Path; 2]),
    Bundle(&'a Path),
}

pub enum Grouping<'a> {
    Keep,
    Replace(Option<&'a str>),
}

pub(super) fn snapshot_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Validates and packages the original files without indexing their messages.
pub fn pack(
    output: &mut impl Write,
    source: PackInput<'_>,
    grouping: Grouping<'_>,
    swapped: bool,
    cancel: &TransferCancel,
) -> Result<()> {
    pack_with_watches(output, source, grouping, swapped, None, cancel)
}

/// Attaches the supplied original watch files after verifying both captured rounds.
pub fn attach_watches(
    output: &mut impl Write,
    source: PackInput<'_>,
    watches: [&Path; 2],
    cancel: &TransferCancel,
) -> Result<()> {
    pack_with_watches(output, source, Grouping::Keep, false, Some(watches), cancel)
}

fn pack_with_watches(
    output: &mut impl Write,
    source: PackInput<'_>,
    grouping: Grouping<'_>,
    swapped: bool,
    replacement_watches: Option<[&Path; 2]>,
    cancel: &TransferCancel,
) -> Result<()> {
    let (paths, names, original_grouping, original_watches, _directory) = match source {
        PackInput::Snapshots(paths) => (
            paths.map(Path::to_owned),
            paths.map(snapshot_name),
            None,
            None,
            None,
        ),
        PackInput::Bundle(path) => {
            let file = open_read_only(path).context("Opening the SSH log comparison file")?;
            let contents = extract(file, cancel)?;
            (
                contents.files,
                contents.names,
                contents.grouping,
                contents.watches,
                Some(contents.directory),
            )
        }
    };
    let [before, after] = paths;
    let [before_name, after_name] = names;
    let (before, _) = open_snapshot_file(&before).context("Reading the Before log")?;
    let (after, _) = open_snapshot_file(&after).context("Reading the After log")?;
    let mut snapshots = [(before_name, before), (after_name, after)];
    let mut watches = replacement_watches.or_else(|| {
        original_watches
            .as_ref()
            .map(|paths| paths.each_ref().map(PathBuf::as_path))
    });
    if swapped {
        snapshots.swap(0, 1);
        if let Some(watches) = &mut watches {
            watches.swap(0, 1);
        }
    }
    let pattern = match grouping {
        Grouping::Keep => original_grouping.as_deref(),
        Grouping::Replace(pattern) => pattern,
    };
    write_with_watches(output, snapshots, pattern, watches)
}

pub fn has_magic(path: &Path) -> io::Result<bool> {
    let mut prefix = [0; MAGIC.len()];
    match File::open(path)?.read_exact(&mut prefix) {
        Ok(()) => Ok(prefix == MAGIC),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

/// Writes the manifest and the two original snapshots in Before/After order.
pub fn write(
    output: &mut impl Write,
    inputs: [(String, File); 2],
    grouping: Option<&str>,
) -> Result<()> {
    write_with_watches(output, inputs, grouping, None)
}

pub(super) fn write_with_watches(
    output: &mut impl Write,
    inputs: [(String, File); 2],
    grouping: Option<&str>,
    watches: Option<[&Path; 2]>,
) -> Result<()> {
    let [(before, mut a), (after, mut b)] = inputs;
    let mut watches = watches.map(watch_evidence::Inputs::open).transpose()?;
    if let Some(watches) = &mut watches {
        let header = |file: &mut File| -> Result<Header> {
            file.rewind()?;
            Header::read(&mut BufReader::new(file))
        };
        watches.validate([&header(&mut a)?, &header(&mut b)?])?;
    }
    let manifest = Manifest {
        version: if watches.is_some() {
            3
        } else if grouping.is_some() {
            2
        } else {
            1
        },
        sources: [
            Source {
                name: before,
                bytes: a.metadata()?.len(),
            },
            Source {
                name: after,
                bytes: b.metadata()?.len(),
            },
        ],
        grouping: grouping.map(str::to_owned),
        watch_bytes: watches.as_ref().map(watch_evidence::Inputs::lengths),
    };
    manifest.validate()?;
    let header = serde_json::to_vec(&manifest)?;
    ensure!(
        (header.len() as u64) < HEADER_LIMIT,
        "SSH log comparison header exceeds its size limit"
    );
    output.write_all(MAGIC)?;
    output.write_all(&header)?;
    output.write_all(b"\n")?;
    for (file, source) in [&mut a, &mut b].into_iter().zip(manifest.sources) {
        file.rewind()?;
        ensure!(
            io::copy(&mut file.take(source.bytes), output)? == source.bytes,
            "An SSH log snapshot ended while writing the comparison"
        );
    }
    if let Some(watches) = &mut watches {
        watches.write(output)?;
    }
    output.flush()?;
    Ok(())
}

/// Extracts the bounded, validated members into private temporary files.
pub fn extract(file: File, cancel: &TransferCancel) -> Result<Contents> {
    let directory = diagnostic_scratch::tempdir()?;
    extract_into(file, cancel, directory)
}

fn read_manifest(file: File) -> Result<(BufReader<File>, Manifest)> {
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file(),
        "Choose a regular SSH log comparison file"
    );
    let mut input = BufReader::new(file);
    let mut prefix = [0; MAGIC.len()];
    input
        .read_exact(&mut prefix)
        .context("Reading the SSH log comparison header")?;
    ensure!(prefix == MAGIC, "Choose a saved SSH log comparison");
    let mut header = Vec::new();
    (&mut input)
        .take(HEADER_LIMIT)
        .read_until(b'\n', &mut header)?;
    ensure!(
        header.last() == Some(&b'\n'),
        "Invalid SSH log comparison header"
    );
    let manifest: Manifest =
        serde_json::from_slice(&header).context("Reading the SSH log comparison manifest")?;
    manifest.validate()?;
    let total = manifest.sources[0].bytes
        + manifest.sources[1].bytes
        + manifest
            .watch_bytes
            .unwrap_or_default()
            .into_iter()
            .sum::<u64>();
    ensure!(
        metadata.len() == MAGIC.len() as u64 + header.len() as u64 + total,
        "SSH log comparison length does not match its manifest"
    );
    Ok((input, manifest))
}

/// Reads both snapshot headers in archive order without extracting the log bodies.
pub fn snapshot_headers(path: &Path) -> Result<[(String, Header); 2]> {
    let file = open_read_only(path).context("Opening the SSH log comparison file")?;
    let (mut input, manifest) = read_manifest(file)?;
    read_snapshot_headers(&mut input, manifest.sources)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Before,
    After,
}

impl Side {
    pub fn label(self) -> &'static str {
        match self {
            Self::Before => "Before",
            Self::After => "After",
        }
    }
}

impl std::str::FromStr for Side {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "before" => Ok(Self::Before),
            "after" => Ok(Self::After),
            _ => anyhow::bail!("--side requires before or after"),
        }
    }
}

#[derive(Serialize)]
pub struct Member {
    pub side: Side,
    pub file_name: String,
    pub grouping_regex: Option<String>,
}

pub(super) struct MemberInput {
    pub file: File,
    pub start: u64,
    pub header: Header,
    pub body: std::ops::Range<u64>,
    pub member: Member,
}

/// Locate a single log by its stored role, independent of its display name.
pub(super) fn open_member(path: &Path, side: Side) -> Result<MemberInput> {
    let file = open_read_only(path).context("Opening the SSH log comparison file")?;
    read_member(file, side)
}

pub(super) fn read_member(file: File, side: Side) -> Result<MemberInput> {
    let (mut input, manifest) = read_manifest(file)?;
    let [before, after] = manifest.sources;
    let mut start = input.stream_position()?;
    let source = match side {
        Side::Before => before,
        Side::After => {
            start += before.bytes;
            input.seek(SeekFrom::Start(start))?;
            after
        }
    };
    let header = Header::read(&mut (&mut input).take(source.bytes))
        .context("Reading the selected SSH log header")?;
    Ok(MemberInput {
        file: input.into_inner(),
        start,
        body: start + header.body_offset..start + source.bytes,
        header,
        member: Member {
            side,
            file_name: source.name,
            grouping_regex: manifest.grouping,
        },
    })
}

fn read_snapshot_headers(
    input: &mut BufReader<File>,
    [before, after]: [Source; 2],
) -> Result<[(String, Header); 2]> {
    let mut read = |source: Source, side: &str| -> Result<(String, Header)> {
        let start = input.stream_position()?;
        let header = Header::read(&mut (&mut *input).take(source.bytes))
            .with_context(|| format!("Reading the {side} log header"))?;
        input.seek(SeekFrom::Start(start + source.bytes))?;
        Ok((source.name, header))
    };
    Ok([read(before, "Before")?, read(after, "After")?])
}

/// Checks the embedded watches against the stored log order without copying journal bodies.
pub fn verify_attached_watches(path: &Path) -> Result<[(String, Header, Result<()>); 2]> {
    let file = open_read_only(path).context("Opening the SSH log comparison file")?;
    let (mut input, manifest) = read_manifest(file)?;
    let lengths = manifest
        .watch_bytes
        .context("This SSH log comparison has no attached source watches")?;
    let [(before_name, before), (after_name, after)] =
        read_snapshot_headers(&mut input, manifest.sources)?;
    let [before_result, after_result] =
        watch_evidence::check_archive(&mut input, lengths, [&before, &after]);
    Ok([
        (before_name, before, before_result),
        (after_name, after, after_result),
    ])
}

fn extract_into(file: File, cancel: &TransferCancel, directory: TempDir) -> Result<Contents> {
    let (mut input, manifest) = read_manifest(file)?;
    let files = NAMES.map(|name| directory.path().join(name));
    for (path, source) in files.iter().zip(&manifest.sources) {
        extract_member(&mut input, path, source.bytes, cancel)?;
    }
    let watches = manifest
        .watch_bytes
        .map(|lengths| {
            watch_evidence::extract(
                &mut input,
                directory.path(),
                lengths,
                files.each_ref().map(PathBuf::as_path),
                cancel,
            )
        })
        .transpose()?;
    Ok(Contents {
        names: manifest.sources.map(|source| source.name),
        files,
        directory,
        grouping: manifest.grouping,
        watches,
    })
}

fn extract_member(
    input: &mut impl Read,
    path: &Path,
    mut remaining: u64,
    cancel: &TransferCancel,
) -> Result<()> {
    let mut output = BufWriter::new(File::create_new(path)?);
    let mut buffer = [0; 64 * 1024];
    while remaining > 0 {
        ensure!(
            !cancel.is_cancelled(),
            "Opening the SSH log comparison was canceled"
        );
        let size = remaining.min(buffer.len() as u64) as usize;
        input.read_exact(&mut buffer[..size])?;
        output.write_all(&buffer[..size])?;
        remaining -= size as u64;
    }
    output.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn preserves_order_labels_and_original_bytes() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let inputs = ["old.txt", "new.txt"].map(|name| fixture.path().join(name));
        let bytes: [&[u8]; 2] = [b"old\n", b"new\r\n\xff\n"];
        for (p, bytes) in inputs.iter().zip(bytes) {
            fs::write(p, bytes)?;
        }
        let path = fixture.path().join("compare.w11log");
        write(
            &mut File::create(&path)?,
            [
                ("new.txt".into(), File::open(&inputs[1])?),
                ("old.txt".into(), File::open(&inputs[0])?),
            ],
            Some("[0-9]+"),
        )?;
        assert!(has_magic(&path)?);
        let opened = extract(File::open(&path)?, &TransferCancel::default())?;
        let scratch = diagnostic_scratch::tempdir()?;
        let extracted = opened.directory.path().to_owned();
        assert_eq!(extracted.parent(), scratch.path().parent());
        assert_eq!(opened.names, ["new.txt", "old.txt"]);
        assert_eq!(opened.grouping.as_deref(), Some("[0-9]+"));
        assert_eq!(fs::read(&opened.files[0])?, bytes[1]);
        assert_eq!(fs::read(&opened.files[1])?, bytes[0]);
        drop(opened);
        assert!(!extracted.try_exists()?);

        let cancel = TransferCancel::default();
        cancel.cancel();
        assert!(extract(File::open(&path)?, &cancel).is_err());
        Ok(())
    }

    #[test]
    fn reads_snapshot_headers_in_order_without_crossing_member_boundaries() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let before = dir.path().join("before.txt");
        let after = dir.path().join("after.txt");
        let bundle = dir.path().join("compare.w11log");
        let save = |path: &Path, endpoint: &str| -> Result<()> {
            let mut file = File::create(path)?;
            Header::write_sftp_preamble(&mut file, endpoint, "/var/log/test")?;
            file.write_all(b"\xff\noriginal body\n")?;
            Ok(())
        };
        let pack = || {
            write(
                &mut File::create(&bundle)?,
                [
                    ("old.txt".into(), File::open(&before)?),
                    ("new.txt".into(), File::open(&after)?),
                ],
                None,
            )
        };
        save(&before, "ops@old:22")?;
        save(&after, "ops@new:22")?;
        pack()?;
        let [(first, old), (second, new)] = snapshot_headers(&bundle)?;
        assert_eq!(
            (first.as_str(), old.endpoint.as_str()),
            ("old.txt", "ops@old:22")
        );
        assert_eq!(
            (second.as_str(), new.endpoint.as_str()),
            ("new.txt", "ops@new:22")
        );

        let mut header = Vec::new();
        Header::write_sftp_preamble(&mut header, "ops@old:22", "/var/log/test")?;
        header.pop();
        fs::write(&before, header)?;
        pack()?;
        let error = snapshot_headers(&bundle).unwrap_err();
        assert!(format!("{error:#}").contains("Incomplete or oversized SSH log header"));
        Ok(())
    }

    #[test]
    fn rejects_unsupported_versions_unsafe_names_and_inexact_lengths() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("invalid.w11log");
        let source = |name: &str, bytes| serde_json::json!({"name": name, "bytes": bytes});
        for (version, first, data) in [
            (2, source("old.txt", 1), "ab"),
            (1, source("../old.txt", 1), "ab"),
            (1, source("old.txt", MAX_BYTES + 1), "ab"),
            (1, source("old.txt", 1), "a"),
            (1, source("old.txt", 1), "abc"),
        ] {
            let manifest = serde_json::json!({
                "version": version, "sources": [first, source("new.txt", 1)]
            });
            let mut file = File::create(&path)?;
            file.write_all(MAGIC)?;
            writeln!(file, "{manifest}")?;
            file.write_all(data.as_bytes())?;
            drop(file);
            assert!(extract(File::open(&path)?, &TransferCancel::default()).is_err());
        }
        Ok(())
    }
}
