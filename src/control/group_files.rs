use super::*;
use crate::{
    sftp::{valid_deployment_timeout, validate_group_upload_path},
    ssh::triage::diagnostic_destination,
};
use std::io::Write;

/// The UI resolves the checked, shown panes and their SSH generations together.
/// The control worker owns the reads, so dropping the request cancels pending jobs.
pub struct GroupFileCapture(std::pin::Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>);

impl GroupFileCapture {
    pub fn new(capture: impl Future<Output = Result<Value, String>> + Send + 'static) -> Self {
        Self(Box::pin(capture))
    }
}

impl std::fmt::Debug for GroupFileCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GroupFileCapture")
    }
}

impl Registry {
    pub(super) async fn ssh_group_file_snapshot(
        &self,
        window_id: WindowId,
        tab_id: u64,
        path: String,
        timeout_seconds: u64,
        output_file: Option<PathBuf>,
    ) -> Result<Value> {
        ensure!(
            valid_deployment_timeout(timeout_seconds),
            "SFTP timeout must be 1..=3600 seconds"
        );
        ensure!(
            path.starts_with('/'),
            "Provide an absolute remote file path"
        );
        validate_group_upload_path(&path)?;
        if let Some(file) = &output_file {
            diagnostic_destination(file, "SSH group file comparison")?;
        }
        let (reply, response) = oneshot::channel();
        self.window_ui(window_id)?(UiRequest::PrepareSshGroupFileSnapshot {
            tab_id,
            path,
            reply,
        });
        let capture = tokio::time::timeout(TIMEOUT, response)
            .await
            .context("Timed out reading the SSH file roster")?
            .context("The SSH group window closed during roster selection")?
            .map_err(anyhow::Error::msg)?;
        let snapshot = tokio::time::timeout(Duration::from_secs(timeout_seconds), capture.0)
            .await
            .context("Timed out comparing SSH group files")?
            .map_err(anyhow::Error::msg)?;
        if let Some(file) = output_file {
            let path = tokio::task::spawn_blocking(move || -> Result<_> {
                crate::transcript::save_with(&file, false, |mut writer| {
                    serde_json::to_writer_pretty(&mut writer, &snapshot)?;
                    writeln!(writer)
                })?;
                Ok(file)
            })
            .await??;
            Ok(json!({"window_id": window_id, "tab_id": tab_id, "snapshot_path": path}))
        } else {
            Ok(json!({"window_id": window_id, "tab_id": tab_id, "snapshot": snapshot}))
        }
    }
}
