//! A status-only projection of the connected pane's login and shell evidence.
//! Keep paths, bundle names and diagnostic text out of the inspection response.
use super::{
    DotfileSyncStatus, ShellMarkerStatus, SshConnectionPhase, State, ToolBundleSyncStatus,
    ToolPathSyncStatus,
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SshSetup {
    pub connection_generation: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dotfiles: Option<Dotfiles>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Tools>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell_markers: Option<ShellMarkerStatus>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Dotfiles {
    pub status: DotfileSyncStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Tools {
    pub status: ToolBundleSyncStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<ToolPathSyncStatus>,
}

impl State {
    pub(super) fn ssh_setup(&self) -> Option<SshSetup> {
        let generation = self.connected_generation?;
        if self.ssh_connection_phase != Some(SshConnectionPhase::Connected) {
            return None;
        }
        Some(SshSetup {
            connection_generation: generation,
            dotfiles: self
                .dotfile_sync
                .as_ref()
                .filter(|report| report.generation == generation)
                .map(|report| Dotfiles {
                    status: report.status,
                }),
            tools: self
                .tool_bundle_sync
                .as_ref()
                .filter(|report| report.generation == generation)
                .map(|report| Tools {
                    status: report.status,
                    path: report.path,
                }),
            shell_markers: self
                .command_watch
                .as_ref()
                .filter(|watch| watch.generation == generation)
                .map(|watch| watch.marker_status),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{DotfileSyncReport, Events, ToolBundleSyncReport};
    use crate::sftp::DotfileShell;
    use serde_json::json;

    #[test]
    fn inspection_only_reports_setup_for_the_current_ssh_login() {
        let events = Events::default();
        let setup = || events.inspection().ssh_setup;
        events.set_ssh_connection_phase(SshConnectionPhase::Connecting);
        events.record_dotfile_sync(DotfileSyncReport {
            generation: 3,
            shell: DotfileShell::Bash,
            status: DotfileSyncStatus::Skipped,
            detail: Some("private startup path".into()),
        });
        events.record_tool_bundle_sync(ToolBundleSyncReport {
            generation: 3,
            bundle: "private bundle".into(),
            status: ToolBundleSyncStatus::Updated,
            path: Some(ToolPathSyncStatus::Skipped),
            detail: Some("private PATH error".into()),
        });
        events.command_stream(Some(3));
        assert!(setup().is_none());
        events.terminal_connected(3, true);
        events.observe_matched_shell_prompt();
        assert_eq!(
            json!(setup()),
            json!({
                "connection_generation": 3,
                "dotfiles": {"status": "skipped"},
                "tools": {"status": "updated", "path": "skipped"},
                "shell_markers": "regex-only",
            })
        );
        events.set_ssh_connection_phase(SshConnectionPhase::Disconnected);
        assert!(setup().is_none());
        // A reconnect can retain the previous reports and marker watch.
        events.terminal_connected(4, true);
        assert_eq!(json!(setup()), json!({"connection_generation": 4}));
        events.command_stream(Some(4));
        events.record_tool_bundle_sync(ToolBundleSyncReport {
            generation: 4,
            bundle: "private bundle".into(),
            status: ToolBundleSyncStatus::NotRun,
            path: None,
            detail: None,
        });
        assert_eq!(
            json!(setup()),
            json!({
                "connection_generation": 4,
                "tools": {"status": "not-run"},
                "shell_markers": "absent",
            })
        );
    }

    #[test]
    fn local_shell_markers_do_not_imply_ssh_setup() {
        let events = Events::default();
        events.command_stream(Some(1));
        events.terminal_connected(1, false);
        assert!(events.inspection().ssh_setup.is_none());
    }
}
