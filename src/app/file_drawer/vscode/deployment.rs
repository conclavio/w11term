use super::*;
use std::io::ErrorKind;
use tokio::sync::oneshot;

pub(super) const RECEIPT: &str = "deployed.json";
pub(super) const SNAPSHOT: &str = "uploaded.txt";

pub(crate) struct Prepared {
    draft: PathBuf,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Receipt {
    pub(super) sha256: String,
    pub(super) acknowledged_at: SystemTime,
}

impl Prepared {
    pub(super) fn stage(draft: &Path, text: &str) -> Result<Self> {
        write_new(&draft.join(SNAPSHOT), text.as_bytes())
            .context("Saving the exact deployment snapshot")?;
        Ok(Self {
            draft: draft.to_owned(),
            sha256: sha256(text.as_bytes()),
        })
    }

    pub(in crate::app::file_drawer) fn confirm(&self) -> Result<()> {
        ensure!(
            regular_directory(&self.draft) && self.draft.parent().is_some_and(regular_directory),
            "The local deployment directory is unavailable"
        );
        checked_snapshot(&self.draft, &self.sha256)?;
        let result = Receipt {
            sha256: self.sha256.clone(),
            acknowledged_at: SystemTime::now(),
        };
        let mut file = tempfile::NamedTempFile::new_in(&self.draft)?;
        serde_json::to_writer(file.as_file_mut(), &result)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(self.draft.join(RECEIPT))?;
        Ok(())
    }
}

pub(in crate::app::file_drawer) fn record_on_success(
    reply: oneshot::Receiver<Result<Value, String>>,
    prepared: Arc<Prepared>,
) -> Result<oneshot::Receiver<Result<Value, String>>> {
    let (send, receive) = oneshot::channel();
    std::thread::Builder::new()
        .name("w11term deployment receipt".into())
        .spawn(move || {
            if let Ok(result) = reply.blocking_recv() {
                let result = result.map(|value| match prepared.confirm() {
                    Ok(()) => value,
                    Err(error) => {
                        serde_json::json!({"deployment_record_error": format!("{error:#}")})
                    }
                });
                let _ = send.send(result);
            }
        })
        .context("Waiting for the reviewed upload acknowledgement")?;
    Ok(receive)
}

pub(super) fn receipt(draft: &Path) -> Result<Option<Receipt>> {
    let path = draft.join(RECEIPT);
    match fs::symlink_metadata(&path) {
        Ok(metadata) => ensure!(
            metadata.is_file() && !reparse_point(&metadata),
            "Choose a regular deployment receipt"
        ),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("Opening the deployment receipt"),
    }
    let text = w11term::sftp::local_preview_text(&path, &TransferCancel::default())?;
    let receipt: Receipt = serde_json::from_str(&text).context("Reading the deployment receipt")?;
    ensure!(
        receipt.sha256.len() == 64 && receipt.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "The deployment receipt has an invalid fingerprint"
    );
    Ok(Some(receipt))
}

pub(super) fn stored_path(draft: &Path, work: &Path, receipt: Option<&Receipt>) -> PathBuf {
    if receipt.is_some() {
        draft.join(SNAPSHOT)
    } else {
        work.to_owned()
    }
}

pub(in crate::app::file_drawer) fn confirmed_draft(path: &Path) -> Result<Option<&Path>> {
    let draft = path
        .parent()
        .filter(|work| work.ends_with(WORK_DIRECTORY))
        .and_then(Path::parent);
    let Some(draft) = draft else { return Ok(None) };
    Ok(receipt(draft)?.map(|_| draft))
}

pub(super) fn saved_text(draft: &Path, work: &Path) -> Result<String> {
    saved_content(draft, work).map(|(text, _)| text)
}

/// Returns the saved text and whether it came from a verified deployment.
pub(super) fn saved_content(draft: &Path, work: &Path) -> Result<(String, bool)> {
    match receipt(draft)? {
        Some(receipt) => Ok((checked_snapshot(draft, &receipt.sha256)?, true)),
        None => Ok((
            w11term::sftp::local_preview_text(work, &TransferCancel::default())?,
            false,
        )),
    }
}

pub(super) fn checked_snapshot(draft: &Path, expected: &str) -> Result<String> {
    let text =
        w11term::sftp::local_preview_text(&draft.join(SNAPSHOT), &TransferCancel::default())?;
    ensure!(
        sha256(text.as_bytes()) == expected,
        "The deployment snapshot does not match the recorded upload"
    );
    Ok(text)
}
