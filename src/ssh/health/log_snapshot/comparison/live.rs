use super::{Comparison, TemporarySnapshots};
use crate::{
    sftp::TransferCancel,
    ssh::health::{
        Target,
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
    pub options: Options,
    pub canceled: oneshot::Receiver<()>,
}

impl Comparison {
    pub fn capture_peak_journals(
        requests: [CaptureRequest; 2],
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let directory = tempfile::tempdir()?;
        let names = ["Before peak journal.txt", "After peak journal.txt"];
        let paths = names.map(|name| directory.path().join(name));
        for ((request, path), side) in requests.into_iter().zip(&paths).zip(["Before", "After"]) {
            ensure!(
                !cancel.is_cancelled(),
                "SSH journal comparison was canceled"
            );
            let mut capture = Snapshot::collect(request.target, request.options, request.canceled)
                .with_context(|| format!("Capturing the {side} peak journal"))?;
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
