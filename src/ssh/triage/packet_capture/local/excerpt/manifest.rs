use super::LocalCapture;
use crate::sftp::{TransferCancel, hash_local_handle, normalize_sha256, open_local_verified};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    ops::Range,
    path::{Path, PathBuf},
};

const FILE_NAME: &str = "w11term-packet-excerpts.json";
const MAX_BYTES: u64 = 16 * 1024;
// This covers the PCAPNG signed seconds offset plus the full range of unsigned ticks in ns.
const MAX_ORIGIN_NS: u128 = 1 << 96;

#[derive(Serialize, Deserialize)]
pub(super) struct Manifest {
    schema_version: u8,
    before: CaptureFile,
    after: CaptureFile,
}

#[derive(Serialize, Deserialize)]
pub(super) struct CaptureFile {
    bytes: u64,
    sha256: String,
    origin_unix_ns: Option<String>,
}

impl Manifest {
    pub(super) fn save(folder: &Path, paths: [&Path; 2], origins: [Option<i128>; 2]) -> Result<()> {
        let manifest = Self {
            schema_version: 1,
            before: CaptureFile::from_file(paths[0], origins[0])
                .context("Hashing the Before excerpt")?,
            after: CaptureFile::from_file(paths[1], origins[1])
                .context("Hashing the After excerpt")?,
        };
        let mut file = File::create_new(folder.join(FILE_NAME))?;
        serde_json::to_writer_pretty(&mut file, &manifest)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    }

    pub(super) fn read(folder: &Path) -> Result<Option<Self>> {
        let file = match File::open(folder.join(FILE_NAME)) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "The packet excerpt manifest is too large"
        );
        let manifest: Self = serde_json::from_slice(&bytes)?;
        ensure!(
            manifest.schema_version == 1,
            "Unsupported packet excerpt manifest version"
        );
        Ok(Some(manifest))
    }

    pub(super) fn scan(
        self,
        [before, after]: [PathBuf; 2],
        offsets: Option<Range<i128>>,
    ) -> Result<[LocalCapture; 2]> {
        Ok([
            self.before
                .scan(before, offsets.clone())
                .context("Opening the before capture")?,
            self.after
                .scan(after, offsets)
                .context("Opening the after capture")?,
        ])
    }

    pub(super) fn into_files(self) -> [CaptureFile; 2] {
        [self.before, self.after]
    }
}

impl CaptureFile {
    fn from_file(path: &Path, origin: Option<i128>) -> Result<Self> {
        let file = File::open(path)?;
        let bytes = file.metadata()?.len();
        let sha256 = hash_local_handle(file, bytes, None, &TransferCancel::default())?;
        Ok(Self {
            bytes,
            sha256,
            origin_unix_ns: origin.map(|ns| ns.to_string()),
        })
    }

    fn scan(self, path: PathBuf, offsets: Option<Range<i128>>) -> Result<LocalCapture> {
        let (file, origin) = self.open(&path)?;
        LocalCapture::scan_file(path, file, offsets, None, origin)
    }

    pub(super) fn open(self, path: &Path) -> Result<(File, Option<i128>)> {
        let origin = self
            .origin_unix_ns
            .as_deref()
            .map(parse_origin)
            .transpose()?;
        let sha256 = normalize_sha256(&self.sha256)?;
        Ok((open_local_verified(path, self.bytes, &sha256)?, origin))
    }
}

fn parse_origin(origin: &str) -> Result<i128> {
    let origin: i128 = origin
        .parse()
        .context("Invalid packet excerpt clock origin")?;
    ensure!(
        origin.unsigned_abs() <= MAX_ORIGIN_NS,
        "Packet excerpt clock origin is outside the timestamp range"
    );
    Ok(origin)
}
