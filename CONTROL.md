# External control

[User guides](docs/README.md) · [w11term](README.md)

Use `w11term-cli.exe` from the same release as the GUI to drive existing panes without taking keyboard focus. [Build both executables](docs/guide/install.md) with `cargo build --release --bins` if working from source.

## Quick start

Start w11term, then run these PowerShell commands in the extracted ZIP folder or in `target\release`. This example reads a pane without sending input.

```powershell
$ctl = '.\w11term-cli.exe'
& $ctl instances
$listing = & $ctl list | ConvertFrom-Json
$listing.result.sessions | Select-Object id, window_id, tab_id, label
$pane = $listing.result.sessions[0].id
& $ctl get-text --pane $pane
```

With multiple instances, put `--pid PID` before the command, for example `& $ctl --pid 12345 list`. Replace the sample PID and pane IDs in the reference with your own. Live commands fail if no instance is running. Offline commands can inspect saved files without a GUI.

The CLI writes JSON to standard output. Most calls return one reply. `follow-ssh-group-output` streams JSON Lines. Check the `ok` field and `$LASTEXITCODE` before using the result. Some comparison commands distinguish unmet expectations from request failures.

## Connect and automate

- [Find a session and read alerts](docs/control/instances.md)
- [Windows, tabs and profiles](docs/control/windows.md)
- [Workspaces and portable files](docs/control/workspaces.md)
  <a id="portable-workspace-files"></a>
- [Pane layouts, input and screenshots](docs/control/panes.md)
  <a id="panes-and-terminal-input"></a>
- [Compare pane text or saved files](docs/control/text.md)
  <a id="compare-pane-text"></a>
  <a id="wait-for-a-pane-to-match"></a>
  <a id="compare-text-files-offline"></a>
- [Wait for text, connections and events](docs/control/events.md)
  <a id="waiting-geometry-tabs-and-events"></a>
- [Inspect live panes and running commands](docs/control/inspect.md)
  <a id="live-pane-inspection"></a>
  <a id="waiting-for-pane-activity"></a>
  <a id="running-command-output"></a>
- [Read, compare and wait for completed commands](docs/control/commands.md)
  <a id="completed-shell-commands"></a>
  <a id="compare-retained-command-output"></a>
  <a id="wait-for-a-completed-command"></a>
  <a id="retained-ssh-group-runs"></a>
- [Record and replay VT sessions](docs/control/recording.md)
  <a id="vt-recording"></a>
  <a id="inspect-one-recorded-update-at-a-time"></a>
- [File Explorer, offline manuals and port forwarding](docs/control/system.md)
  <a id="file-explorer-menu"></a>
  <a id="offline-command-reference"></a>
  <a id="manage-ssh-local-port-forwards"></a>
- [Named pipe protocol and smoke tests](docs/control/protocol.md)
  <a id="pipe-protocol-version-1"></a>
  <a id="verification"></a>

## SSH groups and file operations

- [Control SSH host groups and runs](docs/control/groups.md)
  <a id="ssh-group-rosters-and-runs"></a>
- [SFTP operations and transfers](docs/control/sftp.md)
  <a id="sftp"></a>
  <a id="control-drawer-transfers"></a>
  <a id="run-sftp-operations"></a>
- [Check one file across hosts](docs/control/group-files.md)
  <a id="capture-one-file-across-an-ssh-group"></a>
  <a id="check-a-live-file-across-an-ssh-group"></a>
  <a id="wait-for-a-rollout"></a>
  <a id="check-files-against-a-per-host-baseline"></a>
- [Folder comparisons and deployment checks](docs/control/deployment.md)
  <a id="check-a-saved-sftp-folder-comparison"></a>
  <a id="reuse-a-folder-comparison-policy"></a>
  <a id="capture-a-live-sftp-folder-comparison"></a>
  <a id="compare-against-a-saved-sftp-folder-baseline"></a>
  <a id="check-a-live-sftp-deployment"></a>
  <a id="check-several-sftp-deployments"></a>
  <a id="reuse-deployment-check-settings"></a>
  <a id="move-deployment-check-inputs"></a>
  <a id="share-deployment-batch-evidence"></a>
  <a id="compare-a-live-roster-check"></a>
  <a id="compare-saved-deployment-runs"></a>
  <a id="share-a-deployment-comparison-bundle"></a>
  <a id="reopen-deployment-evidence-from-diagnostics"></a>
- [Install and roll out SSH dotfiles](docs/control/dotfiles.md)
  <a id="preview-and-apply-ssh-dotfiles"></a>
  <a id="restore-or-disable-ssh-dotfiles"></a>
  <a id="sync-dotfiles-on-ssh-connect"></a>
- [Install and roll out SSH tools](docs/control/tools.md)
  <a id="download-a-pinned-ssh-tool-bundle"></a>
  <a id="preview-a-managed-ssh-tool-bundle"></a>
  <a id="install-or-roll-back-a-reviewed-ssh-tool-bundle"></a>
  <a id="sync-a-tool-bundle-on-ssh-connect"></a>

## SSH Health and logs

