# w11term

A Windows 11 terminal for working with remote Linux hosts alongside local PowerShell and WSL shells. Open them side by side, save a workspace, and inspect files, processes or logs over the SSH connection while the shell stays interactive.

**[Download Windows x64](https://github.com/conclavio/w11term/releases/latest/download/w11term-windows-x64.zip)** · [Release and checksum](https://github.com/conclavio/w11term/releases/latest) · [User guides](docs/README.md) · [CLI and control API](CONTROL.md)

## Run

Extract the **whole ZIP** into one folder and start `w11term.exe`. Keep the runtime files next to both executables.

1. Choose **+ → Quick connect…** for a one-off SSH session, **+ → New Profile…** to save one, or a local shell from **+**.
2. Use **Pane layout** to split the tab. **Ctrl+Shift+P** finds a pane across tabs.
3. Press **Ctrl+Shift+K** to search actions. Try **SSH Health**, **SFTP files** or **Workspaces**.

To launch from PowerShell in the extracted folder, use your own account and host.

```powershell
.\w11term.exe ssh user@example.com
.\w11term.exe --directory .
```

## Explore

| I want to… | Start here |
| --- | --- |
| <a id="tabs-and-profiles"></a>Set up my terminal | [Profiles and authentication](docs/guide/profiles.md) · [Tabs and panes](docs/guide/tabs.md) · [Workspaces](docs/guide/workspaces.md) |
| <a id="controls"></a>Work with shell output | [Shortcuts and clipboard](docs/guide/controls.md) · [Shell integration](docs/guide/integration.md) · [Command history](docs/guide/history.md) · [Save and replay](docs/guide/capture.md) |
| <a id="share-a-windows-folder-with-linux"></a>Manage hosts and files | <a id="forward-a-local-port"></a><a id="browse-existing-herdr-terminals"></a><a id="durable-linux-shells"></a>[Ports and sessions](docs/guide/remote-sessions.md) · [SSH groups](docs/guide/groups.md) · [SFTP](docs/guide/files.md) · [Share a Windows folder with Linux](docs/guide/shares.md) |
| <a id="read-ssh-health"></a>Investigate a slow host | <a id="resize-ssh-health"></a><a id="check-recent-cpu-usage"></a><a id="inspect-linux-pressure-stalls"></a><a id="inspect-linux-network-traffic"></a><a id="inspect-linux-disk-activity"></a><a id="find-linux-processes"></a><a id="inspect-systemd-services"></a><a id="inspect-docker-containers"></a><a id="save-an-ssh-health-snapshot"></a>[SSH Health](docs/guide/health.md) · [Logs](docs/guide/logs.md) · [Linux diagnostics](docs/README.md#captures-and-analysis) · [Model-assisted review](docs/guide/analysis.md) |
| <a id="player-profiles"></a>Connect to a game | [Player profiles](docs/guide/players.md) · [Graphics, sound and assets](docs/game-client-protocol.md) |
| Automate a session | [Control quick start](CONTROL.md) · [Named pipe protocol](docs/control/protocol.md) |

[Browse all guides](docs/README.md) for the full reference.

## Build from source

On Windows, install the Rust MSVC toolchain and Visual Studio C++ Build Tools. From the repository root, run the following in PowerShell.

```powershell
cargo build --release --bins
.\target\release\w11term.exe
```

<a id="verify"></a>[Build and troubleshoot startup](docs/guide/install.md) · <a id="test-login-sync-on-real-linux"></a>[Run tests](docs/guide/testing.md) · [Roadmap](docs/terminal-workspaces-roadmap.md)

## Architecture

w11term is written in Rust. Windows Reactor hosts the GPU terminal surface. Native SSH panes use russh directly. Local Windows console programs use ConPTY. See <a id="current-boundaries"></a>[architecture and compatibility](docs/guide/architecture.md).

Terminal emulation is provided by **[wezterm-term](https://github.com/wezterm/wezterm/tree/e2a98e1b8af156988ad0ac778658ac27b60a55fb/term)**, the terminal core from [WezTerm](https://wezterm.org/), by Wez Furlong and contributors. Its VT parser, screen model, scrollback/reflow, graphics protocols, and semantic prompt support are the foundation of w11term's terminal. The vendored crate retains its [original MIT license](vendor/wezterm-term/LICENSE.md). Our local changes are documented in [PATCHES.md](vendor/wezterm-term/PATCHES.md).

## License

w11term's original project code is licensed under [Apache-2.0](LICENSE). Vendored `wezterm-term`, `wezterm-cell`, and `wezterm-escape-parser` remain MIT-licensed, with their upstream copyright and license notices preserved. Other dependencies retain their respective licenses. See [NOTICE](NOTICE) for attribution.
