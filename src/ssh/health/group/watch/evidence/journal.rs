use super::{
    Evidence, KIND, MAX_BYTES, TOO_LARGE, WatchDocument,
    comparison::{self, ArchiveSide},
    read_bounded,
};
use crate::ssh::health::{LogRange, group::watch::JournalWindow, log_snapshot::WatchRound};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use std::{num::NonZeroUsize, path::Path};

pub(crate) struct JournalCapture {
    pub(crate) range: LogRange,
    pub(crate) round: WatchRound,
}

pub struct JournalSource {
    pub document: WatchDocument,
    pub round_index: usize,
    pub host_index: usize,
    pub from_comparison: bool,
}

enum JournalEvidenceKind {
    Watch,
    Comparison,
}

fn read_journal_evidence(path: &Path) -> Result<(JournalEvidenceKind, Vec<u8>)> {
    let data = read_bounded(
        path,
        comparison::ARCHIVE_MAX_BYTES,
        "Saved watch evidence is too large",
    )?;
    Ok((journal_evidence_kind(&data)?, data))
}

fn journal_evidence_kind(data: &[u8]) -> Result<JournalEvidenceKind> {
    #[derive(serde::Deserialize)]
    struct Marker {
        kind: String,
    }

    let marker: Marker =
        serde_json::from_slice(data).context("Reading the selected watch evidence")?;
    let kind = match marker.kind.as_str() {
        KIND => {
            ensure!(data.len() as u64 <= MAX_BYTES, "{TOO_LARGE}");
            JournalEvidenceKind::Watch
        }
        comparison::ARCHIVE_KIND => JournalEvidenceKind::Comparison,
        _ => anyhow::bail!("Choose a saved SSH Health watch or watch comparison archive"),
    };
    Ok(kind)
}

/// Saved watch evidence loaded once for verifying one or more journal headers.
pub struct JournalSourceEvidence {
    watches: Vec<Evidence>,
}

impl JournalSourceEvidence {
    pub fn load(path: &Path) -> Result<Self> {
        let data = read_bounded(
            path,
            comparison::ARCHIVE_MAX_BYTES,
            "Saved watch evidence is too large",
        )?;
        Self::parse(&data)
    }

    pub(in crate::ssh::health) fn parse(data: &[u8]) -> Result<Self> {
        let kind = journal_evidence_kind(data)?;
        let watches = match kind {
            JournalEvidenceKind::Watch => vec![Evidence::parse(data)?],
            JournalEvidenceKind::Comparison => {
                comparison::Comparison::read_journal_source_evidence(data)?.into()
            }
        };
        Ok(Self { watches })
    }

    pub fn verify(&self, provenance: &WatchRound, endpoint: &str) -> Result<()> {
        let evidence = self
            .watches
            .iter()
            .find(|watch| watch.matches_journal_digest(provenance))
            .context("The selected file does not match this journal's source watch SHA-256")?;
        evidence.verify_journal_source(provenance, endpoint)?;
        Ok(())
    }
}

impl Evidence {
    pub fn journal_window(
        &self,
        side: ArchiveSide,
        number: usize,
        endpoint: &str,
        duration: JournalWindow,
    ) -> Result<LogRange> {
        self.journal_window_details(side, number, endpoint, duration)
            .map(|(range, _)| range)
    }

    pub(crate) fn journal_capture(
        &self,
        label: &str,
        side: ArchiveSide,
        number: NonZeroUsize,
        endpoint: &str,
        duration: JournalWindow,
    ) -> Result<JournalCapture> {
        let (range, completed_at) =
            self.journal_window_details(side, number.get(), endpoint, duration)?;
        Ok(JournalCapture {
            range,
            round: WatchRound::new(label, &self.document_sha256, number, completed_at),
        })
    }