- [Open SSH Health and saved diagnostics](docs/control/diagnostics.md)
  · [Check installed SSH tools](docs/control/diagnostics.md#check-diagnostic-tools)
  <a id="view-ssh-health"></a>
  <a id="open-ssh-diagnostics"></a>
  <a id="list-saved-diagnostics"></a>
- [Collect SSH Health snapshots and history](docs/control/health.md)
  <a id="collect-an-ssh-health-snapshot"></a>
  <a id="check-saved-ssh-health-snapshot-budgets"></a>
  <a id="save-retained-ssh-health-history"></a>
  <a id="capture-the-kernel-journal-for-a-saved-oom-increase"></a>
  <a id="share-a-recorded-oom-incident"></a>
  <a id="record-ssh-health-for-a-fixed-duration"></a>
  <a id="compare-saved-ssh-health-histories"></a>
  <a id="check-saved-ssh-health-history-budgets"></a>
  <a id="check-saved-memory-activity-budgets"></a>
  <a id="check-saved-disk-timing-budgets"></a>
  <a id="check-oom-kills-in-a-saved-ssh-health-history"></a>
  <a id="record-process-storage-io-for-a-fixed-duration"></a>
  <a id="read-the-journal-around-a-process-storage-peak"></a>
  <a id="check-saved-process-storage-history-budgets"></a>
  <a id="check-saved-ssh-descriptor-peaks"></a>
- [Inspect systemd timers and service runs](docs/control/services.md)
  <a id="list-and-inspect-systemd-timers"></a>
  <a id="list-systemd-service-runs"></a>
  <a id="compare-live-systemd-service-runs"></a>
- [Capture, search and compare SSH logs](docs/control/logs.md)
  <a id="capture-ssh-log-snapshots"></a>
  <a id="wait-for-a-new-ssh-log-line"></a>
  <a id="wait-for-a-new-docker-event"></a>
  <a id="search-a-saved-ssh-log"></a>
  <a id="find-gaps-between-matching-entries"></a>
  <a id="exchange-saved-ssh-log-bookmarks"></a>
  <a id="build-a-timeline-from-saved-ssh-log-bookmarks"></a>
  <a id="search-several-saved-ssh-logs"></a>
  <a id="find-the-first-difference-in-ssh-log-order"></a>
  <a id="compare-elapsed-time-between-matching-log-entries"></a>
  <a id="ssh-log-comparison-json"></a>
  <a id="save-an-ssh-log-comparison-bundle"></a>
  <a id="verify-the-source-watches-from-the-cli"></a>
  <a id="share-journals-with-their-source-watches"></a>
  <a id="check-ssh-log-limits"></a>
- [Inspect and check Docker usage](docs/control/docker.md)
  <a id="capture-a-docker-usage-snapshot"></a>
  <a id="compare-saved-docker-usage"></a>
  <a id="record-docker-usage-over-time"></a>
  <a id="compare-peaks-across-docker-recordings"></a>
  <a id="extract-a-full-docker-recording"></a>
  <a id="check-docker-usage-budgets"></a>
  <a id="check-peak-docker-usage-in-a-recording"></a>
  <a id="check-peak-regressions-between-docker-recordings"></a>
  <a id="repeat-a-docker-baseline-and-check-its-budget"></a>
  <a id="capture-docker-peak-evidence-from-a-script"></a>
- [Check SSH group Health and rollout watches](docs/control/group-health.md)
  <a id="collect-an-ssh-group-health-snapshot"></a>
  <a id="compare-saved-ssh-group-health-reports"></a>
  <a id="check-saved-ssh-group-health-reports"></a>
  <a id="check-a-live-ssh-group-against-a-baseline"></a>
  <a id="watch-a-live-ssh-group-after-a-rollout"></a>
  <a id="save-and-reuse-group-health-policies"></a>
  <a id="reopen-a-saved-group-health-check"></a>
  <a id="compare-saved-ssh-group-health-checks"></a>

## Linux diagnostics

- [Collect and compare Linux performance reports](docs/control/triage.md)
  <a id="collect-linux-performance-triage"></a>
  <a id="search-a-linux-performance-report"></a>
  <a id="collect-linux-triage-across-ssh-panes"></a>
  <a id="compare-saved-batches-from-a-script"></a>
  <a id="check-fleet-regression-budgets"></a>
- [Capture packets and open Wireshark](docs/control/packets.md)
  <a id="capture-linux-packets-and-open-wireshark"></a>
  <a id="check-packet-comparison-limits"></a>
- [Capture and compare syscall traces](docs/control/syscalls.md)
  <a id="capture-linux-syscalls"></a>
- [Capture CPU profiles and explore flame graphs](docs/control/cpu.md)
  <a id="capture-a-linux-cpu-profile"></a>
  <a id="view-and-share-the-flame-graph"></a>

## Model-assisted diagnostics

- [Review pane text and commands with OpenRouter](docs/control/analysis.md)
  <a id="review-terminal-text-with-openrouter"></a>
- [Attach triage, trace and Health evidence](docs/control/evidence.md)
- [Run checks in the SSH scratchpad](docs/control/scratchpad.md)
  <a id="run-a-check-in-the-ssh-scratchpad"></a>
- [Input limits and cost tracking](docs/control/costs.md)
  <a id="set-the-analysis-limit-and-check-costs"></a>
- [Follow up, search and save analyses](docs/control/history.md)
  <a id="ask-a-follow-up"></a>
  <a id="reuse-a-question"></a>
  <a id="pin-a-reusable-question"></a>
  <a id="find-a-passage-in-the-open-analysis"></a>
  <a id="compare-a-previous-analysis-with-a-live-ssh-pane"></a>
  <a id="quote-earlier-analysis-in-a-follow-up"></a>
- [Use OpenAI, Open Terminal and Open WebUI](docs/control/providers.md)
  <a id="use-openai-directly"></a>
  <a id="read-open-terminal-output"></a>
  <a id="ask-an-open-webui-model"></a>
  <a id="read-open-webui-chats"></a>
  <a id="save-a-new-chat-on-open-webui"></a>
  <a id="check-for-replies-after-an-open-webui-export"></a>
