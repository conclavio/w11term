use super::{
    super::{
        Evidence, JournalCapture, MAX_BYTES, TOO_LARGE, WatchDocument, read_bounded,
        watch_json_sha256,
    },
    Comparison, NamedPolicy,
};
use crate::ssh::health::group::watch::JournalWindow;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::{
    io::{BufWriter, Write},
    num::NonZeroUsize,
    path::{Path, PathBuf},
    sync::Arc,
};

pub(in crate::ssh::health) const ARCHIVE_KIND: &str =
    "w11term-ssh-group-health-watch-comparison-archive";
pub(in crate::ssh::health) const ARCHIVE_MAX_BYTES: u64 = 2 * MAX_BYTES + 64 * 1024;
const RECORDED_VERSION: u32 = 1;
const SHARED_POLICY_VERSION: u32 = 2;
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

    fn reordered(self, swapped: bool) -> Self {
        if swapped {
            self.pick([Self::After, Self::Before])
        } else {
            self
        }
    }
}

#[derive(Clone)]
pub(super) enum Originals {
    Pair([Source; 2]),
    Archive {
        file: Source,
        shared_policy: Option<NamedPolicy>,
        swapped: bool,
    },
    Documents([Arc<WatchDocument>; 2]),
}

impl Originals {
    fn reorder(&mut self, reverse: bool) {
        if reverse {
            match self {
                Self::Pair(files) => files.swap(0, 1),
                Self::Archive { swapped, .. } => *swapped = !*swapped,
                Self::Documents(documents) => documents.swap(0, 1),
            }
        }
    }
}

enum PolicySelection {
    Embedded,
    Override(Option<NamedPolicy>),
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

