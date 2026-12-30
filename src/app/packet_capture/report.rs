use super::*;
use w11term::options::CaptureFiles;

pub struct CaptureInput {
    files: CaptureFiles,
    require_report: bool,
}

impl CaptureInput {
    pub(in crate::app) fn remembered(path: PathBuf, remembered_report: Option<PathBuf>) -> Self {
        Self {
            files: CaptureFiles {
                path,
                report: remembered_report,
            },
            require_report: false,
        }
    }
}

impl From<PathBuf> for CaptureInput {
    fn from(path: PathBuf) -> Self {
        Self::remembered(path, None)
    }
}

impl From<CaptureFiles> for CaptureInput {
    fn from(files: CaptureFiles) -> Self {
        Self {
            files,
            require_report: true,
        }
    }
}

pub struct OpenedCapture {
    pub(super) capture: Arc<LocalPacketCapture>,
    pub(super) report: Option<Arc<Status>>,
    pub(super) report_to_remember: Option<PathBuf>,
}

impl OpenedCapture {
    pub(super) fn open(input: CaptureInput) -> anyhow::Result<Self> {
        let CaptureFiles { path, report } = input.files;
        let warning = match report {
            Some(report_path) => {
                match LocalPacketCapture::open_with_report(path.clone(), &report_path) {
                    Ok((capture, report)) => {
                        return Ok(Self {
                            capture: Arc::new(capture),
                            report_to_remember: input.require_report.then(|| report_path.clone()),
                            report: Some(Arc::new(Status::Verified(report_path, report))),
                        });
                    }
                    Err(error) if input.require_report => {
                        return Err(error.context("Verifying the packet capture report"));
                    }
                    Err(error) => Some(Arc::new(Status::Unavailable(format!(
                        "Saved capture report could not be verified · {error:#}"
                    )))),
                }
            }
            None => None,
        };
        Ok(Self::with_report(
            Arc::new(LocalPacketCapture::open(path)?),
            warning,
        ))
    }

    pub(super) fn plain(capture: LocalPacketCapture) -> Self {
        Self::with_report(Arc::new(capture), None)
    }

    pub(super) fn with_report(
        capture: Arc<LocalPacketCapture>,
        report: Option<Arc<Status>>,
    ) -> Self {
        Self {
            capture,
            report,
            report_to_remember: None,
        }
    }
}

pub enum Status {
    Verified(PathBuf, CaptureReportVerification),
    Unavailable(String),
}

/// Keep the capture receipt even when the companion or local scan fails.
pub(super) fn inspect_recording(
    capture: PacketCapture,
    companion: bool,
) -> (Box<Recording>, Option<Arc<Status>>) {
    let open =
        || LocalPacketCapture::open_verified(capture.path.clone(), capture.bytes, &capture.sha256);
    let (analysis, report) = match companion.then(|| save_and_inspect(&capture)) {
        Some(Ok((local, report))) => (Ok(local), Some(report)),
        Some(Err(warning)) => (open(), Some(Status::Unavailable(warning))),
        None => (open(), None),
    };
    let recording = Recording {
        receipt: capture,
        analysis: analysis.map(Arc::new).map_err(|error| format!("{error:#}")),
    };
    (Box::new(recording), report.map(Arc::new))
}

fn save_and_inspect(capture: &PacketCapture) -> Result<(LocalPacketCapture, Status), String> {
    let path = file_picker::save_companion(&capture.path, |file| capture.save_report(file))
        .map_err(|error| format!(
                "Could not save the JSON report · {error:#}. Use Save capture report… to choose another location."
            ))?;
    // Verify and summarize through one handle, as when opening a saved pair.
    let (local, report) = LocalPacketCapture::open_with_report(capture.path.clone(), &path)
        .map_err(|error| {
            format!(
                "Saved the report but could not verify it · {} · {error:#}",
                path.display()
            )
        })?;
    if report.sha256 != capture.sha256 {
        return Err("The capture changed before the report could be verified.".into());
    }
    Ok((local, Status::Verified(path, report)))
}

pub(super) fn verify_saved(
    capture: &PacketCapture,
    path: &Path,
) -> anyhow::Result<CaptureReportVerification> {
    let verified = verify_packet_capture_report(&capture.path, path)?;
    anyhow::ensure!(
        verified.sha256 == capture.sha256,
        "The capture changed before the report could be verified."
    );
    Ok(verified)
}

impl Status {
    pub(super) fn verified(&self) -> Option<&CaptureReportVerification> {
        match self {
            Self::Verified(_, report) => Some(report),
            Self::Unavailable(_) => None,
        }
    }

    pub(super) fn fields(&self) -> Vec<KeyedView> {
        match self {
            Self::Verified(path, report) => {
                let mut fields = vec![text(
                    "report-checksum",
                    format!("Capture matches report · {} bytes verified", report.bytes),
                )];
                if let Some(details) = &report.details {
                    fields.extend(verified_report_view(path, details));
                } else {
                    fields.push(text("report-path", format!("Report · {}", path.display())));
                }
                fields
            }
            Self::Unavailable(warning) => vec![text("report-warning", warning)],
        }
    }
}
