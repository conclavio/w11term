use super::{Comparison, SourceWatches, TemporarySnapshots, archive};
use crate::{
    sftp::TransferCancel,
    ssh::health::{
        ContainerId, InvocationId, JournalSeverity, LogRange, ServiceUnit, Target,
        diagnostic_scratch,
        group::watch::evidence::{
            WatchDocument,
            comparison::{ArchiveSide, Comparison as WatchComparison},
        },
        log_snapshot::{
            DockerSampleContext, WatchRound,
            capture::{Options, Snapshot},
        },
    },
};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::oneshot;

pub struct CaptureRequest {
    pub target: Target,
    pub source: CaptureSource,
    pub canceled: oneshot::Receiver<()>,
}

pub enum CaptureSource {
    PeakJournal(Options),
    TriageJournal(Options),
    WatchRoundJournal {
        options: Options,
        round: WatchRound,
    },
    ServiceRun {
        unit: ServiceUnit,
        invocation: InvocationId,
        severity: JournalSeverity,
        range: Option<LogRange>,
    },
    DockerSample {
        id: ContainerId,
        range: LogRange,
        sample: DockerSampleContext,
    },
    DockerSampleEvents {
        id: ContainerId,
        range: LogRange,
        sample: DockerSampleContext,
    },
}

/// The watch documents used to choose the journal windows.
pub enum CaptureWatches {
    Single(Arc<WatchDocument>),
    Pair(Arc<WatchComparison>),
}

impl CaptureWatches {
    fn save(self, directory: &Path, cancel: &TransferCancel) -> Result<[PathBuf; 2]> {
        let [before, after] =
            ["before-watch.json", "after-watch.json"].map(|name| directory.join(name));
        let save = |watch: &WatchDocument, path: &Path| -> Result<()> {
            ensure!(
                !cancel.is_cancelled(),
                "SSH journal comparison was canceled"
            );
            let output = BufWriter::new(File::create_new(path)?);
            let mut output = CaptureWriter { output, cancel };
            watch.write_json(&mut output)?;
            output.flush()?;
            Ok(())
        };
        match self {
            Self::Single(watch) => {
                save(&watch, &before)?;
                Ok([before.clone(), before])
            }
            Self::Pair(comparison) => {
                for (side, path) in [(ArchiveSide::Before, &before), (ArchiveSide::After, &after)] {
                    ensure!(
                        !cancel.is_cancelled(),
                        "SSH journal comparison was canceled"
                    );
                    let watch = comparison.inspect_document(side)?;
                    save(&watch, path)
                        .with_context(|| format!("Saving the {} source watch", side.label()))?;
                }
                Ok([before, after])
            }
        }
    }
}

impl CaptureSource {
    fn name(&self) -> &'static str {
        match self {
            Self::PeakJournal(_) => "peak journal",
            Self::TriageJournal(_) => "triage journal",
            Self::WatchRoundJournal { .. } => "watch round journal",
            Self::ServiceRun { .. } => "service run journal",
            Self::DockerSample { .. } => "Docker sample logs",
            Self::DockerSampleEvents { .. } => "Docker sample events",
        }
    }

    fn snapshot_name(&self, side: &str) -> String {
        match self {
            Self::WatchRoundJournal { round, .. } => {
                format!("{side} watch round {} journal.txt", round.round)
            }
            _ => format!("{side} {}.txt", self.name()),
        }
    }
}

impl Comparison {
    pub fn capture_journals(
        requests: [CaptureRequest; 2],
        cancel: &TransferCancel,
    ) -> Result<Self> {
        Self::capture_journals_with_watches(requests, None, cancel)
    }

    pub fn capture_journals_with_watches(
        requests: [CaptureRequest; 2],
        watches: Option<CaptureWatches>,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        Self::capture_live_with_watches(requests, watches, cancel)
    }

