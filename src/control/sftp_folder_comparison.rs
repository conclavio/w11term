use super::*;
use crate::{
    diagnostic_text::ssh_endpoint,
    sftp::{
        CapturedFolderSide, FolderFileCheck, FolderReportEndpoint, Job, Operation, TransferCancel,
        VerifiedFolderFile, compare_folder_inventories, valid_comparison_file_path,
        write_folder_comparison_report,
    },
    ssh::triage::diagnostic_destination,
    transcript,
};
use std::{collections::BTreeSet, num::NonZeroU64, time::SystemTime};
use tokio::time::Instant;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SftpFolderSelection {
    pub pane: NonZeroU64,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_generation: Option<NonZeroU64>,
}

struct SftpFolderPeer {
    generation: u64,
    endpoint: FolderReportEndpoint<'static>,
}

impl Registry {
    pub(super) async fn compare_sftp_folders(
        &self,
        reference: SftpFolderSelection,
        current: SftpFolderSelection,
        sha256_paths: Vec<String>,
        timeout_seconds: u64,
        output_file: PathBuf,
    ) -> Result<Value> {
        ensure!(
            (1..=3600).contains(&timeout_seconds),
            "SFTP timeout must be 1..=3600 seconds"
        );
        for source in [&reference, &current] {
            ensure!(
                source
                    .path
                    .strip_prefix('/')
                    .is_some_and(|path| path.is_empty() || valid_comparison_file_path(path)),
                "Use canonical absolute SFTP folder paths as shown by realpath"
            );
        }
        let mut selected = BTreeSet::new();
        for path in &sha256_paths {
            ensure!(
                valid_comparison_file_path(path),
                "Invalid relative SHA-256 path {path:?}"
            );
            ensure!(selected.insert(path), "Duplicate SHA-256 path {path:?}");
        }
        let reference_pane = self.pane(reference.pane.get())?;
        let current_pane = self.pane(current.pane.get())?;
        let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
        let (reference_peer, current_peer) = tokio::try_join!(
            folder_peer(
                &reference_pane,
                reference.connection_generation,
                deadline,
                "reference"
            ),
            folder_peer(
                &current_pane,
                current.connection_generation,
                deadline,
                "current"
            ),
        )?;
        ensure!(
            reference.pane != current.pane || reference_peer.generation == current_peer.generation,
            "The SSH connection changed while selecting both folders"
        );
        let output = output_file.clone();
        tokio::task::spawn_blocking(move || {
            diagnostic_destination(&output, "folder comparison report").map(|_| ())
        })
        .await??;
        let paths: Arc<[String]> = sha256_paths.into();
        let cancel = TransferCancel::default();
        let captures = tokio::try_join!(
            capture_side(
                &reference_pane,
                reference.path,
                reference_peer.generation,
                paths.clone(),
                cancel.clone(),
                deadline,
                "reference"
            ),
            capture_side(
                &current_pane,
                current.path,
                current_peer.generation,
                paths.clone(),
                cancel.clone(),
                deadline,
                "current"
            ),
        );
        // A failed side should also stop the other inventory or hash in progress.
        cancel.cancel();
        let (before, after) = captures?;

        tokio::task::spawn_blocking(move || {
            let comparison = compare_folder_inventories(&before.inventory, after.inventory);
            let stamp = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()
                .map(|time| time.as_secs());
            let checks = paths
                .iter()
                .map(|path| {
                    let reference_sha256 = before
                        .sha256
                        .get(path)
                        .context("Missing captured reference SHA-256")?;
                    let current_sha256 = after
                        .sha256
                        .get(path)
                        .context("Missing captured current SHA-256")?;
                    Ok((
                        path.clone(),
                        FolderFileCheck {
                            completed_at_unix_seconds: stamp,
                            digests: VerifiedFolderFile {
                                reference_sha256: reference_sha256.clone(),
                                current_sha256: current_sha256.clone(),
                            },
                        },
                    ))
                })
                .collect::<Result<BTreeMap<_, _>>>()?;
            let reference_endpoint = destination(&reference_peer);
            let current_endpoint = destination(&current_peer);
            transcript::save_with(&output_file, false, |file| {
                write_folder_comparison_report(
                    file,
                    current_peer.endpoint,
                    &comparison,
                    &checks,
                    Some((&reference_endpoint, &current_endpoint)),
                )
            })?;
            Ok(json!({
                "report_path": output_file,
                "reference": {
                    "pane": reference.pane,
                    "connection_generation": reference_peer.generation,
                    "path": comparison.reference_root,
                    "ssh_destination": reference_endpoint,
                },
                "current": {
                    "pane": current.pane,
                    "connection_generation": current_peer.generation,
                    "path": comparison.current_root,
                    "ssh_destination": current_endpoint,
                },
                "sha256_checks": checks.len(),
            }))
        })
        .await
        .context("Saving the SFTP folder comparison report")?
    }
}

fn destination(peer: &SftpFolderPeer) -> String {
    let endpoint = &peer.endpoint;
    ssh_endpoint(&endpoint.user, &endpoint.host, endpoint.port)
}

async fn folder_peer(
    pane: &Pane,
    generation: Option<NonZeroU64>,
    deadline: Instant,
    side: &str,
) -> Result<SftpFolderPeer> {
    let (reply, response) = oneshot::channel();
    pane.input
        .send(Command::ReadModes(reply))
        .with_context(|| format!("The {side} pane is closed"))?;
    let snapshot = tokio::time::timeout_at(deadline, response)
        .await
        .with_context(|| format!("Timed out selecting the {side} SSH connection"))?
        .with_context(|| format!("The {side} pane is closed"))?;
    ensure!(
        generation.is_none_or(|generation| generation.get() == snapshot.connection_generation),
        "The {side} SSH connection changed"
    );
    let route = snapshot
        .ssh
        .with_context(|| format!("The {side} pane needs an authenticated SSH connection"))?;
    let peer = &route.destination;
    Ok(SftpFolderPeer {
        generation: snapshot.connection_generation,
        endpoint: FolderReportEndpoint {
            host: peer.host.clone().into(),
            user: peer.user.clone().into(),
            port: peer.port,
        },
    })
}

async fn capture_side(
    pane: &Pane,
    path: String,
    generation: u64,
    sha256_paths: Arc<[String]>,
    cancel: TransferCancel,
    deadline: Instant,
    side: &str,
) -> Result<CapturedFolderSide> {
    let (reply, response) = oneshot::channel();
    pane.input
        .send(Command::Sftp(Job {
            expected_generation: Some(generation),
            operation: Operation::CaptureFolderComparisonSide { path, sha256_paths },
            deadline,
            reply,
            progress: None,
            cancel: Some(cancel),
        }))
        .with_context(|| format!("The {side} pane is closed"))?;
    let value = tokio::time::timeout_at(deadline, response)
        .await
        .with_context(|| format!("Timed out capturing the {side} folder"))?
        .with_context(|| format!("The {side} pane disconnected during capture"))?
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("Could not capture the {side} folder"))?;
    serde_json::from_value(value).with_context(|| format!("Invalid {side} SFTP capture"))
}
