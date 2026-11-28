use super::*;

pub struct CaptureInput {
    path: PathBuf,
    remembered_report: Option<PathBuf>,
}

impl CaptureInput {
    pub(in crate::app) fn remembered(path: PathBuf, remembered_report: Option<PathBuf>) -> Self {
        Self {
            path,
            remembered_report,
        }
    }
}

impl From<PathBuf> for CaptureInput {
    fn from(path: PathBuf) -> Self {
        Self::remembered(path, None)
    }
}

pub struct OpenedCapture {
    pub(super) capture: Arc<LocalPacketCapture>,
    pub(super) report: Option<Arc<Status>>,
}

impl OpenedCapture {
    pub(super) fn open(
        CaptureInput {
            path,
            remembered_report,
        }: CaptureInput,
    ) -> anyhow::Result<Self> {
        let warning = match remembered_report {
            Some(report_path) => {
                match LocalPacketCapture::open_with_report(path.clone(), &report_path) {
                    Ok((capture, report)) => {
                        return Ok(Self {
                            capture: Arc::new(capture),
                            report: Some(Arc::new(Status::Verified(report_path, report))),
                        });
                    }
                    Err(error) => Some(Arc::new(Status::Unavailable(format!(
                        "Saved capture report could not be verified · {error:#}"
                    )))),
                }
            }
            None => None,
        };
        Ok(Self {
            capture: Arc::new(LocalPacketCapture::open(path)?),
            report: warning,
        })
    }

    pub(super) fn plain(capture: LocalPacketCapture) -> Self {
        Self {
            capture: Arc::new(capture),
            report: None,
        }
    }
}

pub enum Status {
    Verified(PathBuf, CaptureReportVerification),
    Unavailable(String),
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