    pub fn capture_live_with_watches(
        requests: [CaptureRequest; 2],
        watches: Option<CaptureWatches>,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let directory = diagnostic_scratch::tempdir()?;
        let watches = watches.map(|source| {
            SourceWatches::Captured(
                source
                    .save(directory.path(), cancel)
                    .map_err(|error| format!("{error:#}")),
            )
        });
        let paths = capture_live_files(requests, directory.path(), cancel)?;
        let names = paths.each_ref().map(|path| archive::snapshot_name(path));
        let mut model = Self::open(paths, cancel)?;
        for (capture, name) in model.captures.iter_mut().zip(names) {
            capture.path = PathBuf::from(name);
        }
        model.temporary = Some(Arc::new(TemporarySnapshots {
            archive: None,
            watches,
            _directory: directory,
        }));
        Ok(model)
    }
}

pub(crate) fn save_journal_archive(
    requests: [CaptureRequest; 2],
    output: &Path,
    source_watches: Option<&Path>,
) -> Result<()> {
    save_live_archive(requests, output, source_watches, &TransferCancel::default())
}

pub(crate) fn save_live_archive(
    requests: [CaptureRequest; 2],
    output: &Path,
    source_watches: Option<&Path>,
    cancel: &TransferCancel,
) -> Result<()> {
    let directory = diagnostic_scratch::tempdir()?;
    let paths = capture_live_files(requests, directory.path(), cancel)?;
    crate::transcript::save_with_before_publish(
        output,
        false,
        |file| {
            let mut output = CaptureWriter {
                output: BufWriter::new(file),
                cancel,
            };
            let source = archive::PackInput::Snapshots(paths.each_ref().map(PathBuf::as_path));
            match source_watches {
                Some(path) => archive::attach_watches(&mut output, source, [path; 2], cancel),
                None => archive::pack(&mut output, source, archive::Grouping::Keep, false, cancel),
            }
            .map_err(io::Error::other)
        },
        || {
            ensure!(!cancel.is_cancelled(), "SSH log comparison was canceled");
            Ok(())
        },
    )
}

fn capture_live_files(
    requests: [CaptureRequest; 2],
    directory: &Path,
    cancel: &TransferCancel,
) -> Result<[PathBuf; 2]> {
    let sides = ["Before", "After"];
    let paths = std::array::from_fn(|index| {
        directory.join(requests[index].source.snapshot_name(sides[index]))
    });
    for ((request, path), side) in requests.into_iter().zip(&paths).zip(sides) {
        ensure!(!cancel.is_cancelled(), "SSH log comparison was canceled");
        let label = request.source.name();
        let mut capture = match request.source {
            CaptureSource::PeakJournal(options) | CaptureSource::TriageJournal(options) => {
                Snapshot::collect(request.target, options, request.canceled)
            }
            CaptureSource::WatchRoundJournal { options, round } => {
                Snapshot::collect(request.target, options, request.canceled).map(|mut snapshot| {
                    snapshot.header.watch_round = Some(round);
                    snapshot
                })
            }
            CaptureSource::ServiceRun {
                unit,
                invocation,
                severity,
                range,
            } => Snapshot::collect_invocation(
                request.target,
                unit,
                invocation,
                severity,
                range,
                request.canceled,
            ),
            CaptureSource::DockerSample { id, range, sample } => Snapshot::collect_container_range(
                request.target,
                id,
                range,
                sample,
                request.canceled,
            ),
            CaptureSource::DockerSampleEvents { id, range, sample } => {
                Snapshot::collect_container_events(
                    request.target,
                    id,
                    range,
                    sample,
                    request.canceled,
                )
            }
        }
        .with_context(|| format!("Capturing the {side} {label}"))?;
        let output = BufWriter::new(File::create(path)?);
        capture.write(CaptureWriter { output, cancel })?;
    }
    Ok(paths)
}

struct CaptureWriter<'a, W> {
    output: W,
    cancel: &'a TransferCancel,
}

impl<W: Write> Write for CaptureWriter<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("SSH log comparison was canceled"));
        }
        self.output.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}