    fn journal_window_details(
        &self,
        side: ArchiveSide,
        number: usize,
        endpoint: &str,
        duration: JournalWindow,
    ) -> Result<(LogRange, DateTime<Utc>)> {
        let label = side.label();
        let round = number
            .checked_sub(1)
            .and_then(|index| self.rounds.get(index))
            .with_context(|| format!("{label} round {number} was not recorded"))?;
        let matches = round
            .hosts()
            .iter()
            .filter(|host| host.matches_current_endpoint(endpoint))
            .count();
        ensure!(
            matches == 1,
            "{label} round {number} does not identify the selected SSH endpoint uniquely"
        );
        let completed = DateTime::parse_from_rfc3339(round.current_completed_at())
            .with_context(|| format!("Invalid completion time for {label} round {number}"))?;
        let range = duration
            .range(completed)
            .with_context(|| format!("Invalid journal window for {label} round {number}"))?;
        Ok((range, completed.to_utc()))
    }

    fn matches_journal_digest(&self, provenance: &WatchRound) -> bool {
        self.document_sha256
            .eq_ignore_ascii_case(&provenance.watch_sha256)
    }

    fn verify_journal_source(
        &self,
        provenance: &WatchRound,
        endpoint: &str,
    ) -> Result<(usize, usize)> {
        ensure!(
            self.matches_journal_digest(provenance),
            "The selected file does not match this journal's source watch SHA-256"
        );
        let round_index = provenance.round.get() - 1;
        let round = self
            .rounds
            .get(round_index)
            .context("The source watch is missing the journal's round")?;
        let completed = DateTime::parse_from_rfc3339(round.current_completed_at())?.to_utc();
        ensure!(
            completed == provenance.completion()?,
            "The source watch round completion does not match this journal"
        );
        let mut matches = round
            .hosts()
            .iter()
            .enumerate()
            .filter(|(_, host)| host.matches_current_endpoint(endpoint));
        let (host_index, _) = matches
            .next()
            .context("The source watch round does not contain the captured SSH endpoint")?;
        ensure!(
            matches.next().is_none(),
            "The source watch round contains an ambiguous SSH endpoint"
        );
        Ok((round_index, host_index))
    }
}

impl WatchDocument {
    pub fn open_journal_source(
        path: &Path,
        provenance: &WatchRound,
        endpoint: &str,
    ) -> Result<JournalSource> {
        Self::open_journal_source_labeled(path, provenance, endpoint, None)
    }

    pub fn open_attached_journal_source(
        path: &Path,
        provenance: &WatchRound,
        endpoint: &str,
    ) -> Result<JournalSource> {
        Self::open_journal_source_labeled(path, provenance, endpoint, Some(&provenance.watch_name))
    }

    fn open_journal_source_labeled(
        path: &Path,
        provenance: &WatchRound,
        endpoint: &str,
        label: Option<&str>,
    ) -> Result<JournalSource> {
        let (kind, data) = read_journal_evidence(path)?;
        let (document, from_comparison) = match kind {
            JournalEvidenceKind::Watch => {
                let label = label.map_or_else(
                    || {
                        path.file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy()
                            .into_owned()
                    },
                    str::to_owned,
                );
                (Self::from_data(label, data)?, false)
            }
            JournalEvidenceKind::Comparison => (
                comparison::Comparison::load_journal_source_watch(&data, &provenance.watch_sha256)?,
                true,
            ),
        };
        let (round_index, host_index) = document
            .evidence
            .verify_journal_source(provenance, endpoint)?;
        Ok(JournalSource {
            document,
            round_index,
            host_index,
            from_comparison,
        })
    }

    pub fn journal_provenance(&self, number: usize) -> Option<WatchRound> {
        let number = NonZeroUsize::new(number)?;
        let round = self.evidence.rounds.get(number.get() - 1)?;
        let completed_at = DateTime::parse_from_rfc3339(round.current_completed_at())
            .ok()?
            .to_utc();
        Some(WatchRound::new(
            &self.label,
            &self.evidence.document_sha256,
            number,
            completed_at,
        ))
    }

    pub(crate) fn journal_capture(
        &self,
        side: ArchiveSide,
        number: NonZeroUsize,
        endpoint: &str,
        duration: JournalWindow,
    ) -> Result<JournalCapture> {
        self.evidence
            .journal_capture(&self.label, side, number, endpoint, duration)
    }
}
