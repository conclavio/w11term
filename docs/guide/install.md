# Install, build and launch

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Download and update](#download-and-update)
- [Build from source](#build-from-source)
- [Troubleshoot startup](#troubleshoot-startup)
- [Launch examples](#launch-examples)
- [First launch and profile files](#first-launch-and-profile-files)
- [Window shortcuts and startup options](#window-shortcuts-and-startup-options)
- [Starting directories and File Explorer](#starting-directories-and-file-explorer)

## Download and update

[Download the latest Windows x64 ZIP](https://github.com/conclavio/w11term/releases/latest/download/w11term-windows-x64.zip)

The ZIP contains the GUI, `w11term-cli.exe` and the Windows App Runtime. Extract the entire ZIP into one folder and launch `w11term.exe`. The latest release page includes the SHA-256 checksum. [Latest release](https://github.com/conclavio/w11term/releases/latest) · [Previous builds](https://github.com/conclavio/w11term/releases)

In the app, open **Settings → Windows release** to see the running build. **Check latest Windows release** fetches the current public release from GitHub, shows when it was published in the client’s Windows time zone, and links to its ZIP and checksum page. Run `w11term-cli --version` to see the build revision of the CLI from the same package.

Choose **Save verified ZIP** to download that build to a new file. w11term checks the ZIP size and the published SHA-256 before saving it. You can cancel the download from the same panel.

## Build from source

Building from source requires Windows and the Rust MSVC toolchain with Visual Studio C++ Build Tools. The first build downloads Rust dependencies, a pinned WezTerm source revision, and Microsoft's runtime packages. The build stages the WinUI runtime beside the executable.

Launch the build with `cargo run --release`, `.\target\release\w11term.exe`, or
`.\launch.ps1` from the project root. Copying only `w11term.exe` into another folder
does not produce a standalone installation: keep the runtime DLLs, PRI resource
files, and runtime subfolders beside it. Move the complete staged runtime folder
when deploying elsewhere.

## Troubleshoot startup

Startup failures write `%LOCALAPPDATA%\w11term\startup.log` (or the directory in
`W11TERM_DATA_DIR`) and report the error to stderr. An Explorer launch without a
console shows a native error dialog. A missing Windows App Runtime is a packaging
error; renaming `profiles.json` does not repair it.

Rust panics append a bounded record to `panic.log` in the same data directory,
even when the GUI has no console. Each record includes the build, thread,
source location, and panic message. Both files use the protected ProgramData
directory when w11term runs elevated.

## Launch examples

Use your saved names in place of the example profiles and workspaces. To read the sample catalog from the repository root, run `cargo run -- --profiles .\profiles.json --list-profiles`.

```powershell
cargo run
cargo run -- --profile root
cargo run -- --profile play-6789
cargo run -- --profile play-6792
cargo run -- --profile root --tab play-6789 --tab play-6792
cargo run -- --workspace "Admin console"
cargo run -- --workspace "Admin console" --window-name "Operations" --summon-key Ctrl+Alt+F8
cargo run -- --workspace "Admin console" --tab-index 1 --skip-ssh-commands
cargo run -- --profile root --window-name "Logs" --drop-down=60 --summon-key Ctrl+Alt+F9
cargo run -- --profile "Windows PowerShell"
cargo run -- --directory .
cargo run -- --profile "PowerShell 7" --directory "C:\src\Team project"
cargo run -- --profile root --directory /srv/app --tab "Windows PowerShell"
cargo run -- --list-profiles
cargo run -- ssh user@example.com --identity C:\path\to\id_ed25519
cargo run -- ssh user@example.com --port 2222 --host-key SHA256:verified-fingerprint
cargo run -- ssh play@conclav.io --port 6789 --auth none
```

## First launch and profile files

Without a launch target, the app opens the **local terminal lab** until you choose a startup profile or workspace. The lab’s ANSI colors, Unicode text, and kitty image are actual VT traffic processed by the same engine used for SSH. Typing in the lab exercises local echo. Use `--demo` to open the lab directly.

Profiles normally load from `%LOCALAPPDATA%\w11term\profiles.json`. Use `--profiles C:\path\to\profiles.json` to select a different catalog. Relative identity and certificate paths resolve beside that file. CLI SSH options can override a profile.

The source checkout includes a sample `profiles.json` with three SSH targets. The `root` example expects a local `hostinger` key, which is excluded from Git. The two `play` examples use SSH `none` authentication without contacting the agent or offering a key.

## Window shortcuts and startup options

When saving a Windows shortcut for a profile, folder, or workspace, choose which settings to reuse. The Save dialog offers **Window name**, **Summon key**, **Drop-down**, **Fullscreen**, **Focus mode**, and **Always on top** when active in the current window. Each starts unchecked. **Drop-down** includes the height and auto-hide preference. Saving leaves the live window and profile unchanged.

Use `--focus-mode` for a compact title bar or `--always-on-top` to keep a monitoring window visible above ordinary windows. Either works with `--fullscreen` or a drop-down. For example, `w11term --profile root --focus-mode --fullscreen` starts a compact fullscreen session. Press **F11** to restore the normal window and choose **Exit focus mode** to bring the tabs back. Fullscreen and drop-down are mutually exclusive and use the monitor size, so omit `--cols` and `--rows` with either one.

To set a name and system-wide key manually, add `--window-name "Operations" --summon-key Ctrl+Alt+F8` to its target. Either option works on its own. They apply only when the command creates its initial window. Child windows start with their own defaults, and switching to an existing workspace leaves its name and key alone.

Use **Find window** to search for the name or shortcut. A malformed key fails argument validation. If the key is already assigned, the shell opens with a warning and you can pick a different shortcut in **Settings → Keyboard → Summon this window**. These options leave saved profiles, workspaces and keyboard settings unchanged.

Use `--drop-down` to start in the upper half of the work area, or `--drop-down=60` for the upper 60 percent. Choose a whole percentage from 25 through 90. The monitor determines the terminal grid, so omit `--cols` and `--rows`. **Exit drop-down mode** in the command palette returns to the normal placement. Entering the mode again in that window keeps the chosen height. New windows use their own launch settings.

## Starting directories and File Explorer

Use `w11term.exe --directory .` to start the system Windows PowerShell in the caller’s folder, even when a remote profile or workspace normally opens at startup. Choose `--profile NAME` for another shell. A Windows path can be absolute or relative to the caller. The folder applies only to the first shell. Additional `--tab` profiles and the saved catalog keep their settings.

In an existing window, choose **Open folder in Windows PowerShell…** in the command palette. Pick a folder on a local drive to open a new tab named after it. The picker starts in the current PowerShell folder when available. This uses the system shell even if a saved profile has the same name. Cancel to stay in the original tab.

To add **Open w11term here**, open **Settings → Application → File Explorer menu** and choose **Add to File Explorer**. Right-click a folder, its background or a drive. On Windows 11, look under [Show more options](https://blogs.windows.com/blog/2021/07/19/extending-the-context-menu-and-share-dialog-in-windows-11/). The command opens Windows PowerShell in that folder in a new window.

The menu is optional and applies to your Windows account. The setting shows the active copy of w11term. If you move the application, choose **Use this copy** from its new location. Use **Repair menu** to restore missing entries or **Remove menu** to turn it off. Scripts can run [`w11term-cli explorer-menu status`, `install` or `remove`](../control/system.md#file-explorer-menu) without opening a window.

For a named interactive WSL profile or a direct SSH shell, give an absolute Linux path such as `/srv/app`. This also works with `w11term.exe ssh user@example.com --directory /srv/app`. SSH needs a POSIX shell and exec support. A missing remote folder is reported by the session. Durable and RustMUSH profiles manage their own starting location.