    fn archive_bytes(&self) -> Result<Vec<u8>> {
        self.verified(ARCHIVE_MAX_BYTES, ARCHIVE_TOO_LARGE, "comparison archive")
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive<'a> {
    kind: &'a str,
    schema_version: u32,
    labels: [String; 2],
    shared_policy: Option<NamedPolicy>,
    #[serde(borrow)]
    before: &'a RawValue,
    #[serde(borrow)]
    after: &'a RawValue,
}

impl<'a> Archive<'a> {
    fn read(data: &'a [u8]) -> Result<Self> {
        let mut archive: Self =
            serde_json::from_slice(data).context("Invalid SSH group Health watch archive")?;
        ensure!(
            archive.kind == ARCHIVE_KIND
                && matches!(
                    (archive.schema_version, archive.shared_policy.is_some()),
                    (RECORDED_VERSION, false) | (SHARED_POLICY_VERSION, true)
                ),
            "Expected a version 1 recorded-policy or version 2 shared-policy SSH group Health watch comparison archive"
        );
        archive.shared_policy = archive
            .shared_policy
            .map(NamedPolicy::validate)
            .transpose()
            .context("Invalid shared policy in the SSH group Health watch comparison archive")?;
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

    fn validate_other_watch(&self, side: ArchiveSide) -> Result<()> {
        let other = side.pick([ArchiveSide::After, ArchiveSide::Before]);
        self.load_watch(other)
            .with_context(|| format!("Loading the {} Health watch", other.label()))?;
        Ok(())
    }

    fn load_checked_watch(&self, side: ArchiveSide) -> Result<Evidence> {
        self.validate_other_watch(side)?;
        self.load_watch(side)
            .with_context(|| format!("Loading the {} Health watch", side.label()))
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
        let archived = match &self.originals {
            Originals::Archive { file, .. } => Some(file.archive_bytes()?),
            _ => None,
        };
        let archive = archived.as_deref().map(Archive::read).transpose()?;
        let version = if self.shared_policy.is_some() {
            SHARED_POLICY_VERSION
        } else {
            RECORDED_VERSION
        };
        let mut output = BufWriter::new(output);
        write!(
            output,
            "{{\"kind\":\"{ARCHIVE_KIND}\",\"schema_version\":{version},\"labels\":"
        )?;
        serde_json::to_writer(&mut output, &self.labels)?;
        if let Some(policy) = &self.shared_policy {
            output.write_all(b",\"shared_policy\":")?;
            serde_json::to_writer(&mut output, policy)?;
        }
        for (side, key) in [
            (ArchiveSide::Before, "before"),
            (ArchiveSide::After, "after"),
        ] {
            write!(output, ",\"{key}\":")?;
            match (&self.originals, &archive) {
                (Originals::Archive { swapped, .. }, Some(archive)) => {
                    let source = side.reordered(*swapped);
                    output.write_all(archive.document(source).get().as_bytes())?;
                }
                (Originals::Pair(files), _) => {
                    output.write_all(&side.pick(files.each_ref()).watch_bytes(side)?)?
                }
                (Originals::Documents(documents), _) => {
                    output.write_all(&side.pick(documents.each_ref()).bytes)?
                }
                (Originals::Archive { .. }, None) => {
                    unreachable!("the archived source was read before writing")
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
        let selection = shared_policy.map_or(PolicySelection::Embedded, |policy| {
            PolicySelection::Override(Some(policy))
        });
        Self::build_archive(&data, source, selection, false)
    }

    pub fn open_archive_with_recorded_policies(path: &Path) -> Result<Self> {
        let (data, source) = Source::capture(path, ARCHIVE_MAX_BYTES, ARCHIVE_TOO_LARGE)?;
        Self::build_archive(&data, source, PolicySelection::Override(None), false)
    }

    fn build_archive(
        data: &[u8],
        source: Source,
        selection: PolicySelection,
        swapped: bool,
    ) -> Result<Self> {
        let archive = Archive::read(data)?;
        let shared_policy = match selection {
            PolicySelection::Embedded => archive.shared_policy.clone(),
            PolicySelection::Override(policy) => policy,
        };
        let mut labels = archive.labels.clone();
        if swapped {
            labels.swap(0, 1);
        }
        Self::build(
            labels,
            shared_policy,
            |side| Ok((archive.load_watch(side.reordered(swapped))?, ())),
            |_| Originals::Archive {
                file: source,
                shared_policy: archive.shared_policy.clone(),
                swapped,
            },
        )
    }

    pub fn recheck(&self, policy: NamedPolicy) -> Result<Self> {
        self.rebuild(Some(policy), false)
    }

    pub fn use_recorded_policies(&self) -> Result<Self> {
        self.rebuild(None, false)
    }

    pub fn swapped(&self) -> Result<Self> {
        self.rebuild(self.shared_policy.clone(), true)
    }

    fn rebuild(&self, policy: Option<NamedPolicy>, reverse: bool) -> Result<Self> {
        let mut originals = self.originals.clone();
        originals.reorder(reverse);
        if let Originals::Archive { file, swapped, .. } = originals {
            let data = file.archive_bytes()?;
            return Self::build_archive(&data, file, PolicySelection::Override(policy), swapped);
        }
        let mut labels = self.labels.clone();
        if reverse {
            labels.swap(0, 1);
        }
        Self::build(
            labels,
            policy,
            |side| Ok((self.inspect_watch(side.reordered(reverse))?, ())),
            |_| originals,
        )
    }

    pub fn inspect_watch(&self, side: ArchiveSide) -> Result<Evidence> {
        match &self.originals {
            Originals::Pair([before, after]) => {
                let source = side.pick([before, after]);
                let data = source.watch_bytes(side)?;
                Evidence::parse(&data)
            }
            Originals::Archive { file, swapped, .. } => {
                let data = file.archive_bytes()?;
                Archive::read(&data)?.load_watch(side.reordered(*swapped))
            }
            Originals::Documents(documents) => Ok(side.pick(documents.each_ref()).evidence.clone()),
        }
    }

    pub fn inspect_watches<T>(
        &self,
        mut inspect: impl FnMut(ArchiveSide, Evidence) -> Result<T>,
    ) -> Result<[T; 2]> {
        let [before, after] = [ArchiveSide::Before, ArchiveSide::After];
        if let Originals::Archive { file, swapped, .. } = &self.originals {
            let data = file.archive_bytes()?;
            let archive = Archive::read(&data)?;
            return Ok([
                inspect(before, archive.load_watch(before.reordered(*swapped))?)?,
                inspect(after, archive.load_watch(after.reordered(*swapped))?)?,
            ]);
        }
        Ok([
            inspect(before, self.inspect_watch(before)?)?,
            inspect(after, self.inspect_watch(after)?)?,
        ])
    }

    pub fn inspect_document(&self, side: ArchiveSide) -> Result<Arc<WatchDocument>> {
        let bytes = match &self.originals {
            Originals::Pair(files) => side.pick(files.each_ref()).watch_bytes(side)?,
            Originals::Archive { file, swapped, .. } => {
                let data = file.archive_bytes()?;
                Archive::read(&data)?
                    .document(side.reordered(*swapped))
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

    pub(crate) fn load_journal_source_watch(
        data: &[u8],
        expected_sha256: &str,
    ) -> Result<WatchDocument> {
        let archive = Archive::read(data)?;
        let side = [ArchiveSide::Before, ArchiveSide::After]
            .into_iter()
            .find(|&side| watch_json_sha256(archive.document(side).get().as_bytes()).eq_ignore_ascii_case(expected_sha256))
            .context("The selected comparison contains no watch matching this journal's source watch SHA-256")?;
        archive.validate_other_watch(side)?;
        WatchDocument::from_data(
            side.pick(archive.labels.each_ref()).clone(),
            archive.document(side).get().as_bytes().to_vec(),
        )
    }

    pub(in crate::ssh::health::group::watch::evidence) fn read_journal_source_evidence(
        data: &[u8],
    ) -> Result<[Evidence; 2]> {
        let archive = Archive::read(data)?;
        Ok([
            archive
                .load_watch(ArchiveSide::Before)
                .context("Loading the Before Health watch")?,
            archive
                .load_watch(ArchiveSide::After)
                .context("Loading the After Health watch")?,
        ])
    }

    pub(crate) fn archive_journal_captures(
        path: &Path,
        [before, after]: [NonZeroUsize; 2],
        [before_endpoint, after_endpoint]: [&str; 2],
        duration: JournalWindow,
        retained: Option<&mut dyn Write>,
    ) -> Result<[JournalCapture; 2]> {
        let data = read_bounded(path, ARCHIVE_MAX_BYTES, ARCHIVE_TOO_LARGE)?;
        let archive = Archive::read(&data)?;
        let window = |side: ArchiveSide, number: NonZeroUsize, endpoint: &str| {
            let label = side.label();
            let evidence = archive
                .load_watch(side)
                .with_context(|| format!("Loading the {label} Health watch"))?;
            evidence.journal_capture(
                side.pick(archive.labels.each_ref().map(String::as_str)),
                side,
                number,
                endpoint,
                duration,
            )
        };
        let captures = [
            window(ArchiveSide::Before, before, before_endpoint)?,
            window(ArchiveSide::After, after, after_endpoint)?,
        ];
        if let Some(output) = retained {
            output
                .write_all(&data)
                .context("Retaining the source watch comparison for the journal comparison")?;
        }
        Ok(captures)
    }

    pub fn read_archive_document(
        path: &Path,
        side: ArchiveSide,
    ) -> Result<(WatchDocument, Option<NamedPolicy>)> {
        let data = read_bounded(path, ARCHIVE_MAX_BYTES, ARCHIVE_TOO_LARGE)?;
        let archive = Archive::read(&data)?;
        archive.validate_other_watch(side)?;
        let document = WatchDocument::from_data(
            side.pick(archive.labels.each_ref()).clone(),
            archive.document(side).get().as_bytes().to_vec(),
        )
        .with_context(|| format!("Loading the {} Health watch", side.label()))?;
        Ok((document, archive.shared_policy))
    }
}
