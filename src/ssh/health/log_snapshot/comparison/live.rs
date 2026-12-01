use super::{Comparison, TemporarySnapshots};
use crate::{
    sftp::TransferCancel,
    ssh::health::{
        InvocationId, JournalSeverity, ServiceUnit, Target,
        log_snapshot::capture::{Options, Snapshot},
    },
};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::PathBuf,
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
    ServiceRun(ServiceUnit, InvocationId, JournalSeverity),
}

impl CaptureSource {
    fn name(&self) -> &'static str {
        match self {
            Self::PeakJournal(_) => "peak journal",
            Self::ServiceRun(..) => "service run journal",
        }
    }
}

impl Comparison {
    pub fn capture_journals(
        requests: [CaptureRequest; 2],
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let directory = tempfile::tempdir()?;
        let sides = ["Before", "After"];
        let names = std::array::from_fn(|index| {
            format!("{} {}.txt", sides[index], requests[index].source.name())
        });
        let paths = names.each_ref().map(|name| directory.path().join(name));
        for ((request, path), side) in requests.into_iter().zip(&paths).zip(sides) {
            ensure!(
                !cancel.is_cancelled(),
                "SSH journal comparison was canceled"
            );
            let label = request.source.name();
            let mut capture = match request.source {
                CaptureSource::PeakJournal(options) => {
                    Snapshot::collect(request.target, options, request.canceled)
                }
                CaptureSource::ServiceRun(unit, id, severity) => Snapshot::collect_invocation(
                    request.target,
                    unit,
                    id,
                    severity,
                    request.canceled,
                ),
            }
            .with_context(|| format!("Capturing the {side} {label}"))?;
            let output = BufWriter::new(File::create(path)?);
            capture.write(CaptureWriter { output, cancel })?;
        }
        let mut model = Self::open(paths, cancel)?;
        for (capture, name) in model.captures.iter_mut().zip(names) {
            capture.path = PathBuf::from(name);
        }
        model.temporary = Some(Arc::new(TemporarySnapshots {
            archive: None,
            _directory: directory,
        }));
        Ok(model)
    }
}

struct CaptureWriter<'a> {
    output: BufWriter<File>,
    cancel: &'a TransferCancel,
}

impl Write for CaptureWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("SSH journal comparison was canceled"));
        }
        self.output.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}
