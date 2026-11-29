use super::{
    CaptureExcerpt, CaptureExcerptPair, LocalCapture, SourceStamp, manifest, open_source,
    publish_pair, published_capture_path, read_format,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::File,
    io::{self, BufReader, Read, Seek, Write},
    path::{Path, PathBuf},
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAX_CAPTURE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_ZIP_BYTES: u64 = 2 * MAX_CAPTURE_BYTES + 16 * 1024 * 1024;

impl CaptureExcerptPair {
    /// Write a portable ZIP containing exactly the two excerpts and their optional manifest.
    pub fn pack_folder(folder: &Path, destination: &Path) -> Result<()> {
        let paths = Self::paths_in(folder)?;
        Self::write_zip(folder, paths.each_ref().map(PathBuf::as_path), destination)
    }

    /// Pack the exact files from an existing Diagnostics entry.
    pub fn pack_saved_pair(paths: [&Path; 2], destination: &Path) -> Result<()> {
        let folder = paths[0]
            .parent()
            .filter(|folder| paths[1].parent() == Some(folder))
            .context("The two excerpts must share an export folder")?;
        let current = Self::paths_in(folder)?;
        ensure!(
            current.each_ref().map(PathBuf::as_path) == paths,
            "The saved excerpt files changed. Reopen the folder before exporting its ZIP"
        );
        Self::write_zip(folder, paths, destination)
    }

    fn write_zip(folder: &Path, paths: [&Path; 2], destination: &Path) -> Result<()> {
        ensure!(
            destination.is_absolute(),
            "Choose an absolute packet excerpt ZIP path"
        );
        let (verification, manifest_bytes) = manifest::Manifest::read_document(folder)?
            .map_or(([None, None], None), |(manifest, bytes)| {
                (manifest.into_parts().0.map(Some), Some(bytes))
            });
        crate::transcript::save_with(destination, false, |file| {
            write_archive(file, paths.into_iter().zip(verification), manifest_bytes)
                .map_err(io::Error::other)
        })
    }

    /// Validate and unpack a portable ZIP into a newly published pair folder.
    pub fn unpack_archive(archive: &Path, parent: &Path) -> Result<Self> {
        let (folder, captures) = Self::unpack_and_open(archive, parent)?;
        Ok(Self {
            folder,
            excerpts: captures.map(|capture| CaptureExcerpt {
                path: capture.path,
                packets: capture.summary.stats.packets,
            }),
        })
    }

    /// Return the validated captures at their published paths for immediate comparison.
    pub fn unpack_and_open(archive: &Path, parent: &Path) -> Result<(PathBuf, [LocalCapture; 2])> {
        publish_pair(parent, |stage, folder| {
            extract_archive(archive, stage)?;
            let mut captures = Self::open(Self::paths_in(stage)?)?;
            for capture in &mut captures {
                capture.path = published_capture_path(&capture.path, folder)?;
            }
            Ok((folder.to_owned(), captures))
        })
    }

    /// Use an existing pair folder or an archive extracted for the duration of the operation.
    /// The operation should verify the manifest before using the captures, as for any pair folder.
    pub fn with_source_folder<T>(
        source: &Path,
        operation: impl FnOnce(&Path) -> Result<T>,
    ) -> Result<T> {
        ensure!(
            source.is_absolute(),
            "Choose an absolute packet excerpt folder or ZIP path"
        );
        let metadata = source
            .metadata()
            .context("Opening the packet excerpt folder or ZIP")?;
        if metadata.is_dir() {
            return operation(source);
        }
        ensure!(
            metadata.is_file(),
            "Choose a packet excerpt folder or ZIP file"
        );
        let stage = tempfile::Builder::new()
            .prefix("w11term-packet-zip-")
            .tempdir()
            .context("Creating temporary storage for the packet excerpt ZIP")?;
        extract_archive(source, stage.path())?;
        operation(stage.path())
    }
}

fn extract_archive(path: &Path, destination: &Path) -> Result<()> {
    ensure!(
        path.is_absolute(),
        "Choose an absolute packet excerpt ZIP path"
    );
    let file = File::open(path).context("Opening the packet excerpt ZIP")?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Choose a packet excerpt ZIP file");
    let stamp = SourceStamp::from(&metadata);
    ensure!(
        stamp.bytes <= MAX_ZIP_BYTES,
        "The packet excerpt ZIP exceeds the archive size limit"
    );
    let mut archive =
        ZipArchive::new(BufReader::new(file)).context("Reading the packet excerpt ZIP")?;
    ensure!(
        (2..=3).contains(&archive.len()) && !archive.has_duplicate_names(),
        "The packet excerpt ZIP needs two unique captures and at most one manifest"
    );
    ensure!(
        !archive.has_overlapping_entries()?,
        "Overlapping packet excerpt ZIP entries"
    );
    unpack_entries(&mut archive, destination)?;
    ensure!(
        stamp == SourceStamp::from(&archive.into_inner().get_ref().metadata()?),
        "The packet excerpt ZIP changed during extraction"
    );
    Ok(())
}

fn write_archive<'a>(
    output: &mut File,
    inputs: impl Iterator<Item = (&'a Path, Option<manifest::CaptureFile>)>,
    manifest_bytes: Option<Vec<u8>>,
) -> Result<()> {
    let mut zip = ZipWriter::new(output);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (path, verification) in inputs {
        let name = path
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .context("Naming the archived capture")?;
        let (mut source, stamp) = if let Some(verification) = verification {
            ensure!(
                verification.byte_count() <= MAX_CAPTURE_BYTES,
                "{name} exceeds the 1 GiB archive limit"
            );
            let (file, _) = verification
                .open(path)
                .with_context(|| format!("Verifying {name}"))?;
            let stamp = SourceStamp::from(&file.metadata()?);
            (BufReader::new(file), stamp)
        } else {
            open_source(path, None)?
        };
        ensure!(
            stamp.bytes <= MAX_CAPTURE_BYTES,
            "{name} exceeds the 1 GiB archive limit"
        );
        read_format(&mut source, stamp.bytes).with_context(|| format!("Reading {name}"))?;
        source.rewind()?;
        zip.start_file(name, options)?;
        copy_exact(&mut source, &mut zip, stamp.bytes)
            .with_context(|| format!("Packing {name}"))?;
        ensure!(
            stamp == SourceStamp::from(&source.get_ref().metadata()?),
            "{name} changed while packing the ZIP"
        );
    }
    if let Some(bytes) = manifest_bytes {
        zip.start_file(manifest::FILE_NAME, options)?;
        zip.write_all(&bytes)?;
    }
    zip.finish()?;
    Ok(())
}

fn unpack_entries(archive: &mut ZipArchive<BufReader<File>>, stage: &Path) -> Result<()> {
    let mut seen = [false; 3];
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let (role, name, limit) = match entry.name_raw() {
            b"before.pcap" => (0, "before.pcap", MAX_CAPTURE_BYTES),
            b"before.pcapng" => (0, "before.pcapng", MAX_CAPTURE_BYTES),
            b"after.pcap" => (1, "after.pcap", MAX_CAPTURE_BYTES),
            b"after.pcapng" => (1, "after.pcapng", MAX_CAPTURE_BYTES),
            name if name == manifest::FILE_NAME.as_bytes() => {
                (2, manifest::FILE_NAME, manifest::MAX_BYTES)
            }
            _ => bail!("Unexpected packet excerpt ZIP entry"),
        };
        ensure!(
            !seen[role],
            "Multiple ZIP entries for the same excerpt role"
        );
        ensure!(
            entry.is_file() && !entry.is_symlink() && !entry.encrypted(),
            "Expected a regular unencrypted ZIP entry for {name}"
        );
        let bytes = entry.size();
        ensure!(
            bytes <= limit,
            "{name} exceeds its {limit}-byte extraction limit"
        );
        let mut output = File::create_new(stage.join(name))?;
        copy_exact(&mut entry, &mut output, bytes).with_context(|| format!("Extracting {name}"))?;
        output.sync_all()?;
        seen[role] = true;
    }
    ensure!(
        seen[0] && seen[1],
        "The packet excerpt ZIP must contain both captures"
    );
    Ok(())
}

fn copy_exact(reader: impl Read, output: &mut impl Write, bytes: u64) -> Result<()> {
    let copied = io::copy(&mut reader.take(bytes + 1), output)?;
    ensure!(
        copied == bytes,
        "The data length differs from the expected {bytes} bytes"
    );
    Ok(())
}
