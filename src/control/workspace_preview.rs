use super::{Registry, TIMEOUT, UiRequest, WindowId};
use crate::workspace::{WorkspacePreview, WorkspaceStore};
use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::oneshot;

#[derive(Serialize)]
struct CheckedPreview<'a> {
    #[serde(flatten)]
    preview: WorkspacePreview<'a>,
    profile_check: Option<ProfileCheck>,
}

#[derive(Serialize)]
struct ProfileCheck {
    window_id: WindowId,
    missing_ssh_profiles: Vec<String>,
}

impl Registry {
    pub(super) async fn get_workspace(
        &self,
        name: &str,
        window_id: Option<WindowId>,
    ) -> Result<Value> {
        let layout = WorkspaceStore::open()?.entry(name)?.layout;
        let preview = WorkspacePreview::new(name, &layout);
        let profile_check = if let Some(window_id) = window_id {
            let ui = self.window_ui(window_id)?;
            let (reply, response) = oneshot::channel();
            ui(UiRequest::CheckWorkspaceProfiles {
                names: preview.required_ssh_profiles().map(str::to_owned).collect(),
                reply,
            });
            let missing_ssh_profiles = tokio::time::timeout(TIMEOUT, response)
                .await
                .context("checking workspace profile availability timed out")?
                .context("GUI is closed")?
                .map_err(anyhow::Error::msg)?;
            Some(ProfileCheck {
                window_id,
                missing_ssh_profiles,
            })
        } else {
            None
        };
        Ok(serde_json::to_value(CheckedPreview {
            preview,
            profile_check,
        })?)
    }
}
