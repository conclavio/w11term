use super::{
    super::{Evidence, MAX_BYTES, TOO_LARGE, WatchDocument, read_bounded},
    Comparison, NamedPolicy,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::{
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

pub(in crate::ssh::health) const ARCHIVE_KIND: &str =
    "w11term-ssh-group-health-watch-comparison-archive";
pub(in crate::ssh::health) const ARCHIVE_MAX_BYTES: u64 = 2 * MAX_BYTES + 16 * 1024;
const ARCHIVE_VERSION: u32 = 1;
const MAX_LABEL_BYTES: usize = 1024;
const ARCHIVE_TOO_LARGE: &str = "SSH group Health watch comparison archive exceeds its size limit";

#[derive(Clone, Copy)]
pub enum ArchiveSide {
    Before,
    After,
}

impl ArchiveSide {
    pub fn label(self) -> &'static str {
        match self {
            Self::Before => "Before",
            Self::After => "After",
        }
    }

    pub fn pick<T>(self, [before, after]: [T; 2]) -> T {
        match self {
            Self::Before => before,
            Self::After => after,
        }
    }
}

#[derive(Clone)]
pub(super) enum Originals {
    Pair([Source; 2]),
    Archive(Source),
    Documents([Arc<WatchDocument>; 2]),
}

#[derive(Clone)]
pub(super) struct Source {
    path: PathBuf,
    sha256: [u8; 32],
}

impl Source {
    pub(super) fn open(path: &Path) -> Result<(Evidence, Self)> {
        let (data, source) = Self::capture(path, MAX_BYTES, TOO_LARGE)?;
        Ok((Evidence::parse(&data)?, source))
    }

    fn capture(path: &Path, max_bytes: u64, too_large: &str) -> Result<(Vec<u8>, Self)> {
        let path = std::path::absolute(path)?;
        let data = read_bounded(&path, max_bytes, too_large)?;
        let source = Self {
            path,
            sha256: Sha256::digest(&data).into(),
        };
        Ok((data, source))
    }

    fn verified(&self, max_bytes: u64, too_large: &str, label: &str) -> Result<Vec<u8>> {
        let data = read_bounded(&self.path, max_bytes, too_large)
            .with_context(|| format!("Reading the {label} for this comparison"))?;
        let digest: [u8; 32] = Sha256::digest(&data).into();
        ensure!(
            digest == self.sha256,
            "The {label} changed. Reopen the comparison."
        );
        Ok(data)
    }

    fn watch_bytes(&self, side: ArchiveSide) -> Result<Vec<u8>> {
        self.verified(MAX_BYTES, TOO_LARGE, &format!("{} watch", side.label()))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive<'a> {
    kind: &'a str,
    schema_version: u32,
    labels: [String; 2],
    #[serde(borrow)]
    before: &'a RawValue,
    #[serde(borrow)]
    after: &'a RawValue,
}

impl<'a> Archive<'a> {
    fn read(data: &'a [u8]) -> Result<Self> {
        let archive: Self =
            serde_json::from_slice(data).context("Invalid SSH group Health watch archive")?;
        ensure!(
            archive.kind == ARCHIVE_KIND && archive.schema_version == ARCHIVE_VERSION,
            "Expected a version 1 SSH group Health watch comparison archive"
        );
        check_labels(&archive.labels)?;
        for side in [ArchiveSide::Before, ArchiveSide::After] {
            ensure!(
                archive.document(side).get().len() as u64 <= MAX_BYTES,
                "{} watch evidence exceeds 128 MiB",
                side.label()
            );
        }
        Ok(archive)
    }

    fn document(&self, side: ArchiveSide) -> &'a RawValue {
        match side {
            ArchiveSide::Before => self.before,
            ArchiveSide::After => self.after,
        }
    }

    fn load_watch(&self, side: ArchiveSide) -> Result<Evidence> {
        Evidence::parse(self.document(side).get().as_bytes())
    }

    fn load_checked_watch(&self, side: ArchiveSide) -> Result<Evidence> {
        let load = |side: ArchiveSide| {
            self.load_watch(side)
                .with_context(|| format!("Loading the {} Health watch", side.label()))
        };
        load(side.pick([ArchiveSide::After, ArchiveSide::Before]))?;
        load(side)
    }
}

fn check_labels(labels: &[String; 2]) -> Result<()> {
    ensure!(
        labels
            .iter()
            .all(|name| !name.is_empty() && name.len() <= MAX_LABEL_BYTES),
        "Each archived watch needs a file label of at most 1024 bytes"
    );
    Ok(())
}

impl Comparison {
    pub fn write_archive(&self, output: impl Write) -> Result<()> {
        ensure!(
            self.can_save_archive(),
            "This watch comparison is already archived"
        );
        check_labels(&self.labels)?;
        let mut output = BufWriter::new(output);
        write!(
            output,
            "{{\"kind\":\"{ARCHIVE_KIND}\",\"schema_version\":{ARCHIVE_VERSION},\"labels\":"
        )?;
        serde_json::to_writer(&mut output, &self.labels)?;
        for (side, key) in [
            (ArchiveSide::Before, "before"),
            (ArchiveSide::After, "after"),
        ] {
            write!(output, ",\"{key}\":")?;
            match &self.originals {
                Originals::Pair(files) => {
                    output.write_all(&side.pick(files.each_ref()).watch_bytes(side)?)?
                }
                Originals::Documents(documents) => {
                    output.write_all(&side.pick(documents.each_ref()).bytes)?
                }
                Originals::Archive(_) => {
                    unreachable!("saving the archive requires separate watch documents")
                }
            }
        }
        output.write_all(b"}\n")?;
        output
            .flush()
            .context("Writing the Health watch comparison archive")
    }

    pub fn open_archive(path: &Path) -> Result<Self> {
        Self::open_archive_with_policy(path, None)
    }

    pub fn open_archive_with_policy(
        path: &Path,
        shared_policy: Option<NamedPolicy>,
    ) -> Result<Self> {
        let (data, source) = Source::capture(path, ARCHIVE_MAX_BYTES, ARCHIVE_TOO_LARGE)?;
        Self::build_archive(&data, source, shared_policy)
    }

    fn build_archive(
        data: &[u8],
        source: Source,
        shared_policy: Option<NamedPolicy>,
    ) -> Result<Self> {
        let archive = Archive::read(data)?;
        Self::build(
            archive.labels.clone(),
            shared_policy,
            |side| Ok((archive.load_watch(side)?, ())),
            |_| Originals::Archive(source),
        )
    }

    pub fn recheck(&self, policy: NamedPolicy) -> Result<Self> {
        if let Originals::Archive(source) = &self.originals {
            let data =
                source.verified(ARCHIVE_MAX_BYTES, ARCHIVE_TOO_LARGE, "comparison archive")?;
            return Self::build_archive(&data, source.clone(), Some(policy));
        }
        Self::build(
            self.labels.clone(),
            Some(policy),
            |side| Ok((self.inspect_watch(side)?, ())),
            |_| self.originals.clone(),
        )
    }

    pub fn inspect_watch(&self, side: ArchiveSide) -> Result<Evidence> {
        match &self.originals {
            Originals::Pair([before, after]) => {
                let source = side.pick([before, after]);
                let data = source.watch_bytes(side)?;
                Evidence::parse(&data)
            }
            Originals::Archive(source) => {
                let data =
                    source.verified(ARCHIVE_MAX_BYTES, ARCHIVE_TOO_LARGE, "comparison archive")?;
                Archive::read(&data)?.load_watch(side)
            }
            Originals::Documents(documents) => Ok(side.pick(documents.each_ref()).evidence.clone()),
        }
    }

    pub fn inspect_document(&self, side: ArchiveSide) -> Result<Arc<WatchDocument>> {
        let bytes = match &self.originals {
            Originals::Pair(files) => side.pick(files.each_ref()).watch_bytes(side)?,
            Originals::Archive(source) => {
                let data =
                    source.verified(ARCHIVE_MAX_BYTES, ARCHIVE_TOO_LARGE, "comparison archive")?;
                Archive::read(&data)?
                    .document(side)
                    .get()
                    .as_bytes()
                    .to_vec()
            }
            Originals::Documents(documents) => {
                return Ok(Arc::clone(side.pick(documents.each_ref())));
            }
        };
        Ok(Arc::new(WatchDocument::from_data(
            side.pick(self.labels.each_ref()).clone(),
            bytes,
        )?))
    }

    pub fn read_archive_watch(path: &Path, side: ArchiveSide) -> Result<Box<RawValue>> {
        let data = read_bounded(path, ARCHIVE_MAX_BYTES, ARCHIVE_TOO_LARGE)?;
        let archive = Archive::read(&data)?;
        archive.load_checked_watch(side)?;
        Ok(archive.document(side).to_owned())
    }

    pub fn read_archive_evidence(path: &Path, side: ArchiveSide) -> Result<Evidence> {
        let data = read_bounded(path, ARCHIVE_MAX_BYTES, ARCHIVE_TOO_LARGE)?;
        Archive::read(&data)?.load_checked_watch(side)
    }
}
