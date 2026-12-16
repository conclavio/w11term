# w11term

A Windows-native terminal in Rust. Windows Reactor hosts the window and GPU terminal surface. SSH panes connect directly through russh. Local shell profiles run Windows console programs through ConPTY.

Terminal emulation is provided by **[wezterm-term](https://github.com/wezterm/wezterm/tree/e2a98e1b8af156988ad0ac778658ac27b60a55fb/term)**, the terminal core from [WezTerm](https://wezterm.org/), by Wez Furlong and contributors. Its VT parser, screen model, scrollback/reflow, graphics protocols, and semantic prompt support are the foundation of w11term's terminal. The vendored crate retains its [original MIT license](vendor/wezterm-term/LICENSE.md); our local changes are documented in [PATCHES.md](vendor/wezterm-term/PATCHES.md).

## Run

[Download the latest Windows x64 ZIP](https://github.com/conclavio/w11term/releases/latest/download/w11term-windows-x64.zip)

The ZIP contains the GUI, `w11term-cli.exe` and the Windows App Runtime. Extract the entire ZIP into one folder and launch `w11term.exe`. The latest release page includes the SHA-256 checksum. [Latest release](https://github.com/conclavio/w11term/releases/latest) · [Previous builds](https://github.com/conclavio/w11term/releases)

In the app, open **Settings → Windows release** to see the running build. **Check latest Windows release** fetches the current public release from GitHub, shows when it was published in the client’s Windows time zone, and links to its ZIP and checksum page. Run `w11term-cli --version` to see the build revision of the CLI from the same package.

Choose **Save verified ZIP** to download that build to a new file. w11term checks the ZIP size and the published SHA-256 before saving it. You can cancel the download from the same panel.

Building from source requires Windows and the Rust MSVC toolchain with Visual Studio C++ Build Tools. The first build downloads Rust dependencies, a pinned WezTerm source revision, and Microsoft's runtime packages. The build stages the WinUI runtime beside the executable.

Launch the build with `cargo run --release`, `.\target\release\w11term.exe`, or
`.\launch.ps1` from the project root. Copying only `w11term.exe` into another folder
does not produce a standalone installation: keep the runtime DLLs, PRI resource
files, and runtime subfolders beside it. Move the complete staged runtime folder
when deploying elsewhere.

Startup failures write `%LOCALAPPDATA%\w11term\startup.log` (or the directory in
`W11TERM_DATA_DIR`) and report the error to stderr. An Explorer launch without a
console shows a native error dialog. A missing Windows App Runtime is a packaging
error; renaming `profiles.json` does not repair it.

Rust panics append a bounded record to `panic.log` in the same data directory,
even when the GUI has no console. Each record includes the build, thread,
source location, and panic message. Both files use the protected ProgramData
directory when w11term runs elevated.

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

When saving a Windows shortcut for a profile, folder, or workspace, choose which settings to reuse. The Save dialog offers **Window name**, **Summon key**, **Drop-down**, **Fullscreen**, **Focus mode**, and **Always on top** when active in the current window. Each starts unchecked. **Drop-down** includes the height and auto-hide preference. Saving leaves the live window and profile unchanged.

Use `--focus-mode` for a compact title bar or `--always-on-top` to keep a monitoring window visible above ordinary windows. Either works with `--fullscreen` or a drop-down. For example, `w11term --profile root --focus-mode --fullscreen` starts a compact fullscreen session. Press **F11** to restore the normal window and choose **Exit focus mode** to bring the tabs back. Fullscreen and drop-down are mutually exclusive and use the monitor size, so omit `--cols` and `--rows` with either one.

To set a name and system-wide key manually, add `--window-name "Operations" --summon-key Ctrl+Alt+F8` to its target. Either option works on its own. They apply only when the command creates its initial window. Child windows start with their own defaults, and switching to an existing workspace leaves its name and key alone.

Use **Find window** to search for the name or shortcut. A malformed key fails argument validation. If the key is already assigned, the shell opens with a warning and you can pick a different shortcut in **Settings → Keyboard → Summon this window**. These options leave saved profiles, workspaces and keyboard settings unchanged.

Use `--drop-down` to start in the upper half of the work area, or `--drop-down=60` for the upper 60 percent. Choose a whole percentage from 25 through 90. The monitor determines the terminal grid, so omit `--cols` and `--rows`. **Exit drop-down mode** in the command palette returns to the normal placement. Entering the mode again in that window keeps the chosen height. New windows use their own launch settings.

Use `w11term.exe --directory .` to start the system Windows PowerShell in the caller’s folder, even when a remote profile or workspace normally opens at startup. Choose `--profile NAME` for another shell. A Windows path can be absolute or relative to the caller. The folder applies only to the first shell. Additional `--tab` profiles and the saved catalog keep their settings.

In an existing window, choose **Open folder in Windows PowerShell…** in the command palette. Pick a folder on a local drive to open a new tab named after it. The picker starts in the current PowerShell folder when available. This uses the system shell even if a saved profile has the same name. Cancel to stay in the original tab.

To add **Open w11term here**, open **Settings → Application → File Explorer menu** and choose **Add to File Explorer**. Right-click a folder, its background or a drive. On Windows 11, look under [Show more options](https://blogs.windows.com/blog/2021/07/19/extending-the-context-menu-and-share-dialog-in-windows-11/). The command opens Windows PowerShell in that folder in a new window.

The menu is optional and applies to your Windows account. The setting shows the active copy of w11term. If you move the application, choose **Use this copy** from its new location. Use **Repair menu** to restore missing entries or **Remove menu** to turn it off. Scripts can run [`w11term-cli explorer-menu status`, `install` or `remove`](CONTROL.md#file-explorer-menu) without opening a window.

For a named interactive WSL profile or a direct SSH shell, give an absolute Linux path such as `/srv/app`. This also works with `w11term.exe ssh user@example.com --directory /srv/app`. SSH needs a POSIX shell and exec support. A missing remote folder is reported by the session. Durable and RustMUSH profiles manage their own starting location.

Without a launch target, the app opens the **local terminal lab** until you choose a startup profile or workspace. The lab’s ANSI colors, Unicode text, and kitty image are actual VT traffic processed by the same engine used for SSH. Typing in the lab exercises local echo. Use `--demo` to open the lab directly.

`profiles.json` contains the three initial targets. `root` uses the local `hostinger` key; both `play` profiles use SSH `none` authentication, without contacting the agent or offering a private key. The key is excluded by `.gitignore`. Profiles load from the current working directory, then beside the executable or up to two parent directories (for development builds), or from an explicit `--profiles C:\path\to\profiles.json`. Relative identity and user certificate paths resolve beside that configuration file. CLI SSH options can override a profile.

## Tabs and profiles

Set **Tab color** in the SSH or local profile editor to give new panes from that profile a colored dot in the tab strip. Choose from six colors or **None**. In a split tab, the focused pane supplies the color. The tab's accessible name also includes the color, and pinned tabs keep their pushpin.

Choose **More → Tabs → Tab color** or use the command palette to set a fixed color for the current tab, hide its marker, or return to **Use profile tab color**. An override follows the tab across pane focus changes and window moves. Saved workspaces, duplicate layouts, and reopened layouts retain it.

To give an SSH or local PowerShell profile its own colors, open **Settings → Profiles**, edit the profile, choose **Terminal color scheme**, and save. Choose **Follow Windows** to switch between **One Half Light** and **One Half Dark** with the Windows app appearance, including while a pane is open. You can also choose either scheme directly or keep **w11term (default)**. The schemes set the pane's foreground, background, cursor and first 16 ANSI colors. Two panes can use different schemes while sharing one SSH connection. Applications can query these colors and temporarily override them with OSC. Resetting an indexed color or a default color restores that part of the pane's current scheme. [Windows Terminal scheme definitions](https://github.com/microsoft/terminal/blob/main/src/cascadia/TerminalSettingsModel/defaults.json)

To change an open pane, choose **Panes → Color scheme** or search for **Set pane color scheme** in the command palette. The current choice is marked. Existing output and scrollback take on the new defaults, and the running process keeps its connection. Colors explicitly set by an application stay in effect until the application resets them. A reconnect in the same pane keeps your choice. Newly opened panes start with their profile's saved scheme.

In an SSH or local profile editor, set **Terminal text size** from 6 to 72 to choose the starting size for new panes. Leave the field blank to use the window's text size. **Reset pane text size** returns an open pane to its profile or window default. Display scaling and **Follow Windows text size** apply to both.

Terminal applications can request the pane's light or dark preference with `CSI ? 996 n`. w11term answers `CSI ? 997 ; 2 n` for One Half Light and `CSI ? 997 ; 1 n` for the dark schemes. An application that enables `CSI ? 2031 h` also receives a report when the effective palette changes, including when a pane follows Windows from light to dark. It can stop notifications with `CSI ? 2031 l`. The preference follows the user's selection even if an editor sets its own RGB background or requests reverse screen. [Contour theme reporting](https://contour-terminal.org/vt-extensions/color-palette-update-notifications/)

In **Settings → Profiles**, use **Filter profiles** to find a profile by name or SSH address, then choose **Edit…**. The filter accepts the profile pickers’ search operators. Try `fltnrth :2222$ !staging` to find **Fleet North** on port 2222 and exclude Staging, or choose **?** for examples. Use the up and down arrow buttons to arrange SSH and local shell profiles together. Each move takes one step in the full catalog order, even while the list is filtered. The **+** menu, split submenus, command palette, and remote session browser use that order. Changes are saved immediately in `profiles.json` and appear in other open windows when you switch to them.

Use **Search settings** to find controls by label or terms such as `copyOnSelect`, `OSC 52`, or `startup workspace`. Settings and Keyboard support the palette’s search operators. Try `^appearance$ cgu` for **Cursor guide** or `cmdplt ^f7$` for **Command palette** assigned to F7. Choose **?** for examples. You can edit settings directly in the filtered list. **Keyboard** carries over the shortcut query, and **Back to settings** restores the original search.

In the same section, set **Startup profile** to a saved SSH or local shell profile. The choice applies to launches without a target and becomes the fallback when you choose a startup workspace. Choose **Terminal lab** for the built-in demo. Explicit launches use their requested target.

Use the pin button beside an SSH or local profile to keep that profile in the **+** menu. Pinned profiles follow the catalog order. Open **Other profiles** or use **Find Profile…** for the rest. The pins are saved in the current profile catalog and follow profile renames.

In an SSH or local profile editor, **Scrollback lines** sets how many rows the terminal can keep above the primary screen. The default is 10,000. Set it to zero to keep only the current screen, or enter up to 32,767 for longer build logs. A wrapped line can occupy several rows. Find and **Save scrollback as text…** use the retained rows. Open a new pane from the edited profile to use its limit. Reconnecting or restarting a shell in an existing pane keeps that pane’s limit. The JSON setting is `"scrollback_lines": 2000`.

When creating or editing an SSH profile, **SSH terminal type (TERM)** selects the terminfo name sent with each new PTY. Existing profiles use `xterm-256color`. Choose `xterm-sixel` for a host running Venti with Sixel graphics, or choose **Custom…** to enter a terminfo name supported by the host. This setting is stored as `"terminal_type": "xterm-sixel"` for the Sixel preset. Direct shells and PTY-based zmx and tmux attachments request `COLORTERM=truecolor`. A process already running inside a durable session keeps its existing environment.

Open **More → Command palette…** or press **Ctrl+Shift+K** to search actions for the current window. Search by words in any order, a profile name, or a current shortcut. You can also type letters in order within a command name, such as `rnmtb` for **Rename tab…**. Literal matches appear first, and the fuzzy results favor word starts and groups of consecutive letters. Use Up and Down to highlight a result, then press Enter or click it. Disabled commands stay visible when their pane or connection requirements are unmet. Escape returns to the current pane. The palette also works from Settings and other utility tabs.

With an empty search, **Recent actions** shows up to six actions you chose from the palette, newest first. The list belongs to the current window and shows actions available in the current tab or pane. Typing a query uses the usual search ranking.

Check **Available actions only** or press **F6** in the command palette to hide actions you cannot run from the current tab or pane. The window remembers the filter when you reopen the palette. Clear it to see unavailable commands and manage any hidden pins.

Highlight an action and choose **Pin selected action**, or press **Ctrl+Enter**, to keep it in **Pinned actions** above recents. Pins are shared across windows and survive app restarts. Press the same shortcut or choose **Unpin selected action** to remove a pin.

Matching letters appear in bold in the command name or keyboard shortcut, so you can see which parts of each result matched your query.

Press **Page Up** or **Page Down** to move through a full page of results in the command palette, its dedicated pickers, the pane picker, or **Find in all panes**. The page size follows the current window and the space used by help or previews. The search box keeps keyboard focus.

Choose **?** or press **F1** inside the command palette to see search examples while keeping your current query and results.

Use `'raw` for a literal substring, `'tab'` for a whole word, `^open` for a prefix, and `F8$` for a suffix. Put `!` before a term to exclude it, as in `^open !recent`. A standalone `|` joins adjacent alternatives, so `^open tab$ | pane$` looks for names starting with **Open** and ending in **tab** or **pane**. Use a backslash to include a space or operator in a term, as in `^rename\ tab$`. [fzf search syntax](https://github.com/junegunn/fzf#search-syntax)

Open **More → Command reference** to browse short manuals beside the terminal. Search for a command like `rg`, a subcommand like `git checkout`, or a task like `comparative benchmark`. Task search includes descriptions and example labels from the selected platform and common pages, including private manuals. **Look up selected command** finds the closest exact manual for a highlighted invocation such as `git checkout -- main.rs`. Selections without an exact command match use ordinary reference search. The platform defaults to Windows for local shells and Linux for WSL and SSH. The platform dropdown also applies to highlighted lookups. Each result identifies its platform and links to the command's documentation where available. w11term adds offline Linux pages for `diskwatch`, `mdd` (mddog), and `netwatch` when the catalog has no match.

On Windows, the offline catalog also covers `Get-Process`, `Get-Service`, `Get-WinEvent`, `Select-Object`, `Group-Object`, `ForEach-Object`, `Write-Output`, and `Format-Table`. Look up `Get-Process` for a working set ranking or `Get-Service` for a list of running services. Your private pages and matching tldr-pages take precedence.

Look up a pipeline from selected text in Linux or PowerShell, command history or the book icon on an analysis suggestion. For example, `git log -5 | rg "error|warning" | head` offers the known manuals in command order. **Manuals on this line** switches pages without changing the original line. A new search leaves the list. This handles up to 16 commands on one line of up to 4,096 bytes. A PowerShell tab or a PowerShell code block uses PowerShell quoting even when you choose a different manual platform. Batch commands and complex expressions such as nested substitutions or script blocks keep the first-command lookup.

Follow **See also** links to open related manuals offline. **Back to previous manual** restores the previous page, search query, and selected match.

Enable **Fuzzy search** to use the palette’s search operators on command names, titles, and platforms. For example, `^windows$ ^get gchld` finds **Get-ChildItem** for Windows. Choose **?** for examples. Turn off **Fuzzy search** to search descriptions and example labels for a task.

Use `w11term-cli command-reference "git checkout" --platform linux --format text` to read a manual offline from a shell. Add `--search` for task or partial-name matches. [Offline command reference](CONTROL.md#offline-command-reference)

Use `w11term-cli open-command-reference "git checkout" --window 2` to show the manual in a running window while keeping keyboard focus where it is. [Control options](CONTROL.md#offline-command-reference)

Choose **SSH setup status** in the command palette or Command reference to see what happened during the current SSH login. The panel shows whether command history has recorded a complete command, the dotfile and tool sync results, and any managed PATH issue. Opening it reads local evidence only. Choose **Check installed SSH tools** to check the remote launchers over SFTP, or **Review PATH repair** to preview a fix when PATH setup was skipped. For automation, `w11term-cli inspect --pane 7` includes a [summary without file paths](CONTROL.md).

In a connected SSH pane, **Installed SSH tools** lists active commands from w11term-managed bundles on that host. Choose a command to open its exact Linux or common page and see the managed bundle name and selectable launcher path. **Install SSH tools** shows the last login sync result and any PATH conflict. Use it to review and apply a manifest or open **Bundle versions** to review and restore a retained release on the same pane. Select **Installed SSH tools** again after a bundle update or rollback to recheck the remote launchers.

If a managed command runs the wrong version, open its page from **Installed SSH tools**. For ripgrep, choose **Copy type -a 'rg'**. Run the copied line at your Bash, Zsh or Fish prompt and compare the first result with the displayed launcher path. An alias, function or earlier directory on PATH can take precedence. Copying sends no input to the shell.

In a writable direct SSH shell, press **Ctrl+Shift+K** and choose **Set up SSH tools…** or **Set up SSH dotfiles…**. The editor opens at that section and uses the original login for review. For Quick Connect and command-line SSH, **SSH setup** shows just the selected task and the connected account. It shows the verified host key automatically. Review reads the SFTP home for you. For tools, pick a preset and choose **Review on SSH…**. You can see the builds your server needs before downloading anything. Install once without saving, or choose **Show full profile** to keep editing the same settings. Opening the editor alone leaves your files unchanged.

Use **Settings → Edit profile → SSH tools** to sync an approved bundle of Linux utilities before login or reconnect. Select a manifest and choose **Review on SSH…** with a matching SSH tab open. Check the target and builds. Once the plan is ready, choose **Back to profile**, **Approve tool sync** and **Save changes** for future logins. For a one-time install, choose **Install reviewed bundle** instead. This leaves the profile unsaved and login sync unchanged. Choose **Manage PATH for new shells** to review a separate update to Bash, Zsh or Fish startup files. The control CLI can preview, install, and roll back bundles on an existing SSH connection. [SSH tool bundle setup](CONTROL.md#sync-a-tool-bundle-on-ssh-connect)

Saved dotfile and SSH tool profile rollout receipts can authorize rollback in the w11term data directory and Windows account that created them. Reopen a receipt to start a fresh rollback review. Earlier unauthenticated receipts and receipts from other data directories or Windows accounts remain readable as JSON. To restore the previous approvals in those cases, select the original bundle or manifest and affected profiles, then review and apply a new rollout. [Dotfile setup](CONTROL.md#sync-dotfiles-on-ssh-connect), [SSH tool setup](CONTROL.md#sync-a-tool-bundle-on-ssh-connect)

If a managed PATH edit is skipped at login, **Install SSH tools → Review PATH repair** shows the proposed startup-file changes before you apply them on the connected pane. The repaired PATH takes effect in new shells. [SSH tool bundle setup](CONTROL.md#sync-a-tool-bundle-on-ssh-connect)

Choose **Linux essentials** and **Download** in the profile editor to prepare `rg`, `jq`, `dust`, and `hyperfine` for Linux x86-64 and ARM64. **Linux admin tools** adds `bandwhich`, `diskwatch`, `mdd` (mddog), `ncdu`, and `netwatch`. Use **Custom tools** to select just the commands a profile needs. All built-in selections share the same managed bundle and rollback history. [Download a pinned SSH tool bundle](CONTROL.md#download-a-pinned-ssh-tool-bundle)

The admin additions record their source releases and the evidence available for each pin. CI checks the archive and executable hashes on both architectures, compares upstream checksums where available, and verifies the signed ncdu and netwatch builds. Bandwhich v0.23.1 is checked against the repository's pins and the bytes served by its upstream release. Maintainers can rerun the same checks with `python scripts/verify_admin_bundle_provenance.py` and an authenticated GitHub CLI. [Admin utility provenance](examples/tool-bundles/admin-additions-provenance.json)

In **SSH tools**, use **Create…** to package your own Linux executables. w11term detects x86-64 and ARM64, pins each file by SHA-256, and selects the saved manifest for profile review. **Revise…** opens a saved manifest and saves your changes as a new file for review. [SSH tool bundle setup](CONTROL.md#sync-a-tool-bundle-on-ssh-connect)

Choose **Copy** to copy an example, or **Edit example** to fill in its placeholders. **Insert into terminal** puts the edited text in the selected writable shell. Press Enter in the terminal when you are ready to run it. English pages are available offline on first launch. **Update pages** downloads the latest English archive from tldr-pages and keeps the current pages available if the update fails. Search for a command and choose **New private page** or **Edit private page** to save TLDR-format Markdown for the selected platform. Private pages live in `%LOCALAPPDATA%\w11term\command-reference\pages\<platform>\<command>.md` and can also be edited outside w11term. [tldr-pages](https://github.com/tldr-pages/tldr)

Choose **Save page** on a manual to keep it in **Saved pages**. Each entry remembers the command and its platform, including private pages with the same command name as a bundled manual. The list stays available after restarting w11term. Use **Remove from saved pages** on an open manual to remove its shortcut. When a manual disappears from the catalog, its saved entry offers removal from the list.

In the private page editor, choose **Import Markdown…** to load a UTF-8 manual from a file. Review or edit it in the draft and choose **Save private page** to publish it for the displayed command and platform.

Switch to another sidebar and reopen **Command reference** to resume a draft or return to an installer. Work already in progress can finish while the sidebar is hidden.

Choose **Export Markdown…** in the editor to save a UTF-8 copy of the current draft to a separate file. The draft stays open and the library keeps its saved version.

Choose **Review private page removal…** in an existing manual’s editor to archive its saved Markdown and reveal the bundled manual when available. Open that command and platform in the editor and choose **Archived versions…** to preview a saved version. **Use archived draft** loads it into the editor for review before **Save private page**.

From the command palette, choose **Find saved manual…** and search by page title, command name, or platform. Try `^linux$ ^rg$ tmrgn` to find a Linux page for `rg` titled **Team rg notes**. Press **F1** or choose **?** for search syntax, **Enter** to open the selected manual beside the current pane, or **Esc** to leave the search.

After editing an example, choose **Save as command…**, give it a name, and choose **Save to commands**. This works offline and without a writable terminal. The shared command library keeps the edited text for recall from the command palette or an SSH group. Inserting or sending a saved command takes a separate action.

Choose **Fill placeholders…** in the example editor for a form with one field per distinct value and a choice for each short or long option. Enter values as they should appear in the command. The live preview includes the manual's surrounding quotes. **Apply values** returns the preview to the editable draft for review, saving, or insertion. [tldr-pages example syntax](https://github.com/tldr-pages/tldr/blob/main/CLIENT-SPECIFICATION.md#page-structure)

Choose **Ask…** in the example editor to open a new analysis. It starts with the manual’s platform and the edited command. Redact private values, ask about a flag or side effect and review the request before sending. Reopen **Command reference** to return to the original edit. To compare an example with terminal output or a previous answer, choose **Attach example** while that analysis is open.

While reviewing a suggested SSH command, open the book icon and edit a Linux or common example. **Use in review** replaces the whole line. **Undo example** brings back your previous edit. Check the destination and the entire line before choosing **Insert without Enter**. If you left an example open, the book icon restores it before switching manuals.

From **Command history**, select an entry and choose **Look up command manual**. Command reference opens beside the history entry and uses the source pane's platform. It looks for a manual matching the leading command and subcommand words, then falls back to the executable.

To look up a command while reading its output, choose **Look up manual for command in view** in the palette. This uses the command reported by the shell, even when its prompt is above the viewport. At the live edge it uses the latest visible completion. If the shell did not report the command, select the command text and use **Look up selected command**. Assign `lookup_command_in_view` in Shortcuts for one-key access.

Use **Ctrl+Shift+P** or **More → Find → Find pane…** to search terminal panes in every window in the same w11term instance, including panes in other tabs and hidden splits. Search by title, name, profile, position, or SSH `user@host`. Find pane supports the palette's search operators. For example, `Window 2 ^build !staging` searches only Window 2 for build panes and excludes staging. Press **F1** or choose **?** for syntax help. Use the arrow keys or hover over a match to preview its live viewport, including terminal graphics. The preview preserves each pane’s grid size and focus. Screen readers can read the last two nonblank preview lines. Press Enter or click a result to bring its window forward and focus that pane. Escape returns to the pane you were using.

Find Pane accepts ordered-letter abbreviations such as `bldout` for **Build output**. Combine an abbreviation with an SSH address or port to narrow the results. Whole-query literal matches appear first.

Highlight a different pane in **Find pane** and press **Ctrl+Enter** or choose **Compare selected pane with active pane**. The comparison opens in your current window. It uses the active pane as the reference and the highlighted preview as the second capture. The other window can stay minimized. Closing the comparison returns you to the original pane, and any reference you previously pinned stays in place unless you pin a new one.

Choose **Refresh both** to compare the same two panes again after their output changes. The dialog keeps your changed-line filter when differences remain. If either pane is empty, unavailable, prompting for credentials or on a new connection, you can still inspect and save the previous comparison. Refreshing leaves pinned snapshots unchanged.

With an SSH pane highlighted, press **Ctrl+Shift+C** or use the copy icon to copy `user@host:port` for Quick Connect. The search stays open and the target window stays where it is. This also works when choosing a destination in **Move pane** or finding a host in a group. **Ctrl+C** still copies selected text in the search field.

In **Find pane** or **Move pane**, search by a folder reported by an SSH, PowerShell or WSL shell. Try `ops@conclav.dev /srv/logs` or `C:\src\w11term`. Folder matches use literal text and ignore case. The path appears in the result when it explains the match. A directory report for a different SSH host is ignored.

Start a **Find pane** or **Move pane** search with `ssh:here` to show only panes sharing the current SSH login, including those in other tabs and windows. A second login to the same host stays separate. Try `ssh:here logs` or `ssh:here Window 2`. The list updates as shells join or leave the connection. To search for the literal text instead, use `'ssh:here`.

Start **Find pane**, **Move pane** or **Find tab** with `cwd:here` to find shells working in the same folder across windows. Try `cwd:here logs` or `cwd:here Window 2`. Both shells must report their current folder. SSH matches require the same user, host and port, even across separate logins. Use `ssh:here cwd:here` to limit results to one login. WSL matches stay within the same distribution. Local Windows paths ignore case, while Linux paths preserve it. Results follow folder changes while the search is open. Use `'cwd:here` to search for those words literally.

Choose **Find panes with unread alerts** in the command palette or assign `find_unread_panes` under **Settings → Keyboard**. You can also start **Find pane** or **Move pane** with `is:unread` to see the unread alert count for each pane across windows, including panes hidden by zoom. Try `is:unread Window 2` or `ssh:here is:unread ssh:connected` to narrow the results. Counts update while you search. Searching and focusing a pane leave its alerts unread. SSH group notices stay with the group. Use `'is:unread` to find a literal title.

Use `is:watched` to list panes waiting for a matching line, output, silence or command completion. The picker shows each one-shot watch and updates as watches fire or are canceled. Try `is:watched quiet`, `is:watched Tab 2` or `ssh:here is:watched`. To search for the literal text, use `'is:watched`.

Start **Find pane** or **Move pane** with `has:status` to see live program reports across windows. Use `is:waiting` for requests for input, `is:working` for running jobs, `is:paused` for paused progress, `is:error` for errors or `is:done` for completed work. Try `is:waiting approval`, `is:error Tab 2` or `ssh:here is:working`. Results follow the status shown for each pane and update while the picker is open. These filters use reported states, so an ordinary shell prompt or a pane named “Error” does not count. Start with an apostrophe to search for a literal filter name.

Use `ssh:all` in **Find pane** or **Move pane** to see SSH connections and their current states across windows. `ssh:offline` finds disconnected, stopped and failed sessions. `ssh:pending` shows queued connections, initial logins and reconnect attempts. Narrow it to an exact state with `ssh:connected`, `ssh:queued`, `ssh:connecting`, `ssh:reconnecting`, `ssh:disconnected`, `ssh:stopped` or `ssh:failed`. Add a host, profile or position, for example `ssh:offline prod` or `ssh:pending Window 2`. The list updates even when the remote shell is silent. Selecting an offline result takes you to the pane without starting another connection.

Use **Find SSH prompts** or start **Find pane** with `ssh:prompt` to locate sessions waiting for host-key verification, sign-in or a key passphrase. Press Enter to focus the pane and review its dialog. The search never answers a prompt. Results use fixed labels and omit challenge text, fingerprints and key paths. `is:waiting` continues to search for input requested by running programs. You can assign `find_ssh_prompts` under **Settings → Keyboard**.

Run **Show SSH connections** or **Find offline SSH panes** in the command palette to start one of these searches. Type a host or profile to narrow the results. Both actions accept optional shortcuts under **Settings → Keyboard** (`find_ssh_connections` and `find_offline_ssh`).

Run **Show pane activity** or **Find panes waiting for input** from the command palette to open **Find pane** with `has:status` or `is:waiting` already filled in. Edit the query to narrow it. Press Enter to visit the highlighted pane or Escape to stay where you are. Both actions start unassigned in **Settings → Keyboard** (`find_pane_activity` and `find_waiting_panes`).

Use **Focus next waiting pane** or **Focus previous waiting pane** to jump directly to another program asking for input in this window. Both commands follow tab and split order, wrap around, and skip the current pane. They leave approval requests unanswered. Paused progress alone does not count. Assign `focus_next_waiting` and `focus_previous_waiting` in **Settings → Keyboard** if you want shortcuts.

Choose **More → Find → Find in all panes…** to search terminal text across tabs and splits in every window in the same w11term instance. Type a word or phrase to see each matching pane, its match count and an excerpt from the first match. Results in other windows show their window number. The search includes retained scrollback and words split across soft wraps. In an alternate-screen application it searches the current screen. Use Up and Down to choose a pane. Enter brings its window forward and opens its Find bar at the displayed match, where you can step through the other occurrences. Escape returns to your original pane and scroll position. You can assign **Find in all panes** a shortcut under **Settings → Keyboard**.

Press **F3** or **Shift+F3** to preview the next or previous match in the highlighted pane. The excerpt and position update without scrolling the terminal. Navigation wraps at either end. Press **Enter** to open that exact occurrence.

Press **F4** or select **Show surrounding lines** to preview the highlighted match. The **±2** menu sets how many lines to show on each side. Choose zero for the matching line alone, one, two (the default) or five. **Shift+F4** cycles these sizes for the current search. The preview joins soft wraps, masks concealed text, and highlights the matching line. Use **Up** and **Down** to change results or **F3** to step through hits in the same pane. **Esc** or **F4** returns to the list at the same hit. **Enter** opens the match. Use **F5** to refresh if the terminal rewrote the matching row.

Choose **Copy surrounding lines** inside the preview to copy the match line and its neighbors as plain text. The copy includes complete lines even if the preview shortens them, preserves blank lines and omits line numbers. **Ctrl+Shift+C** still copies just the match.

When a pane has several matches, press **Ctrl+Enter** or choose **List matches in this pane** to see a page of excerpts from it. Use **Up**, **Down**, **Page Up** and **Page Down** to browse. **Enter** opens the selected occurrence. **Escape** or the back arrow restores the original list of panes and the preview you left there. Editing the search or pressing **F5** returns to results for the selected scope. If the pane changes and the original match is no longer there, refresh the search.

Use the copy icon or **Ctrl+Shift+C** to copy just the bold match as plain text. You get the original spelling from the displayed result, including for case-insensitive and regex searches. The search stays open. If the match itself exceeds the 16 KiB preview limit, copying is disabled. **Ctrl+C** still copies selected text in the search field.

To widen a search you already have open, choose the panes icon beside the arrows in the Find bar, use **More → Find → Find in all panes…**, or press your assigned shortcut. The wider search starts with the current text and the **Match case**, **Regex** and **Whole word** settings. Edit it freely and press Escape to return to the original search.

With the Find bar closed, select a phrase and open **Find in all panes** to search for it literally. This works with mouse selections and keyboard copy mode and reads the text directly from the terminal. Soft wraps are fine. A selection with a hard line break, an oversized selection or no selection leaves the field empty. The wider search ignores options from a closed Find bar.

Use the scope selector or press **F7** to cycle through **All windows**, **This window**, **This tab**, **This pane**, **This SSH login**, **This profile** and **This folder** when available. The search runs again with the same text and options. **This tab** includes every split, even when one pane is zoomed. **This pane** shows a list of occurrences in just the focused split. Starting **Find in all panes** normally selects **All windows**.

Press **F8** or use the arrow beside the scope to switch between oldest and newest matches first. This changes the order within each pane and keeps the panes in place. For long logs, **Newest first** searches from the bottom and retains the latest 10,000 matches per pane. Opening a result preserves that range in the Find bar, where the arrows still follow screen order. **Ctrl+Enter** reopens the list at that match with the same ordering.

**This folder** appears when the active shell reports a valid directory. It uses the same matching rules as `cwd:here` and searches the entire retained history of each matching pane, including output from before it entered that directory. If either shell changes folders, press **F5** to search again. Losing the active folder report leaves the scope selected and the search paused until you refresh or choose another scope.

**This SSH login** searches the retained text of shells sharing your connection across tabs and windows. Separate logins to the same address stay out of the results. If a shell disconnects, its old match won’t switch you to a replacement session. Use **Refresh** to search the current set of shells.

**This profile** searches panes opened from the same named local or SSH profile in any window. It includes independent SSH logins with the same username, host and port. Other profiles at that address stay out of the results. The profile scope appears in panes with a profile, and the login scope appears in SSH panes.

Press **F5** or choose **Refresh** to include later output. The same pane stays highlighted if it still matches, even if its position changes. Otherwise the first remaining result is selected. Refresh leaves the terminal views alone until you open a result.

Turn on **Match case** for case-sensitive matching or **Regex** for a regular expression. **Whole word** excludes matches next to Unicode word characters such as letters, digits, combining marks and underscores. These settings carry over to the selected pane’s Find bar. Queries accept up to 4,096 UTF-8 bytes, and results show `10,000+` when a pane contains additional matches. Regex search skips logical lines larger than 64 KiB and flags panes with incomplete results.

The native WinUI tab strip sits in the title bar. Click **+** to open a profile in a new tab. **+** and **More** stay in the toolbar beside the window controls as tabs fill the strip. The other toolbar icons toggle SFTP files in an SSH pane, open **Pane layout**, open scrollback Find, and open the command palette or Attention inbox. When space gets tight, **Terminal tools** groups SFTP, pane layout, Find, and the command palette beside the inbox. **More** (the ellipsis) includes those commands alongside Workspaces, SSH host groups, SFTP transfers, Attention inbox, and Settings.

The **Back** arrow in the full and compact title bars follows the visible tool. The mouse Back button follows the same path, including with a minimal toolbar. In CPU and syscall capture it dismisses process search or a review first, keeping the PID and duration for editing. From the CPU form it returns to the flame graph, then Diagnostics, then the terminal. In Health it steps from process or service details back to the list. When you open a CPU profile or packet capture from SSH Health, Back returns to that process, socket list or network section. Use **Trace this process** to configure and review a trace in Health with the shell still visible. A trace tab opens only after you choose a save location. Back from the results returns to the original SSH pane and keeps the trace available. Health sampling pauses while the capture tool is open. Switching panes or reconnecting clears the return path. In Files it follows folder history. In the Attention inbox it closes a reconnect review without retrying, then takes you from a login report or output match back to the same filtered list. It is disabled when no return is available. Use the **Home** icon on a CPU capture form or packet comparison to visit Diagnostics and return with your draft or selection intact. You can leave a running capture and reopen it from **Diagnostics → Activity**. The elapsed clock runs from confirmation through transfer and verification. The capture limit applies to recording on the remote host, so the clock can exceed it.

Open **Tab width and title bar…** in the command palette to change tab placement, width, numbers or title bar tools. Each group marks the current choice. Type `width wide` to show more of each title or `width compact` to fit more tabs. Enter applies the choice and Escape leaves your settings alone. The same presets are available in **Settings → Interaction → Tab width**. **Standard** is the default. **Adaptive** keeps the same toolbar icons as Standard and stretches tabs into unused space up to the Wide size. While recording the active pane, Adaptive leaves the extra space for the recording indicator. The setting applies immediately. The tab strip can still shrink in small windows to leave room for dragging the window and using the caption buttons.

Under **Settings → Interaction → Tab placement**, choose **Top** (the default), **Left** or **Top and left**. In the title bar picker, search for `placement left !top` to use just the sidebar. The active title, **+**, **More** and the toolbar stay in the title bar. Choose **Top and left** to keep the draggable strip alongside the sidebar.

The left side shows numbered tabs and the focused pane’s connection or folder when available. Click to switch, right-click for tab actions, or use the magnifier to search. Below 1,040 logical pixels of window width (1,560 pixels at 150% scaling), the top strip takes over. Widen the window to restore the sidebar automatically. Focus mode hides both.

Open **Tabs** at the top of the sidebar to change its width, **Expand all split tabs** or **Collapse all split tabs**. The two actions also appear in the command palette and accept optional shortcuts under **Settings → Keyboard**. They leave focus and zoom in place. Newly split tabs start collapsed.

The sidebar shows when SSH needs a host-key decision, sign-in or key passphrase. A collapsed split tab counts these prompts first, separately from offline or connecting panes, even when PowerShell has focus. Expand it to see each affected pane’s state. The label clears when SSH connects.

Expand a split tab with its chevron to see each pane’s name and destination in layout order. You can inspect a background tab without leaving the current shell. Select a pane to focus it directly. Right-click a pane and choose **Zoom pane** to fill the tab with it, even from a background tab. Selecting another pane keeps it zoomed. Choose **Restore panes** on the zoomed row to return to the split layout. Use **Rename pane…** on any row to label a shell without switching to it. **Use default** clears that label. Collapsing the list leaves the split layout alone.

Right-click a tab in the strip or sidebar and choose **Copy SSH address** to copy its focused pane’s Quick Connect destination, including any nondefault port. For a different pane, expand the tab in the sidebar and right-click that pane. Both actions leave focus and zoom alone, even on background tabs.

When a direct SSH, PowerShell or named WSL shell reports its folder, the same menus offer **Copy current directory**. You can copy a path from a hidden split while another pane stays zoomed. If the shell changes folders or reconnects after you open the menu, reopen it to copy the new path.

Use **Show tab sidebar** or **Hide tab sidebar** in the command palette, or click the left chevron to collapse it. Reopening it restores your last choice of **Left** or **Top and left**. You can assign **Toggle tab sidebar** under **Settings → Keyboard** (`toggle_tab_sidebar`, unbound by default).

Drag the right edge of the tab sidebar to resize it. Release the divider to save the width for future windows. While the sidebar is visible, use **Widen tab sidebar** or **Narrow tab sidebar** in the command palette. Each step is 48 logical pixels. **Reset tab sidebar width** restores the default of 240. You can assign shortcuts to all three actions under **Settings → Keyboard**. The saved width ranges from 192 to 480 logical pixels. A smaller window temporarily limits the width to leave at least 800 for the workspace.

Choose **Fit tab sidebar to titles** to size the list to the full tab captions and expanded pane names, including those on background tabs. The command measures the current text once. Later title changes leave the saved width alone. Assign `fit_tab_sidebar` in **Settings → Keyboard** for a shortcut.

Long tab titles shorten in the middle so you can still see the host ending or port. When that would make different titles look identical, w11term tries to show the part that differs, such as `…prod-db-01…` and `…prod-db-02…`. Hover over a tab for the full title. **Find tab**, screen readers, and the CLI keep the full name.

When a program status and title cannot fit together, the tab strip and sidebar use a short status mark to leave room for the host. `?` means input is needed, `!` means an error, `Ⅱ` means paused, `▶` means running and `✓` means done. Running tasks with a percentage keep their number. Hover over the tab for the full status and title.

When titles match, the strip shows their positions, for example `2 · PowerShell` and `5 · PowerShell`. The numbers follow the tab order and match **Ctrl+Alt+1** through **Ctrl+Alt+9**. They disappear when the titles become distinct. Under **Settings → Interaction → Tab numbers**, choose **Matching titles only** (default), **Always**, or **Never**.

Hold **Ctrl** and press **Tab** or **Shift+Tab** to look through tabs in this window. Use Up and Down to move one row, Page Up and Page Down to move one visible page, or Home and End to jump to the first or last choice. Release Ctrl to switch or press Escape to stay put.

To go straight to tab 10, press **Ctrl+Tab**, keep holding **Ctrl**, type **10**, then release **Ctrl**. Use the number row or keypad. Backspace corrects a digit. If the number doesn't match a tab, releasing Ctrl leaves you where you started.

The highlighted row stays in view as you cycle. Row numbers follow the tab strip even in most-recently-used order. Each terminal shows its focused pane’s SSH destination or shell and reported folder when available. In short windows, hover over a row for those details.

The tooltip and Windows UI Automation help text identify the original SSH destination or local shell even when you rename the tab. Both the tooltip and **Ctrl+Tab** show SSH prompts, pending connections and offline panes even with the sidebar hidden. Split tabs count each affected pane once. For a split tab, the last focused pane comes first, followed by up to three other panes.

The **Folder** line shows the last focused pane’s reported working directory, even in a background tab. SSH, PowerShell and named WSL shells can report folders. Reports for other hosts and invalid paths clear the line. The directory is a hint from the shell and may differ from the folder a program is using.

Under **Settings → Interaction → Title bar tools**, **Automatic** adjusts the toolbar to the available space. Choose **Compact** to group tools into a menu next to the inbox even in wide windows, or **Minimal** to keep just **+** and **More**. You can still reach the other tools through **More**.

Choose **+ → Find profile…** to search launchable profiles by name or SSH address, including the username and port. If a saved username contains a colon, the profile picker, the Settings profile list and workspace searches show and search `SSH user` in its place. You can still find the host and port. The saved login stays unchanged. Profile names accept abbreviations, and the profile pickers for tabs, windows, and splits support the command palette's search operators. For example, `^fleet :2222$ !staging` finds Fleet profiles at port 2222 and excludes staging. Press **F1** or choose **?** for syntax help. Press Enter to open the selected profile in a new tab or Escape to return without opening anything. Local shell profiles appear alongside SSH profiles. **Find profile…** is also available in the command palette.

Use **Open profile in** or press **F7** to cycle through **New tab**, **New window**, **Split right** and **Split below** while searching. Changing the destination keeps the query and highlighted profile. Press **Enter** to launch it. Only terminal panes offer splits. Choosing a jump host or saving a Windows shortcut keeps its original action.

In **Find profile** and **Settings → Profiles**, use `type:ssh`, `type:local`, `is:pinned`, `is:startup`, `has:jump` or `color:blue` to narrow the list. For example, `type:ssh !has:jump color:none` finds direct SSH profiles without a tab color.

Use `host:conclav.io`, `user:play` or `port:6792` to search only the destination field. Ports match exactly. Usernames and hostnames match part of the text, ignoring case. Anchor either end with `^` or `$`, as in `host:^conclav.io$` or `host:^[2001:db8::1]$`. Use `via:bastion` to find profiles that pass through a matching jump hostname. The result shows the matching hop. Combine filters to narrow a route, such as `host:prod user:ops !via:staging`. A leading single quote searches for literal text such as `'host:prod`.

Filter the destination’s saved login method with `auth:key` (key file), `auth:agent`, `auth:certificate`, `auth:password`, `auth:vault`, `auth:interactive` or `auth:none`. Certificates also match their key file or agent. Try `auth:agent | auth:key has:jump` to find logins through a jump host. Prefix a filter with a single quote to search for its literal text.

Type an abbreviation such as `fltnrth` for **Fleet North**, or combine it with an address term such as `fltnrth 6792`. Literal matches appear first. The same search works when opening a profile in a new window or split.

Run **Find profiles for this SSH address…** from the command palette in an SSH pane, Quick Connect or the SSH profile editor to check for existing profiles before creating another. Only profiles with the same username, host and port appear. Clearing the filter keeps that restriction. **Ctrl+Enter** edits a match, **Enter** opens it with its saved settings, and **Esc** returns to your original pane or draft. Assign a shortcut in **Settings → Keyboard** (`find_matching_ssh_profiles`, unbound by default).

In Quick Connect and the SSH profile editor, a count such as **1 saved** appears beside the title when the address matches a saved login. Hover to see the profile name, or select the count to browse the matches. When editing a profile, the count stays hidden if the only match is the profile being edited. You can still save another profile with different authentication or a different route.

Use `is:open` to find profiles with at least one pane in this process, `is:multiple` for two or more panes or `!is:open` to hide profiles already in use. These filters work in **Settings → Profiles** and the profile pickers. They count open panes, including disconnected SSH sessions, across all windows. Try `type:ssh is:open !is:multiple` to find profiles with exactly one SSH pane.

In a profile picker, press **F2** or select the info icon to inspect the highlighted profile. The preview follows your search and selection. SSH details include the destination, the jump hosts in connection order, the authentication method and host key policy at each hop. Local details show the executable name and any recognized WSL distribution. The preview omits key paths, vault references, arguments and working directories. If the saved connection changes while the preview is open, Enter refreshes it for review before launch. **F1** switches to search help.

Press **F5** on a saved SSH profile or select **Test saved SSH connection** in **F2** details. The profile editor opens and tests the saved login, including jump hosts. You can respond to trust and authentication prompts or cancel the test there. No shell starts and the test leaves the profile unchanged. If another edit changed the saved settings, review the refreshed result first. For an unsaved draft, use **Ctrl+Enter** to return to the editor and review the changes before testing.

Press **F6** in a saved profile picker or use the pin in **F2** details to add or remove the highlighted profile from **New Tab** favorites. The picker stays open and keeps your query. Search for `is:pinned` to review favorites. Unpinning a match removes it from that filtered list immediately.

Click the **2 open** count beside a profile or press **F4** to find its existing panes across windows. Search within those panes and press **Enter** to focus one, or press **Escape** to return to your original profile search. SSH panes must match both the profile name and the saved address. The same controls work when choosing a profile for a new window or split.

Click the pencil beside a result or press **Ctrl+Enter** on the highlighted profile to edit it without opening a session. The finder returns to any unsaved SSH or local profile draft already open in this window. If the SSH address changed on disk while the finder was open, review the refreshed result and choose again.

Choose **Save Windows shortcut for profile…** in the command palette. Search by profile name or SSH address, press **Enter** and choose a new `.lnk` on your desktop or in another folder. Saving a shortcut leaves the current session alone. Double-click it to open just that profile in a new window. The shortcut references this copy of w11term, the profiles file and profile name. Credentials and shell arguments stay out of the link. After renaming a profile, changing the SSH route or replacing the local shell, review the profile and save a new shortcut.

Hover over the copy icon beside the profile search field to check the selected SSH address. Click it or press **Ctrl+Shift+C** to copy `user@host:port` and keep searching. If the address changed on disk, the finder refreshes the result and leaves the clipboard alone. **Ctrl+C** still copies selected text in the search field.

In **Settings → Keyboard**, assign shortcuts to **Quick connect…**, **Find recent SSH address…**, **New Profile…**, **Find profile…**, **Open profile in new window…**, **Find profile to split right…** or **Find profile to split below…**. These start unassigned. The split shortcuts work from a terminal pane. The others also work from Settings and other utility tabs. Quick connect and New Profile open an editor without connecting or saving.

Choose **+ → Open profile in new window…** or use the same command in the palette to start a fresh SSH login or local shell in another window. The new window uses the profile’s saved placement when available. Both windows appear in **Find window…**, and the source window keeps its tabs and sessions.

To reorder the selected tab, drag it or use **Move tab left** or **Move tab right** in **More** or the command palette. Both actions can be assigned shortcuts under **Settings → Keyboard**. Moving a tab keeps the same pane focused. Numbered tab shortcuts follow the new order. Closing a tab closes its panes, and closing the last tab closes the window. Each visible pane renders independently. Background sessions continue receiving output.

Choose **Move tab to position…** in the palette or right-click a tab in the strip or sidebar. Type a one-based position such as `3` or `Tab 3`, search for a title, or enter `first` or `last`. Each choice shows where the moved tab will land relative to the named tab. Pinned and unpinned tabs stay in their own sections. Moving a background tab keeps the current terminal selected. Press Escape to cancel. The `move_tab_to_position` shortcut starts unassigned.

Choose **More → Find → Find tab…** or search for **Find tab** in the command palette. Search by title, tab position, window name, pane name, profile, SSH address or reported folder across this w11term instance, including tabs beyond the visible strip. A query like `Window 2 ops@conclav.dev /srv/logs` finds a connection even if you renamed the tab. The profile, address and folder must match the same pane. Each tab appears once, with the folder shown when it explains the match.

Filter **Find tab** by `is:pinned`, `is:unread`, `is:split`, `is:zoomed` or a color such as `color:blue`. The color follows the tab’s displayed marker, including profile defaults and `color:none`. Try `is:unread !is:pinned` for unread work outside your pins or `Window 2 is:split color:red | color:orange` for red or orange splits. Positive filters show their matches beside the tab number. Use `'is:pinned` to search for that literal text in a title.

In **Find tab**, type `Tab 10` to jump to the tenth position, even beyond the visible strip. In **Find pane** and the move destination picker, combine positions such as `Window 2 Tab 3 Pane 1` with names or addresses. These are one-based positions in each window and tab. Filtering keeps the original positions. To search for the phrase “Tab 1” in a title, escape the space as `Tab\ 1`.

**Find tab** also matches the address in an open SSH profile editor or Quick Connect form. Look for **Draft** beside the address. Hover over the tab or use **Ctrl+Tab** to see the destination. Selecting a draft takes you back to the form without connecting.

While testing an SSH profile, the tab tooltip, **Ctrl+Tab** and **Find tab** show **Testing**, **Input needed**, **Test passed** or **Test failed**. Try `draft failed` to find a login to fix or `input needed` to return to a prompt. Editing the connection clears its test status. Prompt text and error details stay in the editor.

When a draft has matching SSH panes, choose **2 open** (or the count shown) or press **F4** to preview them across windows. The username, host and port must match exactly. Press **Escape** to restore the tab search or **Enter** to focus a pane. Pressing **Enter** on the draft itself still opens the editor.

To pick a particular split, click the pane count beside a **Find tab** result or press **F4**. The preview starts on the pane whose name, profile, SSH address or folder matched your query. A tab title match starts on the last active pane. You can still browse the other panes in that tab. Enter focuses the chosen pane. Escape or the back arrow restores your tab search and selection. The pane search keeps any `ssh:here` and `cwd:here` filters. Remove them to include other panes in that tab.

For a direct jump from **Find tab**, press **Ctrl+Enter** or choose **Focus matching pane** beside the search field. The arrow appears when the match is in a different split from the one you last used. Plain Enter still returns to the last active split.

Press **Ctrl+Shift+C** or choose the copy icon in **Find tab** to copy the SSH address of the matching pane or draft. Hover over the icon to check the exact `user@host:port`. A title-only match uses the tab’s last focused pane. Copying leaves the search open and the target window in place. Local panes and drafts without a complete, unambiguous address have no copy action.

Start a **Find tab** query with `ssh:here` to see tabs with a pane on your current SSH connection. Separate logins to the same address stay out of the results. Try `ssh:here Window 2 /srv` to find a shared shell by window and folder. Tab numbers keep their original positions. The list updates as shells join or leave the connection.

Search accepts abbreviations such as `ckpttls` for **Cockpit tools** and the command palette's operators. Press **F1** or choose **?** for syntax help. Use Up and Down to choose a match, Enter to bring its window forward and restore the tab's last focused pane, and Escape to keep your current tab. To focus a particular split, use **Find pane**. Assign a shortcut for **Find tab** under **Settings → Keyboard**.

Choose **More → Window → Rename window…** or run **Rename window** from the command palette to name the current window. The name appears in the Windows title and in cross-window search and move results. Search by its name in **Find tab…**, **Find pane…**, or **Move pane to existing tab**. The numeric **Window N** filter remains available if several windows share a name. Names last until the window closes. **Use default** clears the name.

Use **More → Find → Find window…** or run **Find window** from the command palette to switch between windows in the same w11term instance. Search by name, any tab title, **Window N**, or the assigned **Summon this window** shortcut. For example, type `^Ctrl+Alt+F8$` to find that exact shortcut. Search for `minimized`, `fullscreen`, `drop-down`, `auto-hide`, `focus mode`, or `always on top` to narrow the list. Use `focus !always` to find compact windows without Always on top. Combine them with a name or height, as in `logs drop-down 60% minimized`. Names and titles accept abbreviations and the command palette's operators. For example, `^production 'build' !logs` matches a name starting with Production and a whole word “build” while excluding “logs.” Press **F1** or choose **?** for syntax help. Enter brings the selected window forward, restores it if minimized, and keeps its active tab and pane. Escape keeps you in the current window. Assign a shortcut under **Settings → Keyboard**.

Combine a window name or mode with a tab number or state. For example, `minimized is:unread`, `Window 2 Tab 3` and `production is:split color:blue` each show one row per matching window. The tab title, position and state must all match the same tab. When a background tab matches, the row shows its number and title followed by the active title.

To jump directly to a matching background tab, press **Ctrl+Enter** in **Find window** or choose **Focus matching tab** beside the search field. The action restores the tab’s last focused pane. Plain Enter keeps the window’s active tab. The arrow only appears for a background match.

To look inside a window before switching, choose its tab count or press **F4**. All of that window’s tabs appear, with the matching tab selected. A window-only match selects the active tab. Press **F4** again to browse a tab’s panes. Enter switches to the selected result. Escape or the back arrow returns one level and restores the previous search. You can preview panes in a minimized window without restoring it.

Builds, deployments, and other programs that emit **OSC 9;4** can report progress in the tab header and on the window’s Windows taskbar button. The header shows a percentage, **Paused**, **Error**, or **In progress**. When several panes report at once, an error takes priority, followed by paused, normal, and indeterminate progress. Within the same state the least complete operation wins. Clearing a pane’s progress reveals the next one. Expand the tab in the left sidebar to see each pane’s own progress and program status, including which pane needs approval. [Windows Terminal progress sequences](https://learn.microsoft.com/en-us/windows/terminal/tutorials/progress-bar-sequences)

Programs that emit **OSC 7501** can also show **Done**, **Needs approval**, **Needs an answer**, or **Needs sign-in** on their tab. Hover over the tab to read the reported title and message and identify the pane that sent them. Each live pane keeps up to 64 reports. A new shell prompt or process exit clears active work while leaving completed and failed results visible. A terminal reset or a fresh connection clears all reports. [Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status)

Use **Pane layout** to split right or below. Splitting the current host opens a new shell channel on its authenticated SSH connection when the endpoint, user, authentication method and host-key settings match. A server that declines the extra channel gets a separate login attempt. Choosing a specific profile always opens an independent login. Each pane owns its PTY and SFTP handles. Either pane can close while the other keeps running.

In **Pane layout**, choose **Find profile to split right…** or **Find profile to split below…** to search by profile name or SSH address. The same actions are in the command palette. Enter opens the selected profile beside the focused pane. Escape returns to that pane. With a compact toolbar, open **Terminal tools → Pane layout**. If the toolbar hides those tools, use **More → Panes → Pane layout**. The same menu offers text and image exports.

Choose **More → Panes → Input → Broadcast typing to panes** or search for it in the command palette to type into the connected, writable direct SSH and local shells visible in the current tab. The bar below the panes shows the recipient count and lets you stop. Switching tabs or changing the eligible panes ends the broadcast. Typing and committed IME text are mirrored. Use the per-pane paste commands for clipboard text.

Choose **More → SSH & profiles → SSH host group** or search for it in the command palette to submit one shell command to selected SSH panes across this window’s tabs. Each target shows its profile or pane name, SSH address, and prompt state. A fresh OSC 133 or OSC 633 prompt with start and input markers reports **Ready**. The bundled Bash and Zsh integrations emit these markers. Typing into a pane uses its prompt until the shell reports a fresh one. Select one or more targets, enter the line, and choose **Send to _n_ hosts**. Each result reports whether the command reached that SSH channel. Use **Focus pane** to read its output or respond to an authentication prompt.

When w11term sees a command start, the pane waits for an explicit end for that command and a fresh prompt before group sends resume. A prompt redraw or terminal reset can occur while a command is still running. Readiness reflects the shell's reported state. If a shell integration omits command ends, use the pane interactively and reconnect after updating the integration.

For an appliance SSH shell, set **SSH group prompt regex** in its profile and open a new pane from that profile. For example, `rack-[12]>>` matches the visible prompt on either rack. The regex matches the full line up to the cursor with trailing spaces removed. A fresh match reports **Ready · prompt match**, and the next match after a submission reports **Prompt returned · exit status unavailable**. Inspect the pane for command output. OSC 133 and OSC 633 take precedence when present. Choose a pattern specific to the prompt because matching output can also mark the pane ready.

Choose **Prompt setup…** on a connected host’s roster row to copy the Bash, Zsh, or Fish integration and open the pane to paste and run it. For an appliance, **Apply to pane** changes its prompt regex immediately and keeps the setting for reconnects in that pane. A blank regex disables matching. The pane waits for a freshly printed matching prompt after a change. Use the profile field to set the default for new panes.

Use **Host filter** to find SSH panes by profile, pane name, or address. **Select shown** and **Deselect shown** change the visible rows. The filter preserves hidden selections and scopes **Send** and **Interrupt selected** to the shown hosts. Prior submission results remain visible.

Turn on **Use wildcards** for a list such as `web-[01][0-9], db-??, !*-canary`. Patterns match whole hostnames, SSH addresses with or without ports, pane names, or profile names. Separate patterns with commas. Use `*` for any number of characters, `?` for one character, brackets for sets or ranges, and `!` before a pattern to exclude matching hosts. Use `*, !*-canary` to include every host except canaries. A backslash escapes a special character. Matching ignores case. An incomplete pattern keeps the target list empty until you fix it.

The command bar above the host filter shows how many selected, visible hosts are ready. The Send button shows the recipient count, and its adjacent **Send options** menu offers recording and alerts. From **Roster actions**, choose **Select only ready shown** to check visible hosts with a fresh shell marker or a configured prompt match and uncheck the other visible hosts. The selection stays in place as prompts change. Review the recipients before choosing **Send**.

Expand **Dispatch settings** to configure readiness, parallelism, pacing, expiry, and canary behavior. The collapsed header shows the active non-default settings. The adjacent **Preview send order** button shows how the current draft would run.

Turn on **Require all recipients ready** to wait for every visible, checked host to have a fresh prompt before **Send** or **Send and record** becomes available. Choose when to send once they are ready. The app checks every prompt again before dispatch, and each pane reports its own delivery outcome.

Set **Parallel SSH commands** to run a submission in batches. The default is **Unlimited**. With a limit, the results show queued hosts and the next host gets a slot when an earlier command settles. A queued command still needs the original verified prompt. **Cancel queued commands** withholds the remaining sends while active commands continue.

With a parallel limit, send interval, or expiry, turn on **Stop queue on failure** to withhold the remaining commands as soon as a host settles without a confirmed zero exit status. Active commands continue. **Save roster defaults** remembers this choice for a named group.

Use **Preview send order** to see how the checked, visible hosts will be dispatched. Queues with a parallel limit, pacing, or expiry follow the current roster sort, with a chosen canary promoted to the first send. Immediate unlimited sends use tab order. The preview shows unavailable hosts and the concurrency that applies after canary approval. For these queues, select **Earlier** or **Later** to move a ready host in the next run. **Use roster order** clears the draft order. Sending uses that order for the submitted queue and starts the next draft in roster order.

Set **Time between sends** to leave a minimum gap between dispatches within each run. The first host can start immediately. Later hosts still need a free parallel slot and any required canary approval. **No delay** is the default.

Set **Expire unsent commands** to cap how long the current run can wait to dispatch. The timer starts on submission and keeps running during pauses and canary approval. When it expires, queued hosts are withheld and active commands can finish. **Never** is the default.

Use **Pause queue** to hold unsent commands while you inspect results. Active commands continue, and stop-on-failure still applies. **Resume queue** rechecks the original prompts before sending again. Use **Skip host** on a queued result to remove just that recipient. The remaining queue keeps its limits and canary approval requirement. Skips are counted separately from failures.

Choose a **Canary host** from the checked recipients to run on that shell first. It needs a fresh OSC 133 prompt and at least one other ready recipient. After a confirmed exit 0, inspect the result and select **Approve remaining hosts** to continue at the chosen concurrency. If the canary fails or its exit status is unavailable, the remaining commands are withheld. Check **Notify when canary finishes** before sending to get an Attention Inbox entry that opens the exact run when the canary succeeds or needs attention.

Use the host-state dropdown to show ready shells, disconnected panes, or another current state. The state filter combines with the name or wildcard filter and keeps checks on hidden hosts. Sending and other actions on checked hosts use the visible selection.

The live state count summarizes every host matching the name or wildcard filter. When a state filter hides hosts, the summary shows how many are visible out of the matching total.

The roster shows **Connecting** while the first shell opens and **Reconnecting** during a retry. Automatic retries show their attempt number. These states are available in the host-state filter and the copied roster.

Filter by **Connection failed** to find panes whose SSH attempt ended with an error. Each failed row shows a short diagnostic and offers **Reconnect** when the pane can restart.

Choose **Stop selected SSH attempts** to stop connecting, signing in, or retrying for the checked hosts shown by the roster. The command palette also offers **Stop pending SSH connections**. A stopped pane keeps its scrollback and can be reconnected explicitly.

Choose **Notify when logins finish** to watch the currently checked, shown SSH attempts. When all of those attempts settle, the Attention inbox gets one entry with the connected, failed, stopped, and closed counts. Select it to return to the roster. **Cancel login notification** disarms the watch.

Choose **View login results** beside a login alert for each watched host's address, original outcome, and any failure message. A later reconnect leaves the original report intact. Open a pane from the report while that pane is still available.

Use **Copy login report** or **Save login report…** to share the captured results as plain text. Saved reports use UTF-8.

Use **Review failed logins** to see which failures from the report can still be retried. Confirm to reconnect the listed panes through the roster's login queue. If a pane has already reconnected or the eligible hosts change, review the remaining hosts again.

Choose **Close ended SSH panes…** to review and close checked, visible panes whose connection has ended. Closing discards their scrollback. Panes in pinned tabs, panes with unsaved SFTP drafts and panes that reconnect before confirmation stay open. The command palette offers **Review close for ended SSH panes**.

Choose **Open next SSH prompt** to open the first pending host-key or sign-in prompt in the displayed roster. The button shows how many visible hosts are waiting and follows the roster filters and sort order. Select the group tab to return to the roster.

Choose **Show last command output** under **Roster display** to see the exit status and a short excerpt from each visible host’s latest completed shell capture. **Open history** opens that capture in the host’s command history. The preview uses the current SSH connection and hides during authentication and alternate-screen applications.

Choose **Show current terminal line** under **Roster display** to see the bottommost text line in each shown host’s live screen, including shells without integration. The preview masks concealed cells and hides during authentication and alternate-screen applications. When a preview is on, its menu entry changes to **Hide**.

Choose **Roster actions → Copy shown roster** to copy a plain-text status report. It includes every host shown by the current filters, its check state, SSH address, pane ID, and connection or prompt status.

Use **Sort SSH roster** to display hosts in tab order, alphabetically by label, checked first, or with hosts needing attention first. The copied roster follows the display order. Command dispatch and `POLYSH_RANK` use tab order.

In a named SSH group tab, choose **Save roster defaults** from the roster scope menu to remember its sort order, output previews, readiness requirement, parallel command limit, send interval, and queue expiry. These defaults apply when you open the group again and travel with exported group definitions.

When an SSH shell has exited or its connection attempts have ended, use **Reconnect** on its roster row or **Reconnect selected** for checked hosts shown by the filter. Each attempt starts a fresh SSH login in the same pane with its scrollback and selection intact. Previous submissions stay available, and the replacement shell needs a fresh prompt before it can receive another group command.

Choose **Disconnect selected…** to review the connected, checked shells shown by the roster filters. Confirm to end those shells and keep their panes, scrollback, and selection. A changed connection or selection requires a fresh review. Use **Reconnect** when you want to start a new shell.

From an SSH group tab, open the command palette to copy the shown SSH roster, open the next sign-in or host-key prompt, reconnect selected hosts, or review a disconnect. These commands follow the current roster filters and apply the same recipient and connection checks as the roster buttons.

Choose **Find SSH host in group…** from the command palette to search the shown hosts by pane name, title, profile, or SSH address. Try `bld :2222$ !staging` to find a host with a name matching the abbreviation for Build and an SSH address on port 2222, while excluding Staging. Press **F1** or choose **?** for search syntax. The picker follows the group’s live filters and shows a preview. Press **Enter** to focus a host or **Esc** to return to the roster.

After delivery, the group follows each host separately. Matching shell markers show when the command runs and give its captured output and exit status. **View full output** opens that command’s history entry while the pane still retains it. The group keeps the last eight submissions, each with an output preview per host. Use **Previous submission** and **Next submission** to revisit them while a slow command continues in the background.

Choose **Find run…** in the results or **Find group run…** in the command palette to jump to a retained submission. Search its command text or enter a run number such as `#3`. Runs appear newest first, with repeated commands listed separately. Enter opens the selected result and Escape returns to the current submission. The command draft and checked hosts stay in place.

Use **Find group runs across tabs…** in the command palette from any tab to see retained runs in the current window. Search by group tab title, command or exact run number. Active runs appear first, with their host progress updated while the picker is open. Enter opens the result in its original group tab. Escape leaves your current tab in place.

In **Find run…** or **Find group runs across tabs…**, press **F6** for optional fuzzy search. Try `prb #3 !debug` to find run 3 with a command such as **probe** and exclude debug runs. `#3 | #12` accepts either run number. Press **F1** for syntax help.

While a verified command runs, its result shows elapsed time. On completion it shows **Shell time**, the interval between the shell markers as received by w11term. Network and output buffering can affect that interval. Timing is available when the shell reports the start of command output and the command can be matched to the submission.

Choose **Live output…** on a submission to follow recent output from all its hosts, newest first. Each line identifies its source and lets you focus that pane. **Pause output** freezes the available history while the shells continue, and **Resume output** catches up to the newest retained lines. The combined feed keeps 128 lines. Selecting a host can recover lines that a burst from another host pushed out of the combined feed. Each host can retain up to 128 lines, with a shared budget of 512 additional lines per run. The view marks skipped or shortened output. It shows completed text lines from verified shell markers and the final line when the command ends. For prompt-only appliances or a full transcript, open the source pane or its command history.

**Find in live output** starts with case-insensitive literal search. Turn on **Regular expression** to match a pattern against each retained line or **Match case** to distinguish uppercase from lowercase. Use the host dropdown to narrow the results to one SSH pane. The match count uses the retained lines in the selected feed. The view keeps the filters when you pause, resume, or visit an originating pane. An invalid pattern shows a diagnostic and disables export until corrected. **Clear output filters** restores the combined feed and the default search options.

Turn on **Show surrounding lines** to include up to two retained lines before and after each match from the same host. The view labels those lines as context and shows the match count separately. Copy and save include the context in the order shown.

Choose **Oldest first** to read the output in the order w11term received it. **Show elapsed time** annotates each line with the local capture time since w11term started tracking the run. Lines from the same batch can share a time. Both options carry over when you switch runs, and copy and save use the displayed order and timestamps.

Scripts can use `w11term-cli wait-ssh-group-output` to wait for a matching line and get its host and capture time. Use `get-ssh-group-output` to read available lines in batches or `follow-ssh-group-output` to stream retained and live lines as JSON Lines. Pass a returned cursor or line ID as `--after-line` to continue in the same run. [Control protocol](CONTROL.md#ssh-group-rosters-and-runs)

While a run is active, enter a search and choose **Notify on next match**. The alert uses the search options and host filter selected when you arm it. It watches new output even when the view is paused or another tab is active. Live output and the run results both show the armed query, match options, and host scope. Choose **Cancel output alert** from either view before it fires. The first match adds the host and a short excerpt to the Attention inbox. Open the notice to return to that run's results.

Choose **View matching output** in the Attention inbox for the matched line and up to two nearby lines on each side from the same host. If that history has expired, the view shows the saved alert excerpt. From there, return to the inbox or open the original run results while they are retained.

From the command palette, choose **Find armed SSH output alerts…** to review alerts across group tabs in the current window. Search by saved query, host scope, tab title, command, or run number such as `#4`. Enter opens the run, preserving its Live output view if it is already open for that run. Alerts leave the picker when they fire, are cancelled, or the run settles.

**F6** also enables fuzzy search in the armed alerts picker. Combine a group or command abbreviation with literal rule text, for example `dply \^ready\$` to find deploy alerts whose saved rules contain `^ready$`.

Choose **Send options → Send with alert…** to catch a match from the start of a command. Review the command and recipients, set the search rule, then choose **Send with alert**. w11term rechecks the command and prompts and arms the alert before dispatch, including for queued and canary runs.

Turn on **Record full output** in the same review to choose a new text file before sending. The alert uses your search rule, and the recording retains marked output up to its size limit and saves host outcomes when the run settles. Cancelling the file picker leaves the command unsent. Scripts can use `submit-ssh-group-command --record-output PATH` and wait for the writer with `wait-ssh-group-run`.

Open **Saved alert rules…** in Live output or the send-with-alert review to save a named copy of the current query and matching options. Select its name to fill in the search for a new run. The preset uses the current view's host scope, and you choose when to arm or send. Saved rules are available across windows and restarts.

In **Send with alert…**, turn on **Alert if expected output is missing** to look for a confirmation line across the selected hosts. A verified match clears the alert quietly. If the run settles without a match, the Attention inbox reports either **Expected output missing** when capture completed for all recipients or **Could not verify expected output** when delivery or capture was incomplete.

Select **Require a match from every host** when each recipient needs to produce its own confirmation. Scripts can arm the same check with `submit-ssh-group-command --expect-output`. The inbox summarizes missing and unverified hosts at settlement. Open the notice to see which hosts fall into each group. Copied results, saved text and JSON reports, and the CLI run detail include each recipient's resolved check, including successful matches.

The run selector switches among retained submissions and keeps the text search, its options, and the selected host. If the selected host is absent from a run, the view stays scoped to that host until you select another. The destination opens in live mode. **Back to results** opens the selected run, and any original recording continues on its own run.

Choose **Copy shown output** or **Save shown output…** to share a plain-text excerpt of the active view, with source labels and newest lines first. The save dialog takes a snapshot when it opens. Paused views export the frozen lines that match the current filters.

In **Live output…**, choose **Record output…** to write that submission's host-labeled output to a new UTF-8 text file in arrival order. The recording starts with the retained lines and continues while the view is paused or another tab is focused. Missing or shortened lines are marked in the file. Choose **Stop recording** to finish writing and see the saved path.

Each SSH group recording is capped at 256 MiB, including its header and host outcomes. The file marks where capture reached the limit and reserves space for outcomes when the run settles. You can also choose **Stop recording** to save the outcomes known so far. Commands and live output continue after the cap. For CLI recordings, `--record-max-bytes` can set a smaller limit.

At the end of a recording, **Host outcomes** lists each checked host's delivery status and the shell result known at the time. A host still running when you stop is shown as running. For confirmed completions the file includes the exit code when the shell reported one.

After saving, choose **Show in File Explorer** to select the file or **Copy recording path** to copy its full path. If you save several recordings of the same submission, use the **Saved recordings** selector to revisit an earlier file from the results or the live output view.

Choose **Send options → Send and record…** beside the group command to attach a recorder before dispatch. Pick a new text file and w11term will recheck the command, checked hosts, and their prompts before sending. Cancelling the picker or choosing an existing file leaves the command unsent. If the checked scope changes while the file is being prepared, it records that no command was sent. The recorder saves automatically once every host finishes, rejects the send, or loses its connection, even while another tab is active. To finish sooner, choose **Stop recording** in the live output view.

The submission progress bar and counts cover every recipient in the viewed run. Use **Filter submission results** to see waiting, running, successful, or attention-needed results. **Needs attention** includes nonzero exits, commands withheld or unconfirmed, and outcomes without a verified exit status.

Use **Search result recipients** to find recipients by profile, pane, or SSH address. Search ignores case and combines with the outcome filter. It follows you through earlier and later submissions in the same tab and clears on a new run or when you open a run from Attention. The table shows how many recipients match. **Interrupt selected** and **Prepare retry** use the matching results and the live roster scope.

Choose **Notify when run finishes** from **Run actions** on a pending submission to get one entry in the Attention inbox once all its hosts settle. The alert includes success and attention counts, and selecting it takes you back to the retained submission. If another application has focus, the owning taskbar button flashes. The results show when the notification is armed. Choose **Cancel run notification** from the same menu to disarm it while the run is pending.

Use **Sort submission results** to show the longest or shortest shell times first. The sort compares live elapsed time with completed durations. Ties keep their submission order and untimed results appear last. The sort stays with the group tab as you move between submissions. Exports keep the original submission order.

Choose **Load command** from **Run actions** on a previous submission to put its exact text back in the group editor. Edit it if needed, check the current host selection, then choose **Send** to run it. **Restore draft** recovers the text you were editing before loading from history.

Press **Ctrl+R** in an SSH host group, choose **Command library → Recent commands…**, or find **Recent group commands…** in the command palette to search the last 50 distinct commands submitted from this tab, newest first. Search matches the full command without regard to case. Press Enter to load the selected command as a draft or Esc to return to your current draft. The host filter and checked hosts stay as they are. Recent commands are kept in memory for the life of the group tab.

Press **F6** to enable fuzzy search in this picker. Try `gst ^git !debug` to find commands such as `git status` and exclude debug commands. Fuzzy matches are ranked by relevance, with the newest command first when ranks tie. Press **F1** or choose **?** for syntax help.

Choose **Prepare retry** to load the exact command and select original recipients with a confirmed nonzero exit or withheld delivery. The roster and result filters scope the selection to the hosts you can see. Review the command and checked hosts, then choose **Send** when the targets have fresh prompts. **Restore draft** also restores the previous host selection and roster filter. Unconfirmed delivery and exit outcomes remain available in **Needs attention** for inspection.

Choose **Command library → Saved commands…** or **Find saved command…** in the command palette to browse the library while the group is active. Search saved names with abbreviations and operators. For example, `^fleet flthlth !uptime` finds **Fleet health**. Press **F1** for examples. Choosing a command fills the draft for review, and **Restore draft** restores the previous text.

Choose **Command library → Save as command…** to add the draft to the shared library. Enter a name and choose **Save to commands**. The form shows the exact text it will save, and sending remains a separate action.

Choose **Copy results** from **Run actions** to copy the viewed submission as plain text, including every recipient’s delivery, execution and interrupt status. The report uses full output retained in each pane and labels any preview that stands in for expired output. Large reports shorten output to fit the clipboard while retaining every host’s status.

Choose **Save results…** in the same menu to write a UTF-8 report of the viewed submission. It includes every recipient and all retained output from completed commands, even when the roster or result filters hide a host. A host still running appears with its status at the time you opened the Save dialog.

When the result filters show a nonempty subset, use **Copy shown results**, **Save shown results…**, or **Save shown results as JSON…**. These reports keep the displayed recipient order, the original recipient count, and the run's dispatch settings and queue activity. Text reports identify the subset in their heading. JSON reports include `total_recipient_count`, with the shown hosts in `recipients`.

Scripts can find windows and live groups with `w11term-cli list-ssh-groups`, discover a window's saved group names with `list-saved-ssh-groups`, and launch a saved group with `open-ssh-group`. Use `get-ssh-group-roster` to check live selection and `wait-ssh-group-ready` to wait for verified prompts. Use `submit-ssh-group-command` with explicit pane IDs to send a shell line and get a run ID. Use `get-ssh-group-run` to inspect the run, `wait-ssh-group-run` to wait for final outcomes, or `save-ssh-group-report` to export a JSON or text report with captured output. [SSH group control commands](CONTROL.md#ssh-group-rosters-and-runs)

Command results, reports, and output recordings show the dispatch settings captured for that run. These settings stay with the run when you change the next draft. **Show queue activity** lists pauses, resumes, canary decisions, and stops with elapsed time since submission. Reports and completed recordings include the most recent 32 queue events and count any earlier events omitted.

Text and JSON reports include the known per-host times when you open the Save dialog. In JSON, `execution.elapsed_ms` is the running time for a verified running command and `execution.duration_ms` is the final time for a completed command.

**Save results as JSON…** exports the same snapshot for scripts. The document has `schema_version: 1`, a `submission_id` scoped to its group tab, `kind` (`command` or `environment`), `label`, `command`, and an ordered `recipients` array. Each recipient has `pane_id`, `name`, `profile`, `address`, and `command`. A command submission puts the shared command at the top level. An environment export puts the commands on the recipients.

- Command submissions include `dispatch_policy` with the numeric `parallel_limit` (null means unlimited), `interval_ms`, effective `stop_on_failure`, and a `canary` with its `pane_id` and `label` when selected. The canary field is null for a run without one. With an expiry configured, `queue_expiry_ms` gives the time allowed for unsent commands.
- When queue events exist, `queue_activity` contains an `omitted` count and an ordered `events` array with `elapsed_ms` and `kind` for each event.
- `delivery.state` and `interrupt.state` use `pending`, `sent`, `rejected`, or `unconfirmed`. A queued command uses `queued` until dispatch and `skipped` if removed before sending. A host skip in `queue_activity` carries its `pane_id`. A rejection includes `reason`. The `interrupt` field is `null` until an interrupt is requested.
- `execution.state` uses `awaiting_markers`, `awaiting_prompt`, `running`, `prompt_returned`, `completed`, or `unavailable`. A completed execution includes `connection_generation`, `command_id`, and `exit_code`. The exit code is `null` when the shell supplied none.
- `output.state` uses `complete` or `preview` with `text`, or `unavailable` with `reason`. A run without a completed capture has `output: null`. A complete, empty capture uses an empty `text` string.

Choose **Compare results…** from **Run actions** to group the viewed submission by exact captured output and verified exit code. Smaller groups appear first. Each distinct result shows its hosts, an output preview, and where its output first differs from the largest group. If sizes tie, the earliest group in the submission is the reference. Running commands, unverified exits, and results with only a truncated preview are listed separately. Use **Refresh comparison** to include results that arrived after opening the view.

Choose **View differences** on a result to see added and removed lines against the reference group with original line numbers and both exit codes. Large differences show a bounded excerpt. Use **View full output** from the comparison to inspect a longer result in its command history.

Use **Compare with earlier run…** on a completed host result to compare the same pane and SSH address across two retained runs. Pick the earlier run and choose **Compare output**. Both sides need complete output and a reported exit code. The view shows the two run IDs, command labels, and exit codes. Choose **Save full run differences…** to export the complete line changes.

Choose **Compare runs…** from **Run actions** to see those changes across the entire group. The overview separates changes in output and exit status, hosts in one run only, and unavailable comparisons. Search by host label or SSH address and filter by classification. Choose **All hosts** to include identical results. Choose **Compare runs** again to refresh the captures. Open **View differences** on a comparable host for the detailed diff and return to the same filters when finished.

Use **Copy comparison** or **Save comparison as JSON…** to share the run labels, counts and every host classification, including hosts hidden by filters. The JSON report uses `schema_version` 1 and includes `earlier` and `current` runs, `counts` and `hosts`. Each host entry identifies its pane, profile label, SSH address and classification. Exit codes are available when both runs provided comparable captures. An unavailable comparison includes a detail message.

Choose **Use as reference** on a result group when a particular host is the expected baseline. Refresh keeps that choice while the host still belongs to a comparable group. **Use largest group** restores automatic selection.

In the diff view, choose **Save full differences…** to write a UTF-8 report of the current comparison. It includes the command, both hosts and exit codes, and changed lines at full length. If the changed sections are too large to align, the report includes both full unmatched sections in source order.

Choose **Prepare follow-up** on a result group to return to the roster with the original command in the editor and that group’s visible, matching panes checked. The button shows how many hosts are in scope when the roster excludes some members. Edit the draft if needed, then use **Send to _n_ hosts** when the intended shells are ready. **Restore draft** brings back the previous draft, roster filter, and checked hosts.

While viewing a submission, choose **Interrupt selected** to send Ctrl+C to its selected hosts that still report the matching command as running. The result shows Ctrl+C delivery and the command’s eventual exit status separately. w11term uses each pane’s current keyboard mode.

In **SSH host group**, choose **New group**, name it, and check the saved SSH profiles to include. After creating your first group, find **New group** in **Saved group actions**. **Open group** uses the current group tab. **Saved group actions → Open in new tab** and the palette command **Open SSH group** create a named group tab. Each launch starts a fresh SSH tab for every member. Unavailable profiles are reported before any member tabs open. Uncheck a pane to pause delivery to it. **Saved group actions → Edit group** changes the saved name or members, and **Delete group** removes the saved group. Group definitions live with their profiles in `profiles.json`. Renaming a profile updates its group memberships, and deleting a profile removes it from those groups.

Choose **Duplicate group…** to save the selected group under a new name. The copy keeps its profile order, recipient sets, and roster defaults. It appears in the saved groups list and can be opened separately.

Choose **Saved group actions → Export group definition…** to save a portable JSON file with the saved group name, ordered profile names, recipient sets, and roster defaults. To use the file elsewhere, open **Saved group actions → Import group definition…** and review the matching local SSH profiles and their addresses. If a profile is missing, create it locally and choose **Refresh local profiles**. Saving adds the group to the catalog for later launch.

Use **Choose local profile…** on an imported member to map it to a differently named local profile. Search by name or SSH address. Each imported member needs a distinct local profile, and the saved recipient sets follow the mapping in their original order.

Choose **Saved group actions → Open group in new window** to keep the roster and its fresh SSH panes together in a separate window. The new window uses the group’s saved roster defaults.

To open just a subset or a recipient set in its own window, use **Saved group actions → Review group launch…** and choose new panes for the included hosts. **Open reviewed group in new window** rechecks the review before connecting. A partial roster keeps the saved group’s full membership available for future launches.

Set **Parallel SSH logins** in the launch review to limit how many fresh connections authenticate at once. The default is **Unlimited**. A queued pane shows **Waiting to connect** and can be stopped from the roster. A slot becomes available after login and opening an SSH session channel, so active shells do not count against the limit.

The server has 15 seconds to open a session channel and another 15 seconds to acknowledge terminal setup. If either stage times out, the roster reports the SSH error or retry. These limits start after authentication.

Choose **Save as default** beside the login limit to use it in future reviews and when opening the saved group directly in a tab or window.

In a saved group's roster, **Reconnect selected** uses the same saved limit. Overlapping batches in the same roster share the queue. Each queued retry keeps its original pane and can be stopped from the roster.

**Parallel SSH logins** is also available when reviewing an imported host list or adding saved profiles to a roster. A named roster starts these reviews at its saved limit. Changing the value in the review applies to this launch.

When creating or editing a group, filter by profile name or SSH address. **Check matches** and **Uncheck matches** apply to every matching profile across pages. **Move up** and **Move down** change a checked profile’s position in the full group. Fresh tabs open in the saved order.

Group tabs keep their own drafts, filters, host selections, and results. A named tab shows the panes opened for that group and panes added with **Saved group actions → Import host list…**. The scope button shows **Group panes** or **All window panes**. Open it and choose **Show all window SSH panes** to include other connections. Choosing **Show group panes only** clears checks on those other panes. **New SSH group tab** opens an independent window-wide roster with an empty selection. **SSH host group** returns to the most recently used group tab.

In a named tab, choose **Manage live panes…** from the roster scope menu to add or remove existing SSH panes. Search by profile, pane name, or SSH address, then choose **Apply membership**. Newly added panes appear unchecked for command delivery. Removing a member clears its send selection and leaves its SSH session open. These changes apply to the current tab. The same menu offers **Update saved group…** when the full saved group was opened. Review proposed additions and removals based on roster membership. The preview shows skipped panes without an available saved profile or outside the window. Reopen the group if its saved membership changed elsewhere.

Choose **Saved group actions → Add saved profiles…** to search saved SSH profiles by name or address. Check profiles and review the choice of new or matching live panes. The added panes join the live roster unchecked, and the current draft, filters, and checked hosts stay in place.

Choose **Saved group actions → Review group launch…** for a saved group to pick which hosts to open. Check individual profiles or choose a **Launch recipient set** such as *Canaries*. Each included profile offers live panes that match its settings. A single match is suggested. With several matches, choose the exact pane or open a new one. **Open reviewed group** checks the included profiles, approved connections, and selected recipient set again before opening the tab. Use **Refresh review** if any of them changes. A partial launch uses just its chosen hosts in the new roster. Use **Saved group actions → Edit group** to change the underlying saved membership.

Filter the review by profile name or SSH address to find members in a large group. **Include matches** adds matching hosts, **Skip matches** excludes them, and **Include only matches** limits the launch to their available profiles across all pages. The launch totals include every checked host, even when the filter hides it.

**Use new panes for matches** and **Reuse unique matches** apply to included profiles across every matching page. A blank filter covers all included profiles. **Reuse unique matches** picks a live pane when exactly one is available and keeps the current connection choice for other profiles.

Choose **Save as recipient set…** in the launch review to name and save the included profiles before connecting. The saved set becomes the selected set in the review and is available for future launches from the command palette.

Use **Update recipient set…** to apply the current inclusion choices to an existing set. Pick the set and review its additions and removals before confirming the update.

Use **Manage sets…** to rename or delete a saved set before connecting. Deleting a set keeps the current host and connection choices in launch review.

From a terminal, search the command palette for **Review SSH group** and the group name, or **Review SSH recipient set** with the group and set names. Press Enter to open the review with the matching hosts checked. **Open reviewed group** turns that tab into the live roster. **Cancel** returns you to the tab you came from.

In a named tab, check the shown recipients you want to keep and open **Roster actions → Recipient sets…**. Save a name such as *Canaries* or *Full fleet*. From that tab, you can also search the command palette for **Apply recipient set** and the name, then press Enter. Applying a set replaces the checks, clears the filter, and returns to the named roster. Each saved profile must match exactly one pane in that roster. If a profile is missing or ambiguous, adjust the live roster before applying the set. Applying a set leaves the command ready for a separate **Send** action.

From **Roster actions**, choose **Save selection as group…** to start a new group from the shown, checked panes. The editor preselects each available saved profile once, in roster order, and reports how many selected panes lack an available profile. Review the members and name the group before saving.

Use **Saved group actions → Import host list…** to paste a fleet into the SSH group or choose **Open host list file…** to load it from disk. The editor accepts UTF-8 and BOM-marked UTF-16 files. Enter one saved profile name, host, or SSH address per line. Use `#` for comments and put a space before a comment following an `ssh://` address. Numeric groups such as `ops@rack<1,3>-web<03-01,07>.example:2222` expand left to right, preserving zero padding and the order written. A list can expand to 64 entries. [Polysh host syntax](https://github.com/innogames/polysh/blob/master/tests/test_host_syntax.py)

Host-only entries can reuse a unique saved profile or use the default SSH user from the form. New addresses use the authentication selected in the form and the usual host-key prompt. Select **Preview hosts** to see the expanded addresses, saved profile matches, duplicates, and ambiguous entries. Checked targets default to new panes. A matching open connection can be selected by pane, or **Reuse unique matches** can select the single eligible match for each checked entry. Confirm the reviewed choices to use that mix of existing and new SSH panes. Use **Save selection as group…** afterward for targets backed by saved profiles.

Choose **Save checked hosts as group…** in the import preview to keep the checked entries for future use. Enter a group name and review the suggested names for profiles created from one-time addresses. The group and new profiles save together, using the authentication settings from the import. Saving returns to the group view without opening any SSH connections.

Choose **Roster actions → Export host list…** to preview the addresses of the checked panes shown in the roster. Copy the list or save it as UTF-8 text with one `user@host:port` per line. Repeated endpoints appear once. Paste the addresses into **Saved group actions → Import host list…** or pass a hostname or IPv4 list to `polysh --hosts-file=ssh-hosts.txt`. w11term can reimport the bracketed IPv6 entries. Configure authentication and jump hosts in the receiving client. [Polysh hosts-file option](https://github.com/innogames/polysh#options)

Choose **Saved group actions → Export saved group hosts…** to share a saved group before connecting. In a launch review, **Export included hosts…** previews every included profile in saved order, including hosts hidden by the filter. Both actions offer the same address-only clipboard and file export.

Choose **Roster actions → Upload files…** to send local files by SFTP to the checked hosts shown in the roster. For one file, enter the full remote path, including the filename. For several files, enter an existing absolute remote directory. Each file keeps its local name, and the group reports an outcome for each host and file. Existing files are kept, and a collision leaves other files eligible to upload. Review the recipients and choose **Upload to _n_ hosts**. A host that reconnects during review needs a fresh review. The group offers cancellation while uploads are active.

Choose **Roster actions → Compare file…** to check the same absolute path on 2 to 64 checked, visible SSH panes. Review the hosts and choose **Compare on … hosts**. w11term reads up to four hosts at once over SFTP, groups identical UTF-8 files by their exact bytes and shows each host's version and file size. The limit is 256 KiB per regular file. Line endings count. Missing files, unreadable files and replaced connections are listed separately. **Compare again** reads the same path on the reviewed connections. Return to the roster to include a reconnected host. No shell input or local file copies are needed.

For binaries or larger files, select **Compare by SHA-256** before starting. w11term streams each regular file through the existing SFTP channel and calculates its SHA-256 locally, up to 64 MiB per host. Review the total transfer limit before starting. Results group files by size and full digest. You can select the digest text, change the reference host and filter the results. **Compare again** keeps the first digest beside the new one on changed hosts. The hash report retains no file contents.

For two different versions up to 256 KiB each, select **Reference host** and **Compare with**, then choose **Read text differences**. w11term reads only those two files again over SFTP. The viewer opens when both files are UTF-8 and their sizes and SHA-256 digests still match the report. If a file changed, the original results stay visible. Choose **Compare again** to refresh them.

To check a deployment against a known build, paste its 64-digit checksum into **Expected SHA-256** in the results or choose **Choose local file…**. w11term hashes that Windows file once. Changing the expectation checks the captured digests without another SFTP read. The summary and filter separate matches, mismatches and unavailable files. **Compare again** keeps the same expected digest even if the Windows file changes. Pick it again to capture a new digest, or clear the field to return to comparing hosts.

When each host has its own configuration, choose **Compare with saved report…** in the text or SHA-256 results menu. Pick a trusted JSON report from the UI or `ssh-group-file-snapshot`. The remote path and set of SSH addresses must match exactly, with one pane per address. Pane numbers and tab order can change. w11term compares each host with its latest saved size and SHA-256 and displays the saved time in your local time zone.

In a text comparison, filter to **Changed since saved report** and choose **View saved change** to inspect the changed lines. The report contains only fingerprints. The viewer can show the old version when its size and SHA-256 match text already captured in the first check, current check or local reference. When no text matches, the row explains why the old version is unavailable. This lookup never opens a file or contacts a server.

**Changed since saved report** shows confirmed differences. **Unverified against saved report** shows hosts missing either reading. Loading or clearing the baseline uses the files already captured. **Compare again** keeps the baseline alongside the first reading and any expected digest. **Clear saved baseline** removes that comparison. Saving the current report leaves the imported baseline out, so keep both JSON files to repeat the review.

For a local configuration template, choose **Compare with local text file…** from the results dropdown after a text comparison. Select a UTF-8 file up to 256 KiB. **Different from local file** shows just the mismatched hosts, even when every server has the same configuration. Choose a host in **Compare with** and use **View differences** to see the local file on the left and the host’s file on the right. Both are captured copies. Line endings and a UTF-8 byte order mark count.

**Compare again** refreshes the remote files and keeps the same local copy. Choose the template again to load local edits. **Clear local reference** restores the host pair. The full JSON report includes the expected SHA-256 and match results and omits the template name and contents. A reopenable `.w11diff` includes both texts and their labels.

When text versions differ, choose **Reference host** and **Compare with**, then **View differences**. The first two distinct versions are selected initially. Switching the reference to the other selected host reverses the comparison. The viewer uses the captured files, even if a server has changed since the check. You can filter the changed lines, inspect surrounding text, save the full differences or save the two complete files in a reopenable `.w11diff`. Treat that archive as sensitive if either file contains secrets.

After **Compare again**, the version numbers describe the latest files. Each row also shows what changed on that host since the first check. Choose **View change** to compare that host's first and latest file, even after all the hosts agree. Cancelling a refresh keeps the previous report. **Back to host group** clears the captured files from this view.

Use the dropdown beside the summary to show only readable files that differ from the reference, hosts that changed since the first check (including lost or recovered access), or unavailable hosts. Switching the reference updates the list immediately. The filter only changes the rows you see. The summary and **Compare again** still cover all reviewed hosts.

To follow up on a subset, filter the comparison and choose **Select only these … hosts**. Only those panes stay checked. This also clears checks hidden by the original roster filter. The command draft stays in place and nothing is sent. If one of the chosen connections has changed, w11term keeps the selection intact and explains why. Before submitting, **Restore draft** returns to the saved draft, filter and checks.

From the results dropdown, choose **Save full report as JSON…** to record every reviewed host, including rows hidden by a results filter. The file contains the remote path, pane names and addresses, reviewed connection generations, file sizes, SHA-256 digests, version numbers and availability. Text comparisons include the digest of the exact captured UTF-8 bytes. Repeated checks include first and current fingerprints, completion times in the client's time zone and per-host changes. An expected digest, if set, is included with the match result for each readable host. The export omits file contents, raw server errors and the local comparison file path. Treat host details and digests as sensitive.

Capture the same SHA-256 report from a running window with `ssh-group-file-snapshot`. It reads the checked, shown hosts even when another tab is active. [Capture options and limits](CONTROL.md#capture-one-file-across-an-ssh-group)

For a one-step check, run `w11term-cli --pid 12345 check-live-ssh-group-files --window 1 --tab 9 --path /opt/app --local-file .\build\app`. It returns the same verdict and exit codes without creating a snapshot on disk. Both the local build and its file path stay on the client.

Check the saved JSON offline with `w11term-cli check-ssh-group-files`. For example, a deployment job can require two specific hosts and compare every captured file with a Windows build.

```powershell
w11term-cli --pid 12345 ssh-group-file-snapshot --window 1 --tab 9 --path /opt/app --output-file .\ssh-group-files.json
w11term-cli check-ssh-group-files .\ssh-group-files.json --require-path /opt/app --require-address ops@east:22 --require-address ops@west:22 --local-file .\build\app
```

Use `--expected-sha256 HEX` or `--local-file PATH` to supply an independent expectation. Without an explicit expectation or baseline, the offline checker uses the recorded digest when present, or requires every readable file to agree. Repeat `--require-address` to check for specific hosts. Add `--exact-roster` to require exactly those hosts, one pane per address. The live checker verifies this before reading remote files. `--require-unchanged` also requires a readable first capture for each host and checks it against the latest. `--output-file PATH` writes the verdict to a new JSON file.

Use `--baseline prior.json` on either file checker for hosts with intentionally different configurations. Each host must match its own saved file. The live checker requires the exact saved SSH addresses before reading any remote files. [Compare with per-host baselines](CONTROL.md#check-files-against-a-per-host-baseline)

For a rolling deployment, add `--attempts 6 --interval 10` to a live check with a complete baseline or an exact roster and a known build. The CLI stops at the first complete match and reports each attempt in one verdict. [Wait for a rollout](CONTROL.md#wait-for-a-rollout)

Exit 0 means every required check passed. Exit 2 means a difference was found, even if some hosts were unavailable. Exit 1 covers malformed input, a different remote path, or incomplete evidence without a confirmed difference. Inspect `complete` and `missing_addresses` in the verdict for coverage. The offline checker reads only the report and any explicitly chosen local file. It checks internal consistency and cannot authenticate a report or confirm the current state of a server.

Choose **Roster actions → Download files…** to collect files from the checked hosts shown in the roster. Enter one absolute remote file path per line, pick a local parent folder, and review the hosts. w11term skips blank lines and repeated paths. It creates a new `ssh-group-download-*` folder and names each completed file by pane ID and, for a batch of several paths, the path's position among the distinct entries. It includes the original filename where Windows permits it. The report shows each host and remote file, its status, and the local filename if it downloaded. Cancelling discards incomplete downloads and keeps completed files.

Choose **Roster actions → Export group variables…** to set Polysh-compatible environment variables in the checked, shown SSH shells. Review the command for each host and choose POSIX shell or Fish syntax. `POLYSH_NR_SHELLS` is the reviewed host count, `POLYSH_RANK` starts at zero in roster order, `POLYSH_NAME` is the SSH hostname, and `POLYSH_DISPLAY_NAME` is the roster label. Each host needs a fresh prompt. If the reviewed prompts or recipients change, review again. The variables are available to later commands in the same shell and need to be exported again after reconnecting to a fresh shell. [Polysh control commands](https://github.com/innogames/polysh#control-commands)

Under **Settings → Saved commands**, add a name and a one-line command you reuse. In **Command history**, select a completed command and choose **Save as command…** to keep its original text under a name you choose. Search the palette by name or choose **Find saved command…** to search only that library. Use `^status\ check$` for the exact name **Status check** or press **F1** for more examples. Choosing a result inserts its text into the focused, writable direct SSH or local shell. You can edit the line in the shell before pressing Enter. Commands are stored as plain text on this Windows account.

Choose **Panes → Current directory → New tab in current directory** to start another shell in the folder the focused shell reports. The new tab opens at full width and the original pane keeps its running program. To see both shells side by side, choose **Split right in current directory** or **Split below in current directory** from the same menu. All three actions are also available in the command palette and under **Settings → Keyboard**.

From a connected direct SSH pane, choose **Panes → Open on this SSH connection** to open a new tab or split right or below. You can also run **New tab on this SSH connection** from the command palette. Each shell has its own input, output and scrollback and starts in the account's default directory. No working directory report or second login is needed. Closing the original pane leaves the other shells running.

Scripts can use [`w11term-cli open-ssh-shell`](CONTROL.md#panes-and-terminal-input) with the source pane ID and connection generation to open a tab or split in the background. Use `--current-directory` to follow the source shell's reported folder or `--directory "/srv/Team Projects"` to start in a specific remote folder on that login.

If the server refuses the extra channel or the connection drops, the new pane reports the failure. Choose **Restart exited pane** to explicitly start a fresh login.

In **Settings → Keyboard**, assign shortcuts to **New tab on this SSH connection**, **Split right on this SSH connection** and **Split below on this SSH connection**. All three start unassigned. The menu and command palette show the chosen shortcuts.

In a local PowerShell pane, change to a checkout and use either action to start a separate PowerShell process there. The bundled PowerShell integration reports the folder with OSC 7. Existing prompts can also report a drive path with Windows Terminal’s OSC 9;9, for example `ESC ] 9 ; 9 ; "C:\My Projects" BEL`. Both quoted and unquoted paths work with BEL or ST termination. A reported location such as `Env:` clears the previous directory. [Windows Terminal shell integration](https://learn.microsoft.com/en-us/windows/terminal/tutorials/shell-integration)

On an ordinary SSH connection, the actions use the directory reported by the remote shell and open another shell on the same server. w11term recognizes OSC 7 file URIs and the paired OSC 1337 `RemoteHost` and `CurrentDir` reports from iTerm2 shell integration. The iTerm2 report must name the SSH login and host. If you connect through an alias and the shell reports a different hostname, set `iterm2_hostname` in the remote shell to the hostname in your SSH profile. The server must provide a POSIX shell and accept SSH exec requests. [iTerm2 Bash integration](https://iterm2.com/shell_integration/bash)

In a named WSL shell, the same actions open another shell in the distribution using the reported directory. The shell can send an OSC 7 file URI such as `file:///home/dev/my%20project`, or an OSC 9;9 path from `wslpath -w "$PWD"`. For example, follow the Bash or Zsh instructions for reporting the working directory. Duplicate and Reopen start fresh WSL processes using each pane’s saved launch directory. [WSL prompt examples](https://learn.microsoft.com/windows/terminal/tutorials/new-tab-same-directory#bash)

Choose **Panes → Current directory → Copy current directory** to put the focused shell’s reported path on the Windows clipboard as plain text. It works in direct SSH, PowerShell and named WSL panes after they report a directory. WSL paths use Linux syntax, including Windows drives mounted by that distribution. Find the command in the palette or assign it a shortcut under **Settings → Keyboard**.

To return to a project from Windows, choose **Save Windows shortcut for current folder…** in the command palette and save a new `.lnk`. The focused pane must match a saved profile and report a folder on that host. Direct SSH and named WSL shells use absolute Linux paths. PowerShell uses a local drive path. Double-click the shortcut to start a fresh shell in that folder. The link includes the path and leaves your profile’s starting directory unchanged.

To keep the project in the profile list, choose **Duplicate profile in current folder…** in the command palette. Give the copy a name, review the starting folder and choose **Save copy**. SSH uses **Remote starting directory** under **Connection settings**, PowerShell uses **Starting directory** and a named WSL shell uses its `--cd` argument. The original profile and running shell stay as they were.

Choose **Panes → Current directory → Open current folder in File Explorer**, or search for it in the command palette, to browse the folder reported by the focused PowerShell or named WSL shell. For Linux paths, Explorer opens the folder through that distribution’s Windows share. The action becomes available after the shell reports a supported directory. [WSL file access from Windows](https://learn.microsoft.com/en-us/windows/dev-environment/wsl-interop#access-linux-files-from-windows)

In a direct SSH or named WSL pane, choose the setup for your shell under **More → Panes → Shell integration** or in the command palette. Use **Copy Bash directory setup** for Bash 5.1 or later, **Copy Zsh directory setup** for Zsh, or **Copy Fish directory setup** for Fish. Paste the setup into your shell prompt and press Enter. The Fish setup replaces Fish’s stock directory reporter so the path works when the SSH alias and shell hostname differ. For future sessions, add the setup to your shell startup file, such as `.bashrc`, `.zshrc` or `~/.config/fish/config.fish`. [Bash prompt hooks](https://www.gnu.org/software/bash/manual/html_node/Bash-Variables.html#index-PROMPT_005fCOMMAND) · [Zsh prompt hooks](https://zsh.sourceforge.io/Doc/Release/User-Contributions.html#Manipulating-Hook-Functions) · [Fish prompt events](https://fishshell.com/docs/current/language.html#event-handlers)

Choose **Copy Bash shell integration**, **Copy Zsh shell integration**, or **Copy Fish shell integration** for directory reporting, prompt navigation, command history and command completion alerts together. Paste the setup into the matching interactive shell and press Enter. For future sessions, add it after your theme in `.bashrc`, `.zshrc`, or `~/.config/fish/config.fish`. Bash 5.1 or later uses `PS0` and `PROMPT_COMMAND` with the default `promptvars` option. Its command history uses the text displayed by the shell. Zsh requires the default `PROMPT_PERCENT` setting. Fish uses its built-in markers when available and installs event hooks otherwise. If your theme or another plugin already emits semantic markers, choose the directory-only setup for that shell. [Bash interactive behavior](https://www.gnu.org/software/bash/manual/html_node/Interactive-Shell-Behavior.html) · [Zsh prompt expansion](https://zsh.sourceforge.io/Doc/Release/Prompt-Expansion.html) · [Fish prompt markers](https://fishshell.com/docs/current/language.html#feature-flags) · [OSC 133 markers](https://learn.microsoft.com/en-us/windows/terminal/tutorials/shell-integration)

When **Command history** is empty on SSH or WSL, use **Review script…** to read the built-in Bash, Zsh or Fish setup for this session. **Copy and return to pane** copies that exact script and selects the original pane. Nothing is pasted or run automatically. **Back to setup** leaves the clipboard untouched. **Copy shell integration** still offers direct copies for all three shells.

On a writable SSH connection without dotfile sync, the script viewer also offers **Review Bash startup files…** (or Zsh or Fish). It opens a one-time comparison for the shell on screen, using the verified login without changing a saved profile. Check the diff and choose **Apply reviewed dotfiles** if you want this setup in future shells. If the profile already syncs dotfiles, use **Back to setup → Set up for this SSH profile…** to update its bundle.

Paste at an empty prompt in the matching shell with bracketed paste enabled, then press Enter. Without bracketed paste, a multiline paste can run immediately. Run `echo marker-test` and check that the command appears. History starts with new commands.

The empty page shows what the current shell has reported. **Prompt markers received** means the shell has marked both its prompt and the start of input. Try a command before changing setup. **Command start received** means the shell has begun reporting a command, but no completed entry is available yet. A prompt matched by a regular expression alone cannot populate history. When the first command is captured, the page switches to the command list automatically.

For a connected SSH tab opened from a saved profile, **Set up for this SSH profile…** opens its **SSH dotfiles** section. The shortcut checks that the profile and connection still match, leaves unfinished edits alone, and uses the original SSH pane for the home lookup. Opening setup does not write files. You can also go to **Settings → Edit profile → SSH dotfiles**.

On an unsaved direct SSH connection, choose **Set up on this SSH account…**. Pick your shell or choose **Check login shell** to suggest the Linux account default. You can change the selection before review. Select **Review Bash integration…**, **Review Zsh integration…**, or **Review Fish integration…**. This prepares the built-in script locally and checks the connected account in one step. If w11term already manages the prompt, review keeps its verified environment and prompt text and adds or updates the shell hooks. Check the changes before choosing **Apply reviewed dotfiles**. Use **Open fresh SSH shell** to try them on the same login. The existing pane stays open, and your saved profiles stay unchanged.

In the full profile editor, **Check login shell** also works with a matching writable SSH login and no bundle selected. In both editors, **Review on SSH…** keeps existing managed settings when adding the built-in integration. Choose **Save installed bundle…** after applying to keep those settings together with the new hooks for future logins. This optional step selects a new, verified Windows JSON file in the draft. Choose a private location since the file may contain secrets in plain text. Login sync still needs separate approval. Approving the script alone asks before replacing the managed settings on login.

After installing the built-in integration, choose **Open fresh SSH shell**. The new tab shows when it receives prompt markers. Run `echo marker-test` or your next command. **Command history is working** means that the terminal recorded a completed command with readable command text. Choose **View history** to see it or dismiss the check with **×**. The check sends no keystrokes.

Keep the source SSH tab open. With no bundle selected, choose your shell and **Set up Bash integration** (or Zsh or Fish). This prepares a local bundle and fills the server key and home from the matching connection. For any bundle, choose **Review on SSH…** to fill missing account details from the verified login and inspect startup file changes beside the draft. **Apply reviewed dotfiles** installs them for new shells on this account without saving the profile or typing in the current shell. To try the account’s default shell immediately, choose **Open fresh SSH shell**. That new tab uses the same login and skips saved profile setup. For ongoing sync, choose **Back to profile**, **Approve dotfiles sync**, save and reconnect. Run `echo marker-test` again. If you already have a bundle, choose **Revise… → Add shell setup** to keep your other settings.

Shells that already emit VS Code’s **OSC 633** markers can use the same prompt navigation, command history and directory actions. w11term reads the shell’s reported command line, exit status and working directory. The directory is resolved using the pane’s configured SSH, PowerShell or WSL backend. [VS Code shell integration sequences](https://code.visualstudio.com/docs/terminal/shell-integration#_supported-escape-sequences)

Saving the workspace remembers the starting directory of the new tab or split. Its next launch opens a shell there.

Windows PowerShell 5.1 can treat square brackets in its starting directory as a wildcard. For those paths, w11term restores the literal directory if PowerShell opens at `$PSHOME` or a matching sibling. A profile that intentionally selects that same fallback directory will also start in the requested folder.

Click a pane to focus it, drag a divider to resize, or zoom one pane and restore the layout when finished. `Alt+Shift+Arrow` moves the nearest divider on that axis by five percent of its span. Hold the chord to keep moving it. The same resize actions appear under **Panes → Focus and resize**, and saving a workspace keeps its divider positions. The control CLI keeps targeting the same pane as focus and layout change.

**Panes → Focus previous pane** returns to the last terminal pane you used in this window, including a pane in another tab. Invoke it again to switch back. For example, you can alternate between an SSH editor and a PowerShell build. From Settings, the action returns to the terminal you just left. Find it in the command palette or assign a shortcut under **Settings → Keyboard**. In split tabs it lives under **Panes → Focus and resize**.

Choose **More → Tabs → Pin tab** or use the command palette to keep a terminal tab on the left of the strip. A pushpin marks the tab and its close button disappears. **Close tab** and **Close pane** leave it open when the action would close the whole tab. You can still close an individual split, move the live tab to another window, or close the window itself. Choose **Unpin tab** to restore the tab’s close button. Saved workspaces remember pins.

Right-click a tab header to rename it, set its color, pin or unpin it, duplicate its layout, or close it. Rename, color, pin and close can operate on a background tab while your current pane stays selected. Duplicating opens and selects the new tab.

Assign **Rename tab…**, **Rename focused pane…**, or **Rename window…** under **Settings → Keyboard**. All three start unassigned. Tab and pane shortcuts apply to terminals. The window shortcut also works from utility tabs. Choose **Use default** in the rename dialog to clear a custom name.

Choose **Close tabs to the left**, **Close tabs to the right** or **Close other tabs** from the More menu or command palette to close tabs around your selection. From a tab's right-click menu, these commands use the clicked tab. All pinned tabs stay open. Focus stays on the selected tab if it survives and moves to the clicked tab if the selection closes. Closed terminal layouts enter the usual reopen history, with the rightmost eligible tab reopening first.

If a bulk close includes a profile editor, a Quick Connect form, an unsaved workspace layout or an unsaved SFTP draft, w11term asks before closing it. **Keep editors** preserves each affected tab and all its panes, even when the Files drawer is closed or another split is focused. Only the other targeted tabs close. **Cancel** keeps everything open. Confirming the full count discards these drafts, which cannot be reopened from terminal history.

**Close pane** checks the selected pane for unsaved SFTP work. **Close tab** checks every pane in the tab, including hidden splits. Closing a window checks every tab in that window, including pinned tabs.

Closing a tab or window also checks for changes to SSH and local shell profiles, including unfinished jump hosts, forwarding fields and profile copies. Quick Connect protects entered details, even an unfinished SSH command. Blank and unchanged forms close immediately. A form’s own **Cancel** button discards it directly. Closing a workspace editor with unsaved tab or pane changes offers **Resume draft**. Reopening Workspaces also preserves these edits.

Use **Find unsaved drafts…** in the command palette to check this window for pending files, SSH and local profile edits, workspace layouts and Quick Connect forms. You can pin the finder or assign it a shortcut in **Settings → Keyboard** (`find_unsaved_drafts`, unbound by default). Individual results stay out of pins and recent commands. Search by filename, profile, form, tab or pane number. Quick Connect results show the tab number and omit the address and key paths. Search for `workspace` to resume layout edits. The result shows the tab number and keeps command text and connection details private.

When closing with one draft, **Resume draft** cancels the close and returns directly to its editor. With several, **Find drafts** lists just the files and forms that would be lost. Enter resumes the selected draft and Esc returns to your current tab. Both keep all panes open.

**Cancel** keeps your current pane selected. **Discard and close** closes without saving. If an editor dialog is open, finish or close that dialog first. The CLI `close-pane` command returns an error for an unsaved SFTP draft and leaves keyboard focus alone. Drafts are held in memory and cannot survive a forced process exit.

Choose **More → Tabs → Duplicate tab layout** to open a fresh copy near the current tab. It keeps the tab name, pane arrangement, divider positions, focused pane, zoom and read-only input locks. Each SSH pane makes an independent login, and each local shell starts a new process. The original tab keeps its jobs and scrollback. A configured local or SSH starting directory carries over. Copies start unpinned. You can assign **Duplicate tab layout** a shortcut in Settings.

Choose **Duplicate tab layout in new window** from **More**, the tab’s context menu, or the command palette to open the same fresh copy in a separate window. The source tab stays in place. This action has its own optional shortcut in **Settings → Keyboard**.

If you close a terminal tab by accident, choose **More → Tabs → Reopen last closed tab layout** in the same window. The tab returns to its former position with its name, splits, focus, zoom and input locks. SSH panes log in again and local shells start new processes with empty scrollback. Each window remembers up to ten eligible layouts. Repeat the action to reopen them from newest to oldest. Closing Settings or a tab that runs a startup command, durable session or game attachment leaves that history intact. The action also appears in the command palette and can be assigned a shortcut in **Settings → Keyboard**.

Choose **More → Find → Recently closed tabs…** to reopen a specific layout from that history. Search by tab title, pane name, profile, SSH address, or former tab position. Names accept abbreviations and the command palette's search operators. For example, `^tab\ 1$ oprtns !scratch` finds an Operations layout that was in the first tab and excludes Scratch. Press **F1** or choose **?** for syntax help. Equally ranked results appear newest first and show the former tab position and pane count. Enter reopens the selected layout. Escape keeps your current tab. The picker is also available from the command palette and **Settings → Keyboard**.

In **Recently closed tabs…**, choose **Reopen in new window** or press **Ctrl+Enter** to restore the selected layout in its own window. The layout stays in history until the new window opens successfully.

Choose **More → Tabs → Reopen last closed pane** to recover an ordinary SSH or local shell you closed from a split. Each window remembers up to ten panes separately from closed tabs. Repeat the action to rebuild nested splits, newest first. If you also closed their tab, reopen the tab layout in the same window first.

Each reopened pane starts a fresh shell with its name, text size and input lock. Surviving panes keep running. If the original split position or its neighbors have changed, the shell opens in its own tab. The action is also available in the command palette and **Settings → Keyboard**.

To pick an older pane, run **Recently closed panes…** from the command palette or assign it a shortcut in **Settings → Keyboard**. Search by pane name, tab title, profile or SSH address. Each result shows the original side of the split. Press **F1** for search syntax, **Enter** to reopen the selection or **Esc** to leave the history unchanged.

Choose **Reopen in new tab** or press **Ctrl+Enter** to give the selected pane its own tab and leave the current splits alone. A **New tab** marker in the results means the original split is unavailable, so plain **Enter** will also open a new tab.

In either **Recently closed panes…** or **Recently closed tabs…**, select an entry and choose **Remove from history** (trash icon) or press **Ctrl+Shift+Delete**. This removes just that entry from the window's reopen history. Live shells, saved profiles and workspaces stay unchanged. Plain **Delete** still edits the search text.

Duplication works with ordinary SSH and interactive local shell launches. The menu explains when a workspace startup command, durable viewer, RustMUSH player session or local command makes a tab ineligible. If a profile has been edited or removed, the duplicate still uses the original pane’s connection settings.

Choose **More → Panes → Move and swap → Move tab to new window** to move the whole terminal tab, including every split, to another native window. The tab keeps its title, focused pane, split proportions and zoom. Each SSH channel and local shell keeps running with its scrollback. The last tab leaving a window closes that window after the destination takes ownership. Both windows share a process and control pipe. Use the pane’s `window_id` in `w11term-cli list` to find its current window.

Choose **More → Window → Move all terminal tabs to another window** and select a window in the same instance. The command palette also lists each destination. The existing sessions, split layouts, and tab order within the pinned and unpinned sections move together. The source window keeps utility tabs such as Settings and closes if the move empties it.

Use **More → Panes → Move and swap → Move tab to existing window** to move the live tab back into another window in the same process. Choose a destination by its window ID and active tab title. The moved tab joins the end of the destination’s tab strip and becomes selected. The command palette also lists the available destinations.

Both move commands are also on the tab header’s right-click menu. Moving a background tab keeps the source window’s current tab selected.

To monitor an SSH or local shell, choose **More → Panes → Input → Enable read-only pane input** or search for **read-only** in the command palette. The pane’s status line and picker entry show **Read-only**, and `w11term-cli list` reports `read_only: true`. Typing, IME commits, paste, and application mouse input are blocked. A control-pipe write gets a read-only error. Output, terminal query replies, resizing, selection, copying, and scrollback search continue. Use **Disable read-only pane input** to resume typing. The lock follows the live pane when it moves. Newly opened panes start unlocked. Closing panes and SFTP file operations are still available.

To trade places with a neighboring pane in the same tab, choose **More → Panes → Move and swap → Swap pane left**, **right**, **up**, or **down**. Focus follows your shell. Both panes keep their sessions and IDs, and the dividers stay in place. When two panes share an edge with yours, the action uses the same neighbor as directional focus. Unzoom to swap panes. All four actions are searchable in the command palette and can be assigned shortcuts under **Settings → Keyboard**.

In a split tab, the **Pane layout** toolbar menu offers **Zoom pane**. It becomes **Restore panes** while the focused pane is zoomed. All of these actions are also in the command palette.

Use **Pane layout → Pane text size** or search the command palette for **Increase pane text size** or **Decrease pane text size** to change the focused pane's font size. It follows the pane between tabs and windows and applies to previews and PNG captures. Saved workspaces, duplicated tabs, and reopened panes and tabs keep explicit adjustments. **Reset pane text size** uses the profile or window default again.

Choose **Pane layout → Rotate split** to turn the divider next to the focused pane. Side-by-side panes become stacked, with the left pane on top. Rotate again to restore the original arrangement. In a nested layout this changes only the focused pane’s immediate split and preserves both branches, their proportions and running sessions. The action is available when the split is visible and the panes fit in the new orientation. You can assign it a shortcut under **Settings → Keyboard**.

Choose **Pane layout → Balance panes** to even out the rows and columns in the current tab. For example, splitting the right half of a tab again creates three columns of different widths. **Balance panes** gives each about a third of the available width. It accounts for the dividers and each pane’s minimum size, and keeps your focused pane, running shells and split arrangement. You can also run it from the command palette or assign a shortcut under **Settings → Keyboard**.

Use **Pane layout → Arrange panes** to turn a live tab into equal **Columns**, **Rows** or a **Grid**. The grid is available for three or more panes and fills each row from left to right in pane order. Each shell stays connected, the focused pane keeps focus, and applications get their new terminal dimensions. Restore zoomed panes first. An arrangement is unavailable if it already matches the tab or the panes cannot fit. You can also find the three actions in the command palette and assign shortcuts under **Settings → Keyboard**.

Choose **Pane layout → Arrange panes → Apply pane layout…** to preview a split. **Main pane on left** gives the focused shell 60% of the width and stacks the other panes on the right. **Main pane on top** gives it 60% of the height with the others side by side below. The other panes keep their relative order. Type `is:preset` to see just these options. Press **Enter** to apply or **Esc** to cancel. The picker is also available from the command palette and **Settings → Keyboard**.

To reuse a custom split, search the same picker by tab title or workspace name. It shows other tabs in this window and saved workspace tabs with the same number of panes. Start with `is:open` or `is:saved` to narrow the results. For example, `is:open Ops left` finds an open Ops tab with a left/right split at the top level. Each diagram shows the split and the percentage describes the first divider.

Only the divider directions and proportions change. Live panes fill the layout in their current order, visiting the left or upper branch first at each split. The current shell keeps focus. The source tab stays as it was, even if zoomed. If its split changes or the tab moves while you are choosing, reopen the picker. Saved profiles, commands, directories, fonts and names stay out of the running tab. Even a tab with a missing profile can supply the layout. If the layout needs more room, enlarge the window and try again.

To get back a hand-sized split, choose **Pane layout → Arrange panes → Undo pane layout**. **Redo pane layout** reapplies it. Both commands are in the palette and can be assigned shortcuts in **Settings → Keyboard**. Neither has a default binding.

Each live tab keeps its last 32 layout edits, including divider resizes, swaps, rotations, balancing and presets. Dragging a divider counts as one edit. Undo restores the pane positions and proportions while keeping the current shell focused. If a previous layout would be too small, enlarge the window or reduce the font size and try again. Unzoom a zoomed tab first.

Moving the whole tab to another window keeps its history. Adding, closing or moving individual panes between tabs clears the affected history. A new edit after undo clears redo. Duplicated, reopened and saved workspaces start with the layout they open with and an empty history.

Choose **More → Panes → Move and swap → Move pane to new window** to give the focused pane in a split its own native window. The moved shell keeps its session, scrollback and pane ID. The other panes stay in their original tab. The action is also available from the command palette and can be assigned a shortcut under **Settings → Keyboard**.

To move a running shell beside one in another tab, choose **More → Panes → Move and swap → Move pane to existing tab…**. Search by title, profile or SSH address and press Enter or click the destination. The picker includes other windows in the same w11term instance and supports abbreviations and search operators. Try `Window 2 ^build !logs` or press **F1** for examples. Press an arrow key or choose **Move left**, **Move right**, **Move above** or **Move below**. Escape cancels at either step. The moved pane keeps focus, scrollback and its control ID. SSH channels and local processes keep running. Moving the last pane closes its source tab and closes the source window if it is empty. You can assign a shortcut in Keyboard settings.

By default, a tab shows its focused pane’s label. Turn on **Settings → Use application titles for tabs** to let a shell or editor name its tab. For example, when Vim saves the shell title, sets its own and restores the original on exit, the tab header follows each change. Switching between split panes shows the focused pane’s title. The window title and tab switcher follow the same setting.

Hover over a tab to see its full title and connection details. SSH panes show the login, host and port used to open the pane. Local panes show the executable name or WSL distribution. A custom title still leaves the saved profile visible in the tooltip. Split tabs list the last focused pane first, then up to three more panes in layout order. The numbers match the pane IDs in `w11term-cli list`.

Choose **More → Tabs → Rename tab…** to give a group of panes a name such as `Production logs`. That name takes precedence across the tab strip, window title, tab switcher and pane picker. Saving a workspace keeps the name. Choose **Use default** to let the focused pane supply the label again. The control pipe’s `list` reply includes the optional explicit `tab_title` alongside each pane’s own `label` and terminal `title`.

Choose **Pane layout → Rename focused pane…** to tell two shells on the same host apart. You can also use the command palette. For example, name one `Deploy` and the other `Logs`, then type either name in the pane picker. You can still search by the shell’s title, profile or SSH address. Your pane name follows the shell when you move it and is saved with its workspace. An unnamed tab shows its focused pane’s custom name, even when application titles are enabled. **Use default** restores the usual label for that pane.

Choose **+ → Windows PowerShell · Local** to start a local shell or **More → Panes → Split right with profile** to put it beside an SSH session. PowerShell 7 appears separately when installed. Under **Settings → New local shell profile…**, choose an executable, its arguments and an optional starting directory. Each argument is a separate value, so paths with spaces need no extra quoting. The same profiles work with `--profile`, `--tab` and `w11term-cli open --profile`.

Use the folder icons beside **Executable** and **Starting directory** to browse from the current paths. Relative folders start beside the profiles file. Choosing a path updates only the draft.

The local profile editor keeps **Save profile** and **Cancel** in view as you scroll. The footer shows which required field is missing. Expand **Terminal and appearance** to change scrollback, color scheme, text size or tab color. Cancel discards the draft.

Installed Windows Subsystem for Linux distributions appear as **WSL: <distribution>** local profiles. Open them from **+**, split with them from the pane menu or command palette, or save them in a workspace. Each starts in the distribution user's home directory. w11term reads the current user's registrations when it loads the profile catalog and leaves Docker Desktop and Rancher Desktop helper distributions out of the menu. [WSL launch options](https://learn.microsoft.com/windows/wsl/basic-commands)

Drop files or folders from Explorer onto an interactive PowerShell or named WSL pane to insert their paths as quoted arguments. A drop focuses the pane and leaves the command ready for you to edit or submit. WSL uses the selected distribution’s `wslpath` for Windows drive paths and accepts Explorer paths inside that distribution. To upload a file over SSH, drop it on the SFTP file drawer. [WSL path translation](https://learn.microsoft.com/windows/dev-environment/wsl-interop#path-translation)

For current-directory splits, command history and completion alerts in an interactive local PowerShell, choose **Settings → Edit…** for that profile, check **Enable PowerShell integration**, save, and open a fresh pane. The setting defaults to off. It works with Windows PowerShell and PowerShell 7 and can also be set with `"powershell_integration": true` on a local profile. The bundled `shell-integration.ps1` runs under the shell’s normal script policy, wraps its existing prompt and PSReadLine reader for that process, and leaves the profile file and keyboard bindings alone. The checkbox is available for interactive launches with supported startup switches. Profiles that run a script or a command keep their configured invocation.

History shows 0 for success and the native exit code when PowerShell supplies a changed, nonzero `$LASTEXITCODE`. A failed cmdlet and a native program that repeats the preceding nonzero code can look identical to the shell hook. History reports 1 for that case. The hook preserves the shell’s own `$?` and `$LASTEXITCODE` values.

Saved workspaces record the local executable, arguments and directory. Opening the workspace launches a fresh process in that directory. Closing the pane terminates its local process tree. Remote SSH panes keep their own shell, input stream and SFTP connection.

On an SSH pane, open **SFTP files** from the title bar or **More → Panes**. The drawer keeps Back, Forward, Up, Refresh, Find, Upload, and Download available above the file list. Select a directory and choose **Open folder**, or select a file and choose **Download…**. **More folder actions** opens bookmarks, folder creation and upload, and folder reports. You can also drag files and folders together from Explorer onto the drawer to upload them into the displayed directory. The footer shows confirmed bytes and cancellation during a transfer. Transfers stay attached to the originating pane when you switch tabs.

Select a row and open **Selected entry actions** beside Download for commands such as Properties, Preview, Rename, and Delete. File type and the current selection determine which commands are available. The Open folder button sits beside the path.

The **Sort files** dropdown below the list shows the current sort. Expand **File options** for shell-directory following, overwrite, and timestamp or atomic upload preferences. The collapsed header shows when following or overwriting is on.

Choose **More folder actions → Filesystem space…** to check the filesystem containing the displayed remote folder. The report shows total and used capacity, space available to unprivileged users, any reserved free space, and the server’s read-only flag when set. **Refresh space** reads a new snapshot over the same SSH connection. The server must support the OpenSSH `statvfs` extension. [OpenSSH filesystem statistics](https://github.com/openssh/openssh-portable/blob/V_10_2_P1/PROTOCOL#L2206-L2262)

Choose **More folder actions → Folder contents…** to total the reported lengths of regular files in the displayed folder and its subfolders. The scan reads SFTP metadata and skips symbolic links. Sparse files count by their logical length, and each hard-linked name counts separately. The scan reports missing sizes and unreadable folders, and labels the total partial if it skips unmeasurable entries or reaches the existing scan bounds of 128 folders, 16,384 entries, or 24 nested levels. **Stop scan** keeps the partial totals, and **Measure again** starts a fresh scan.

Choose **Select entries…** to mark files or folders across pages, sorts, and filters. **Mark all matches** adds every file and folder that matches the current filter across all pages. The drawer shows how many existing marks are outside the filter. **Clear marks** clears the whole selection. **Download marked** saves the selected entries to a local folder. An existing destination, transfer error, or cancellation stops the batch and keeps items already saved. **Move marked entries…** moves them to another folder on the same SSH connection. The drawer refreshes the source listing and keeps untouched entries marked. Use **Stop after current move** to skip the remaining queued moves.

Enable **Preserve modification times** in the SFTP drawer to keep the server’s reported modification times on downloaded files and folders. This covers search results, batches, and verified or resumed downloads. Entries without a reported time keep their local write time. Scripts can select the same behavior with `--preserve-mtime`. [SFTP control commands](CONTROL.md#run-sftp-operations)

If a drawer transfer finishes while another pane is active or the drawer is closed, the **Attention inbox** gets one result for the transfer or batch. Select the result to open the originating pane’s SFTP drawer.

Open **SFTP transfers** from the More menu or command palette to see active drawer uploads and downloads across the current window. The tab shows the current item and byte progress for each transfer. Cancel a transfer from the list or use **Open SFTP drawer** to visit its pane.

**Recent transfers** keeps the last 20 results in that window, newest first. Each result shows its outcome and the original transfer message. Closing an SSH pane keeps its recent results, including any Explorer action for a saved file or folder. Closing the window clears this history.

Expand **Transfer item details** to see what happened to each attempted upload or download at the top level. The details show selectable Windows and remote paths, the item outcome, and any byte count reported by the transfer. A folder is one item. Large batches show the first 64 completed items and always include the item that stopped the batch, if any. The report counts any remaining items that never started.

For a completed item, **Show remote entry** returns to the originating pane and selects its current path in the SFTP drawer while the original pane and SSH connection are available. **Show in File Explorer** beside a completed batch download selects that exact saved item. **Open download folder** still opens the batch’s destination folder.

Choose **Save as JSON…** beside **Recent transfers** to save the current window’s displayed results, newest first. The versioned report includes transfer IDs and finish times, SSH accounts and addresses, Windows and remote paths, outcomes, saved download locations, and the available item details. It captures the history when you choose Save and remains readable after the panes close.

Scripts can list, cancel, and wait for drawer transfers with `w11term-cli sftp list-transfers`, `cancel-transfer`, and `wait-transfer`. [SFTP control commands](CONTROL.md#control-drawer-transfers)

After a file or folder is saved, choose **Show download in File Explorer** in the drawer or beside its inbox result to select it. Use **Open download folder** for a batch that saved at least one item. Each inbox result keeps its own destination so you can find earlier downloads.

For a saved SSH profile, open **More folder actions → Default download folder → Choose default download folder…** and select a folder on a local Windows drive. File, directory, and marked-item download dialogs for that profile open in the chosen folder, including downloads from search results. You still choose the destination for every transfer. Select **Use Windows default folder** to clear the preference. Windows also uses its usual starting folder if the saved folder is unavailable.

Use **More folder actions → Default upload folder** to choose a separate starting point for file and folder upload pickers. Pick the source items in each dialog. Each submenu can open its saved folder in File Explorer, and **Use Windows default upload folder** clears the upload preference.

Select a regular file and choose **Preview text…** to read it over the pane’s existing SSH connection. You can select and copy text from the preview. It accepts UTF-8 files up to 256 KiB, including empty files. The top row groups **Edit**, **Snapshot**, **Dotfiles** and **Local diff…**. **Dotfiles** opens eligible source text in the saved profile’s dotfiles editor. **Close preview** returns to the listing.

**Find in preview** searches the captured text without another SFTP request. Type a case-insensitive literal and use **Enter** or **Shift+Enter** to move between matching lines. Type `:42` to go to line 42, or `::443` to find the literal text `:443`. Clear the field to return to the original diagnostic, folder search match or full file.

Choose **Copy location** beside the selected line to copy the remote path and line number, such as `/srv/app/src/main.rs:42`. This works for diagnostics, line jumps and search matches. The clipboard receives just the location.

**Find recent SFTP file…** searches the last 32 successful text and image previews in the current SSH pane. Filter by filename or folder, then press **Enter** to read the current remote file and return to the last selected line when available. Closing Files keeps the recent list in memory. Reconnecting or closing the pane clears the history.

In either recent file or recent log search, press **F4** or choose **Show in Files** to list the containing directory and select the entry. This works for pinned paths too. It reads the directory listing without downloading the file or starting a log viewer.

Press **Ctrl+Shift+C** or click **Copy selected remote path** in recent file, recent log, visited folder or SFTP bookmark search. This copies the literal absolute path as plain text and keeps the picker open. Line numbers, pin labels and shell quoting stay out of the clipboard. **Ctrl+C** copies selected text in the search field.

On a saved SSH profile, choose **Pin file to profile** or press **Ctrl+Enter** in that picker. Pins appear first and keep the line selected when you pinned the file. Opening a pin reads the current remote file. **Unpin file** or **Ctrl+Enter** removes a pin even if the file has disappeared. Each profile can store up to 64 pins per verified SSH destination. Pins store the remote path, preview type and optional line number in `profiles.json`. File contents and searches stay out of the pin. A different host key, account, port or host-key alias has its own list.

Markdown files add **Source** and **Preview**. Both use the same captured file, and **Edit** opens the source text. Preview formats headings, lists, tables, and fenced code. Click the displayed HTTP or HTTPS address to follow a link. Image alt text and embedded HTML are displayed as text.

From **Edit**, choose **Open in VS Code** to open a local working copy of an existing remote text file. If you opened a diagnostic or selected a file search match, the first handoff uses [VS Code’s Go to Line option](https://code.visualstudio.com/docs/configure/command-line) to jump to that line. Editing the text or refreshing the remote version first drops the jump. Save in VS Code, then choose **Review saved changes** to compare the proposed upload with the captured remote text. **Upload reviewed changes** sends that reviewed snapshot after checking for remote edits. **Use in editor** brings the reviewed draft into the built-in editor. The handoff uses the standard Windows VS Code installation locations or a Code.exe on PATH and is available when w11term runs without administrator rights.

Remote `.code-workspace` files open as local text copies. Uploads use the original SSH filename. For an older working copy with the original extension, choose **Edit copy → Save as text copy** before opening it in VS Code.

To resume after closing w11term, reopen the same remote file in **Edit** and choose **Recover VS Code copy…**. Pick from the registered copies for that file, ordered by modification time in the Windows time zone. Selecting a copy shows its local path. Choose **Review copy** when the authenticated SSH destination, remote path, and original remote bytes match.

If you only remember the host, open **Files → More folder actions → Saved VS Code copies…**. The list groups new handoffs by remote file for the current authenticated SSH destination and shows the most recently modified copies first. From the filter, press **Tab** to reach the paths and use **Up** and **Down** to select one. Tab to **Local copies…** or **Open remote file…** and press **Enter** to review its local versions or open the current remote text. Earlier handoffs without an index entry are still available from **Recover VS Code copy…** on the remote file.

Use **Filter saved file paths** to search the loaded index, including entries beyond the first 64 results. For example, `^/etc dply !archive` finds saved files whose names match `dply` under `/etc` and excludes archive paths. Returning from **Local copies…** keeps the filter.

From a connected SSH pane, choose **Find saved SFTP copies…** in the command palette to open the picker before browsing any remote directory. The path filter is ready for typing when the picker opens.

Choose **Recover SFTP copies offline…** in the command palette to search indexed working copies after a restart, including from a local PowerShell pane. Search by remote path or saved SSH destination, then review a version, reopen it in VS Code, or export it with **Save as…**. Older indexed copies with no saved host identity appear under **Unknown SSH destination**. Opening the connected picker for that destination supplies the identity for future offline searches.

If the remote file was removed, renamed, or has become unreadable, choose **Local copies…** beside that file. Pick a saved version by its Windows-local modification time and size to see its changes against the SSH file captured at handoff. The review supports UTF-8 files up to 256 KiB and shows changes to the BOM and line endings.

When several versions exist, use **Compare against** to choose a different saved copy as the baseline. Removed lines come from that baseline and added lines come from the selected version. Switch back to **Original SSH file** to see the changes since handoff. This comparison is also available in offline recovery.

After saving in VS Code, choose **Refresh review** to load the latest bytes of the selected copy and any comparison copy. A failed refresh keeps the previous review visible.

Choose **Merge these copies…** when both were made from the same captured SSH original. The merge uses the two snapshots shown in the comparison. Independent line edits combine automatically. For overlaps, choose the selected or comparison copy for each conflict and review the result. **Save merged copy** creates a third working copy in the library, using the original file's BOM and line-ending format. Both source copies stay available.

Choose **Edit copy…** to make a change in w11term, including in offline recovery. **Save as new copy** adds another version to the library and opens its review. The editor preserves the selected copy's UTF-8 BOM and line endings and asks before discarding unsaved edits from the picker.

Choose **Version actions → Name version…** to give a saved copy a name such as “Before deploy.” The name appears beside its timestamp and size in the local library and the comparison chooser. Save a blank name to clear it. Select **Named versions** under **Saved copy view** to search by version name, remote path, or SSH destination. Choose **Review version…** to open the exact copy.

Choose **Version actions → Import local version…** from an active copy to bring in an existing Windows text file, even offline. The new version inherits the selected copy's captured SSH original. From the connected editor, **Recover VS Code copy… → Import local version…** uses the remote text currently open in the editor as the original and works before any saved copies exist. Both paths accept UTF-8 text up to 256 KiB, preserve the file's BOM and line endings, and open the new draft for review. When connected, review the draft on SSH and approve the upload to apply it.

Choose **Version actions → Archive version** from a local review to take that version out of the active lists. Select **Archived versions** under **Saved copy view** to find it by name, path, or SSH destination. You can review and export archived copies offline. Choose **Version actions → Return to active copies** to use a version for editing, comparison, or SSH review again. Archiving preserves the local file, its name, and the captured original.

To permanently remove an archived version, open its review and choose **Version actions → Delete archived version…**, then confirm **Delete archived version**. This removes the Windows copy and its captured original and deployment record. If the working folder contains other files, move them to a separate folder before retrying.

Choose **Open in VS Code** or **Save as…** from the selected version. Export copies the exact saved bytes to a new Windows file, keeps existing destinations intact, and applies the same Windows security marking as an SFTP download. The local review, open, and export actions work when the original remote file is unavailable.

Choose **Review on SSH…** from the connected picker to compare the selected snapshot with that file's current SSH contents. If the file changed since handoff, independent edits merge against the captured original and overlaps open the conflict resolver. **Upload reviewed changes** checks the live file again before replacing it.

**Close editor** and **Resume draft** preserve the exact SSH review for later approval. From any tab in the same window, search the command palette for **Resume SFTP draft**, a filename, profile or pane number. Choose a result to reopen the editor in its original pane. These entries disappear when the draft is gone and stay out of pinned and recent commands.

Choose **Save review locally** to register a separate SFTP version containing the reviewed bytes and the SSH file used as its baseline. It appears in the saved-copy library after a restart. A review resumed after reconnecting can still be saved under its original SSH destination.

Check **Keep deployed version** before choosing **Upload reviewed changes** to save the reviewed bytes and their SSH baseline on Windows before sending them. The copy appears in **Saved copy view → Deployed versions** after SSH acknowledges the upload. If the upload fails, the local draft stays in **Saved files**. Review or export the deployed snapshot, or use **Edit copy…** to start a new draft from it.

From a connected saved-copy review, choose **Compare against → Current SSH file** to see changes from the selected saved snapshot to the live file. The comparison reads the file without opening an editor or writing to SSH. **Refresh SSH comparison** reads the live file again and keeps the prior comparison visible if the read fails.

Choose **Snapshot** above a text preview or **Save SSH snapshot** in a live comparison to keep the exact SSH bytes already read. The new **SSH snapshot** appears under **Named versions** and retains the captured file as its original. You can find, compare, or edit it offline, including when no earlier working copy exists.

The live comparison also checks the acknowledged deployment history for that SSH destination and file, including archived versions. If the captured SSH bytes match a recorded version, **Review matching deployment** opens the most recent match found. A match describes the file at the time of the comparison.

Choose **Save comparison as text…** to save all changed lines from the displayed snapshots, including lines omitted by the preview. The report identifies both sides and labels BOM and line-ending changes. It saves to a new Windows file and works with captured originals, pairs of saved versions, and live SSH comparisons.

To undo a deployed version, open the saved review you uploaded and compare it against **Original SSH file**. Choose **Version actions → Create rollback version** to save the reverse change as a separate draft named **Rollback**. The draft uses the deployed version as its comparison baseline and restores the captured original. **Review on SSH…** merges unrelated edits made since deployment and shows overlapping edits for resolution. Approve **Upload reviewed changes** to apply the rollback.

Choose **Restore to SSH…** and confirm the original directory, type another destination, or use **Browse folders…**. Select **Open restore draft** to review the saved UTF-8 snapshot and enter a filename. **Create file** writes it over the current authenticated connection and requires a free filename. When the saved baseline is missing, the restore editor still shows the full saved text.

Copies made against older remote contents are marked **Remote file changed**. New handoffs keep the original remote text alongside the working copy in the local application data directory. Choose **Merge copy…** to combine separate edits and resolve overlaps inside w11term. Copies without the original text can be merged manually in VS Code using the displayed path. **Upload reviewed changes** checks the remote file again before replacing it.

Use **Browse…** to select a registered copy directly, including one outside the list. The picker starts in that file's working-copy directory. Open its dated draft folder, then **work**, and select the saved file. Copies created before recovery was added can still be opened directly from **editor-work** in the application data directory.

Choose **Local diff…** above a text preview to see changed lines with their original remote and local line numbers. The comparison includes line endings, final newlines and UTF-8 byte order marks. It compares a local UTF-8 file up to 256 KiB with the remote snapshot already displayed. Choose **Return to preview** to go back to the remote file.

To compare two remote text files, open the first preview and choose **Set** in the **Pane reference** row. Browse to the second file and choose **Compare selected with reference…**, or use **Compare with reference…** in the search results. The view shows both paths and uses the captured reference text. The reference belongs to the SSH pane and expires when it reconnects. Use **Clear comparison reference** when you’re done.

To compare files across SSH panes, choose **Set** in the first preview’s **Window reference** row. Open a preview in another SSH pane in the same window and choose **Compare** beside the window reference. The diff identifies both SSH destinations and paths. The window reference keeps the captured text after the source pane closes, until you replace or clear it.

To check the same configuration on another server, open the command palette in the target SSH pane and choose **Compare SFTP file with window reference…**. Review both SSH destinations and the suggested remote path. Change it if the file lives elsewhere, then choose **Compare files**. The target file is read only after confirmation. The source stays as captured, even if its pane has closed.

When a window reference is pinned, **Compare with window reference…** is also available for a selected file and in file search results. It reads the selected file and opens the diff directly. The Files drawer shows the pinned destination and path and lets you clear the reference.

After a deployment, choose **Compare again** in a pane or window reference diff. Only the current file is read again. The reference stays as captured. **Return to preview** shows the last successfully read version. If a refresh fails, the previous comparison stays visible with an explanation.

File preview diffs, saved comparisons, and the **Compare text** view in folder reports show up to 256 changed lines per page. Use the arrows beside the range to move one page, or **First** and **Last** to jump to either end.

**Filter changed lines** searches the complete text of added and removed lines across all pages. Matching is literal and case-insensitive. Clear the field to return to your earlier position. **Compare again** reapplies the filter to the new comparison. Reports and saved comparisons always include the full result.

With the filter focused, **Enter** opens the first change on the current page and **Shift+Enter** opens the last. Press them again to step forward or backward through the matching changes. Navigation stops at the ends.

**Show context** starts at the first change on the current page. Step through changes across page boundaries to see the full selected line, its original number, and up to two neighboring lines on each side from the corresponding snapshot. **All changes** returns to the page containing that change. Navigation never rereads either file.

Choose **Save full differences…** in a text-preview comparison to save the complete changes between the captured files. The report identifies both sides and includes lines that the preview clips or omits. You can use it for a Windows file, a pane reference, or a reference from another SSH host.

If Windows and Linux line endings obscure the changes, turn on **Ignore line endings**. It appears only when switching modes changes which lines are shown. The comparison keeps spaces, blank lines and byte order marks significant. The filter stays in place when you switch modes. Text reports follow the selected mode and show each changed line's original ending.

Choose **Save reopenable comparison…** to keep both captured text snapshots and their source labels in a `.w11diff` file. Use **Open saved file comparison…** in the command palette to review it offline and export its full differences again. The archive keeps the original line endings and always reopens in exact mode.

Open a file or pane comparison with `w11term --open-file-comparison check.w11diff` to skip the startup profile and review the captures without a shell. You can also drop the archive onto **Diagnostics overview** or [open it in a running window from a script](CONTROL.md#compare-pane-text). These paths add the archive to **Recent files**. The command palette's **Open saved file comparison…** keeps it out of Diagnostics history.

To compare remote folders, open the first folder and go to **More folder actions → Compare folders**. Choose **Set folder as comparison reference…**, browse to the second folder, and choose **Compare folder with reference…** from the same menu. The report compares relative paths, entry types, and regular-file sizes and modification times. Entries with missing metadata and otherwise matching symbolic links appear under **Needs inspection**. Filter the complete result by change type and by a case-insensitive substring of the relative path. Use **Previous differences** and **Next differences** to browse the filtered results. The scan reads directory metadata and can see changes made while it runs. A stopped scan, an unreadable folder, or a scan that exceeds the limits leaves the previous reference in place. The reference lasts until you clear it, close the pane, or reconnect.

To compare folders across SSH panes, capture the first folder, then choose **More folder actions → Window folder reference → Pin folder reference**. In the second pane, run **Compare SFTP folder with window reference…** from the command palette. Review both SSH destinations and keep or edit the suggested path. **Compare folders** scans metadata, including subfolders. If the server resolves the path to a different folder, review that path and enter it explicitly. You can also browse to the folder and choose **Compare with window folder reference…**. The report and JSON export identify both SSH destinations. File text and SHA-256 comparisons read each side over its original connection. The pinned metadata remains available after the source pane closes. To compare live contents after its connection ends, capture and pin a fresh reference.

Choose **Set Windows folder as reference…** to capture a folder from the Windows file picker. Then use **Compare folder with reference…** on a remote folder. The Windows snapshot stays in w11term and uses exact relative path spelling and timestamps at SFTP’s one-second resolution. Junctions and other reparse points appear as entries without traversing their targets. Choose the Windows folder again to capture later changes.

Use **Save folder reference…** under **Compare folders** to keep a metadata baseline in a `.w11folder` file. For a captured SSH folder, **Save folder reference with SHA-256…** lets you select files to hash and include in the archive. On a later connection, choose **Open saved folder reference…** and **Compare folder with reference…**. The report identifies the saved source and shows when it was saved in your Windows time zone.

Choose **Save comparison as JSON…** to write the captured report to a file. The versioned report includes the SSH account and endpoint, both folder paths and their origins, the comparison totals, every difference, and files with matching metadata in path order regardless of the current filters. File sizes are in bytes and modification times are Unix seconds. A missing side or unavailable metadata is represented by JSON `null`. Use **Open saved folder comparison…** in the command palette to browse the saved differences, matching files, and recorded SHA-256 checks offline. Older reports can still be opened with their saved differences and checks.

Use `w11term-cli compare-sftp-folders` to capture a report from two open SSH panes and optionally hash selected files on both sides. Use `check-sftp-folder-comparison REPORT` offline to enforce a changed-path budget or require recorded SHA-256 matches. [Scripted folder comparisons](CONTROL.md#capture-a-live-sftp-folder-comparison)

Use `save-sftp-folder-check-policy` to keep the same path filters, digest requirements, and expected SSH sources across repeated checks. Apply the file with `check-sftp-folder-comparison --policy`. [Saved check policies](CONTROL.md#reuse-a-folder-comparison-policy)

Use `check-sftp-deployment` to evaluate a policy against an open SSH pane and a saved folder baseline in one command. Add `--report-file` to retain the comparison for review. [Live deployment checks](CONTROL.md#check-a-live-sftp-deployment)

In an SSH host group, check the hosts you want to verify and choose **Roster actions → Check deployments…**. Enter the shared absolute SFTP folder path, choose a saved baseline and policy, then select **Run deployment check**. The review lists the checked hosts shown by the roster in its current sort order and pins their SSH connections. Each host reports its own outcome. Use **Review findings** on a host to see its policy threshold, digest checks, and up to 64 findings from that run. Under **Evidence output**, choose a folder for individual `pane-ID.json` reports or choose a ZIP for the whole run. The results offer **Open evidence ZIP** after the archive is saved. [Scripted batch checks](CONTROL.md#check-several-sftp-deployments)

In that review, use **Deployment settings → Save settings…** to reuse the baseline, policy, remote folder, timeout, and any selected earlier evidence ZIP. The app and CLI check the earlier ZIP's saved SHA-256 before scanning hosts. **Load settings…** fills a fresh review so you can confirm the current hosts and choose an evidence destination before running. [Reusable deployment settings](CONTROL.md#reuse-deployment-check-settings)

Use **Evidence output → Choose earlier deployment ZIP…** to compare each new check in the current roster review with that earlier run. The results show the regression gate and open the reports from both captures, including when you run without an evidence destination. [Compare a live roster check](CONTROL.md#compare-a-live-roster-check)

Scripts can add `--compare-with EARLIER_ZIP --require-no-regressions` to `check-sftp-deployments` to scan and compare in one command. The JSON reply includes both the current policy outcome and the regression gate. [Live deployment gate](CONTROL.md#compare-a-live-roster-check)

For a portable record of a CLI batch, use `check-sftp-deployments --evidence-bundle` to save the target outcomes and their comparison reports in one ZIP. Choose **Open deployment evidence…** in the command palette to verify the ZIP and review its reports offline. The run time appears in Windows local time. Scripts can verify the same ZIP with `summarize-sftp-deployment-evidence`. [Portable deployment evidence](CONTROL.md#share-deployment-batch-evidence)

Choose **Compare deployment evidence…** in the command palette to review two saved ZIPs side by side and open either run's captured reports. Scripts can run the same comparison with `compare-sftp-deployment-evidence BEFORE_ZIP AFTER_ZIP --changes-only --format text`. The comparison pairs exact SSH destinations and folders across pane IDs and checks that the baseline and policy match before classifying regressions or recoveries. [Compare saved deployment runs](CONTROL.md#compare-saved-deployment-runs)

Add `--require-no-regressions` in scripts to require complete paired evidence and stop a rollout on a newly exceeded policy. The app shows the same result, and the CLI still writes the comparison report when the gate fails. [Deployment regression gate](CONTROL.md#compare-saved-deployment-runs)

Use **Save comparison bundle…** to share both deployment runs as one `.w11deployment` file. Open it from the command palette or with the CLI to review the captured reports after the original ZIPs have moved. [Portable deployment comparisons](CONTROL.md#share-a-deployment-comparison-bundle)

**Diagnostics overview** remembers verified deployment files and the original ZIPs in recent comparisons. Pin a file to keep it handy or reopen it with **Find saved diagnostic…**. [Deployment evidence in Diagnostics](CONTROL.md#reopen-deployment-evidence-from-diagnostics)

Use `save-sftp-folder-reference` to retain a known-good remote inventory with selected SHA-256 digests. Compare a deployment against the archive with `compare-sftp-folders --reference-file` or open it in Files and choose **Verify SHA-256** on a paired file. [Saved deployment baselines](CONTROL.md#compare-against-a-saved-sftp-folder-baseline)

Choose **Show in drawer** beside a difference with a current remote entry to open its containing folder and select it. The drawer selects symbolic links themselves. If the entry is gone or its type or containing path has changed, the comparison stays open so you can scan again. When the action opens a subfolder, **Back** returns to the folder you compared.

Choose **Compare contents…** on a paired file, or use **Compare file contents…** and enter its exact relative path. **Compare text** reads both live files and shows their line differences. Each file can be up to 256 KiB of UTF-8 text. Save the full differences as text or keep both snapshots in a reopenable `.w11diff` file. **Compare SHA-256** can find byte changes even when the file size and modification time match. Each file may be up to 32 MiB for that check. Both actions accept live Windows and remote references.

Select **Files with matching metadata** in the comparison filter to browse regular files with equal reported size and modification time. **Back to comparison** restores the filter and page after a per-file comparison.

The comparison remembers the last completed SHA-256 check for each path until you choose **Compare again** or close the report. The JSON export lists those checks separately from the metadata differences, with both digests, a result, and the completion time in Unix seconds.

Choose **Verify files on this page…** to check every row on the current page that has a regular file on both sides. The dialog shows progress and any per-file errors. **Stop page verification** keeps completed checks and leaves the remaining files unchecked.

Use the comparison filter’s **SHA-256** options to find paired files whose contents differ, whose contents match, or whose check has yet to complete. These options cover files with both matching and changed metadata and work with the relative path filter.

Choose **Preview image…** on a PNG, JPEG or GIF in the SFTP listing or search results to see the image and its original dimensions. The preview reads a regular file over the pane’s existing connection and displays a scaled still image, including the first frame of an animated GIF. It accepts files up to 8 MiB with dimensions up to 4096 pixels per side and up to 8,388,608 pixels in total.

Choose **Tail text file…** in the listing or search results to read up to 200 lines from the last 64 KiB of a regular UTF-8 file. The drawer shows the file size and indicates when it omitted earlier text. **Refresh tail** reads the path again, so it picks up appended output or a log file replaced by rotation. You can select and copy the text.

Choose **Follow tail** to refresh about once a second and keep new output in view. The tail shows leading timestamps with an explicit offset in the client’s Windows time zone. Clear **Windows local timestamps** to see and copy the original text. The last snapshot stays visible while the file is temporarily unavailable during rotation. **Pause follow** stops the automatic reads and keeps the snapshot available to select and copy. Closing the tail also stops the reads.

Run **Preview SFTP file…** from the command palette to read a remote file by path. PNG, JPEG and GIF paths switch to **Preview image** and hide the line field. Choose **Open SFTP log…** for the full log viewer. Enter a line number to see that line in context. Leave it blank for the entire text preview or the newest log page.

You can also paste a location such as `/srv/app/main.rs:42` or `src/trace.rs:11:1` into either path field. Leave **Line number** empty and choose **Use line 42** or **Use line 11** to split the location into editable fields. Skip that action to keep a literal filename such as `server.log:12`.

Select a path such as `src/trace.rs:11:1` in the terminal before running either command to prefill the path and line. Selected relative paths use the shell’s reported directory. For paths you type, the open drawer’s folder takes precedence. The dialog shows the host and base directory. You can edit both fields or cancel before w11term reads anything. **Preview file** or **Open log** lists the parent directory over SFTP and opens the exact regular file. Spaces and shell metacharacters are literal. You need permission to list the folder and read the file.

Choose **Find recent SFTP log…** to search pinned logs and the last 32 distinct log paths opened successfully in this SSH pane. Search by filename or folder and press **Enter** to read the current file from the server and show the newest page. To start watching for new entries immediately, press **Shift+Enter** or choose **Follow**. **Pause follow** stops the automatic updates. Closing the drawer keeps the history in memory. Reconnecting or closing the pane clears the history.

To select the log in its folder without opening it, press **F4** or choose **Show in Files**.

In the picker, choose **Pin log to profile** or press **Ctrl+Enter** to remember a live log across connections. Choose **Unpin log** or press **Ctrl+Enter** again to remove it. The saved profile keeps up to 64 log paths per verified SSH destination, separately from file preview pins. Opening a pinned log always reads the newest page at that path, even after rotation. Use a saved log bookmark to keep a particular snapshot and line.

Choose **Open full log…** from the file actions, search results, or a paused tail. It opens on the newest page with selectable monospace text, aligned line numbers, and color for common timestamps and severity labels. A leading ISO timestamp with an explicit offset is shown in the client’s Windows time zone, using the offset in effect on that date. Clear **Windows local timestamps** to view the original timestamp. **Find** searches the timestamps as displayed and supports regex and case matching. In the Find field, press **Enter** to find the first matching line or advance to the next one. **Shift+Enter** starts at the last matching line or moves back. Both directions wrap. You can also choose **Previous match** or **Next match**.

Choose **Save log snapshot…** to save the entire current capture with its SSH endpoint and remote path. The snapshot keeps the original file bytes, timestamps, and line numbers. Open it from **Open saved diagnostic…** or with `w11term --open-health-log` to browse it offline. To find pauses between repeated events, run `w11term-cli search-ssh-log service.txt --gaps --limit 5 heartbeat`. The [gap report](CONTROL.md#find-gaps-between-matching-entries) gives the longest intervals, timestamps and original line numbers across the whole search.

Highlight a line and choose the bookmark icon beside **Copy log entry** to save and name it in one dialog. The snapshot keeps the full captured file with its original timestamps, and the bookmark keeps the original line number. Use **Find saved log bookmark…** to return to it later.

After finding a match, choose **Save matches…** beside **Find** to write a local UTF-8 report. It includes the SSH endpoint, remote path, search options, and matching lines from every page with their original line numbers. The report uses the selected timestamp format and the snapshot available when the save dialog opens. It records any lines skipped by the 64 KiB search limit.

Choose **Show matches** to browse the captured file's matching lines. Expand **Longest gaps between matches** to find pauses across the full captured file. Choose either line number to inspect that end of the gap. Select a line to see its surrounding entries, then choose **Back to matches** to return to the same results page. **Save with context…** includes nearby entries for the whole search. Resuming follow clears the list so a later search uses the new capture.

Type a line number next to the displayed range and press **Enter** or choose **Go to line** to highlight that line. An out-of-range number leaves the current page visible and reports the available range. Like paging or searching, jumping to a line pauses follow.

Use **Back** and **Forward** beside the page arrows to revisit up to 32 positions in the open SFTP log. Jumps by line, time, page or match share one history. A new jump after going back replaces the forward path. If you change searches, a previous match reopens as a selected line. Resuming follow clears the history so an old position cannot lead into a rotated file.

Type an incident time and press **Enter** or choose **Go to time** to highlight the earliest captured timestamp at or after that instant. Use a Windows-local time such as `2026-06-30 17:05` or include a UTC offset to distinguish repeated local times. The jump searches the captured text and pauses follow.

Choose **Copy log entry** when a line is highlighted to copy the SSH endpoint, remote path, original line number, and displayed entry as plain text.

Use **Explain…** beside the copy action to review a highlighted SFTP log row with OpenRouter. Pause follow first. The analysis sidebar reuses the indexed capture and supports search, cited lines and follow-up excerpts even if the remote file rotates. You can edit or redact the draft before sharing it. Switch to the shell and back to continue from the same line. **Close source log** releases the capture and keeps your conversation.

Choose **Follow log** to jump to the end and read appended bytes as the log grows. **Pause follow** keeps your current position and cancels an in-progress download while checks for new output continue. Paging or searching also pauses follow. A shorter file or a changed byte sample at the saved boundaries marks a log change. Resuming follow after such a change opens the current file and restarts line numbering. The viewer uses a temporary local file and supports up to 256 MiB. Long lines are shortened for display. When you open a match, the preview shows the matching part. **Copy log entry** includes the selected line up to 64 KiB, even when the preview is shorter. Longer lines are skipped during search and labeled **Copy shortened entry** when selected by number or time. The lightweight **Follow tail** view continues to work for larger files.

While following an SFTP file, enter text or a regex and choose **Pause on next match**. This watches newly completed lines in each download using the current case and timestamp settings. A partial line waits for its newline. Truncation or replacement restarts the watch at the first line of the new file. The first match opens in context, and the rest of that download stays searchable. **Cancel pause on match** or editing the search disarms the watch without stopping follow.

Choose **Properties…** on a file, folder or symbolic link to read its current metadata. The dialog shows the remote path, entry type, size in bytes, octal permissions, numeric owner and group, and modification and access times in the Windows time zone. Unreported fields are marked **Not reported**. For a symbolic link, the dialog shows the link’s own attributes and asks the server for its target path. This also works for a dangling link.

Choose **Open link target** in a symbolic link’s Properties to let the SFTP server resolve it. A directory opens in the drawer. A regular file is selected in its containing folder. If the server cannot resolve the link or list the destination, the drawer keeps the link’s Properties open and shows the error. If opening the target changes folders, **Back** returns to the source folder. **Back to search results** restores the search if you opened Properties from a result. [SFTP path resolution](https://datatracker.ietf.org/doc/html/draft-ietf-secsh-filexfer-02#section-6.11)

Choose **Edit permissions…** in the Properties of a regular file or directory with a reported mode. Enter three or four octal digits and choose **Apply permissions**. Three digits are equivalent to a leading zero. The drawer rechecks the entry’s type, mode and ownership on the same SSH connection, sends only the new mode, and shows the resulting mode reported by the server. This edit applies to the selected entry. The server’s permissions policy still applies.

w11term uses OpenSSH’s `lsetstat` extension when available to avoid following the final symbolic link. Other servers use SFTP v3 `SETSTAT`, which addresses the entry by path after the recheck. If the acknowledgement is lost, reopen Properties to check the remote mode. [OpenSSH protocol](https://github.com/openssh/openssh-portable/blob/V_10_2_P1/PROTOCOL#L2304-L2324) · [SFTP v3 attributes](https://datatracker.ietf.org/doc/html/draft-ietf-secsh-filexfer-02#section-6.9)

In a regular file’s properties, choose **Calculate SHA-256** and then **Copy SHA-256**. w11term reads the file over the existing SFTP channel and hashes it locally without saving a copy. Close the calculation to cancel. The digest describes the bytes read and covers the whole file. Reported size or modification-time changes during the read cause an error. **Compare with local file…** shows whether a local file matches the displayed digest and requires no second SFTP read. Choose **Use for verified download** to prefill that digest and optionally enable **Resume interrupted download** before choosing a destination.

Choose **Edit** in the preview to change the text. **Save** replaces the original file. **Save as…** creates a sibling file under a new name. Editing preserves the UTF-8 byte order mark and the line endings on unchanged lines. Each pane keeps one in-memory draft when you close its editor. Use **Resume draft** in the drawer to return to it or **Discard draft…** to remove it. After an SSH reconnect, copy any edits you need, discard the old draft, and reopen the remote file to edit against its current contents. Closing the pane ends its draft.

Choose **New text file…** to start a blank draft in the displayed folder. Enter a filename and choose **Create file** to save it. New files use UTF-8 and LF line endings, and can be empty. If the name already exists, the editor keeps the draft so you can try another name. **Resume draft** restores both the filename and text after you close the editor.

Before replacing a file, w11term compares its contents to the version you opened. If another writer changed it, choose **Refresh and merge…** from the open draft or review. This reads the latest file over the same SSH connection and combines separate edits. For overlaps, compare the draft and current remote text, expand **Original text** if needed, and choose **Use draft** or **Use remote** for each section. **Review resolved changes** shows the combined result. **Use in editor** lets you refine it, and **Upload reviewed changes** checks the latest remote text again before writing. **Cancel merge** returns to the prior draft or review. **Save as…** can still save a sibling copy.

Replacement uses the server’s OpenSSH atomic rename extension and preserves the POSIX mode, owner and group when reported. The replacement gets a new inode, which matters for hard links, ACLs and extended attributes. SFTP has no atomic compare-and-swap, so another writer can still change the file between the last check and the rename. Servers with standard SFTP v3 support **Save as…**. If the connection drops during publication, refresh the directory and preview the destination to see which version reached the server.

**Copy directory path** copies the displayed remote directory to the Windows clipboard. **Copy selected path** copies the full remote path of the selected file, folder or symbolic link. Both copy plain text, preserving spaces and Unicode. A symbolic link keeps its own path.

Choose **Download and verify…** on a file and paste its expected SHA-256 digest from a source you trust. w11term checks the downloaded bytes before saving to the chosen destination. If the digest differs, the temporary download is discarded and any existing destination is kept, even with **Replace existing files** enabled.

Enable **Resume interrupted download** to keep a partial file beside the destination after a disconnect, cancellation, or restart. Repeat the download with the same destination and digest to continue. w11term checks the SHA-256 of the entire file before publishing it. To abandon an interrupted download, delete its `.w11term-download-*.part` file after the transfer stops.

Choose **Download folder…** on a remote directory and select a Windows folder
to receive it. For example, choosing `Downloads` for `/tmp/diagnostics`
creates `Downloads\diagnostics`. The transfer preserves regular files, dotfiles
and empty directories, and reports skipped symbolic links and special entries.
It stages the tree beside the destination and publishes it after the download
finishes. The final rename retries briefly if Windows has the staged tree
open. If a completed tree still cannot be published, the error gives the
location of the saved download beside the destination. An existing destination
or an invalid Windows name stops the download. Use **Cancel transfer** in the
drawer to stop it.

Choose **Upload folder…** to copy a Windows folder into the displayed remote
directory. Choosing `C:\Projects\cockpit` while viewing `/tmp` creates
`/tmp/cockpit`, including nested files and empty directories. That name
must be available. The drawer counts skipped junctions and other reparse
points and shows confirmed progress. If you cancel or disconnect after the
remote folder is created, inspect the partial tree at the reported path.

Enable **Preserve upload timestamps** to keep the Windows access and modification times of uploaded regular files. This applies to folder contents, Explorer drops, and atomic file uploads. Scripts can use `--preserve-times`. The SFTP server must accept both timestamps. [SFTP file attributes](https://datatracker.ietf.org/doc/html/draft-ietf-secsh-filexfer-02#section-5)

An Explorer drop keeps the item order supplied by Windows. **Replace existing
files** applies to individual files in that batch. Each dropped folder needs a
new remote name. Dropping a junction or another reparse point as a top-level
item stops the batch before it starts. w11term verifies each queued item before
uploading it. On a volume that cannot identify files reliably, w11term keeps
the selected item open until its turn. If w11term cannot verify an item, an
upload fails, or you cancel, the batch stops. Earlier completed uploads stay
in place.

When a file row or drawer control has keyboard focus, use the keyboard to operate that control. For example, press **Space** on a file row to select it. Click the terminal pane, or choose **Done** in the filename filter, to resume typing into the shell while the drawer stays open.

Choose **Go to folder…** to enter a remote directory directly. An absolute path such as `/var/log` works even if the starting directory could not be listed. Relative paths start in the displayed directory. The SFTP server resolves `.`, `..` and symbolic links. Enter spaces, quotes and dollar signs literally. If the folder cannot be opened, the drawer keeps the previous listing and selection.

Use **Back** and **Forward** to revisit folders opened in the current SSH pane, including folders visited while following the shell. For example, after jumping from a project to `/var/log`, choose **Back** to return to the project. Opening a different folder from there starts a new history branch. Refreshing the listing or trying a path the server cannot open preserves your place. Reconnecting starts a fresh history.

Choose **Find visited SFTP folder…** in the command palette to search up to 32 distinct folders you’ve opened in the current SSH pane. Try `^/srv/ bldout !archive` to match a folder such as `build-output`. The list keeps visits from earlier Back and Forward branches and puts the newer visit first when matches tie. Enter opens the folder on the same SSH connection, even when the drawer is closed. Reconnecting clears the list.

With a saved SSH profile, select a visited folder and press **Ctrl+Enter** or click the star to add or remove its bookmark. **Bookmarked** appears beside saved paths. Your filter, selected path and current listing stay in place. In **Find SFTP bookmark…**, the same shortcut removes the selected bookmark.

Choose **Cancel transfer** to stop the current upload or download and skip the rest of that batch. The drawer waits for the server to acknowledge an in-flight request. A cancelled download leaves an existing local file intact. A cancelled direct upload can leave a partial file once it opens its final destination. The drawer reports the remote path and acknowledged byte count. The SSH shell and subsequent transfers remain available.

Enable **Upload files atomically** before selecting or dropping regular files to stage them next to their remote destinations. Each file is published after all writes and the close are acknowledged. Replacing an existing regular file also requires **Replace existing files** and the server's OpenSSH atomic rename extension. New files start with private permissions. Replacements keep reported ownership and ordinary mode bits, and get a new inode. After a connection loss, the reported temporary path may still exist. If the rename was already sent, refresh to check the destination before retrying.

Choose **Filter filenames…** and type part of a name to search the entire directory listing, including later pages. Matching ignores case and treats punctuation literally. Filtering uses the listing already in memory. **Done** returns keyboard input to the terminal and keeps the results visible. **Clear filter** brings back all entries. Refresh keeps your filter in the current directory, and opening another directory starts with its full listing.

Check **Fuzzy search** to use palette-style operators in that listing. Try `bld .log$ !old` to find build logs and exclude old files. Results follow the current folder sort. Choose **?** for examples. Refresh keeps the search mode, and a different directory starts in literal mode.

Choose **Find files…** to search the displayed directory and its subdirectories by filename. The default is a case-insensitive literal search. Use **Regex** for a regular expression or **Match case** to distinguish uppercase and lowercase. Select a result to open its containing folder with the entry selected, or use **Download…** or **Download folder…** beside a regular file or folder. Direct downloads use the drawer’s destination and overwrite rules, show cancellable progress, and keep the search results in place. The search uses the pane’s SFTP channel, skips symbolic links when descending, and reports incomplete results if it reaches a limit. Cancelling the first scan keeps the matches already collected.

Use **File text contains** to search inside remote UTF-8 text files. It can be the only query or be combined with a filename and the other filters. **Regex** and **Match case** apply to both queries. Each result shows the first matching line and an excerpt. **Preview match…** opens the first current matching line with two lines of context on each side. Use **Previous match** and **Next match** to move between matching lines in the same file. **Show full file** opens the complete text, and **Back to match** returns to the selected line. **Edit** opens the full file for editing. If the file changed and all matches disappeared, the preview shows the current file with a message. This search considers regular files up to 256 KiB and attempts up to 256 file reads per scan. The result summary reports skipped files and any reached limit. Use `--contains TEXT` with `w11term-cli sftp find`. Saved searches retain the text query.

While a search runs, the drawer shows the folder being scanned and counts for inspected entries, completed folders, and matches found. Refreshing keeps the previous results visible until the new scan finishes.

Enable **Match path** to search the path relative to the search folder. Paths use `/` separators and have no leading slash. For example, combine **Regex** and **Match path** with `^src/.*\.rs$` to find Rust files under `src`. The CLI equivalent is `w11term-cli sftp --pane 1 find /repo '^src/.*\.rs$' --regex --match-path`. Saved searches keep this option.

Enter a regex in **Exclude folder paths** to skip matching folders and their contents. The regex uses paths relative to the search root and follows **Match case**. For example, `(^|/)(\.git|node_modules)$` skips those folder names at any depth. The CLI accepts the same pattern with `--exclude-dir-regex`. You can use exclusions on their own or with the other filters, and saved searches retain them.

Open **More filters** to edit folder exclusions, file sizes, and modification dates. **Hide filters** gives the results more room and keeps the selected advanced filters visible in a summary.

Use **Min size** or **Max size** to find regular files within inclusive size limits. Enter whole bytes or binary units such as `16 MiB`. Leave either bound blank for an open-ended range. Size filters apply before the result cap, and files whose size the server cannot report are omitted. The CLI offers `--min-size` and `--max-size`, and saved searches retain both limits.

Use **Modified from** or **Modified through** with `YYYY-MM-DD` dates to filter by modification time. Both dates are inclusive calendar days in the Windows time zone. To search a single day, enter it in both fields. Date filters apply before the result cap, and entries whose modification time the server cannot report are omitted. Saved searches use the Windows calendar dates when you run them. The CLI flags `--modified-from` and `--modified-through` follow the same rule. Pass `--utc-dates` in scripts that need UTC days.

Sort retained results by containing folder, filename, modification time, or file size. Sorting starts on page one, keeps marked downloads, and uses the scan’s existing metadata. Results without a reported modification time or regular file size sort last for that column. **Copy all paths** follows the displayed order across pages.

On a saved SSH profile, open **Saved searches…**, enter a name, and choose **Save current search**. The preset records the remote folder, query, filters, and sort order. Choose **Run saved search** to scan that folder again from any folder in the drawer. Saved searches belong to the profile and the verified SSH endpoint. **Remove saved search** removes the preset from the profile.

Choose **Run saved SFTP search…** in the command palette to find a preset by name or remote folder, even with the drawer closed. Try `lrgbl ^/srv/ !archive` to find **Large build files** for a folder under `/srv` and exclude archive paths. Enter runs the selected preset on the current SSH connection. If another window changed or removed it while the picker was open, reopen the picker to see the current presets.

Choose **Refresh results** to scan again with the same settings. The previous results stay visible during the scan. A successful refresh keeps marks for paths that still match with the same entry type. Cancelling a refresh or encountering a scan error keeps the previous results and marks.

After revealing a match, choose **Back to search results** to return to the same query and results page without rescanning. **Find files…** starts a new search from the current folder. Closing the drawer or reconnecting ends the saved search.

The filename field takes keyboard focus when search opens or you return to the results. With that field focused, **Enter** starts the search and **Escape** returns to the file listing.

Use **Search result type** to find only files, folders, or symbolic links. Choose a type and leave the filename field empty to match any name of that type. Only matching entries count toward the 200-result limit. A file search still descends into real subfolders.

Choose **Properties…** beside a search result to inspect its current metadata without leaving the results. For regular files, you can also calculate or copy the SHA-256 digest and use it for a verified download.

Choose **Preview text…** on a regular file to read its UTF-8 contents, or choose **Edit** in the preview to make an explicit save. **Resume draft** is available from the results if you close the editor with a draft.

Choose **Rename…** beside a file, folder, or symbolic link. The dialog shows the exact source path and renames it within the same remote folder. The search refreshes after success, so the renamed entry appears if its new name still matches.

Choose **Delete…** beside a result and confirm its SSH destination, type, and full remote path. Only files, symbolic links, and empty folders can be deleted. Deleting a link leaves its target intact. After the server confirms deletion, w11term refreshes the current search and keeps marks on unrelated results.

Choose **Shell in containing folder** to open a right split on the same authenticated SSH connection with that folder as its working directory. The search stays open in the source pane.

Choose **Copy path** beside a search result for its absolute remote path, or **Copy all paths** for one path per line from every retained results page. Paths are plain text and keep their spaces, Unicode, and literal names. Copy paths containing line breaks individually.

Use **Filter cached results** to search by fuzzy filename or narrow by a relative path such as `^logs/`. It searches every returned page without accessing the server. **Copy filtered paths** and **Mark filtered results** apply to the visible matches across pages. Previously marked results stay selected, and the view counts marks outside the filter. **Clear result filter** restores the full results.

Choose **Select results…** to mark files and folders from any results page. **Mark all results** adds every file or folder returned by the current search. **Clear marks** clears the selection without closing the results. **Download marked** asks for a new local folder name and keeps the paths relative to the search root. A marked folder includes its subtree, including any separately marked descendants. The new folder appears after the download completes. Cancellation or a transfer error discards the staged download.

**Move marked results…** reviews the selected paths and moves them to one folder on the same SSH connection. All entries keep their names. Unmark descendants of a marked folder and move entries with the same name in separate batches. While moves are queued, choose **Stop after current move** to let the active request finish and skip the rest. The batch also stops after the first failure. It reports the number of confirmed moves and refreshes the search. Confirmed entries stay moved. Entries still at their original paths keep their marks after a successful refresh.

In **Sort files**, choose **Newest first** to find a recent log or capture, or **Largest first** to find the largest regular files. Folders stay first. **Newest first** uses the reported modification time within each group. **Largest first** keeps folders alphabetical and puts files with a reported byte count ahead of other entries. **Sort by name** restores alphabetical order. Changing the sort uses the cached listing and keeps the selected filename in view, including when it moves to another page. Each pane starts with name sorting and keeps its own choice.

The list shows regular-file size and the server-reported modification time in the Windows time zone, using the offset that applies on the date of the file timestamp. In a narrow drawer, the details move below the name. An empty file shows **0 B**, and a dash marks unavailable metadata. Use **Refresh** to update the cached values after a transfer or a change on the server.

Choose **New folder** and enter a name to create a directory under the displayed remote path. After the server confirms creation, the drawer refreshes and selects the new folder. If the name already exists, the drawer shows the server’s error. **Replace existing files** applies to file transfers.

Select a file or directory and choose **Rename…** to change its name in the current remote folder. The drawer checks for an existing destination, sends a standard SFTP rename, and selects the new name after the server confirms it. Renaming a link changes the directory entry itself. If the connection drops before confirmation, refresh the parent directory to see which name the server retained.

Choose **Move to folder…** in the listing or on a search result to move a file, folder, or link under its existing name. Enter an absolute destination or a path relative to the entry’s containing folder. **Browse folders…** starts at the typed path or the entry’s containing folder. Navigate to a destination and choose **Use this folder** to fill in its path. Select **Move** to confirm. The destination folder must exist on the same SSH connection. A confirmed move refreshes the source listing or reruns the search. If the connection drops before confirmation, refresh both folders to check the outcome. A server can reject moves between filesystems.

**Copy to folder…** copies a regular file under its existing name on the same SSH connection. w11term requests mode `0600` for the new file, stages its contents, and publishes the final name after the copy completes. An existing destination name stops the copy. Servers advertising `copy-data` can copy the bytes internally. Other servers send the bytes through w11term in chunks. If the connection drops while publishing, refresh the destination to check the result. [OpenSSH copy-data](https://github.com/openssh/openssh-portable/blob/master/PROTOCOL#L2418-L2467)

Use **Copy marked files…** in selection mode in the listing or search results to copy several regular files into one remote folder. Each file keeps its name. Copy files with the same name in separate batches. An existing destination or other error stops the batch and reports how many copies finished. **Stop after current copy** lets the active copy finish and skips the queue. Confirmed copies stay in the destination, and the originals keep their marks.

Use **Delete marked entries…** in the listing or search results to review the exact remote paths and permanently delete the selected regular files and empty folders. A nonempty folder or other server error stops the batch. **Stop after current delete** lets the active request finish and skips the remaining entries. The drawer refreshes, reports how many deletes the server confirmed, and keeps marks on untouched entries.

Choose **Rename marked entries…** in selection mode in the listing or search results. Enter literal, case-sensitive text to find and preview every changed name in its original folder. An empty replacement removes the matched text. Before renaming, w11term checks the source types and that every destination is free. Unmark entries inside a folder you are renaming. Each rename rechecks its destination, so a new collision stops the batch. **Stop after current rename** keeps confirmed renames and skips the queue. Untouched entries keep their marks after the refresh.

Choose **Duplicate as…** on a regular file to make a copy in its own folder under a new name. You can edit the suggested name before confirming. An existing name leaves both files intact. The current listing or search filter applies to the duplicate.

SFTP v3 requires the server to reject an existing destination. If another process creates the name between the check and the rename, enforcement depends on the server and filesystem. [SFTP v3 rename semantics](https://datatracker.ietf.org/doc/html/draft-ietf-secsh-filexfer-02#section-6.5) · [OpenSSH implementation](https://github.com/openssh/openssh-portable/blob/V_10_2_P1/sftp-server.c#L1187-L1249)

To remove a remote file, symbolic link or empty directory, select it in the SFTP drawer and choose **Delete…**. The confirmation shows the SSH destination, entry type and full remote path. Deleting a link leaves its target intact. A nonempty directory stays in place with its contents. After confirmation, w11term checks the entry type again on the same SSH connection. If the connection drops before the server acknowledges deletion, refresh the parent directory to check the outcome.

SFTP v3 addresses entries by path. Another process can replace an entry between the final type check and the delete request. [SFTP file removal](https://datatracker.ietf.org/doc/html/draft-ietf-secsh-filexfer-02#section-6.5) · [Directory removal](https://datatracker.ietf.org/doc/html/draft-ietf-secsh-filexfer-02#section-6.6)

### Share a Windows folder with Linux

Connect to a saved SSH profile, open **More → SSH & profiles → Shared folders… → Add folder…**, and choose a local NTFS directory. Check the displayed SSH account, host and fingerprint. Enter a mount name and select **Save folder**. For example, sharing `C:\Projects\sprites` as `sprites` makes its files available at `~/windows/sprites` on Linux. New and existing folders default to **Read-only**.

Linux reports the Windows modification and access times for shared files and directories with whole-second precision. SSHFS may briefly cache these values after a Windows edit. [SFTP file attributes](https://datatracker.ietf.org/doc/html/draft-ietf-secsh-filexfer-02#section-5)

Select **Allow write access** when adding a folder to let programs running as that Linux account create, edit, rename and delete files in it. The saved row shows **Read/write**. To change access, choose **Forget**, then select the directory again. Writable selections exclude w11term’s private data directory and the active profile catalog.

Linux waits for Windows to commit each write. An interrupted upload can leave a partial file. If the connection drops after Windows commits a write but before the reply arrives, check the file after reconnecting. The new mount never replays pending writes. Editing file contents requires local NTFS with Windows transaction support. EFS-encrypted files and conflicting Windows opens can cause a write to fail. Renaming to an existing destination is refused. [Windows transactional file I/O](https://learn.microsoft.com/en-us/windows/win32/fileio/programming-considerations-for-transacted-fileio-)

Writable exports check the selected volume before writes, file growth, creation, and renames. They refuse operations projected to leave less than the smaller of 256 MiB and 5% of the volume free. Reads, deletions, and shrinking files are still available. Other Windows processes can change available space after the check.

**Unmount** stops the current export. **Mount** retries it. **Forget** revokes the saved permission. Reconnecting the same profile can remount its folders. A changed host key, account, profile identity or replaced Windows directory requires a new selection. Windows keeps the grants under `%LOCALAPPDATA%\w11term\folder-shares`. A copied profile carries only an opaque identifier. Drive roots, junctions, reparse points and multiply linked files are excluded.

**Mount on connect** is on by default for each saved folder. Clear it when adding a folder to mount it now and leave it unmounted on future connections. You can also change it on the saved row. The checkbox controls future connections. Use **Mount** or **Unmount** for the current one.

Older builds decline to load a grant file containing settings they do not recognize. Before switching back, forget writable grants and turn **Mount on connect** on for folders you want to keep in a build that predates that checkbox.

To stop sharing every folder for a profile, open **Settings**, edit the saved SSH profile and choose **Revoke all shared folders…**. Confirm the profile name. This works while the host is offline. Running exports for that profile refuse new reads and writes. Revocation waits for admitted writes to finish. Reconnecting leaves the folders unmounted until you select them again. Files already read or cached on Linux remain available there. Other profiles and open SSH shells keep working.

On a mounted row, **Copy POSIX shell path** puts its absolute path on the Windows clipboard as one shell argument, with quotes where needed. The row shows visible escapes for invisible formatting or control characters. **Open in SFTP drawer** lists the exact path over the originating pane’s SSH connection, including paths with characters that prevent shell copying. This works when the host exposes the mount at the same absolute path through SFTP, even if SFTP starts in another directory.

The remote account needs SSH exec channels, stock SSHFS 3, `fusermount3` 3.15 or newer, access to `/dev/fuse`, and ordinary Linux shell utilities including util-linux. Run `fusermount3 --version` on the host to check. Version 3.14 can leave an owner-only mount behind after SSHFS exits. w11term reports older helpers before creating the mount. The interactive SSH shell remains available. [SSHFS passive mode](https://github.com/libfuse/sshfs/blob/ba33bab77006cfb81cbd6ecc44a8fc2728d24793/sshfs.rst#L150-L154) · [libfuse owner-only unmount fix](https://github.com/libfuse/libfuse/blob/fuse-3.15.0/util/fusermount.c#L1164-L1201)

The **Inbox** button beside the tab menu shows how many bells and terminal notifications are unread across this window. The inbox keeps the newest 128 alerts, including alerts from background tabs and splits. Times use your Windows time zone. Hover over an alert to see its full date, milliseconds and UTC offset, including when the clocks change. Select a message to mark it read and focus its source pane. To stay in the inbox, right-click an active message and choose **Mark as read** or **Mark as unread**. Changing the read state updates the badges without responding to the remote application. With **Unread only** enabled, a message disappears when marked read. Turn off the filter to find it again. **Mark all read** acknowledges the remaining messages, and **Clear inbox** empties the list. Both leave the per-pane control event journals available to scripts.

Tabs also show an unread count. A split tab combines alerts from its panes, and the count follows a pane when you move it. Expand the tab in the sidebar to see which panes have unread alerts. Hover over the tab or pane for the exact count when its marker shows **9+**. Focusing a pane leaves its alerts unread. Select an alert in the Inbox to acknowledge it.

Choose **Find alert** from the command palette or bind `find_alert` (unassigned by default) to search alerts from open panes and SSH groups in this window. Results use the inbox filters above and show the newest first. Press F1 for examples, Enter to focus the source, or Esc to return to your pane. Focusing preserves the read status and sends no Kitty notification response.

In **Find alert**, press F6 to mark the selected alert read or unread. The results update in place, so you can work through `is:unread` without leaving your current pane. Ctrl+Shift+C or the copy icon copies only the message as plain text. Ctrl+C still copies selected search text. In the inbox, right-click an alert and choose **Copy message**. Copying leaves read status unchanged.

Choose **Focus next unread source** or **Focus previous unread source** in the command palette to cycle through panes and SSH groups with unread alerts in this window. They follow tab and split order, wrap around and skip closed sources. Each pane appears once, even with several alerts. Focusing leaves alerts unread and sends no notification action to the server. Use **Mark current source read** to acknowledge alerts for just the focused pane or SSH group. Other splits keep their unread alerts and the inbox retains the messages. All three shortcuts start unassigned in **Settings → Keyboard**.

To review one split, right-click its row in the tab sidebar and choose **Show pane alerts**. You can also run **Show pane alerts** from the command palette in the focused pane, including a single-pane tab. Assign a shortcut under **Settings → Keyboard** (`show_pane_alerts`, unassigned by default). **Mark pane read** only acknowledges alerts for that pane. With a filter active, **Mark matches read** only acknowledges the displayed matches.

Right-click a terminal or SSH group tab and choose **Show tab alerts** to see its recent alerts. **Mark tab read** acknowledges alerts from that tab. **Show all alerts** returns to the window-wide Inbox.

Use **Filter alerts** in either view to search sources, messages, pane numbers and SSH group runs with the command palette’s search operators. For example, `bldfn !staging` finds “Build finished” and excludes Staging. Use `pane:17` for the exact pane ID or `run:17` for an SSH group run. Choose `is:read` or `is:unread` to filter by status. Combine local calendar dates and alert types, for example `type:ssh on:2026-12-13 !staging` or `type:bell | type:notification after:2026-12-01`. `before:` and `after:` exclude the named day. Types are `bell`, `notification`, `command`, `ssh`, `sftp`, `output`, `program`, `recording` and `group`. A leading apostrophe searches for literal text such as `'type:bell`. **Unread only** hides acknowledged messages. New matches appear first. **Mark matches read** acknowledges the displayed results and leaves hidden alerts unread. Clear the filters to restore the full view and its actions.

SSH applications can send Kitty OSC 99 notifications to the Attention inbox, including multipart titles and bodies and action buttons. Run this in a remote shell to send a title followed by a body.

```sh
printf '\033]99;i=build:d=0;Build finished\033\\\033]99;i=build:p=body;Artifacts are ready\033\\'
```

The application can update a notification by ID, close it, or supply an expiry time. Clicking a notification can focus its pane and report the selected action to the originating connection when requested. The pane's event journal records the published message. Capability queries describe the actions, occasions, and payload types supported by the inbox. [Kitty notification protocol](https://sw.kovidgoyal.net/kitty/desktop-notifications/)

Choose **More → Panes → Current directory → Open files here** to open the drawer at the directory the focused SSH shell reported. For example, the OSC 7 URI `file://server.example/home/me/my%20project` opens `/home/me/my project` on that pane’s connection. The URI must specify an absolute path and either the pane’s SSH host or an empty host. With iTerm2 shell integration, the paired report supplies the absolute path as literal text. An absent, invalid or foreign-host report opens the usual SFTP working directory.

To keep a remote directory for another session, open it in the SFTP drawer and choose **Bookmarks… → Bookmark this folder**. Select its path to reopen it over the current SSH connection, or choose **Remove** beside the path. Bookmarks belong to the saved profile, SSH account, host, port and verified host key. If a bookmarked directory has moved, the drawer shows the error and keeps the previous listing.

From a connected SSH profile, choose **Find SFTP bookmark…** in the command palette to search those folders. Try `^/srv/ bldout !archive` to find a folder such as `build-output` under `/srv` and exclude archive paths. The search uses local bookmarks. Enter opens the selected folder in SFTP, including when the drawer is closed. Press **F1** for syntax help or **Esc** to return to the current pane.

In **Find SFTP bookmark…** or **Find visited SFTP folder…**, press **Shift+Enter** for a new shell tab in the selected folder, **Alt+Right** to split right or **Alt+Down** to split below. These actions require a direct SSH shell and reuse its authenticated connection. They leave the SFTP listing and browsing history alone. The server must allow SSH exec and expose the same folder in the shell.

On a direct SSH shell, **Open shell here** opens a right-hand split in the directory displayed by the SFTP drawer. You can browse to a folder or reopen a bookmark even when the running shell does not report its working directory. The new shell reuses the authenticated SSH connection, and the original pane keeps its running program and file selection. The server must allow SSH exec and expose the selected path to the shell.

For other layouts, choose **More folder actions → Shell in this folder** and select **New tab**, **Split right** or **Split below**. Each uses the current login and the folder shown in the drawer. When the login matches a saved profile, **Save Windows shortcut…** in the same submenu creates a `.lnk` for that folder. Opening the link starts a fresh SSH login.

In the same submenu, **Duplicate profile…** opens a copy of the matching SSH profile with the listed folder as its starting directory. This works even when the remote shell doesn't report its current directory. You can review the copy or cancel before saving.

Check **Follow shell directory** under **File options** to track later directory changes from that shell. The drawer waits for active transfers and file pickers to finish, then reads the latest reported directory when visible. It ignores invalid and foreign-host reports. Opening a folder manually or revealing a file turns following off for that pane.

**Replace existing files** starts off. Downloads publish the local destination after the transfer completes. An interrupted upload can leave a partial file on the server, and the drawer reports that outcome. A new SSH connection clears the previous directory and overwrite choice.

Use **More → Workspaces…** to name and save your current terminal tabs. A workspace remembers tab order, split directions and proportions, the focused pane in each tab and which tab you were using. Under **Switch workspace**, search by workspace, tab, pane, profile, or SSH address. You can combine terms in any order, such as `bcon ops@buildbox` for a workspace containing a **Build console** tab and a pane on that host. Names support fuzzy matches and SSH addresses match literally. Select a workspace to bring its live window forward or reopen the saved layout. Saving a workspace associates the current window with that name.

Choose **Find workspace…** in the command palette from any tab. The picker and the Workspaces page accept the command palette's search operators. For example, `^build :2290$ !staging` finds saved layouts with a name beginning with Build and an SSH destination on port 2290, and excludes Staging. Choose **?** for syntax help or press **F1** in the picker. Use Up and Down to choose a result, Enter to switch, or Esc to return to your tab. Assign a direct shortcut under **Settings → Keyboard**.

Both search views support `is:pinned`, `is:startup`, `is:split`, `has:command` and `has:missing`. For example, `is:split !has:missing` finds layouts with a split and no missing SSH profiles. `has:command ops@` finds workspaces with at least one SSH startup command and a matching address. The search index excludes command text and working directories. A directory-only startup does not count as a command.

Choose **Manage… → Start with this workspace** to use a saved layout on ordinary launches. w11term focuses its existing window or restores the layout, even after a workspace rename. If the saved layout cannot open, w11term shows the reason and opens the fallback startup profile or terminal lab. Use **Stop opening at startup** in Manage or **Clear startup workspace** under **Settings → Profiles** to return to profile startup.

For an existing name, **Update saved workspace** shows which tab positions changed and which tab will open selected. Expand **Saved layout details** and **Replacement layout details** to compare split proportions, pane focus, SSH profiles, startup commands, and local launch settings. Choose **Replace saved workspace** to save the reviewed layout. If another window changes that workspace while the review is open, review the current layout before replacing it.

Use `w11term --switch-workspace "Admin console"` for the same behavior from a launcher. Workspaces match within the same Windows user, session, elevation level, workspace catalog and profile file. **Append in this window** adds a fresh copy of the layout to the current window. `w11term --workspace "Admin console"` always opens a new window. When multiple windows have the same workspace open, switching from one of those windows keeps its sessions selected. Switching from elsewhere lists the matching process IDs so you can choose the window yourself.

Use `w11term --workspace "Admin console" --tab-index 1` to launch only the second saved tab. Add `--skip-ssh-commands` to open SSH shells without running workspace commands. Either option works by itself. These launches leave the saved workspace and its switch target alone. `--switch-workspace` always uses the full workspace.

Choose **Manage… → Save Windows shortcut…** to save a Windows shortcut on your desktop or in another folder. Double-click it to focus the workspace if it is open or restore its saved layout. The shortcut follows workspace renames and uses the profile catalog you selected when saving it. Create a new shortcut if you move the app or profile catalog.

Choose **Open in new window** beside a saved workspace to restore its layout in a separate window within the same running instance. The source window stays open, and the new copy is registered for **Switch workspace** and **Find window…**.

To restore just one saved tab in this window, choose **Manage… → Open one tab…**. Select a tab and review its panes, SSH destinations and any startup commands. **Open selected tab** restores that split layout and its focused pane. Other tabs stay closed, so a missing SSH profile in a different tab does not block this one. If the saved layout or a selected profile changes during review, reopen the preview.

Choose **Skip SSH startup commands** to inspect a tab without launching its SSH jobs. These panes open interactive shells in their saved directories, or use their ordinary SSH profiles if no directory was set. Local programs, normal shell initialization and approved login sync still run. The saved layout is unchanged. The newly opened panes have no workspace startup command, so saving them in another workspace also leaves out those commands.

For automation, preview the second tab with `w11term-cli get-workspace --name Ops --tab-index 1`, then open it with `w11term-cli open-workspace --name Ops --new-window --tab-index 1 --skip-ssh-commands`. Indices start at zero. Omit `--tab-index` to skip SSH commands across the whole workspace. See [control commands](CONTROL.md).

To build a workspace without connecting first, open **Workspaces → New from profile…**. Choose the first profile, select **Start layout** and enter a new workspace name. Add more tabs or split panes before choosing **Create workspace**. Cancel leaves the catalog untouched. Existing workspaces keep their names and contents, even if another window takes your chosen name while you edit.

Choose **Manage… → Organize tabs…** to edit the saved layout without opening sessions. Pick a tab, edit its title or clear it for automatic naming, then use the arrow, pin and remove controls to arrange the layout. Pinned tabs open first. The arrows move tabs within their pin group. **Select on open** chooses the tab that will have focus when the workspace opens. The last tab must stay. **Save tab changes** checks for changes from other windows and leaves live sessions untouched. **Reset tab changes** discards the draft and keeps the editor open.

Use **+** in **Organize tabs** to add a tab without making a connection. Search by profile name or host with the same filters as the profile picker. Review the destination and choose **Add tab**. The workspace stores an SSH profile by name and looks it up on open. For a local profile it stores a copy of the executable, arguments and working directory. Adding a tab keeps the original startup tab selected unless you choose **Select on open**.

**New from profile…** and **+** also list saved SSH groups. Search by group name, member profile or SSH address and review the entire group before continuing. Filtering finds groups and keeps every member. The default **Tabs** gives each host an independent tab. To see the group in one tab, choose **Columns** for side-by-side panes, **Rows** for stacked panes, or **Grid** for three or more hosts. The first host gets focus. You can adjust the splits in **Edit panes…** before saving. The workspace remembers those profile names even if you change the group later. Opening the workspace uses the profiles as currently configured and starts independent sessions without broadcast or the group’s login limits.

To use part of a group, choose a saved recipient set such as **Fleet / Canaries**. You can search by set name or by one of its hosts and choose the same layout options as for a full group. Review the selected hosts in group order before adding them. An unavailable host outside the set does not block you. If the roster, set or a selected profile changes during review, reopen the picker to see the new targets.

Inside **Organize tabs**, choose **Edit panes…** to name a pane, change its position or choose **Focus on open**. Click a number in the layout preview or choose a pane from the list. The highlighted pane is the one being edited. When a layout is too dense for readable buttons, use the list and the position shown beside **Focus on open**. The arrows swap neighboring panes in layout order and preserve the divider proportions. Removing a pane expands its sibling to fill the space. A tab always retains at least one pane. **Cancel** discards edits to the current split. **Apply pane changes** returns to the tab editor, where **Save tab changes** writes all staged edits together.

In **Edit panes**, use the icons beside the heading to arrange the entire tab into **Columns**, **Rows** or a **Grid**. The grid appears for three or more panes and fills each row from left to right. These arrangements keep the current pane order.

To make one shell larger, select it in the preview or **Pane to edit** and choose the icon with a large left or top pane. The selected pane moves to the first position and gets 60% of the width or height. Other panes keep their relative order. Names and launch settings stay with each pane. The pane marked **Focused on open** still gets keyboard focus when the workspace starts. Adjust individual dividers before applying, or choose **Cancel** to return to the original split.

To add a neighboring pane, select the pane to divide in **Edit panes** and use **+**. Pick a profile and choose **Split right** or **Split below**. Both halves start at 50%. The editor selects the new pane so you can divide it again, while the saved focus stays on the original pane. Use **Apply pane changes**, then **Save tab changes**.

**Replace pane from profile** changes just the selected pane. Review the current source and the replacement, then choose **Replace pane**. The pane keeps its name, text size, position and focus. The old startup command, directory or session binding is removed from this pane. A running session stays connected. Use **Apply pane changes** and **Save tab changes** to keep the replacement.

For an ordinary SSH pane, choose **Startup…** next to the destination in **Edit panes**. Enter an absolute remote directory, a command, or both. A command with no directory uses the remote login directory. **Clear both** restores the profile defaults, including its starting directory. Review the destination and choose **Apply startup**, then **Apply pane changes** and save the layout. Editing never connects to the server. Commands run on restore and are stored in plain text in the workspace, so keep credentials out of them.

**Choose saved…** searches the saved command library by name or command text. It copies the selected line into the draft for review, keeping the directory you entered. You can edit the copy without changing the library. If someone edits the saved command while the chooser is open, review it again before using it. Live shell history and its reported folders are available only from the connected pane’s startup editor.

Startup settings stay bound to the SSH host, port, user and host-key alias. If the profile is missing or points to a different account, you can remove its old startup settings. Review the replacement destination before configuring a new command.

For a local pane, **Startup…** lets you browse for a Windows folder or type an absolute drive path, including a project folder you plan to create later. Clear the field to remove the saved working directory. This keeps the saved executable and arguments intact and leaves the original profile alone. If WSL uses `--cd`, that argument still selects its Linux directory.

Use the slider to set the width of the left side or the height of the top side as a percentage. Choose **50/50** to balance a split or **Rotate split** to switch between columns and rows. For nested splits, **Divider to edit** starts with the divider closest to the selected pane. Choose an outer divider to resize a whole group of panes.

Choose **Manage…** beside a saved workspace to rename or remove it. A renamed workspace still switches to its existing window. Removing the saved layout asks for confirmation and leaves any open windows and sessions running. If you save a new workspace under the old name, it has its own identity.

Choose **Manage… → Pin workspace** to move a layout to the top of the unfiltered Workspaces list and the **Find workspace…** picker. Pins follow renames and are stored in the current profile catalog. Search results still rank by how well they match the query. Choose **Unpin workspace** to return the layout to alphabetical order.

In **Manage…**, choose **Duplicate…** to save the recipe under another name. The copy keeps the original tab layout and profile references, has its own identity for **Switch workspace**, and can be managed independently. Saving the copy does not open it.

Choose **Manage… → Export workspace…** to save one workspace as a JSON file. Use **Import workspace…** on the Workspaces page to review its pane sources, startup commands and local executables, then save it under a new name. Under **SSH profiles**, keep each saved name or choose a compatible profile from the current catalog. Each choice updates all panes that refer to that name. Use **Refresh SSH profiles** if you edit a profile during review. You can keep missing references for later and repair them from Workspaces. Local executable and recording paths may need adjustment on another installation. Open the imported layout separately when you want to start its panes.

Use a locally configured SSH profile for jump hosts, host-key pins or aliases, and durable sessions. An inline SSH pane uses ordinary host-key verification and keeps interactive or unauthenticated sign-in. If it named a key, agent, or saved credential, the review shows that the pane will prompt for a password. Inline dotfile and tool sync, local forwards, custom group prompts, and RustMUSH services require a local profile. Imported layouts support up to 64 tabs and 256 panes. Workspace replays read regular files and their sidecars from local drives.

Run `w11term --import-workspace "shared desk.json"` to open the same review directly. Add `--profiles PATH` to pick the profile catalog used by the review. The new window starts on Workspaces, and saving adds the reviewed layout to the catalog for a separate launch.

Use `w11term-cli import-workspace "shared desk.json"` to review the structured launch recipe offline. Repeat with the returned `--review` token and the same options to save it. [CLI workspace import](CONTROL.md#portable-workspace-files)

If an SSH profile was renamed or removed, choose **Manage… → Repair SSH profiles…**. Choose a saved profile for each missing name you want to replace. A choice applies to every pane that refers to that name. Startup commands and durable sessions still require compatible SSH accounts. The repaired layout takes effect the next time you open it.

Existing catalogs load automatically. Saving or editing a workspace writes catalog version 2, which requires a build with workspace management support.

Each restored pane receives a new process-local control ID. SSH panes normally start a fresh shell. A saved durable pane can return to its original shell. Named profile references use the current profile settings. Ad-hoc SSH panes retain their connection options and key paths. Replay panes reference their original capture files. Workspaces are stored in `%LOCALAPPDATA%\w11term\workspaces.json`, or in `W11TERM_DATA_DIR` when set.

To give an ordinary SSH pane a startup command, choose **More → SSH & profiles → Workspace startup…**, enter a remote command or an absolute starting directory, and choose **Apply to pane**. Then save or update the named workspace. Reopening it sends the command as an SSH exec request on a fresh PTY. For example, set the directory to `/srv/game` and the command to `tail -f logs/server.log`. A directory alone starts an interactive shell there. Directory selection requires a POSIX-compatible remote shell. Clearing both fields restores the profile’s default shell.

When the connected SSH shell reports a folder for this host, **Use current folder** copies the path into **Remote starting directory** and keeps any command you typed. Review the resulting startup action before choosing **Apply to pane**. Nothing runs until you reopen the saved workspace.

Use **Choose…** beside **Remote command** to search saved commands and completed commands from this SSH login. You can search by command text, saved name or recorded directory. Only single lines up to 4,096 bytes without hidden formatting are eligible. Choose **Use recorded directory when available** to bring over the working directory from the start of that command. Otherwise the directory you entered stays in place. Review the full line in the editor before applying it. Shell history comes from the remote host, and saved workspaces store commands as plain text.

The recipe belongs to that pane in the saved workspace and is bound to its SSH host, port and user. Editing the recipe leaves the running session alone. After the client sends a startup command, a lost connection leaves the pane available for inspection. Reopen the workspace explicitly to run the command again. Directory-only shells retain their normal reconnect behavior.

**Settings → Import OpenSSH config** previews aliases from your Windows SSH config. You can also open the preview from **OpenSSH aliases…** in Quick Connect. Choose **Browse…** to select a different file and preview it, or type a path and choose **Preview hosts**. Search by alias, hostname, user, or port. Alias and hostname terms accept abbreviations, and space-separated terms narrow the same results together. Pick an alias to see its destination, identity, jump hosts and any unsupported directives. **Connect once** opens a native SSH tab using the reviewed settings and keeps the preview available. **Save profile** creates an editable w11term profile. The preview reads the selected file, and routes or trust settings that cannot be represented are flagged before connecting or saving.

Choose **Edit and test…** to open the reviewed alias in a separate New Profile tab. If its name is taken, the editor suggests a free name. You can change the route, use **Test connection** or save the profile. Opening the draft leaves the preview and its filter in place and makes no connection or file changes.

Both the preview and group review accept the command palette’s search operators. Try `^web :2300$ !staging` to find web aliases on port 2300 and exclude staging. Choose **?** beside either search box for examples.

Choose **Create SSH group from aliases…** to review several aliases together. The group review starts with the preview's search. **Check shown aliases** checks eligible aliases on the current page. Checks carry across filters and pages. An alias can reuse an identically configured saved SSH profile. Edit the profile name for any new profile, including aliases whose original name is already taken. Saving creates the group and any new profiles together. Open the saved group from **SSH host groups** when you are ready to connect.

If your config starts with `Include config.d/*.conf`, aliases and `ProxyJump` hosts in those local fragments appear in the same preview. Relative include paths start at `%USERPROFILE%\.ssh`, including when you select a config elsewhere. Matching filenames are read in lexical order. An `Include` inside a `Host` or `Match` block is flagged for the aliases it could affect. Saving a profile takes a snapshot of the settings you previewed. Import supports one explicit `CertificateFile` per endpoint, with a private key file or with the Windows SSH agent.

When `IdentityFile` points to a plain OpenSSH public key on a local drive, w11term previews and saves its SHA256 fingerprint as **Specific SSH agent key**. Each jump host can use a different key. A missing or invalid `.pub` file is reported in the preview. If the same endpoint specifies `CertificateFile`, w11term uses the agent with that certificate and keeps the fingerprint as an explicit check. A `CertificateFile` without an `IdentityFile` selects its matching agent key automatically. [OpenSSH IdentityFile](https://man.openbsd.org/ssh_config#IdentityFile)

OpenSSH import reads `IdentityAgent` for each destination and jump host that uses agent authentication. It accepts local Windows named pipes and `SSH_AUTH_SOCK` or `$SSH_AUTH_SOCK`. For a host with `IdentityAgent none`, import uses an explicitly configured private `IdentityFile` when supplied and reports an unavailable profile otherwise. [OpenSSH IdentityAgent](https://man.openbsd.org/ssh_config#IdentityAgent)

Imported `ProxyJump` routes use SSH `direct-tcpip` channels. Each jump host and the final destination have their own authentication and host-key checks. The resulting SSH shell and its SFTP drawer use the destination connection. For a manually configured profile, `proxy_jump` is an ordered array of objects with `host`, `user`, optional `port`, `auth` and optional `host_key`. Each hop supports the same authentication choices as the destination.

In **SSH jump hosts**, choose **From profile…** to search saved SSH profiles by name or address. Review the selected profile’s jump hosts and destination, then choose **Append jump hosts** to add them in that order after any existing hops. The draft gets an independent copy of the SSH settings. The original profile stays unchanged, and Windows vault passwords must be entered again on first login. The route can contain up to eight jump hosts.

In the SSH profile editor, expand **SSH jump hosts** to add or change the route. Use each hop’s **Actions** menu to edit, reorder, or remove it. Apply the hop edit and save the profile. New connections visit the hops from top to bottom before opening the destination shell. Each hop has its own authentication, host-key settings, connection timeout, and keepalives. For private-key authentication, use **Browse…** to select the key or enter a path. Relative paths resolve beside `profiles.json`.

Choose **Settings → Keyboard** to edit shortcuts for panes, tabs, the command palette, the pane picker and workspaces. Select **Edit…**, enter a chord such as `Ctrl+Alt+Right` or `F8`, and choose **Save shortcut**. **Clear shortcut** releases its key for the terminal. **Restore default** restores that action’s original binding. The editor identifies conflicts, and pane menus show the current bindings. Changes apply immediately and persist in the per-user settings file.

| Pane action | Default shortcut |
| --- | --- |
| Split right or below | Ctrl+Alt+Shift+Right or Down |
| Focus a neighbor | Ctrl+Alt+Arrow |
| Resize the focused split | Alt+Shift+Arrow |
| Zoom pane or restore layout | Ctrl+Alt+Shift+Z |
| Close focused pane | Ctrl+Alt+Shift+W |

Open **+ → New Profile…** and start typing the profile name. Press Tab to move through the form, enter the host, port and user, then choose **Authentication**. Any key or certificate fields appear directly under that choice. Choose **Save** beside the name to add the profile without contacting the server. The editor stays open for further changes. **Save and connect** saves the profile and opens the SSH session. A duplicate name is rejected.

You can paste `play@conclav.io:6792`, an `ssh://` URL or a command such as `ssh -p 2222 -i "C:\Work Keys\id" ops@build` into **Host** on a new profile. Review the destination and choose **Fill fields**. This replaces Host, User and Port (22 if omitted). A supplied identity selects private key authentication and clears any previous certificate. Without an identity, the authentication choice stays as entered. The command is never executed. Supported options are `-l`, `-p`, `-i`, `-J`, `-o IdentityFile=…` and `-o ProxyJump=…`.

For a route such as `ssh -J ops@edge:2201,dev@inner -i game.key pilot@game`, give each jump host an explicit user and address. Each hop starts with SSH agent authentication. The key applies to the destination. **Review SSH command** in Quick Connect opens a separate New Profile draft with **SSH jump hosts** expanded. Review or change each hop before using **Test connection** or **Connect without saving**. Use **Import OpenSSH config** for aliases that need settings from a config file.

Each time you choose **+ → New Profile…**, you get a fresh tab. You can work on several connections at once and switch back to a draft without losing its settings or test result. The tab shows the host and any nonstandard port until you give the profile a name. Use **Find tab** to jump back to it.

Choose **Test connection** beside **Authentication** to try the current SSH settings before saving a new profile, an edit or a duplicate. The test uses the values in the form, even if the profile has no name yet. It checks the jump hosts, verifies the destination and signs in, then disconnects without requesting a shell, running setup tasks or starting forwards. The footer shows the current step and the address of the jump host or destination, then the result. **Cancel test** or edit the connection to stop the attempt. Accepting a new host key still writes to `known_hosts`. For a Windows vault password, testing prompts for the password and leaves the vault unchanged.

From anywhere in the SSH profile editor or Quick Connect, choose **Test connection** in the command palette or assign it a shortcut under **Settings → Keyboard**. It starts unassigned. The shortcut only applies to those forms, so the same keys still work in a shell.

After a successful test, expand **Verified SSH route** under Authentication to inspect the destination and each jump host. The total setup time is broken down by TCP connection (including DNS) or tunnel, key exchange and authentication. Times include any waits for you to answer prompts. If a step fails, the footer names the step and host, shows the time spent on that step and gives the error. Expand **Failed SSH test timings** in the editor or Quick Connect to see the total time and each step up to the failure. The last step is marked **failed**. The section appears only if SSH setup started.

You can select and copy key fingerprints and review the authentication methods and negotiated algorithms from that login. You can name the profile and change its tab color, color scheme, text size or scrollback limit without interrupting a test or losing the result. Editing the connection or starting another test clears the previous result.

Optional settings start collapsed. **Connection settings** includes host verification, agent pipe, timeouts, keepalives and reconnect. **Terminal and appearance** includes scrollback, colors, text size and TERM. Open **Device key** to generate a key or **Game and sound** for player preferences.

The action bar stays visible while you scroll. When you test, connect or save, the editor explains what needs correcting and takes you to the field, even if you scrolled past it. It also opens **Connection settings**, **Terminal and appearance** or **Game and sound** when the field is inside a collapsed section.

Opening **SSH jump hosts** just to look is fine. For a pending edit, choose **Show jump edit** in the action bar to return to the address field or review a copied route, even when the section is collapsed. Resuming a profile draft also reveals the pending edit. Choose **Apply jump host** to keep a manual edit or **Append jump hosts** to accept a route. **Discard jump edit** leaves your other edits intact.

**Settings → Profiles → Edit…** or **More → SSH & profiles → Edit current profile…** opens an existing profile with its saved values. **Save changes** updates it without opening or disconnecting a session. **Save and connect** opens the updated connection. Connection changes apply to new sessions. Sound and game options update open tabs. Edits preserve unrelated fields and unchanged relative key paths, refuse name collisions, and report a conflict if the profile changed on disk while the editor was open. Saving atomically replaces the file. Only key paths are stored in the configuration.

From the profile editor, **Duplicate saved profile…** opens a copy of the last saved settings, including key paths and custom fields. Give the copy a name, then choose **Save copy** or **Save and connect**. **Delete profile…** asks you to confirm the saved name. Open sessions in this window keep running independently, and key files stay on disk.

To connect once, open **+ → New Profile…**, enter the SSH details and choose **Connect without saving**. The profile name can stay blank. The connection uses the usual authentication and host-key checks, and relative key paths still resolve beside the current `profiles.json`.

For a shorter route, choose **+ → Quick connect…** or search for it in the command palette. Paste an explicit address such as `play@conclav.io:6792`, `ssh://play@conclav.io:6792`, or `user@[2001:db8::1]:2222`, choose authentication, and select **Connect**. Quick Connect uses the existing host-key and authentication prompts. It leaves the profile catalog untouched.

In Quick Connect, choose **Test connection** beside **Authentication** to check sign-in before starting a shell. You can cancel the test, switch tabs while it runs, or expand **Verified SSH route** after success to check the host key and timings. A test leaves recent addresses and saved profiles unchanged. Accepting a new host key still saves it in `known_hosts`. Editing the connection cancels the test and clears its result. **Connect** starts a fresh login.

Choose **New Profile…** in Quick Connect to copy the address, authentication fields and remote starting directory into a separate draft. A successful test follows the copy, including the verified route and timings. Naming the profile keeps the report. Changing the login clears it in that draft alone. The report stays in memory and never fills the profile’s **Host fingerprint** field. Opening the draft keeps Quick Connect intact and leaves recent addresses unchanged. Switch back to the Quick Connect tab or cancel the profile to resume editing the SSH address.

From an SSH pane, run **Copy SSH address** in the command palette to copy its original `user@host:port` for Quick Connect. The command copies only the destination, even if you renamed the tab or changed the saved profile. Authentication, jump hosts and startup settings stay out of the clipboard.

For troubleshooting, choose **Copy verified SSH route** in the command palette after a successful test or from a connected SSH pane. The plain-text report identifies its source and lists the destination and each jump host, including usernames, host-key aliases, public fingerprints, authentication methods and negotiated algorithms. Test reports also include setup timings. Check those details before sharing. The report excludes passwords, private keys, file paths and terminal output.

You can also paste `ssh -p 6792 -i "C:\Keys\game key" play@conclav.io` into **SSH destination** and select **Review SSH command**. Quick Connect reads the destination and the `-p`, `-l`, `-i` and `-o IdentityFile=path` options into the editable form. Quoted paths are literal. Review the result and choose **Connect** to start the native SSH session. Other options and remote commands are rejected. [OpenSSH command reference](https://man.openbsd.org/ssh)

To open a Unix shell in a specific folder, enter an absolute path such as `/srv/my project` in **Remote starting directory**. Find it in Quick Connect or under **Connection settings** when creating or editing an SSH profile (`remote_starting_directory` in JSON). Paths are literal, including spaces. Leave it blank for the server's default shell startup.

The profile directory applies on connect and reconnect. An explicit workspace startup or split directory takes precedence. This requires a server that accepts SSH exec requests and is unavailable for durable and RustMUSH profiles. **Test connection** validates the path format and checks sign-in without starting a shell or checking that the folder exists.

**Recent addresses** lists the last 12 distinct destinations submitted through Quick Connect. Choose one to fill the editable destination field, then select **Connect** when ready. The history survives restarts and stores addresses only. Use **Recent addresses → Forget address** to remove one entry or **Clear recent addresses** to empty the list. Both actions leave the current draft and saved profiles intact.

Choose **Find recent SSH address…** from the command palette or **Recent addresses** to search by username, host or port. You can assign a shortcut in **Settings → Keyboard** (`find_recent_ssh_address`, unbound by default). For example, `ops :2222$ !test` finds matching logins on port 2222 and excludes test hosts. Press **Enter** to review the original address in a separate Quick Connect draft, or **Esc** to go back. Reviewing a result leaves unfinished drafts intact and starts no connection.

Select the open pane count or press **F4** to browse live panes for that SSH login across windows. **Esc** restores your search. **Ctrl+Shift+C** copies the selected `user@host:port`. **Ctrl+Enter** opens a new profile with that username, host and port. You can choose authentication and test the connection before saving.

When a saved SSH profile has the same username, host and port, its name appears alongside the recent address. Search by that name or combine it with a port. If several profiles match, the finder shows the matching name and a count of the others. Select the profile name or press **F3** to browse those saved profiles. **Enter** there uses the saved authentication and route. **Esc** returns to the same history search. Selecting the address itself still opens Quick Connect with its defaults.

If the same SSH username, host and port are already open, choose the count beside **Quick connect** (for example, **2 open**) to preview those panes across windows. Search by tab name, profile or folder and press **Enter** to switch to the existing pane. **Escape** returns to the address field. Browsing leaves your draft and recent addresses intact. **Connect** still starts a new login.

Select a full `user@host[:port]` address or `ssh://` URL in a terminal and choose **Quick connect from selected address** from More or the command palette. It opens a separate Quick Connect draft with the selected destination. Review the address and authentication before choosing **Connect**.

Once a one-off SSH pane is connected, choose **Save SSH connection as profile…** from the More menu or command palette. Enter a new name to add the connection to the profile list and bind it to the current pane. The SSH session and its scrollback stay in place. The profile records the authentication method and any key file path. Passwords and keyboard-interactive answers stay in the session.

If you chose a starting directory in Quick Connect, a directory split or a directory-only workspace, the new profile remembers that folder. Changing folders in the shell leaves this setting alone. Workspace commands and their working directories stay in the workspace.

In a one-off interactive PowerShell or named WSL pane, choose **Save local shell as profile…** in the More menu or command palette. Pick a new name to keep the launch settings and original starting folder. The running process stays in its current directory. This also works after opening a project from File Explorer or the Windows folder picker. The action is unavailable on an already named profile or a shell launched to run a command.

The same destinations work with `w11term ssh`. The optional `--port` flag takes precedence over a port in the address.

In a local shell profile editor, **Duplicate saved profile…** copies the saved executable, arguments, starting directory and scrollback settings. Change the name or settings and select **Save copy**. **Delete profile…** removes a custom profile after confirmation and leaves open shells running. If you customized an automatically discovered PowerShell profile, **Restore defaults…** removes its saved overrides and keeps the installed shell in the menu.

The More menu displays **On**/**Off** for fullscreen, mute, game mode, alternate-screen wheel keys, remote named sounds, and asset synchronization, using the active terminal’s effective settings. Terminal-only actions are disabled when a settings/form tab is selected.

Use **More → Window → Always on top** or the command palette to keep the current window above ordinary windows. The action shows its current state, works from any tab, and lasts until you turn it off or close that window. Assign a shortcut under **Settings → Keyboard**. [Windows window positioning](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowpos)

Choose **Enter drop-down mode** in the command palette to use the upper half of the current monitor’s [work area](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-monitorinfo). The taskbar stays clear. Switch tabs, minimize and summon the window, or press **F11** twice to visit fullscreen and return. **Exit drop-down mode** restores the original size, position and maximized state. Assign **Toggle drop-down mode** under **Settings → Keyboard** to switch layouts without opening the palette. The global summon shortcut below controls visibility independently.

Choose **Set drop-down height…** in the palette to dock a normal window or resize an existing drop-down. Pick a preset or type a whole percentage such as `37%` and press **Enter**. The picker accepts 25 through 90 and marks the current height. **Escape** leaves the layout unchanged. The chosen height lasts for this window.

Choose **Enable drop-down auto-hide** in the palette to minimize this drop-down when you switch to another app. Restore it with the taskbar or its summon key. Auto-hide stays off by default and pauses in fullscreen. Use **Disable drop-down auto-hide** to turn it off, or bind **Toggle drop-down auto-hide** in Keyboard settings. `--drop-down-auto-hide` starts a drop-down with auto-hide enabled. Pair it with `--drop-down=60` to choose a height.

Search the command palette for **Set global shortcut to summon this window…**, or open **Settings → Keyboard → Summon this window**. Assign a system-wide shortcut such as **Ctrl+Alt+F8** to bring that window forward from another app. Press it again while that window has focus to minimize it. Windows start unassigned unless launched with `--summon-key`. **Clear shortcut** or close the window to release it. Pick two modifiers or a function key with Ctrl or Alt. [Windows reserves F12](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey). If another app or window already uses the new shortcut, the previous one stays active.

Choose **More → Window → Enter focus mode** or look up the action in the command palette to hide the current window's tab strip and toolbar. The compact title bar keeps **Exit focus mode** and the Windows caption controls. Tab and pane shortcuts still work, and **F11** can toggle fullscreen independently. Focus mode resets when the window closes. Assign a shortcut under **Settings → Keyboard → Toggle focus mode**.

Choose **More → Terminal → Terminal inspector** to see the focused pane’s cell grid, text area in physical pixels, DPI, in-band resize subscription, primary or alternate screen, mouse and keyboard modes, bracketed paste and synchronized output. The panel follows focus across splits and tabs. It reads the local parser, so it can show a pending synchronized update while the terminal still displays the last committed frame. Close it with **×** or the More menu. To inspect a background pane, run `w11term-cli inspect --pane ID`. [Control protocol and example](CONTROL.md#live-pane-inspection)

After an established SSH connection ends, **Disconnects** shows how many times this pane has gone offline and how long the current interruption has lasted. The clock keeps running through retries and freezes when a replacement connection succeeds. Hover over the line for the original connection number and local time. A manual disconnect counts too. This works with inbox notifications off.

**Reported directory** shows the shell’s latest folder URI, including while idle. Check it when the tab tooltip has no folder. For example, a nested SSH login can report a different hostname. The inspector shows that report even when folder actions can’t use it.

When shell integration reports a command start, the inspector shows the running command, its starting directory when available, and a live elapsed time. A matching directory appears only once. If the shell reports a new directory, both are shown. The control reply supplies the full shell-reported command line and its capture ID. When the command finishes, look up that ID in command history.

Choose **Find running commands…** from More or the command palette to see active shell captures across the window, longest-running first. Search by command, starting directory, pane name, profile, or SSH address. **Enter** focuses the source pane, and **Esc** returns to the original pane. The list refreshes while open and removes completed or disconnected commands.

Start with `cwd:here` to find commands that started in your current folder, or `ssh:here` to find commands sharing your current SSH connection. Combine them with literal or fuzzy terms, for example `cwd:here ssh:here build`. If the active shell reports a new folder, the picker updates while each running command keeps its original starting folder. A leading apostrophe searches for the filter word itself.

Press **F6** or check **Fuzzy search** to find an active command by abbreviation. Try `gst ^ops@ !debug` to find a running **git status** on an SSH session for `ops` and exclude commands or panes containing `debug`. Matches rank by relevance, with the longest-running first when ranks tie. Press **F1** or choose **?** for syntax help. Literal matching is the default for shell text and paths.

Choose **Show recent command output** or press **F9** to preview up to six terminal rows from the highlighted command, including its current unfinished line. The preview updates about once a second and labels omitted rows. It leaves focus in your current pane and pauses during synchronized updates. Alternate-screen applications can be viewed in their source pane.

Scripts can read the same sample with `w11term-cli get-running-output` using the command's `start_token` from `inspect` or the `command-started` event. [Running command output](CONTROL.md#running-command-output)

Use `w11term-cli wait-running-output` with the same token to wait for a status line from that command. It accepts literal text or a regular expression. [Running command output waits](CONTROL.md#running-command-output)

Use `w11term-cli wait-command --start-token` to get that command's exit status and full retained output. The same token works if the command finished before the script began waiting. [Completed shell commands](CONTROL.md#completed-shell-commands)

Use `w11term-cli interrupt-command` to send Ctrl+C to an exact running capture on SSH or local PowerShell without switching panes. [Running command controls](CONTROL.md#running-command-output)

In **Find running commands…**, highlight a command and press **F10** or choose **Interrupt selected command…**. Check the command and source pane, then choose **Send Ctrl+C** or press **Ctrl+Enter**. **Esc** dismisses the review. The picker confirms the write while you stay in your current pane.

Keep the picker open to see the interrupted command's exit status when the shell reports completion. **View command output** opens that exact captured result in command history.

Highlight a result and choose **Notify when selected command finishes** to watch it while keeping your current pane. The Attention inbox opens the capture from that notification. Choose **Cancel selected command notification** to disarm it. **F8** toggles the watch for the highlighted result. The watch ends if the selected capture is replaced or its session disconnects.

For an SSH pane, the inspector shows the connection state and the current step and endpoint during login or reconnection. If the connection ends during a failed step, the inspector keeps the step and error visible. Once connected, expand **Verified SSH route** to see the destination and each jump host with its verified SHA256 host-key fingerprint and any configured host-key alias. Each peer shows the initial key exchange, host-key algorithm, cipher, and whether strict key exchange was negotiated. The route disappears when the authenticated connection ends.

For each peer, the same view shows the sign-in method the server accepted. For public-key sign-in it includes the user key fingerprint, whether it came from a key file or agent, and the issuing CA fingerprint for a user certificate. It also shows any completed password or keyboard-interactive steps after the key. Scripts can read the same details from `w11term-cli inspect`. [Control reply fields](CONTROL.md#waiting-geometry-tabs-and-events)

**SSH transport** shows the connection’s ID, and **Other panes** lists the other live panes sharing that login. A split that reuses the connection shows the same transport ID. A separate login to the same profile gets a different one. The list updates as panes connect and disconnect.

Move the pointer over the focused pane to read its column and row, counted from 1 at the top-left of the visible grid, including while viewing scrollback. **Hyperlink** shows the allowed OSC 8 target or a detected URL under that cell. Moving into the padding or another pane clears the readout. Hovering leaves keyboard focus and the link destination alone.

The **More → Settings** command opens profile management, the terminal font selector and programming-ligatures toggle. The selector includes only installed Cascadia Code, Cascadia Mono, Consolas, JetBrains Mono, Monaspace-family, and Fira Code fonts. Changes apply across the window's terminal tabs and are saved automatically to `%LOCALAPPDATA%\w11term\settings.json`. `W11TERM_SETTINGS_PATH` can override that file for portable configuration or isolated tests. Settings and New Profile tabs use native controls and do not send their typing into an SSH session. The plus menu also includes the terminal lab.

Programming ligatures default to enabled for adjacent ASCII cells with matching attributes. Monaspace also enables its programming-ligature feature sets. DirectWrite shapes connected scripts even with programming ligatures disabled. Font changes recalculate cell geometry and resize existing sessions. PNG capture uses the same font and shaping settings as the live pane. [Monaspace features](https://github.com/githubnext/monaspace#code-ligatures)

The terminal follows **Windows Settings → Accessibility → Text size** by default. Changing the slider and choosing **Apply** updates the cell grid in open panes. Terminal zoom sets the base font size, and **Reset font size** restores that base before Windows scaling is applied. Turn off **Follow Windows text size** in w11term Settings for a grid sized by terminal zoom and display DPI.

In w11term Settings, choose **Default cursor style** for a steady or blinking block, bar, or underline. The choice applies in the current window and is saved for new windows. Applications can still set their own cursor style. When they reset it, the pane uses your preference again. Blinking follows the Windows caret interval.

Set **Cursor guide** to **On** for a horizontal rule at the focused pane’s live cursor row. Choose **Follow applications** to let an editor show or hide the rule with iTerm2’s `OSC 1337;HighlightCursorLine` sequence. The guide is off by default. It stays visible while the caret blinks and disappears while browsing scrollback or when the application hides the caret. [iTerm2 cursor guide](https://iterm2.com/documentation-escape-codes.html#cursor-guide)

SSH supports OpenSSH private keys supplied with `--identity`, protected w11term device keys, the Windows OpenSSH agent (the default for `ssh user@host`), `--auth none`, `--auth password`, and `--auth keyboard-interactive`. Password and MFA challenges use native dialogs. Hidden answers never enter terminal input, profiles, event logs, or recordings. The **Password** method keeps a successful password in memory for reconnection. One-time codes are requested again. Passphrase-protected OpenSSH key files can be unlocked directly in a masked dialog. The passphrase unlocks the file locally and is cleared after each attempt. Choose **Keep this key unlocked for reconnects** to retain the decrypted key in memory after authentication. The choice applies to that SSH session and key file. The key is released when the pane closes or its SSH worker ends. An independent pane or a changed encrypted file prompts again. Direct unlock supports OpenSSH keys with up to 1024 bcrypt rounds. The SSH agent can also supply a previously unlocked key.

Choose **Windows vault password** when editing an SSH profile or jump host to save a successful password in Windows Credential Manager for your Windows account on this PC. Future connections look it up after verifying the server key. If the password is missing or rejected, the masked prompt lets you sign in and save the accepted password. The credential is scoped to the SSH host, port, username and verified host key. The profile contains only `"auth": "windows-vault"` and its opaque `credential_ref`. In a saved profile’s editor, choose **Forget saved password…**, select the destination or jump host if more than one is listed, then check the endpoint and confirm **Forget password**. This clears the Windows vault entries for that reference. Duplicating an SSH profile gives the copy its own vault references, including for jump hosts. Enter the passwords on first login to the copy. If older profiles in this catalog still share a reference, change the authentication on the other entries before choosing **Forget password**. A later successful sign-in can save the password again. [Windows generic credentials](https://learn.microsoft.com/en-us/windows/win32/api/wincred/ns-wincred-credentialw)

Choose **Private key file** in Quick Connect or an SSH profile, then use **Browse…** to select the file through the Windows dialog. The picker starts beside the entered path when that folder is available locally, or in your OpenSSH `.ssh` folder when it exists.

SSH sign-in accepts key and certificate files up to 1 MiB each and waits up to 15 seconds for each file. Other SSH sessions keep running, and you can close the pane while it waits.

Choose **Specific SSH agent key** when an SSH destination or jump host should receive a single plain key from the Windows SSH agent. Select **Load agent keys** and pick a key by its comment and SHA256 fingerprint, or enter the fingerprint yourself. A missing or rejected selection stops authentication. From the command line, use `w11term ssh user@host --agent-key SHA256:…`. The profile stores only `"auth": "agent-key"` and `"agent_fingerprint": "SHA256:…"` for this choice. [OpenSSH identity selection](https://man.openbsd.org/ssh_config#IdentitiesOnly)

Use **SSH agent pipe (optional)** in Quick Connect or a profile to choose a local agent, for example `\\.\pipe\work-agent`. Jump hosts have their own field. The key picker and authentication use the same pipe. Leave the field blank to try the process's `SSH_AUTH_SOCK` and use the Windows OpenSSH agent when it is unset. Enter `SSH_AUTH_SOCK` to require that environment variable. The CLI accepts `--agent-pipe PIPE`, and profiles store this as `agent_pipe`.

If your SSH server trusts a user CA, choose **User certificate file (optional)** beside the private key. Each destination or jump host can have its own matching OpenSSH user certificate. From the command line, use `w11term ssh user@host --identity KEY --certificate KEY-cert.pub`. In a profile, the fields are `"auth": "identity"`, `"identity"`, and `"certificate"`. w11term uses the selected certificate for that endpoint and reports a rejected or mismatched certificate as a login error. [OpenSSH user certificate configuration](https://man.openbsd.org/ssh_config#CertificateFile)

If the signing key is in your Windows SSH agent, choose **SSH agent with user certificate** and select the certificate file. w11term finds the matching key in the agent and uses it to sign. From the command line, use `w11term ssh user@host --certificate KEY-cert.pub` with the default agent authentication, or add `--agent-key SHA256:…` to require a specific signing fingerprint. The profile fields are `"auth": "agent-certificate"`, `"certificate"`, and the optional `"agent_fingerprint"`. [OpenSSH CertificateFile](https://man.openbsd.org/ssh_config#CertificateFile)

SSH sign-in dialogs show the server address and account separately, including when a jump host requests credentials. When a server accepts a key or certificate and asks for a password or keyboard-interactive challenge to finish authentication, w11term opens a **Verify SSH sign-in** dialog. This also works with agent keys. If the server offers both methods, w11term tries keyboard-interactive first. It requests fresh answers for each connection, including reconnects. [OpenSSH authentication methods](https://man.openbsd.org/sshd_config#AuthenticationMethods)

The first connection to an unknown host shows its algorithm and SHA256 fingerprint. **Accept and save** writes the public key to OpenSSH `known_hosts`. Cancel stops the connection. A changed known key fails without offering to replace it. An explicitly verified `--host-key SHA256:...` pin remains an alternative. Headless probes fail on unknown hosts instead of opening a dialog.

w11term logs the line number of a damaged `known_hosts` entry it cannot associate with the connection. A damaged record that selects the current host still stops sign-in with its line number.

w11term reads up to 16 MiB of `known_hosts` and stops sign-in if the file exceeds that limit. When saving a new key, it checks the file again under an exclusive lock. Saving requires a regular file with a single hard link and a directory path without reparse points. If you manage trust through a linked file, add the verified key there yourself before connecting.

To trust a fleet’s SSH host CA, add its public key to `%USERPROFILE%\.ssh\known_hosts`.
For example, a line beginning with `@cert-authority *.example.net ssh-ed25519`
followed by the CA’s base64 key covers that domain on port 22. For port 2222 use
`[*.example.net]:2222` as the host pattern. Each ProxyJump hop uses its own
hostname, port and trust entries.

For a matching CA entry, w11term requests an OpenSSH host certificate and
checks its signature, host principal, validity interval, critical options and
revocations. A valid certificate from the trusted CA can authorize a rotated
host key without a first-connect prompt. A profile fingerprint still pins the
individual host key. Durable sessions and folder grants retain their existing
host-key binding. The supported host certificate and CA key types are Ed25519
and ECDSA P-256, P-384 and P-521. [OpenSSH known_hosts format](https://man.openbsd.org/sshd.8#SSH_KNOWN_HOSTS_FILE_FORMAT)

When you connect through a forwarded port, set **Host key alias** to the name
on the remote server’s certificate or in your `known_hosts`. For example,
`w11term ssh ops@127.0.0.1 --port 2202 --host-key-alias build01.example.net`
dials loopback and verifies `build01.example.net`. The alias is the whole
lookup name even on a custom port. The first-connect dialog shows both the
address and the alias under which it will save the key.

The OpenSSH importer reads `HostKeyAlias` independently for the destination
and each jump. Profiles store it in the optional `host_key_alias` field.
[OpenSSH HostKeyAlias](https://man.openbsd.org/ssh_config#HostKeyAlias)

## Check recent CPU usage

Open **SSH Health** and expand **CPU** to see recent utilization for the whole host and each logical core. The newest reading is on the right. Each five-second slot keeps its highest measured utilization, with dots for missing samples. Hover over a chart to read its values and peak. History covers two minutes and starts fresh when the selected SSH connection changes.

In an SSH host group, use **Roster actions → Check SSH Health…** to compare total CPU, RAM used and capacity, and one-minute load for the checked hosts shown by the current filter. Each host gets a reading or its own error. The check uses two samples per host on separate SSH tool channels, so you can keep using the shells while it runs. **Refresh readings** collects again, and **Cancel health check** stops an in-progress check.

Sort the readings by CPU, percentage of RAM used, or one-minute load. Hosts without a reading for the selected metric appear below measured hosts. Select a host name to open the SSH Health sidebar beside its existing shell. Return to the group tab to see the same readings and sort order.

Choose **Save Health report…** after a check finishes to save a versioned JSON report in the displayed order. The file includes each checked host's identity, Windows-local sample time, raw CPU, memory and load values, or the error that prevented a reading.

Use **Compare with baseline…** after a check finishes to compare it with a saved group Health report. It matches the SSH username, host, and port across checks and shows changes in CPU percentage points, used RAM, and one-minute load. The comparison flags repeated endpoints, failed probes, and hosts present in only one report.

Before a rollout, choose **Rollout baseline → Capture current readings** from the finished Health check. After the rollout, choose **Check against rollout baseline…** from the roster or Health report. This takes fresh readings and opens the comparison and its watch controls. The baseline stays available while the group tab is open. Use the same checked, shown SSH panes and endpoints for the follow-up check.

Use **Choose rollout policy…** under **Rollout baseline** to keep the verified limits with that baseline. Follow-up checks apply those limits automatically, even after the policy file moves. Change or clear the policy in the same menu.

Use **Rollout baseline → Save rollout setup…** to save the baseline readings and selected policy together. To resume in a new tab or after restarting w11term, check and show the same SSH addresses, with one pane per address. Open the setup with **Roster actions → Restore rollout baseline…**. The roster shows the saved timestamp, sampled host count, and policy. Choose **Check against rollout baseline…** to take fresh readings and apply the saved limits. The restore action also accepts plain group Health reports.

From the saved setup in Diagnostics, **Open new SSH group…** lets you review matching local profiles and open a fresh group with the baseline and policy already loaded.

To review a setup's readings and policy before connecting, choose **Diagnostics → Open saved diagnostic…**. When a group tab is open, **Use in SSH group…** also checks the live roster and lets you apply the reviewed setup.

Use **Open saved diagnostic…** in Diagnostics to review a saved group Health report, or **Compare saved diagnostics…** to choose a baseline and current report. The offline comparison can apply policies and save a check report. Recent diagnostics remembers the two files in order. [Open reports from the command line](CONTROL.md#compare-saved-ssh-group-health-reports)

Choose **Open policy…** in that comparison to apply the same saved thresholds as the CLI. Each host shows the observed increase, limit, and result for every configured metric. **Change policy…** reevaluates the same readings, and **Clear policy** returns to the deltas alone. [Create a group Health policy](CONTROL.md#save-and-reuse-group-health-policies)

Choose **New policy…** or **Edit policy…** to set the thresholds in Windows. Leave unused limits blank and choose **Save and apply…** to write the policy file and evaluate the current comparison.

Use **Save check report…** beside the applied policy to save the verdict, effective limits, and per-host results in the same JSON format as `check-ssh-group-health`.

Open a saved check report from **Open saved diagnostic…** or **Recent diagnostics** to review its overall verdict, thresholds, and host results without the source reports or policy file. Filter to **Exceeded**, **Inconclusive**, or **Passed** to focus on the hosts you need. [Reopen a group Health check report](CONTROL.md#reopen-a-saved-group-health-check)

Use **Compare saved diagnostics…** with two saved check reports to review changes by SSH endpoint. The comparison shows regressions, recoveries, sampling gaps, and roster changes. [Compare Health checks from the CLI](CONTROL.md#compare-saved-ssh-group-health-checks)

Use `w11term-cli compare-ssh-group-health BEFORE AFTER` to compare two saved group reports offline. The default is JSON. Use `--format markdown` for a report you can share. [CLI options](CONTROL.md#compare-saved-ssh-group-health-reports)

Use `w11term-cli ssh-group-health-snapshot --window ID --tab ID` to collect a report from an open group's checked, shown hosts. Add `--output-file PATH` to save the report for a later comparison. [CLI options](CONTROL.md#collect-an-ssh-group-health-snapshot)

Use `w11term-cli check-ssh-group-health BEFORE AFTER` with CPU, RAM, or load limits to use those saved reports as a regression check. The JSON records each host's outcome, including cases where a reading is missing. [CLI options and exit codes](CONTROL.md#check-saved-ssh-group-health-reports)

Use `w11term-cli check-live-ssh-group-health` to collect a fresh reading from a running group's checked hosts and check it against a saved baseline. Add `--setup FILE` to use the baseline and limits saved together by **Save rollout setup…**. [Live check options](CONTROL.md#check-a-live-ssh-group-against-a-baseline)

Use `w11term-cli watch-live-ssh-group-health` to repeat a baseline check after a rollout. It stops when a limit is exceeded, reports gaps in sampling, and can save each round as a verdict for Diagnostics. [Watch a live group](CONTROL.md#watch-a-live-ssh-group-after-a-rollout)

In a live group's comparison, apply a policy and choose **Watch Health…** to run the same check from Windows. Set the sample count and interval, then start the watch. It keeps collecting when you switch to another tab. Choose a completed round to see its host verdicts or select **Save round report…** to reopen it in Diagnostics. **Cancel watch** leaves completed rounds available in the watch.

When a Windows watch exceeds a limit or ends inconclusively, it adds one entry to the **Attention inbox** and leaves your active tab in place. Open the entry to inspect the affected round while it is still retained by the watch.

Choose **Save watch…** to keep the policy, watch state, and every completed round in one JSON file. Open it in Diagnostics to review the rounds after the live watch closes. A file saved during collection shows the rounds completed when you chose Save.

Scripts can write the same file with `watch-live-ssh-group-health --evidence-file PATH`, summarize it offline, and extract an individual round as a check report. [CLI evidence options](CONTROL.md#watch-a-live-ssh-group-after-a-rollout)

Use **Compare saved diagnostics…** to compare two watch archives. Diagnostics shows when each host first breached a limit, how many completed rounds included it, and whether both watches used the same baseline and limits. Search by host name or SSH address and filter by observed breaches or gaps in host evidence. **Swap Before and After watches** changes the order and recalculates the repeat gate. The CLI can export the full comparison as JSON or Markdown. [Watch comparison commands](CONTROL.md#watch-a-live-ssh-group-after-a-rollout)

Use **Export watch comparison** to save the full comparison or the shown hosts as Markdown. Choose **Save watch comparison…** in the same menu to keep both watches in one file that reopens after the source files move. The CLI can extract either original watch from that archive. [Portable watch comparisons](CONTROL.md#watch-a-live-ssh-group-after-a-rollout)

Choose **Inspect Before watch** or **Inspect After watch** to browse the original rounds from a comparison. A host’s breach button opens the recorded round with that host first. Back returns to the comparison with its filter restored.

Turn on **Show peak increases** to see the largest CPU, RAM, and load increases that each watch measured under its configured limits. Each peak shows its measurement coverage and opens the original round, including peaks from passing rounds.

Choose **Compare host history…** to see both watches' readings and policy limits for a host. **Round number** lines up rounds by their saved order. **Elapsed time** spaces the readings by their recorded completion times, with each watch's first recorded round at zero. Select a time to see which rounds were recorded at that exact offset. Use **Inspect Before round** or **Inspect After round** to see a recorded round. If the round contains the selected host, its entry appears first. **Back to host history comparison** restores the metric, alignment, and selected reading.

Use `w11term-cli save-ssh-group-health-policy` to reuse the same limits across live and offline group checks. [Group Health policies](CONTROL.md#save-and-reuse-group-health-policies)

Expand **Memory** to see RAM used and swap used over the same window. RAM used is total RAM minus Linux's estimate of available memory. Each chart uses the capacity reported with that sample. Swap history appears when the host reports configured swap during the window.

**Swap in**, **Swap out**, and **Major page faults** show activity per second from comparable samples on the same Linux boot. Their charts keep peaks in the two-minute history, including brief bursts that have already settled. Saved histories retain the same rates for interval inspection and Before and After comparisons. [Linux virtual memory counters](https://man7.org/linux/man-pages/man5/proc_vmstat.5.html)

**Memory** also shows Linux kernel OOM kills since boot and since the previous comparable sample. **Kernel journal for last OOM increase** opens the recorded boot and sample window on the same SSH connection. The link stays available after a quiet refresh. This uses the Linux kernel counter. [Linux OOM killer](https://github.com/torvalds/linux/blob/master/mm/oom_kill.c)

## Find Linux processes

Open **Processes** in SSH Health to browse the latest process sample. Filter by name or enter a PID for an exact match. Sort by CPU usage, resident memory, storage I/O, PID, or name. The view keeps your filter and sort order as samples refresh. A dash means a process still needs two comparable CPU readings. A partial reading can omit processes when the scan reaches its time or output bounds. Open **Capture for PID** on a row to choose **CPU profile…** or **Syscall trace…**. Both open a draft tied to the sampled process. Back returns to the filtered process list. You can also choose **Profile this process** beside the name in process details or beside the verified main PID of a systemd service. Review checks its PID and start time on the selected SSH connection. Recording starts after you approve the review and choose a destination.

Use a row’s journal icon to open its owning systemd system service’s journal. w11term checks the process start time around the systemd lookup so a reused PID cannot open an unrelated journal. From a process opened in either ranked table or **Processes**, choose **Open process service journal** next to the process name. **Back to process details** restores the inspector. The viewer supports the usual search, history, and live follow. **Back to processes** restores the process filter and sort. The remote system manager must be reachable through `busctl`. [systemd unit lookup](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.systemd1.html)

Process details and systemd main-process details group their tools in one row below the process identity. Hover over an icon for its action name. The folder icon opens the working directory in SSH Files when the action is available.

From process details or a service’s main process, choose **Inspect process memory** for resident memory, its anonymous, file-backed, and shared-memory parts, peak RSS, and private anonymous swap. When Linux allows access to `smaps_rollup`, the view also shows proportional memory (PSS), which apportions shared pages among processes, plus private clean and dirty memory and proportional swap when available. Choose **Refresh process memory** for a new sample. The view shows the sample time in Windows local time and keeps the previous reading if a refresh fails. [Linux procfs memory counters](https://docs.kernel.org/filesystems/proc.html)

Choose **Review process memory with OpenRouter…** beside the sample time or in a saved report’s header. The editable preview separates process memory from shared cgroup limits, pressure and event counts. It leaves out identifiers, paths, the command line and the time. Ask a question and review the request before sending.

Expand **Cgroup v2 memory** to see the selected process’s group, current and peak group usage, configured memory and swap limits, and local limit and OOM event counts when Linux exposes them. The usage covers the group and its descendants. An **Unlimited** setting applies at the displayed group, and ancestors can still impose limits. [Linux cgroup v2 memory controller](https://docs.kernel.org/admin-guide/cgroup-v2.html#memory)

Expand **Parent cgroup limits** to see each visible parent’s usage and configured memory and swap limits. The header identifies the tightest visible parent hard limit. The read walks at most 32 parents and reports whether it reached the verified mount root. Parent usage includes sibling groups that share the same cap. [Linux cgroup hierarchy](https://docs.kernel.org/admin-guide/cgroup-v2.html#top-down-constraint)

**Tightest measured limit margins** shows how far usage is below or above the most constrained observed memory high threshold, memory hard limit, and swap hard limit. Each margin uses the usage at the same group as the limit, including shared usage at a parent. **Cgroup memory pressure** shows how often some tasks or all non-idle tasks in the selected group stalled over 10 seconds, one minute, and five minutes. [Linux pressure stall information](https://docs.kernel.org/accounting/psi.html)

Expand **Group memory breakdown** to see the selected group’s anonymous, file, and kernel memory in bytes, along with cumulative reclaim and page fault counts. The file cache total includes shared memory and tmpfs. Linux also reports details such as page tables and reclaimable slab within kernel memory. [Linux cgroup memory statistics](https://docs.kernel.org/admin-guide/cgroup-v2.html#memory)

Choose **Save process memory report…** in the Memory header to keep the displayed reading, including its SSH endpoint, PID, Linux start tick, and any cgroup observations. A report saved after a failed refresh marks the previous reading as stale. Reopen it offline from **Diagnostics overview → Open saved diagnostic…**, Recent diagnostics, or `w11term --open-health-process-memory PATH`. The viewer shows the sample time in the viewing machine’s Windows time zone.

Use **Record process memory** in the same header to sample every five seconds for 5, 15, 30, 60, or 115 seconds. The status shows progress and lets you cancel. You can keep using the SSH shell during the capture. If the process disappears after a reading, the recording keeps the earlier samples and shows when it ended. Choose **Inspect process memory recording** to see the peak and original readings, or **Save process memory recording…** to keep the history for later.

To see what changed during a spike, pin a reading with **Use memory sample as baseline**. Select the peak and choose **Compare memory samples**. You can filter for changes, swap the readings, or save a comparison containing just those two samples. **Back to memory samples** restores your place. This works offline, too.

To check for related events, open **Journal between memory samples…** in that comparison. Choose the system, kernel or service journal. This uses the matching active SSH session and keeps the terminal available.

Pick a measured sample and choose **Review memory recording with OpenRouter…** beside its timestamp. The draft includes all scheduled readings and the selected sample’s detailed counters. Try asking “Did memory return to its earlier level after the spike?” Missing samples and early stops are marked. When a reply cites a reading, expand **Cited evidence** to select the original sample in Health without losing an unfinished question.

Want to compare the full counters? Select another measured row and choose **Attach memory sample** under the answer. Edit the preview, then ask a follow-up. Only the chosen sample’s details are added.

While inspecting a completed recording, choose **Compare with saved process memory history…** to use a saved recording as Before and the current recording as After. You can check budgets, swap the histories, save a comparison that embeds both recordings, or return to the sample you were inspecting.

Scripts can capture the same report from an authenticated SSH pane with `w11term-cli ssh-process-memory-snapshot` and the connection generation, PID, and Linux start ticks from `ssh-health-snapshot --processes`.

Use `w11term-cli ssh-process-memory-record` with the same process identity and `--seconds 30 --output-file memory-history.json` to record every five seconds on the SSH tool channel. Run `w11term-cli summarize-ssh-process-memory-history memory-history.json --format markdown` to see first, peak, and last RSS, PSS, private swap, and usage by cgroup path. The summary shows gaps and offers JSON for scripts.

Open a recording via **Diagnostics overview → Open saved diagnostic…**, Recent diagnostics, or `w11term --open-health-process-memory-history PATH`. The charts show RSS, PSS, and private swap. The viewer opens at the peak RSS sample and lets you inspect other samples, see gaps, and expand the usage summaries for each recorded cgroup path. Sample times use the viewing machine’s Windows time zone.

Use **Compare saved diagnostics…** to compare two memory recordings offline. The charts align by elapsed time and share a scale for each metric. The comparison shows first, peak, and last values, their changes, and how many samples contributed on each side. Cgroup changes require the same SSH endpoint and exact group path. For automation, use `w11term-cli compare-ssh-process-memory-histories BEFORE AFTER` with JSON or `--format markdown`.

Choose **Save reopenable memory history comparison…** to put both recordings in one file in the displayed order. Reopen it from Diagnostics, Recent files, or `w11term --open-health-process-memory-history-comparison PATH`. The original recordings can move independently.

Choose **Export memory history comparison as Markdown…** to share the displayed Before and After order, source names, sample coverage, and memory and cgroup changes. The export includes collapsed sections and can also be made from a reopened archive.

Use `w11term-cli check-ssh-process-memory-histories BEFORE AFTER --max-rss-peak-increase-bytes 16777216 --max-rss-last-increase-bytes 4194304` to enforce separate limits for peak and ending RSS. You can also set limits for PSS and private swap. The command accepts comparison archives and reports insufficient coverage as inconclusive.

Expand **Memory budgets** in Diagnostics to enter those limits beside the comparison. The result updates as you edit or swap the recordings. **Save memory budget report…** exports the same JSON as the CLI.

Choose **Journal around memory peak…** on a memory recording or comparison to see the system, kernel or service journal around an RSS, PSS, or private swap peak. The menu offers peaks from recordings that match the active SSH pane. **Back to memory history** restores the selected sample or comparison and its budget inputs.

In **Diagnostics overview**, choose **Compare saved diagnostics…** and select two process memory reports. Expand a group of counters for the Before and After values. **Changes only** hides unchanged rows, and **Swap Before and After memory reports** reverses the comparison. Both samples show their own endpoint, PID, start tick, and time, so you can compare across a restart. Cgroup byte and pressure deltas require matching endpoints and group paths. Local event and reclaim counters are shown as recorded totals.

Choose **Review memory comparison with OpenRouter…** beside **Changes only** to prepare an editable comparison. It follows the current order and filter, labels different processes and stale samples, and replaces cgroup paths with local aliases. Check the preview before sending.

Run `w11term-cli compare-ssh-process-memory BEFORE AFTER` for the same comparison in JSON. Use `--format markdown` for a readable report or `--changes-only` to skip unchanged counters.

Use `w11term-cli check-ssh-process-memory BEFORE AFTER --max-rss-increase-bytes 16777216` to allow up to 16 MiB of RSS growth in a script. The command also accepts limits for PSS, cgroup memory and swap, and cgroup memory pressure.

Choose **Save reopenable process memory comparison…** to keep both reports in one file in the displayed order. Reopen it in Diagnostics or pass it to the CLI comparison and budget commands after the source files move.

Choose **Inspect process threads** to rank up to 256 sampled threads by CPU usage. Two reads about a second apart measure each thread’s CPU use, where 100% represents one logical CPU. Each row shows the thread name, TID, state and last CPU when available. New or reused TIDs show CPU as unavailable. Filter by name or exact TID and use **Refresh process threads** to measure another interval. The view marks partial scans and keeps the previous reading on failure. [Linux thread files](https://man7.org/linux/man-pages/man5/proc_pid_task.5.html) · [Linux thread counters](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html)

Choose **Inspect process I/O** to see storage reads, accounted writes, cancelled writeback, bytes transferred by read and write calls, and call counts. Each row pairs the kernel’s cumulative count with a rate measured over roughly one second. Linux accounts storage writes when pages are dirtied and includes I/O from children the process has waited for. The view leaves rates unavailable when a counter is new or has decreased. **Refresh process I/O** measures a new interval and keeps the previous reading if the probe fails. [Linux I/O accounting](https://docs.kernel.org/filesystems/proc.html#proc-pid-io-display-the-io-accounting-fields) · [Process I/O counters](https://man7.org/linux/man-pages/man5/proc_pid_io.5.html)

Choose **Watch storage I/O** in that inspector to chart read and write rates on a shared scale for the last two minutes. It samples the same process about every five seconds on a sibling SSH channel and computes rates over the elapsed Linux interval. Missing readings and counter resets leave gaps. After a timeout or a pause, the watch needs two fresh readings to plot a rate. Three consecutive timeouts stop the watch. Other probe errors, leaving the inspector, or switching connections stop it immediately. The manual snapshot remains available for comparison.

Choose **Save storage history…** beside the watch control to freeze the chart as JSON. The report includes the SSH endpoint, PID and start time, sample timestamps, gaps, and measured rates. Reopen it from **Diagnostics → Open saved diagnostic…** to see both charts and the individual intervals in the viewing machine’s Windows time zone. [Open saved process storage history](CONTROL.md#open-ssh-diagnostics)

Use **Compare saved diagnostics…** to put two process storage histories side by side. Both use the same chart scale. The comparison shows observed peak changes and measured bucket counts, and lines up intervals by their age within each history.

Choose **Record process storage I/O** in the process inspector and pick a duration. The timed capture stays with the original process while you use the terminal, switch panes, or close Health. Return to Health to cancel an active capture, or to inspect, save, or dismiss a completed one. [Timed process storage recordings](CONTROL.md#record-process-storage-io-for-a-fixed-duration)

While inspecting a completed capture, choose **Compare with saved process storage history…** to use an earlier file as Before and the current capture as After. You can return to the recording or save it from the comparison.

Choose **Save reopenable process storage comparison…** to keep both histories in one JSON file. Open it from Diagnostics or use it directly with the offline budget checker after the original files move. [Process storage archives](CONTROL.md#check-saved-process-storage-history-budgets)

Expand **Peak budgets** in the comparison to enter read or write increase limits. The viewer shows each result and how many buckets were measured in Before and After. Choose **Save budget report…** to export the result in the CLI's JSON format. [Process storage history budgets](CONTROL.md#check-saved-process-storage-history-budgets)

Choose **Journal around storage peak…** to read the system, kernel or service journal around the recorded read or write peak. The menu offers peaks from the captures that match the active SSH pane. **Back to storage history** restores the recording or comparison with its budget inputs. [Process storage peak logs](CONTROL.md#read-the-journal-around-a-process-storage-peak)

**Service journal** finds units in the newest 2,048 entries in the selected interval, including services that have since disappeared. Choose **Current services** to browse installed and loaded units while keeping the same time range.

Use `w11term-cli ssh-process-storage-record` to capture a process’s I/O rates for a fixed duration from a script. It samples over the pane’s existing SSH connection with the sidebar closed and writes the same history format as the toolbar. [Timed process storage recordings](CONTROL.md#record-process-storage-io-for-a-fixed-duration)

Use `w11term-cli check-ssh-process-storage-history BEFORE AFTER --max-read-peak-increase-bps 4096` to check a read peak regression offline. You can set a separate write budget and require a minimum number of measured buckets in each capture. [Process storage history budgets](CONTROL.md#check-saved-process-storage-history-budgets)

From process details or a systemd service’s main process, choose **Open files and handles**. Filter the snapshot by descriptor number, path, or type. The view shows paths, pipes, sockets by inode, and available file offsets, octal flags, mount IDs, and inode numbers. It reads up to 256 descriptors visible to the SSH account and marks unreadable targets. **Refresh open files and handles** checks the process’s original start time again and keeps the previous snapshot if the read fails. [Linux descriptor links](https://man7.org/linux/man-pages/man5/proc_pid_fd.5.html) · [Linux descriptor metadata](https://man7.org/linux/man-pages/man5/proc_pid_fdinfo.5.html)

Use the folder icon beside a live descriptor with an absolute path to show it in SSH Files. The client rechecks the process and descriptor against the current Linux path before opening the directory or selecting the regular file in its containing folder. If the path is gone or resolves to a different object, Health keeps the snapshot visible and shows the reason.

**Open descriptors** counts the visible descriptors independently of the 256 detail rows. The count is a lower bound when the scan reaches its 65,536-descriptor limit or enumeration ends early. **Open-file limits** shows the process's soft and hard Linux limits when available. Comparisons show the change in count when both counts are complete. The JSON report preserves the count, its coverage, and both limits for each sample.

Choose **Watch descriptor count** to chart the live count at five-second intervals for the last two minutes. Partial counts appear as lower bounds in the latest reading and leave gaps in the chart. A missed deadline keeps the previous reading visible and leaves a gap when sampling resumes. Three consecutive timeouts stop the watch. Other errors, including a changed process or connection, stop it immediately. Pause and resume keep the recent history. The watch leaves the descriptor snapshot and comparison baseline intact and stops when you leave the inspector.

For TCP and UDP sockets, the view looks up local and peer addresses in the process’s network namespace. It shows TCP state when available. The same filter accepts addresses, ports, and protocol or state names. Sockets without a matching entry keep their inode. The view reports when a network table scan reaches its limit. [Linux process network tables](https://man7.org/linux/man-pages/man5/proc_pid_net.5.html)

Choose **Prepare packet capture** on a connected socket to fill in the packet capture form with both directions of the observed address and port pair. The draft starts with the Linux `any` interface and is tied to the SSH pane and network namespace where it was prepared. **Review packet capture** checks that scope before you can capture. The shortcut is available when the socket and capture worker use the same network namespace. [Packet filter syntax](https://github.com/the-tcpdump-group/libpcap/blob/master/pcap-filter.manmisc.in)

Choose **Set baseline** before refreshing to compare each later snapshot with that point in time. **Changes only** shows added and removed descriptor numbers and visible target changes. You can search both the old and new targets. A capped snapshot or an unavailable target or endpoint can leave a comparison incomplete. The comparison only covers what was observed at the two sample times, so a descriptor closed and reopened between them can go undetected. [Linux descriptor reuse](https://man7.org/linux/man-pages/man2/dup.2.html)

Open **Save open files and handles** in the sidebar header to save the current snapshot or its comparison with the pinned baseline as JSON. The file includes all sampled descriptors, the SSH endpoint, capture limits, and Windows-local sample times with their offsets. Targets with invalid UTF-8 also include their original bytes in base64. The current report includes the watch history available when you choose Save, and the baseline keeps the history available when you pinned it. Each of the 24 five-second buckets contains its sample time, count, coverage, and available limits, or is empty if no sample was taken.

Reopen either report from **Diagnostics overview → Open saved diagnostic…**, recent diagnostics, or with `w11term --open-health-handles PATH`. You can filter descriptors, page through results, and use **Changes only** on a saved comparison. The viewer works offline and shows descriptor history when present, using the same scale for the Before and After charts. Sample dates and offsets appear in the viewing machine’s Windows time zone.

Choose **Compare saved diagnostics…** to compare two separately saved handle snapshots. The viewer checks the recorded SSH endpoint, login, PID, and process start ticks. New snapshots record the Linux boot ID when the host exposes it, and the viewer rejects a known boot mismatch. When a sample lacks a boot ID, the viewer shows that limitation. **Swap Before and After handle snapshots** reverses the comparison. **Save reopenable SSH process handle comparison…** keeps both samples in the displayed order in one JSON file.

Choose a process’s name to see its parent PID, real UID, executable, working directory, and command arguments. The lookup checks the sampled process start time before and after reading `/proc`. Arguments are selectable and limited to complete entries within the first 16 KiB. **Open working directory in Files** opens the captured path on the same SSH connection when it resolves to the process’s directory in the remote shell’s filesystem view. [Linux process files](https://docs.kernel.org/filesystems/proc.html)

Turn on **Process tree** to group sampled children under their parents. The selected sort applies to siblings and the CPU, resident memory, and process actions stay available. Collapse a branch to hide its descendants. Search shows matching processes with their ancestor rows and restores your collapsed branches when cleared. Processes whose parents are missing from the sample appear at the top level. New SSH Health snapshots include `parent_pid` for readings that report it.

## Inspect Linux pressure stalls

Open **Pressure stalls** in SSH Health to see how often workloads waited on CPU, memory, or I/O. The table shows the kernel’s 10-second, 1-minute, and 5-minute averages. **Some** measures time when at least one task stalled. **Full** measures time when all non-idle tasks stalled and is shown for memory and I/O. A dash marks a reading the host did not report. These metrics share the existing Health refresh. [Linux pressure stall information](https://docs.kernel.org/accounting/psi.html)

The charts beneath the table show two minutes of 10-second averages on a shared scale. Each position shows the highest reading in its five-second interval. Dots mark missing readings and underscores mark measured zero pressure. Recent peaks stay visible when a later sample omits pressure readings.

## Inspect Linux network traffic

Open **Network** to see average receive and transmit rates and the number of interface errors and drops since the previous Health sample. The collapsed header shows how many interfaces reported an increase in errors or drops. New interfaces and reset counters need two comparable readings. The probe reports up to 512 interfaces and flags a partial sample. Linux includes receive packets missed by the device in the receive drop counter. [Linux interface statistics](https://docs.kernel.org/6.14/networking/statistics.html)

Choose **Show history** beside an interface to compare its last two minutes of receive and transmit rates on a shared scale. Each position shows the highest rate measured in a five-second interval. Dots mark missing readings and underscores mark measured zero traffic. If Linux replaces an interface with one of the same name and a different index, the new interface starts with fresh history.

Choose **Capture packets on** beside an interface to open a fresh capture draft for it. **Review packet capture** checks the draft against the SSH connection that supplied the interface. To use another connection, choose an interface there and review again. **Capture and save…** starts the reviewed capture after you choose a destination.

Run `w11term-cli check-packet-captures` or `check-packet-excerpts` to enforce CI limits on packet counts and original bytes across saved captures. [Packet comparison limits](CONTROL.md#check-packet-comparison-limits)

## Inspect Linux disk activity

Expand **Disk I/O** in SSH Health to see per-device read and write rates, time spent busy during the sample interval, and requests currently in flight. The list puts the busiest devices first. Device and partition rows can show activity from the same storage stack. A new or reset device needs two comparable readings for rates. The regular **Disk** section shows mount capacity and directory sizes. [Linux block I/O statistics](https://docs.kernel.org/admin-guide/iostats.html)

The **Disk** section flags partial or unavailable mount inventories and filesystem capacity readings. Valid capacity rows and the rest of the Health sample stay visible when a filesystem probe fails, times out, or reaches its output limit.

**Read wait** and **Write wait** show how long completed requests spent in the Linux block layer on average. A dash means the interval had no completed requests in that direction or Linux did not provide a comparable timing. **Avg queue** estimates the average number of requests in flight over the sample interval. Saved SSH Health snapshots and their comparisons carry all three measurements. [Snapshot fields](CONTROL.md#collect-an-ssh-health-snapshot)

Open a device's two-minute history to see how its waits and queue depth changed. In a saved history or recording, **Jump to peak** opens the bucket with the highest measured wait or queue depth. History comparisons track coverage separately for each measurement and keep replacement devices separate. [Compare saved SSH Health histories](CONTROL.md#compare-saved-ssh-health-histories)

Choose **Show history** beside a device to see its last two minutes of busy time, read rates, and write rates. Busy time uses a fixed 0–100% scale, and read and write rates share a scale. Each position shows the highest reading from its five-second interval. Dots mark missing readings and underscores mark measured zero activity. A replacement device starts its own history even if Linux reuses the device number.

Choose **Rank processes by storage I/O** in Disk I/O, or select **Storage I/O** in the Processes sort menu. The list ranks processes across the host by combined read and accounted write rates and shows the two rates separately. After two comparable samples, the coverage line shows how many processes could be measured and how many counters the SSH account could read. A reused PID, unreadable file, or decreasing counter leaves the rate unavailable. Select any row for process details. Switching to another sort order stops collection of the storage counters. [Linux process I/O accounting](https://docs.kernel.org/filesystems/proc.html#proc-pid-io-display-the-io-accounting-fields)

Choose **Rank processes by major faults** in Memory, or select **Major page faults** in the Processes sort menu. The list ranks PIDs by major page faults per second over the last comparable sample interval. The rate comes from the same process scan as CPU and resident memory and is available in saved snapshots. [Linux process statistics](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html)

Use **Browse mountpoints** beside a device to see filesystems with that device number, including bind mounts. Choose a mountpoint to run the usual bounded directory scan. The scan checks the mount ID and device number on the SSH host before reading the directory. [Linux mount information](https://docs.kernel.org/filesystems/proc.html#proc-pid-mountinfo-information-about-mounts)

## Read SSH Health

Switch between Overview, Processes, Services and Containers using the tabs above the readings. CPU and Memory align their histories on a common time axis. Dots mark missing intervals. Expand CPU to see up to 16 logical CPUs per page. The ranked tables show PID, name and either CPU percentage or resident memory (RSS). Select a row under **Top CPU processes** or **Top memory processes** to inspect that process. **Back to Health** returns to your expanded charts.

In **Services**, combine search with **Running** to exclude stopped units and completed one-shot services. **Active** includes running and exited active units. **Recent starts** sorts by the most recent main process start in the current boot, including restarts. It falls back to the time the unit became active. Units without timestamps sort last by name.

Choose **Pop out log snapshot** in a service log, the kernel journal or another Health log to open a resizable dark reader. The title identifies the service or container, including the PID when you opened the journal from a process. The reader opens at the exact lines you were reading. The snapshot stays fixed while the sidebar follows new events. Turn **Wrap lines** on or off, select text, or choose **Copy page** for the displayed text without line numbers. Very long rows are previewed.

**Filter all lines** searches the retained snapshot, including indexed files, using the timestamps shown. **Match case** and **Regex** are optional. Search skips indexed rows longer than 64 KiB and reports how many were skipped. The four navigation buttons page through the log or the matches. Clearing the filter returns to your previous position.

The reader highlights the first matching text on each result line in cyan. Choose **Show context** to read the surrounding log without clearing your search. Only the active match stays highlighted, with up to two preceding lines. The arrows now step between individual matching lines, and the footer shows the match count and original line number. **Back to matches** restores the exact filtered page you started from.

In the detached reader, **Ctrl+F** focuses the filter. **F3** opens context at the first result on the displayed page. Use **F3** and **Shift+F3** to move forward and backward through matches, wrapping at either end. **Esc** returns to the results, then clears the filter on a second press. **Ctrl+G** focuses the line or time field and **Ctrl+Enter** jumps to that destination.

Use the **Back** and **Forward** arrows beside the title to retrace line and timestamp jumps. Back restores the filter, match and surrounding lines you left. The reader remembers up to 32 locations per window. Paging through results and failed jumps leave that history alone.

In **Line or timestamp**, enter an original line number and choose **Go to line**, or paste a timestamp and choose **Go to time**. A time such as `2026-06-30 17:05` uses the Windows time zone. Include the offset for a repeated hour, for example `2026-11-01T01:30:00-07:00`. You can also paste a timestamp with brackets or a journal offset such as `+0000`. The reader finds the earliest timestamp at or after that instant across the retained log. A successful jump clears the filter and highlights the entry in context. If the jump fails, the current page and filter stay in place.

## Resize SSH Health

Open **SSH Health** from the tab menu. Drag the divider along the sidebar’s left edge, or use **SSH Health sidebar width** in its header to narrow, widen, or reset it with the keyboard. w11term remembers the width between launches and fits it to smaller windows so the terminal stays visible.

**Last sampled** shows the date, time, and offset in the Windows time zone. The date and offset also appear when a sample goes stale.

## Save an SSH Health snapshot

Choose **Save SSH Health snapshot…** in the Health header to export the last sample as JSON. The file holds the SSH endpoint, Windows-local sample time and offset, CPU, memory, pressure, mounts, device activity, network, and the available per-process CPU and memory readings. The snapshot is fixed when the Save dialog opens. It marks stale or partial data and preserves missing values separately from zero. Linux paths and device names that contain invalid UTF-8 also include their original bytes in base64.

Saving a snapshot while the **Storage I/O** sort is active also captures its process read and write rates, exact sample interval and coverage. The saved viewer ranks measured PIDs. In a before-and-after comparison, it groups measured rates by process name and shows deltas when both process groups and their scans have complete coverage. Use `w11term-cli ssh-health-snapshot --pane ID --process-io` to collect the same counters with the sidebar closed. [SSH Health snapshot commands](CONTROL.md#collect-an-ssh-health-snapshot)

Use `check-ssh-health` with `--max-process-read-increase-bps` or `--max-process-write-increase-bps` to enforce an allowed rate increase for a named process group using two saved snapshots or a comparison archive. [SSH Health checks](CONTROL.md#check-saved-ssh-health-snapshot-budgets)

Open **Process major page faults** in a saved snapshot to rank measured PIDs. In a comparison, the section groups by exact process name and shows the measured coverage on both sides. Use `--max-process-major-fault-increase-per-second 'worker=0.625'` to check a group from the CLI. [SSH Health checks](CONTROL.md#check-saved-ssh-health-snapshot-budgets)

Click **Last sampled** in the SSH Health overview to inspect the last two minutes immediately. The charts open at the latest interval. Live sampling pauses while you explore the frozen readings. You can drag across a spike, compare with a saved history, or review the selection with OpenRouter. **Return to SSH Health** resumes sampling. Any separate timed recording stays available.

To see which processes were busy during a spike, expand **CPU** or **Memory** while sampling. In recent history, choose **Jump to peak**, then expand **Processes at interval peaks**. The CPU and RAM tables show the processes sampled at their respective peaks, with local timestamps. These historical rows stay in memory and cannot launch live tools against a recycled PID. Pin a baseline to compare CPU and RSS changes for matching processes. PID reuse creates separate rows. Search across all intervals by name or exact PID, including names seen before a rename. Select a process to chart its CPU and RSS across recent history, step between recorded readings or jump to its highest observed value. In **Inspect interval**, check **Include process rankings in analysis** to preview the readings with labels like *P1* in place of process names and PIDs. The local tables show which process each label means. In a reply, open **Cited evidence** and select a cited process to see its local identity and original readings without moving the chart.

Choose **Save SSH Health history…** beside **Last sampled** to export the last two minutes of chart data as JSON. The `w11term-ssh-health-history` report includes the verified SSH endpoint, a stale flag, and 24 five-second buckets ordered oldest to newest. Each bucket identifies its age relative to the latest interval. Sampled buckets include the last accepted timestamp with its Windows offset and the chart peaks for CPU, RAM, swap, pressure, network, and block I/O. A bucket with no sample has `null` peaks. The report freezes when the Save dialog opens.

In a saved history or recording, expand **Inspect interval** to line up CPU, RAM, network and disk peaks. Hover over a column to compare all the plots or click to select it. Switch interfaces and disks above their plots without losing your baseline. Choose **Show CPU cores** to see which cores are busy even when the host average looks low. Click a heatmap cell to inspect that CPU and interval.

When you choose **Review interval with OpenRouter…**, the draft marks the plotted CPU, disk and interface **On chart**. They keep a place in the excerpt even on a busy host. The review respects **Changes only** and uses aliases for devices. After a reply, select another column and choose **Attach selected interval** or **Attach interval comparison** in the analysis tab. Review the new readings with your follow-up question. Use **Cited evidence** under a reply to jump back to a referenced column by local time. The charts return to the core, pressure resource, interface and disk from the latest reviewed excerpt for that column. Your current baseline and filters stay in place.

If you change the charts after a reply, use the history icon in the analysis heading. Its tooltip shows **Restore interval**, **Restore comparison** or **Restore range**. It brings back the last Health view you shared, including its baseline and filters, even when the reply contains no citations. Your draft stays in place. [Review workflow and privacy](CONTROL.md#review-terminal-text-with-openrouter)

Rolling and timed Health histories preserve observed kernel OOM increases. In **Inspect interval**, select a bucket marked with OOM kills or use **Jump to last OOM increase**. The saved count and sample window are available offline. From a matching connected SSH pane, use **Kernel journal for this OOM increase** to open that window on the recorded boot.

Use `w11term-cli ssh-health-oom-log --pane ID --history history.json --output-file kernel.txt` to save the recorded kernel window from a matching connected pane. [Capture the kernel journal for a saved OOM increase](CONTROL.md#capture-the-kernel-journal-for-a-saved-oom-increase)

Choose **Save OOM evidence bundle…** from the incident's kernel journal, or use `pack-ssh-oom-evidence` offline. Open the resulting `.w11oom` file in Diagnostics to see the recorded interval and browse its kernel journal. [Share a recorded OOM incident](CONTROL.md#share-a-recorded-oom-incident)

Expand **Kernel journal victims** to see which processes the captured journal reports as killed, how much resident memory they used, and their memory cgroups when available. Open a victim's original journal line from its row. Use `w11term-cli summarize-ssh-oom-evidence incident.w11oom` for the same offline summary. [OOM bundle summary](CONTROL.md#share-a-recorded-oom-incident)

Use **Compare saved diagnostics…** to compare two OOM bundles offline. See how often each task and cgroup appears, inspect each capture's separate kill counter and sample window, and jump to the first matching record on either side. The CLI offers the same comparison with `compare-ssh-oom-evidence BEFORE AFTER`. [OOM bundle comparison](CONTROL.md#share-a-recorded-oom-incident)

When the kernel records the limiting cgroup's usage and limits, **Kernel journal victims** shows those readings beside the affected task. The Before and After view shows the first matching dump on each side and links to the exact source lines. [Reported cgroup limits](CONTROL.md#share-a-recorded-oom-incident)

Use `w11term-cli ssh-health-history --pane ID` to collect the same retained report in a script. Add `--output-file PATH` to save it as a new file. [SSH Health control commands](CONTROL.md#save-retained-ssh-health-history)

Choose **Record SSH Health history** beside **Last sampled**, then pick a duration of 5, 15, 30, 60, or 115 seconds. The recording takes a sample every five seconds from the SSH pane you started on. You can keep typing, switch panes, or close the sidebar. Return to SSH Health to see progress or choose **Save SSH Health recording…** when the recording is ready. **Cancel SSH Health recording** stops collection, and **Dismiss SSH Health recording** clears the result. Losing the original SSH connection ends the recording.

Choose **Inspect SSH Health recording** to view the charts and compare intervals before saving. You can export an interval comparison as Markdown or save the full JSON from the viewer. **Back** returns to live Health and keeps the completed recording available.

From the recording viewer, choose **Compare with saved SSH Health history…** to use an earlier history as Before and the current recording as After. You can export the comparison as Markdown or save a reopenable archive with both inputs. **Back** returns to the same interval in the recording viewer.

Use `w11term-cli ssh-health-record --pane ID --seconds 30 --output-file health.json` to record from a script. [Timed SSH Health recordings](CONTROL.md#record-ssh-health-for-a-fixed-duration)

Add `--oom-evidence-file incident.w11oom` to save the latest recorded OOM increase and its kernel journal in the same run. [Timed SSH Health recordings](CONTROL.md#record-ssh-health-for-a-fixed-duration)

Use `w11term-cli compare-ssh-health-history before.json after.json --changes-only` to compare peak readings and sample coverage across two saved histories. The offline JSON report includes the Windows time and offset of each peak. Add `--format markdown` for a shareable report. [Compare saved SSH Health histories](CONTROL.md#compare-saved-ssh-health-histories)

Expand **Compare OOM kills** to see each capture’s count and sample window. The latest recorded increase can open its kernel journal on a matching SSH pane. The JSON and Markdown reports include both sides’ OOM evidence. [Compare saved SSH Health histories](CONTROL.md#compare-saved-ssh-health-histories)

When the captures show different Linux boots, the comparison keeps core, interface, and disk readings on their original sides. Host-wide CPU, RAM, and pressure still show their changes. [Comparison scope](CONTROL.md#compare-saved-ssh-health-histories)

Use `w11term-cli check-ssh-health-history before.json after.json --max-cpu-peak-increase-pp 5` to enforce a peak regression budget in a script. Checks can also cover RAM and I/O stalls. [Check saved SSH Health history budgets](CONTROL.md#check-saved-ssh-health-history-budgets)

In a history comparison, expand **Memory activity budgets** under **Memory** to check increases in peak swap-in, swap-out, and major page fault rates. The same checks are available from the CLI and reports include coverage for each rate. [Memory activity budgets](CONTROL.md#check-saved-memory-activity-budgets)

Expand **OOM kill budget** in a saved SSH Health history or completed recording to check its Linux OOM count against a limit. Save the check as JSON or run it offline with `w11term-cli check-ssh-health-oom history.json --max-kills 0`. [Check OOM kills in a saved SSH Health history](CONTROL.md#check-oom-kills-in-a-saved-ssh-health-history)

Add `--disk 259:0 --max-disk-read-wait-increase-ms 2.5` to check one disk's peak read wait. Write wait and average queue depth have separate limits. Both histories need matching SSH endpoint, Linux boot ID, and device identity. [Disk timing budgets](CONTROL.md#check-saved-disk-timing-budgets)

In an SSH Health history comparison, select a measurement in **Disk I/O** and expand **Disk timing budgets**. The panel checks the selected device against the displayed Before and After histories. **Save disk timing budget report…** exports the same JSON as the CLI. [Disk timing budgets](CONTROL.md#check-saved-disk-timing-budgets)

Reopen a history from **Diagnostics overview → Open saved diagnostic…**, from recent diagnostics, or with `w11term --open-health-history PATH`. The sample heading and interval selector show the date, time, and offset in the viewing machine’s Windows time zone. Expand a resource to inspect its recorded peaks and gaps. If a device was replaced during the recording, its identities appear on separate rows.

In recent, recorded or saved history, choose **Logs around sample…** under **Inspect interval** when a matching SSH pane is active. After an interval analysis receives a reply, you can also open this menu from the charts beside it. This requires exactly one connected SSH pane in the window matching the recorded host, user and port. With multiple matches, switch to the SSH pane you want. Choose **System journal** for the whole host, or choose **Service journal** or **Docker logs** and select a specific source. The viewer opens a five-minute range centered on the selected sample. System and service journal queries use the recorded Linux boot ID when available. The bounds use Windows local time, and **Time range…** lets you adjust them. **Back to interval** restores your selected sample and baseline. Switching to an unrelated pane or losing the SSH connection restores the interval.

With **Full range** on, choose **Logs between samples…** to narrow the system, kernel, service or Docker logs to the time between the two marked observations. Dragging in either direction works. The query includes both boundary seconds. Clear **Full range** to return to the five-minute window. After checking the logs, choose **Back to interval** and return to the analysis tab. Its citations, selected readings and unsent question still belong to that history.

In the captured log, choose the clock beside **Go to time** and pick **Selected sample** or **Pinned baseline**. **Find nearest log entry…** searches the entire capture for the closest timestamp on either side, favoring the earlier event on a tie. The selected row shows its distance from each observation. These are sample times, so the actual peak may have occurred earlier in the interval. Use **Back in log** to return to your previous position.

To ask about a log entry in the same conversation, pause the log, select a line and choose the paperclip **Attach log line … to Health analysis**. This opens the matching analysis tab with the excerpt ready to edit. If several conversations share this history, switch to the one you want and choose **Attach log line … to follow-up**. You can trim the surrounding lines, redact sensitive text and review the excerpt with your question. **Back to interval** restores the charts. Opening the log or attaching a line sends nothing to the model.

To share timing without the original date, keep the capture open and choose **Redact text… → Use time offsets**. For example, `[-0.35s]` means 350 ms before the selected sample’s last observation. The precise peak time is unknown. The preview keeps line numbers and previous edits. Check the messages for embedded dates and timestamps without a time zone, which stay visible. **Undo redaction** restores the prior preview.

Expand **Cited evidence** under the reply to inspect the original lines on your machine. For example, `[log:1:4]` opens line 4 in the first shared log while that capture is still open. **Back to interval** switches the links back to chart samples. Reopening a journal starts a new capture, even for the same time window.

The interval's **Service journal** picker looks for services in the newest 2,048 journal entries in that range. It can find units that have since been removed. Choose **Current services** to browse the host's installed and loaded units for the same journal range.

Choose **Compare saved diagnostics…** and select two histories to see their peak changes and sample coverage in one view. Choose a resource group or filter by name, then select a measurement to see both histories on a shared scale. **Changes only** shows peaks or coverage that changed. The comparison remembers the order you choose in recent diagnostics.

When the active SSH pane matches one of the captures, choose **Journal around Before peak** or **Journal around After peak** beneath its selected measurement. Choose **System journal** or **Kernel journal** to open a five-minute range around that peak, scoped to the recorded Linux boot when its ID is available. **Back to history comparison** restores the selected measurement and any disk timing budget inputs.

When each peak has a matching connected SSH pane in this window, **Compare peak journals** reads the two windows into the SSH log comparison. Choose **Kernel journal** to compare kernel records or **Service journal** with an exact systemd unit to compare that service on both sides. The comparison can use background panes or two different hosts. If several panes match one capture, focus the pane you want to use. Inspect individual entries, export the message changes, or save a reopenable comparison. The log comparison uses the displayed Before and After order.

Choose **Find services in peak windows** to fill the service field from names seen in either journal. The suggestions identify which side recorded each unit. Type part of a name to narrow the list, or enter a full unit directly.

Select a severity such as **Warnings and above** to apply the same cutoff to both journal queries before capture. This works for system, kernel, and service journals. The comparison records the cutoff in both snapshots and restores the selector when you return to the Health comparison.

Choose **Save reopenable SSH Health history comparison…** to keep both recordings and their displayed Before and After order in one JSON file. Reopen it from **Open saved diagnostic…**, recent diagnostics, or with `w11term --open-health-history-comparison PATH`. The archive still opens after the original files move.

Choose **Export history comparison as Markdown…** to share the peak values, sample counts, and changes with the currently displayed Before and After order. The report covers every resource group and follows **Changes only**. It includes the source filenames and the Windows-local date, time, and offset of each peak.

Expand **Inspect interval** and choose one of the five-second buckets to see its CPU, RAM, swap, pressure, network, and disk readings together. Each value is that metric’s peak within the bucket. The chooser starts on the latest interval and keeps gaps selectable, so a missing sample stays distinct from an idle interval.

Use **Jump to peak** beside the interval selector to find the highest recorded reading for a metric. The menu includes the busiest logical CPU and the leading interface or disk for each device metric. A device peak also selects that exact interface or drive on the timeline. Equal peaks open the most recent matching interval.

Expand **Pressure stalls** in the timeline to compare CPU, memory or I/O delays with demand. A jump to a pressure peak opens the matching plot. **Some** means at least one task was stalled. **Full** means all non-idle tasks were stalled. Each column shows the highest recorded 10-second average in that interval. With **Full range** enabled, the open pressure plot also contributes to the range table, Markdown export and editable analysis preview.

Drag across any chart to compare a range. Start at the baseline and release at the reading you want to inspect. The gold strip previews the span on every chart. Releasing selects **Full range** when the span contains at least two sampled intervals. You can drag in either direction.

Choose **Use interval as baseline** on a sampled bucket, then choose another bucket to see both readings and the change from the baseline. Percentages use percentage points for the change. Missing readings and replacement devices have no numeric delta. Use **Clear interval baseline** to return to a single interval.

Check **Full range** to catch spikes between those two readings. A gold line marks the included columns. The table shows each plotted metric’s median and highest interval peak, the offset of that peak and the number of readings. Hover over an offset for the local timestamp. Choose a value in **Peak** to inspect that interval on its own. **Back to range** restores the original comparison, including the plotted sources and filters. The Markdown export includes this table. **Review full range with OpenRouter…** and **Attach full range** include the plotted series in chronological order in your editable preview. The model can cite an intermediate column and you can open it under **Cited evidence**.

Check **Changes only** to hide unchanged measurements, including unchanged directions on a network interface or disk. A reading that appears or disappears stays visible. The filter stays on while you switch intervals and clears when you remove the baseline.

Choose **Export interval comparison as Markdown…** beside **Changes only** to save the displayed comparison for sharing. The report freezes both intervals and the filter when the Save dialog opens. It includes the SSH endpoint, history filename, and Windows-local sample times.

For a script, run `w11term-cli ssh-health-snapshot --pane ID --output-file PATH` to collect a fresh snapshot over an existing SSH connection. [SSH Health snapshot commands](CONTROL.md#collect-an-ssh-health-snapshot)

Reopen the JSON from **Diagnostics overview → Open saved diagnostic…** or find it through **Find saved diagnostic…**. The read-only view displays sample times in the time zone of the Windows machine viewing the file, with the offset in effect at each sample. To launch directly into a snapshot without opening a terminal session, run `w11term --open-health-snapshot PATH`.

Choose **Compare saved diagnostics…** to open two snapshots together, or run `w11term --open-health-snapshot BEFORE --compare-with AFTER`. The viewer shows both readings and calculates changes where both values are available. It groups processes by command name and shows network errors and drops per sample. Reopen a comparison from recent diagnostics. Use **Export comparison as Markdown…** in the header to save the full comparison, including collapsed sections and the two source filenames, for sharing.

Select **Changes only** to focus on differences in readings or sample coverage. An entry reported by just one snapshot stays visible, even when its utilization or size was unavailable. The Markdown export includes all readings regardless of the filter.

In the live **SSH Health** header, choose **Compare with saved SSH Health snapshot…** to use a saved file as Before and the current reading as After. The After reading is fixed when the file picker opens. Use **Back** to resume the live view for the selected pane.

Use **Save reopenable SSH Health comparison…** to keep both frozen inputs in one JSON file. Reopen it through **Diagnostics overview → Open saved diagnostic…**, recent diagnostics, or `w11term --open-health-comparison PATH`. The file embeds both readings and their source names, so it travels independently of the original snapshot files.

Use `w11term-cli compare-ssh-health BEFORE AFTER` to compare snapshots offline in a script. It writes Markdown by default, with `--changes-only` available to focus on differences. Use `check-ssh-health` to enforce budgets for CPU, memory, and I/O pressure regressions. [SSH Health comparison commands](CONTROL.md#open-ssh-diagnostics)

## Inspect systemd services

Open **SSH Health** from the tab menu, then choose **Systemd services**. The view combines installed service files and loaded units with failed services first. Filter by unit name, state, or description. Choose a service to read up to 200 recent journal entries, then use **Back to services** to return to the same filter.

If a recent journal exceeds the 256 KiB snapshot budget, the viewer keeps the newest complete lines that fit. The viewer and saved snapshots identify omitted lines, and search results keep their original line numbers.

Use the inspect icon beside a service or **Inspect service** from its journal to see the main PID, last process exit, automatic restarts, resource accounting, and unit file. Start and exit times use the client’s Windows time zone. When a listed name is an alias, the inspector shows the canonical unit. **Refresh service details** checks the selected unit again. **Back** returns to the same list filter or journal search. [systemctl show](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html)

Choose **Open unit file in Files** to preview the reported main unit file over SFTP on the same SSH connection. When the unit has overrides, **Drop-ins** lists them in the order systemd reports. Select any path to preview that file. Close the read-only preview to browse the containing folder with the file selected. [systemd drop-in files](https://www.freedesktop.org/software/systemd/man/latest/systemd.unit.html)

Choose **Inspect main process** to see the service’s executable, arguments, owner, and working directory. The probe checks the reported PID and service invocation before and after reading the process. If the service changes, return to **Service details** and refresh to inspect its new main process.

Choose **Journal for this invocation** to see entries from the selected service run. Follow, refresh, and time-range queries keep the displayed invocation ID, even if the service starts again. Saved snapshots include the unit and invocation ID. **Back to service details** restores the inspection you opened it from.

Use `w11term-cli ssh-health-service-runs --pane ID --service UNIT` to discover recent invocation IDs without opening SSH Health. Pass a returned ID and connection generation to `ssh-health-log` to capture that run. [Service run discovery](CONTROL.md#list-systemd-service-runs)

Use `w11term-cli compare-ssh-service-runs` with two invocation IDs to save a `.w11log` comparison for offline inspection. Add `--after-pane` to compare against a second connected host and `--after-service` when its systemd unit has a different name. Use `--first 1m` to match windows from each run's first listed journal second. Set independent windows with `--before-from` and `--before-until` or `--after-from` and `--after-until`. [Live comparison options](CONTROL.md#compare-live-systemd-service-runs)

Choose **Recent service runs** to open an earlier invocation’s journal. The picker lists up to 20 runs with journal times in the Windows client’s time zone and shows the offset in effect at each timestamp. On hosts without a usable invocation list, it groups the latest 2,048 journal records and labels those times as observations. Select a run to open its journal, then choose **Back to service runs** to return to the picker. [journalctl invocation listing](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html)

Select runs as **Before** and **After**, then choose **Compare run journals** to read up to 200 recent entries from each invocation. When two or more runs are available, the picker starts with the preceding and latest recorded runs. Choose a severity cutoff to apply it to both queries before capture. The SSH log comparison records each exact invocation ID and cutoff and supports opening original entries and saving a reopenable comparison. **Back to service runs** restores the run order, windows, and cutoff.

Choose **Before time window…** or **After time window…** to capture that side over a specific period. The editor starts with the selected run's observed journal span. The start is inclusive and the end is exclusive. Times use the Windows client's time zone, and an explicit offset distinguishes a repeated hour. You can combine a window with recent entries or compare two windows from one invocation. **Use recent Before entries** and **Use recent After entries** reset each side independently.

With two distinct runs selected, choose **Match run windows…** to set both sides to the same elapsed duration from each run's first listed journal second. Choose 30 seconds or 1, 5, or 15 minutes, then review both windows before comparing. Each window remains editable. If journal retention or the bounded run scan excluded earlier records, the first listed entry can occur after the service started.

When both captures have a time window, choose **First-entry timing changes** to see which messages first appeared earlier or later in their own window, even when the counts match. **Largest timing shift first** ranks them by the magnitude of the shift. Expand a row to open the original entries. Timing uses the first captured entry with its original line number and requires a recognized timestamp on that entry in both windows.

In **After SSH pane**, select a connected Linux SSH pane in the same window to compare against another host. The picker loads runs for the same unit. Choose **Find peer services** to search the peer's loaded and installed service instances by name, state, or description. Selecting a result loads its runs. You can also enter an exact name in **After service unit** and choose **Load peer service runs**. Pick the After run and compare. The result shows both SSH endpoints. Returning to the picker restores both choices, and a peer reconnect requires loading its runs again.

Choose **Dependencies** to see a service’s directly related units as reported by the running systemd manager. Each row shows how the unit is related, such as `Requires`, `RequiredBy`, or the ordering relationship `After`. Filter by unit or relationship, select a service to inspect it, then choose **Back to dependencies** to return to the same page and filter. [systemd unit relationships](https://www.freedesktop.org/software/systemd/man/latest/systemd.unit.html#Mapping%20of%20unit%20properties%20to%20their%20inverses)

Choose **Timers** beside **System journal** to list loaded system timers and installed timer files, including disabled timers without a loaded schedule. File state is separate from the next and last timestamps reported by the system manager. Those timestamps use the Windows client’s time zone and the offset in effect at each timestamp. Filter by timer name, activated unit, or file state. Select an activated service to open its journal and use **Back to timers** to restore the list and filter. If the installed file listing fails, Health shows the loaded list with a coverage notice. The host’s `systemctl` needs to support JSON timer listings. [systemctl timer and unit-file listings](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html)

Choose **Inspect schedule** on a concrete timer to see its calendar and elapsed-time rules, accuracy window, randomized delay, persistence settings, runtime state, and unit and drop-in file paths. An installed timer without a loaded schedule shows its configuration and the absence of schedule timestamps. **Refresh timer details** reads the selected timer again. Use **Open unit file in Files** or choose a path under **Drop-ins** to preview the reported configuration over SFTP on the same connection. The inspector also opens the activated service’s journal and returns to the same filtered timer list. [systemd timer settings](https://freedesktop.org/software/systemd/man/latest/systemd.timer.html)

Choose **Preview calendar** to calculate up to five upcoming occurrences of an inspected calendar rule. Choose a rule when the timer has more than one. The SSH host evaluates the rule with its system timezone or the timezone named in the rule, and Windows displays the results with the offset in effect at each occurrence. Accuracy windows, random delays, and other trigger rules can affect when systemd actually fires the timer. [systemd-analyze calendar](https://www.freedesktop.org/software/systemd/man/latest/systemd-analyze.html)

Use `ssh-health-timers` and `ssh-health-timer` with `w11term-cli` to read the inventory, inspect a named unit, or preview a calendar rule on an existing SSH pane. [Timer control commands](CONTROL.md#list-and-inspect-systemd-timers)

From **Service details**, choose **Activating timers** to see the loaded timers systemd reports for that service’s canonical unit. Inspect a timer from the results, then use **Back to timers** and **Back to service details** to return to the original service. [systemd unit relationships](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.systemd1.html)

In the timer inspector, choose **Journal around last trigger** to open a five-minute window of the selected service’s journal centered on the recorded trigger. Use the journal’s normal search, range, and snapshot controls. **Back to timer details** restores the inspection.

Choose **Timer journal** in the inspector to read messages for the timer unit itself, including messages from the system manager. Search, filter by severity, view a time range, follow live output, or save a snapshot that identifies the timer. **Back to timer details** restores the same inspection. [journalctl unit filter](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html#--unit=)

Use `ssh-health-log --timer UNIT` to save a timer journal through `w11term-cli`. Use `compare-ssh-watch-journals --timer UNIT` to compare timer messages from the windows around two saved watch rounds. [SSH log capture](CONTROL.md#capture-ssh-log-snapshots)

From a current timer inspection, choose **Start**, **Stop**, or **Restart**. Review the SSH endpoint, exact timer name, and the units it is configured to activate. Starting or restarting can activate those units immediately when a trigger is already due. Before running the action, w11term checks the timer identity and activation targets on the same SSH connection. It reports the outcome and refreshes the timer state. [systemd timer settings](https://www.freedesktop.org/software/systemd/man/latest/systemd.timer.html)

Choose **Enable timer** or **Disable timer** to change a loaded timer's persistent unit-file state. The review shows the current file state and the exact SSH endpoint. The remote check verifies the file state again before calling systemd, which applies the timer's install rules and may also change related units. Use **Start** or **Stop** to change the running schedule. [systemctl unit-file commands](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html#Unit%20File%20Commands)

The list and journal run as read-only requests on sibling channels of the pane’s existing SSH connection. Journal access follows the SSH account’s existing permissions. Use the refresh icon to update the current list or journal. **Find in service journal** searches every line of the captured snapshot, including earlier pages. Use **Regex** or **Match case** to refine the search, then **Previous match** and **Next match** to move between matching lines.

Choose **System journal** above the service list to browse host-wide entries from system services and the kernel. Choose **Kernel journal** for kernel records such as driver errors, device resets, and out-of-memory messages. Both views support search, live follow, time ranges, and snapshots. [journalctl filters](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html)

System, kernel, service, and invocation journals default to **All severities**. Choose a threshold such as **Warnings and above** to filter by the journal's recorded priority. The filter applies to recent entries, the selected time range, and live follow. Changing it while following restarts the stream with the new threshold. Saved snapshots record the cutoff. [journalctl priority filters](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html#--priority=)

Expand **Journal boots** to list up to 64 retained boots, newest first. The picker shows the time of each boot's first journal entry in the Windows client's time zone. Select a boot to narrow recent entries or the current time range. You can combine it with a severity filter. The selected boot is identified by its journal ID, which is included in saved snapshots. Choose **All boots** for live follow. [journalctl boot list and filters](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html#--list-boots)

Open a specific service and choose **Start**, **Stop**, or **Restart**. Review the exact SSH account, host, port, unit, and action before confirming. w11term uses the SSH account’s existing systemd permissions and reports access errors from the remote host. The service state refreshes after a submitted command returns. If the server closes the action channel without reporting an exit status, the viewer marks the outcome unconfirmed so you can check the current state before trying again. [systemctl service commands](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html)

In **Service details**, choose **Enable service** or **Disable service** to change a loaded service's persistent unit-file state. The review shows the canonical service, any alias you selected, and the unit file. w11term rechecks the identity and state before the change and refreshes the canonical service after confirmation, even if systemd removes the alias. Systemd applies the unit's install rules, which can affect related units. Use **Start** and **Stop** for runtime changes. [systemctl unit-file commands](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html#Unit%20File%20Commands)
## Inspect Docker containers

Open **SSH Health** from the tab menu and choose **Docker containers**. The list includes stopped containers and shows the image, state, status, and port mappings. Filter by any of these fields, the name, or the ID.

Choose **Disk usage** for the Docker daemon’s reported space used and reclaimable by images, containers, local volumes, and build cache, alongside total and active counts. The read runs on demand on a separate SSH tools channel. **Refresh Docker disk usage** takes a new reading and keeps the previous result visible if the refresh fails. **Back to containers** restores the list and filter. [Docker disk usage](https://docs.docker.com/reference/cli/docker/system/df/)

Select **Containers** in the disk usage summary to rank running and stopped containers by writable-layer size. The sizes cover data written to each container’s own filesystem layer. Filter by name, ID, image, or state and select a row to inspect that container by its full ID. **Back to container disk usage** keeps the filter and page. [Docker storage layers](https://docs.docker.com/engine/storage/drivers/)

Select **Images** in the summary to rank images by unique size and see how much data they share, their total sizes, and their container counts. Filter by image tag or ID. Selecting a row opens the inspector by full image ID, where **Containers using this image** shows its verified consumers. **Back to image disk usage** keeps the filter and page. [Docker image disk usage](https://docs.docker.com/reference/cli/docker/system/df/)

Choose **Images** from the Docker container list to look up images by repository, tag, registry digest, or full image ID. References to the same image share one row. **Untagged only** includes images available by digest and images with no references. Open a row to inspect its full ID and see the containers using that image. Back navigation preserves your filter and toggle. [Docker image listing and digests](https://docs.docker.com/reference/cli/docker/image/ls/#list-image-digests---digests)

Select **Local Volumes** to rank Docker volumes by reported size and see their drivers and reference counts. **Unreferenced only** shows volumes with zero reported references. Filter by name or driver, then select a volume to see its details and attached containers, including stopped ones. **Back to volume disk usage** keeps the filters and page. [Docker volume disk usage](https://docs.docker.com/reference/cli/docker/system/df/)

Choose **Volumes** from the Docker container list to browse the volumes the daemon reports independently of disk usage. Filter by daemon name, driver, scope, Compose project, or the volume name used in Compose configuration. Inspect a volume to see its mountpoint and current consumers, including stopped containers. Back navigation keeps the volume list’s filter and page. [Docker volume list](https://docs.docker.com/reference/cli/docker/volume/ls/) · [Docker Compose volume labels](https://docs.docker.com/reference/compose-file/volumes/#labels)

Select **Build Cache** to rank the connected Docker daemon’s build cache records by size. Each record shows its type, usage count, whether it is in use or shared, and its last-used time in Windows local time when available. Filter by cache ID or type, or select **Not in use only** to show idle records. [Docker build cache disk usage](https://docs.docker.com/reference/cli/docker/system/df/)

Choose **Compose** to group the reported containers by project. Each row shows the number of represented services, how many containers are running, and how many need attention. Filter projects by project or service name. Open a project to filter its containers and jump to their logs or details. Back navigation restores your filters and pages. **Refresh Compose projects** rereads the same Docker inventory. Containers without a Compose project label are available in the full container list. [Docker Compose project names](https://docs.docker.com/compose/how-tos/project-name/) · [Docker container list](https://docs.docker.com/reference/cli/docker/container/ls/#format-the-output---format)

Within a project, choose **Services** to find a service and see its running, stopped, and unhealthy replicas. **Service logs** combines logs from up to 16 matching replicas and offers the same recent, historical, and live views as project logs. The service roster, replica list, and full project list have independent filters. One-off containers launched with `docker compose run` remain in the full project list and are counted separately in the roster.

Choose **Dependencies** in the Compose service roster to see the relationships reported by current containers. Search by either service name or the startup condition. Each row shows how many replicas report the relationship and the current state of the dependency’s observed replicas. Different declarations stay visible as separate rows. Missing or unreadable labels and the inspection limit appear in the coverage summary. **Refresh Compose dependencies** reads a fresh snapshot and Back restores the service filter. [Docker Compose dependency labels](https://github.com/docker/compose/blob/v2.35.1/pkg/compose/create.go#L481-L497)

Open a relationship to see the observed dependency replicas and the source replicas that reported that exact declaration. Select a replica to inspect its full container ID. Back returns to the relationship and then to the filtered dependency list.

Choose **Configuration sources** inside a Compose project to see its reported working directories and configuration files in order, grouped by the containers that report the same source. The view checks current project containers, including stopped ones, and shows missing labels and differences between containers. Select a usable Linux path to browse its working directory or preview its file over SFTP. Closing **Files** returns to the same configuration view and keeps the project’s container filter. [Docker Compose source labels](https://github.com/docker/compose/blob/v2.35.1/pkg/api/labels.go)

Choose **Activity** beside the logs button on a Compose project or service to read retained container events or follow new ones. Docker’s exact Compose labels determine which events appear, including events from containers that have since been removed. Going back restores the container list and its filter.

Choose **Resources** inside a Compose project to browse its networks and volumes. It includes resources carrying the project’s exact Compose label and resources reported on its containers, including stopped ones. Each row shows why it appears and how many project containers report the attachment. The results show inspection coverage and unresolved attachments. Use the existing resource inspectors to see endpoints or volume consumers, then return to the same project. [Compose network labels](https://docs.docker.com/reference/compose-file/networks/#labels) · [Compose volume labels](https://docs.docker.com/reference/compose-file/volumes/#labels)

Choose **Project logs** to read the matching containers across all pages of the project list. The combined view labels each entry with its container, orders entries by timestamp, and supports search, time ranges, and snapshot export. Filter the project to at most 16 containers. Each snapshot keeps up to 100 recent lines and 128 KiB per container within the requested window, and marks omitted output in the viewer and saved snapshot. **Project log sources** shows the full IDs that refreshes use. Individual read failures are shown beside results from the other containers. If every read fails during a refresh, the previous snapshot stays visible. [Docker log timestamps and time filters](https://docs.docker.com/reference/cli/docker/container/logs/)

Choose **Follow log** in recent project logs to read a fresh tail and stream updates from the same containers. The initial tail keeps the newest entries across containers by timestamp. The combined live view then adds new entries in batches and shows which containers are still following or have failed. **Pause follow** closes the streams and keeps the displayed lines for search or export. Starting a time-range query, navigating away, or changing SSH panes also stops the streams. The project shares one 2,000-line, 256 KiB live buffer. [Docker log follow](https://docs.docker.com/reference/cli/docker/container/logs/#follow)

Choose a container to view up to 200 recent timestamped log entries from stdout and stderr. If the reply exceeds the 256 KiB snapshot budget, the viewer keeps the newest lines that fit and reports omissions. Search and snapshot exports preserve the original line numbers. The viewer shows the full ID used for every refresh and supports the same local search as the service journal. Both views show selectable monospace text, snapshot line numbers, and timestamp and severity highlighting. Queries use the Docker CLI and daemon configured for the remote SSH account.

Use the inspect icon beside a container or **Inspect container** in its log view to see runtime state, health, restarts, resource limits, network addresses, published ports, and mounts. Docker timestamps use the client’s Windows time zone. **Refresh container details** checks the same full container ID. Leaving the details view restores the container filter or the displayed logs and search position. [Docker inspect fields and templates](https://docs.docker.com/reference/cli/docker/inspect/)

Choose **Inspect volume** under **Mounts** to see its Docker driver, scope, host mountpoint, and creation time in the Windows client’s time zone. The view shows the mount destinations and access modes in the selected container, plus other attached containers, including stopped ones. Filter the list and open a consumer by its full container ID. **Back to volume details** restores the filter, and an unsuccessful refresh keeps the previous results visible. [Docker volume inspect](https://docs.docker.com/reference/cli/docker/volume/inspect/)

Choose **Inspect image** to see the image ID pinned to the container alongside the original requested reference, current local tags, registry digests, platform, size, creation time in the Windows client’s time zone, and filesystem layer IDs in base-first order. **Containers using this image** verifies the full image ID of each candidate, lists stopped containers as well as running ones, and reports coverage when the search reaches its 256-candidate limit. Filter the list and open a container by its full ID. [Docker image inspect](https://docs.docker.com/reference/cli/docker/image/inspect/)

Choose **Health checks** in a container inspection to see its current health status and consecutive failures. Select a recent check to read its completion time in the Windows client’s time zone, exit status, elapsed time, and recorded stdout and stderr. The selectable output preview uses the first 8 KiB of recorded output, up to 128 lines. **Refresh health checks** rereads the same full container ID and keeps a selected older check while Docker still retains it. Probe output is fetched when you open or refresh this view. [Docker health checks](https://docs.docker.com/reference/dockerfile/#healthcheck)

Choose **Events** in **Container details** to see Docker’s retained activity for the full container ID, newest first. Switch between the last 15 minutes, hour, or 24 hours, then use **Refresh container events** for a fresh snapshot. The timeline shows Windows-local timestamps, lifecycle actions, health transitions, and any reported exit code or signal. Docker retains up to 256 events across the daemon, so busy hosts may have less history than the selected window. [Docker events](https://docs.docker.com/reference/cli/docker/system/events/)

Choose **Activity** in the Docker container list to see recent events across the connected daemon. Filter by object type, action, name, ID, or scope. Open a container, network, or image by its event ID, or use a volume event to look up the current volume with that exact name. Back returns to the same event filter and page. The timestamps use your Windows time zone. **Refresh Docker activity** takes a new snapshot of the selected interval and keeps the previous result if the request fails. Docker returns at most its most recent 256 events, and local events come from the connected node. [Docker event retention and scope](https://docs.docker.com/reference/cli/docker/system/events/)

Choose **Follow Docker activity** to replay Docker’s retained events for the selected interval and watch new events arrive on the same SSH tools channel. **Pause Docker activity** closes the stream and keeps its captured events searchable. Back navigation, opening a resource, refreshing, or changing the time window also stops the stream. Following again starts a fresh replay. The live view keeps up to 2,000 events within a 256 KiB stream buffer. [Docker event time bounds](https://docs.docker.com/reference/cli/docker/system/events/#limit-events-by-time---since---until)

Choose **Processes** in **Container details** to snapshot the processes in the selected container. Sort by lifetime CPU, resident memory, or PID and filter by process name, PID, or parent PID. The IDs come from the Docker daemon’s host. **Refresh container processes** reads the same full container ID again and retains the previous snapshot if the container changes mid-read. [Docker top](https://docs.docker.com/reference/cli/docker/container/top/) · [procps CPU and RSS definitions](https://gitlab.com/procps-ng/procps/-/blob/master/man/ps.1)

Choose **Files changed** in **Container details** to see the selected container’s writable-layer changes. Search paths or filter Added, Modified, and Deleted entries. The read uses the Docker CLI’s configured daemon over a separate SSH tools channel and verifies the full container ID. **Refresh filesystem changes** keeps the previous snapshot if Docker fails to respond or the output exceeds the inspection limit. [Docker filesystem changes](https://docs.docker.com/reference/cli/docker/container/diff/)

Use the save icon beside an added or modified path to save its current contents to Windows. The export accepts a single regular file up to 64 MiB, including from a stopped container, and marks the saved copy as a download on filesystems that support it. Choose a new destination in the Save dialog. [Docker file copy](https://docs.docker.com/reference/cli/docker/container/cp/)

Choose **Open container shell** in the details of a running container to open `/bin/sh` in a new tab. The shell uses the container’s configured user and a separate PTY on the existing SSH connection. Docker verifies that the full container ID is still running before launch. Use `exit` to end the container shell or switch back to the original SSH tab. Images need to supply `/bin/sh`. The Files drawer and SSH Health continue to address the SSH host. [Docker interactive exec](https://docs.docker.com/reference/cli/docker/container/exec/)

Choose **Inspect network** under **Networks** in **Container details** to see the attached network’s driver, scope, subnets, gateways, and endpoints reported by Docker. Filter by endpoint name, address, or ID. Open another container from its endpoint and use **Back to network details** to return to the same results. **Refresh Docker network** reads the same network ID over a background SSH channel and keeps the previous snapshot if the request fails. [Docker network inspect](https://docs.docker.com/reference/cli/docker/network/inspect/)

Choose **Networks** in the Docker container list to browse all networks the daemon reports, including unused networks. Filter by name, ID, driver, scope, or Compose project and open any row to inspect its exact network ID. **Refresh Docker networks** keeps the last list and filter if a read fails. Back navigation restores both network and container filters. [Docker network list](https://docs.docker.com/reference/cli/docker/network/ls/)

Choose **Start live usage** in the inspector to read the selected container’s CPU, memory, network and block I/O, and process and thread counts. Each reading shows when it arrived in Windows local time. The next request starts five seconds after the current one finishes. A failed refresh keeps the last reading with its timestamp and shows the error. **Pause live usage** keeps the displayed reading and its charts, and leaving the inspector ends sampling. [Docker live container statistics](https://docs.docker.com/reference/cli/docker/container/stats/)

The charts show recent CPU and memory-limit usage from oldest to newest. CPU readings can exceed 100% on multicore hosts. A dot marks a missing reading, and the chart tooltip lists the readings in order. **Logs around peak** opens a five-minute window for the same container centered on the selected CPU or memory peak. **Back to container details** restores the charts and their sampling state.

Choose **Usage** in the Docker, Compose project, or Compose service container list to compare the containers matching its current filter across all pages. Sort by CPU, memory used, or share of the container’s memory limit. The view uses Docker’s reported values and shows how many containers returned readings. Containers without a reading stay in the list. Filter to 32 containers or fewer before collecting a snapshot. **Refresh Docker usage** samples the same full IDs again and keeps the previous snapshot if the request fails. Use the inspect icon to drill into an individual container. [Docker stats columns](https://docs.docker.com/reference/cli/docker/container/stats/)

Choose **Start live** in **Docker container usage** to refresh the same scope and sort order. The next request starts five seconds after the current one finishes. **Pause live** cancels a pending read and keeps the last snapshot. Live refresh waits while you inspect a container and resumes when you return. Leaving the comparison ends it.

Use the save icon in **Docker container usage** to write the displayed result to a versioned JSON file. It includes the verified SSH endpoint, Windows-local sample time and offset, the filter and Compose scope, and containers in the displayed order. Measurements use basis points for percentages and estimated bytes for Docker’s rounded memory values. Missing readings are `null`. A failed refresh marks the retained snapshot as stale. Live updates continue while the Save dialog is open.

Open a Docker usage JSON file with **Open saved diagnostic…** in **Diagnostics**. The viewer works offline and shows the original SSH endpoint and capture scope. It opens in the saved order and can filter by container name or full ID, or re-sort by the available metrics. Diagnostics keeps the report in its recent files.

Use **Compare saved diagnostics…** to compare two Docker usage snapshots from the same recorded SSH endpoint. Containers match by full ID, including when their names changed. Sort by the size of the CPU, memory, or memory-limit change. The comparison shows each capture’s scope and separates containers present in only one snapshot. Changes require a reading for the metric in both snapshots.

Select **Changes only** to keep renames, containers present in only one snapshot, and changes in CPU, memory, or reading availability. Under **Export Docker usage comparison**, choose **Export comparison as Markdown…** to save the displayed rows, with their full IDs, readings, and signed changes. The export includes both snapshot names, capture scopes, and Windows-local sample times with their offsets.

Choose **Save reopenable Docker usage comparison…** from the same menu to save both complete snapshots in one JSON file. Open it through **Open saved diagnostic…** or recent diagnostics after the source files move. It restores the Before and After order, sort, filter, and **Changes only** selection.

Run `w11term-cli compare-docker-usage BEFORE AFTER` or pass a single comparison archive to produce the same Markdown without opening a terminal window. Use `--filter`, `--sort`, or `--changes-only` to select the rows, and `--archive` to produce a portable comparison file. [Docker usage comparison options](CONTROL.md#compare-saved-docker-usage)

Use `w11term-cli check-docker-usage` to enforce per-container CPU, memory, and memory-limit budgets from the same saved inputs. The JSON verdict includes reading coverage and the largest measured increase for each budget. [Docker usage budget options](CONTROL.md#check-docker-usage-budgets)

Use `w11term-cli ssh-docker-usage-snapshot --pane ID --output-file capture.json` to collect a fresh snapshot from an existing SSH connection, including background panes. [Live Docker capture options](CONTROL.md#capture-a-docker-usage-snapshot)

Use `w11term-cli ssh-docker-usage-record --pane ID --seconds 30 --output-file incident.json` to collect a timed series. The offline summary reports coverage and per-container peaks, and you can extract a successful sample for comparison. [Timed Docker recording options](CONTROL.md#record-docker-usage-over-time)

Use `w11term-cli check-docker-usage-recording` to enforce peak CPU, memory, and memory-limit budgets across the whole recording. The verdict includes the sample offset and actual timestamp of each peak. [Recording budget options](CONTROL.md#check-peak-docker-usage-in-a-recording)

In **Health → Docker containers → Usage**, open **Record Docker usage** and choose a duration. The recording samples at the start and every five seconds, keeping the current Compose scope, inventory filter, and sort. Health shows progress and lets you cancel while the SSH shell stays usable. When it finishes, inspect the samples immediately or save the recording as JSON for later review in Diagnostics.

Reopen the recording in **Diagnostics → Open saved diagnostic…** to navigate scheduled samples and gaps. Filter by container name or ID, use **Show peaks** to jump to a container’s peak by metric, or save the selected sample for a separate comparison.

Use the trend icon beside a container in a sample or the peaks list to chart its CPU, memory, or memory-limit readings. The chart follows the full container ID through renames and gives each scheduled slot a column. Gaps and unavailable readings have their own markers. Captured slots show when the reading was taken in the viewing PC’s time zone. Choose a slot and use **Open selected sample** to inspect its saved reading.

Use the log icon beside a captured container to view its logs for the five minutes centered on that sample’s actual timestamp. w11term uses the full recorded container ID and a live SSH pane with the same host, user, and port. It uses the active pane when it matches or the only matching background pane. **Back to Docker recording** restores the selected sample and review controls.

Use **Events around sample** for retained Docker lifecycle activity in the same window. The view can include events from a container that Docker has since removed. For a fresh capture, **Refresh container events** can pick up activity that arrives later in the window. [Docker event retention and timestamps](https://docs.docker.com/reference/cli/docker/system/events/)

Expand **Docker peak budgets** to set optional CPU, memory, and memory-limit ceilings for the recording. The check follows the container filter across recorded names and IDs. Open a metric’s peak sample to inspect the reading, or save the same JSON verdict the CLI produces.

Use `w11term-cli compare-docker-usage-recordings BEFORE AFTER` to compare per-container peaks and capture coverage across two runs. For a deployment that recreates containers, `--match-replacements-by-name` pairs clearly identified replacements and records both IDs. [Compare Docker recordings](CONTROL.md#compare-peaks-across-docker-recordings)

Use `w11term-cli check-docker-usage-recordings` to gate peak increases between two captures or from a comparison archive. The verdict includes each container’s measured change and coverage. [Recording regression checks](CONTROL.md#check-peak-regressions-between-docker-recordings)

Use `w11term-cli ssh-check-docker-usage-repeat` to repeat a saved baseline’s scope and schedule on a matching SSH pane and check the new recording. One archive keeps both recordings, the limits, and the verdict. [Repeat a Docker baseline](CONTROL.md#repeat-a-docker-baseline-and-check-its-budget)

From a Docker recording comparison, save the full **Before** or **After** recording from the export menu. The offline CLI can also extract either side of an archive, including a candidate you want to use as the next baseline. [Extract a full Docker recording](CONTROL.md#extract-a-full-docker-recording)

Expand **Docker peak increase budgets** in a Docker recording comparison to evaluate those limits with the current filter and matching mode. Use **Open Before** or **Open After** below a verdict’s example to inspect the exact sample behind an observed peak. **Back to recording comparison** restores the budget and filters. You can also save the same JSON the CLI produces.

When the example has observed peaks on both sides, **Compare peak logs** and **Compare peak events** use a matching SSH pane to read five minutes around each peak’s actual capture time. Each side uses its own recorded container ID and time, including when the peaks occurred at different offsets. **Back to regression verdict** restores the budget review.

The evidence view and its exports retain the selected container’s original budget verdict, limit, observed increase, and any reason the verdict was inconclusive. If you swap Before and After, the cards label their original verdict roles.

Use `w11term-cli compare-ssh-docker-peak-evidence` to capture the logs or events for two exact container peaks through a background SSH pane and save them with the budget verdict for offline review. [Capture Docker peak evidence from a script](CONTROL.md#capture-docker-peak-evidence-from-a-script)

In Diagnostics, use **Compare saved diagnostics…** to choose two Docker recordings. Filter the containers, switch between CPU and memory metrics, and open a Before or After peak at its recorded sample. Use **Match replacements by name** for unambiguous replacements. The export menu saves either the JSON report or a reopenable archive with both complete recordings and the current comparison settings.

Use **Compare trends** on a matched container to see Before and After on the same scale. The charts align by scheduled time since each recording began. A shorter run shows where its schedule ends, and a failed capture shows as a gap. Select an offset to see each actual capture time, the change when both sides have a reading, and links to the exact saved samples.

When both sides captured that container at the selected offset, use **Compare logs** or **Compare events** on a matching SSH connection. Each comparison reads five minutes around each side’s actual capture time and uses each side’s full container ID. The event comparison shows differences in lifecycle actions, exit codes, and signals and can include retained events for removed containers. **Back to trend comparison** restores the same offset and metric.

Docker log and event comparison cards show the recording filename, metric, observed value, and sample offset and time. Reports and reopenable log comparisons retain these details so they can be read without the source recordings.

Choose **Set baseline** on a captured sample, select another captured sample, and choose **Compare with baseline**. Diagnostics uses the baseline as Before and the selected sample as After, in either time order. The comparison supports Markdown and archive export. **Back to recording** restores your place in the recording.

From the selected container, choose **Start**, **Stop**, or **Restart**. Review the SSH endpoint, container name, and full ID before confirming. w11term checks the ID again before submitting the action using the SSH account’s Docker permissions. The container state refreshes after the request returns. If the connection ends without an exit status, check the state before retrying. [Docker start](https://docs.docker.com/reference/cli/docker/container/start/) · [Docker stop](https://docs.docker.com/reference/cli/docker/container/stop/) · [Docker restart](https://docs.docker.com/reference/cli/docker/container/restart/)

In **Container details**, choose **Change restart policy** to select **Never**, **On failure**, **Always**, or **Unless stopped**. Leave the On failure retry limit blank or enter zero for unlimited retries. The review shows the old and new policies, SSH endpoint, and full container ID. w11term checks the previous policy and auto-removal setting before applying the change, then rereads the container. Docker applies the new policy immediately. [Docker restart policies](https://docs.docker.com/engine/containers/start-containers-automatically/) · [Docker update](https://docs.docker.com/reference/cli/docker/container/update/)

**Windows local timestamps** is on by default in these viewers. The timestamp at the beginning of each log line uses the offset that Windows applies to that date and keeps any fractional seconds. Turn the option off to view or copy the server's original timestamp. Search uses the timestamps currently displayed.

In these log viewers, choose **Follow log** to see the latest 200 entries and subsequent output on a separate SSH channel. **Pause follow** freezes the displayed text for reading and search. Searching or moving to an earlier page also pauses the stream. Following again loads the current recent tail. Leaving the viewer or switching panes stops the old channel. The live buffer keeps the newest 2,000 lines, up to 256 KiB, and marks when older text has dropped out. [journalctl follow](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html) · [Docker log follow](https://docs.docker.com/reference/cli/docker/container/logs/)

To watch a subset of a busy log, enter text or a regex while following and choose **Show only matching live lines**. The funnel shows the latest 32 matching lines with their original numbers and keeps watching for new ones. Check **Hide matches** to suppress repeated messages such as health checks and show the latest 32 other lines. This only changes which lines you see. **Pause on next match** still watches for the search text. **Show all live lines** or editing the search restores the full retained log.

**Pause follow** in a filtered view highlights the last visible line in the full log. To inspect a different entry, use **Go to line** with any retained line number, including hidden ones. **Find** pauses and searches the entire retained log. **Save filtered lines…** writes a numbered text report of all retained lines in the filter count, including those beyond the 32-line preview. The report freezes when the dialog opens. In **Hide matches** mode it omits the query itself. **Save log snapshot…** still includes the hidden lines.

To catch a specific event, enter text or a regex while following and choose **Pause on next match** beside the search box. The viewer stops at the first new complete matching line, highlights it, and keeps the preceding entries available for paging or export. The search uses the selected case and timestamp settings and skips shortened lines. **Cancel pause on match** or changing the query or search options keeps the stream running. The search stays on Windows and pausing leaves your interactive shell connected. Scripts can [wait for a new SSH log line](CONTROL.md#wait-for-a-new-ssh-log-line) without opening the viewer.
Choose **Time range…** in a log viewer to query older entries. **From** includes its time and **Before** excludes its time. Enter dates and times in the Windows time zone, or paste a timestamp such as `2026-11-01 01:30:00 -07:00`. Keep the offset when the clock repeats an hour to distinguish the two occurrences. The returned range is stored in a local temporary file and opens on the last page. You can jump to the first or last page and search across the snapshot. Lines over 64 KiB are shortened in the viewer and skipped by search. The text export includes their full contents. A range request has a 30-second deadline and a 128 MiB output limit. Narrow the range if the host returns too much data. An unsuccessful refresh leaves the previous result available. Choose **Recent logs** to return to the tail or resume following. [journalctl time filters](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html) · [Docker log time filters](https://docs.docker.com/reference/cli/docker/container/logs/)

Under **Time range…**, use **Quick range…** to load the last 15 minutes, hour, or 24 hours, or choose **Today** for entries since the start of the current Windows calendar day. Refreshing a preset reloads the same absolute interval. Choose the preset again to include newer entries.

Use the **Save log snapshot** button next to **Time range…** to write a UTF-8 text report with the SSH endpoint, log source, and every line retained when you open the dialog. The report uses the timestamp format selected in the viewer and includes the loaded time range or any limits that affected retained live output. Search and paging leave the export scope unchanged. Live follow continues while the dialog is open.

After **Find** returns results, choose **Save matches…** beside the match count to save only the matching lines from the whole search. The text report includes the source, search options, and the line numbers and timestamp format shown in the viewer. This also works when searching a saved snapshot offline.

Choose **Show matches** to browse the matching lines by page in SSH Health or in a saved snapshot. **Longest gaps between matches** lists up to five positive gaps across all results when the matching lines have usable timestamps. Select a line number to see where the gap started or ended. Untimed matches, backward timestamps and skipped oversized entries interrupt the measurement. Select a result to open its original log context. **Back to matches** returns to the same results page. Line numbers include earlier dropped entries, and changing the search or timestamp display clears the results.

From the results list, **Save with context…** exports the whole search with up to three lines before and after each match. The UTF-8 report labels each row as a match or context and includes overlapping lines once. Surrounding text over 2 KiB is marked as shortened. Matching rows keep their full captured text, and all rows use the selected timestamp display.

In SSH Health and saved log snapshots, type a line number and press **Enter** or choose **Go to line** to return to an original line from an export. SSH Health and saved snapshots use the displayed line numbers, including the original numbering when earlier live output was dropped.

After a jump, use the **Back in log** and **Forward in log** arrows to revisit up to 32 positions in the current snapshot. These include page changes, matches, bookmarks, and jumps to a line or time. Returning to a match restores its place in the current search. If the query has changed, the old line stays selected without replacing your new query. Refreshing the snapshot or starting live follow clears the history.

With the cursor in **Find** in an SSH Health log or saved snapshot, press **Enter** to search and move to the next matching line. **Shift+Enter** starts from the last match or moves to the previous one. Both wrap at the ends. Searching pauses a live follow.

In SSH Health and saved logs, enter a timestamp and press **Enter** or choose **Go to time**. The viewer searches the whole capture and keeps the current page visible when no entry qualifies.

Choose **Copy log entry** when a line is highlighted to copy the SSH endpoint, source, original line number, and displayed entry as plain text. For saved snapshots, the copied reference also includes the local path.

**Explain log entry with OpenRouter…** beside **Copy log entry** opens an editable draft for a highlighted SSH Health log entry, including saved snapshots. Pause live follow first. The draft includes up to three lines on each side from the current page. Use **Trim context** to keep a smaller range or just the selected line. Review the numbered excerpt for secrets and add your question before sending. To compare another event after the reply, highlight it in the same capture and choose **Attach log line … to follow-up**. If a repeated line differs from the version you shared, its original text is withheld in the new draft. The analysis tab keeps a local view of the source next to the conversation. Expand **Cited evidence** to jump to the original lines referenced by the model, including text redacted before sending.

For live journal and SFTP reviews from a direct SSH shell, the pane name returns to the original session. At a fresh shell-integration prompt you can review and insert a suggested command, press Enter yourself and attach the result to a follow-up. Saved log files have no shell target.

For an entry inside a saved comparison, the viewer and copied text identify the archive, the saved **Before** or **After** side, and the embedded filename. The clipboard includes the local archive path. **Save bookmarked excerpts…** uses filenames only, so the shared Markdown omits local folders.

In a live SSH Health log, highlight a line and choose the bookmark icon beside **Copy log entry**. Pick a snapshot destination and enter a bookmark name in the same dialog. The snapshot captures the retained lines, and **Find saved log bookmark…** can take you back to that entry later. SSH Health stays on the live log.

In a saved log, highlight a line with search, **Go to line**, or **Go to time**. Open **Log bookmarks** to name the line and return to it later. Jump to a bookmark to highlight it, then choose **Edit highlighted bookmark** to rename or remove it. Bookmarks are stored on this PC and follow byte-identical copies of the snapshot.

Use **Find saved log bookmark…** in the command palette to search labels, snapshot filenames, SSH sources, and original line numbers. Opening a result verifies the snapshot before jumping. If the file moved or changed, choose **Locate matching snapshot…** and open a byte-identical copy to jump to the line and update the bookmark’s location.

When you bookmark a line inside a saved comparison, the picker shows the `.w11log` filename and the saved **Before** or **After** side. If the archive moves, use **Locate matching comparison…**. w11term checks the selected log’s contents before opening the line. Opening a standalone copy of the same log also updates its bookmark location.

Use `w11term-cli list-ssh-log-bookmarks pair.w11log --side after` to see the same bookmarks in a script. The import and export commands accept the same `--side` option, so you can share bookmarks for one log in a comparison.

Choose **Save bookmarked excerpts…** under **Log bookmarks** to share the bookmarked lines as Markdown. The report includes the original line numbers, bookmark names, and up to three lines before and after each bookmark. Overlapping excerpts share a single copy of each line. Timestamps use the viewer’s current format.

Under **Log bookmarks → Bookmark files**, use **Export bookmarks…** to save a `.w11bookmarks` file containing labels, original line numbers, and the snapshot fingerprint. Share it alongside the log snapshot. On another PC, open the matching snapshot and choose **Import bookmarks…**. Import adds missing bookmarks and keeps local labels on lines already bookmarked.

Scripts can list, export, and import the same bookmarks without opening a window. [Offline bookmark commands](CONTROL.md#exchange-saved-ssh-log-bookmarks)

Choose **Build SSH log bookmark timeline…** in **Diagnostics → More diagnostic file actions** to turn bookmarked lines across several saved snapshots into an incident report. Timestamped entries appear in chronological order, followed by entries without a timestamp. Each entry keeps its label and original line and opens against the verified snapshot. [Offline timeline builder](CONTROL.md#build-a-timeline-from-saved-ssh-log-bookmarks)

Reopen the report from **Diagnostics overview → Open saved diagnostic…**, **Recent files**, or with `w11term --open-health-log PATH`. Add `--line N` to open a saved snapshot at an original line number from a report. The read-only viewer indexes the exported text and can search the full snapshot offline. By default it displays timestamps in the viewing machine’s Windows time zone. Clear **Windows local timestamps** to see the exact timestamps saved in the file.

Use `w11term --open-health-log journal.txt --at-time '2026-11-01T01:30:00-07:00'` to open the earliest timestamped entry at or after an incident time. Include a UTC offset to distinguish repeated local times. With no offset, the command interprets the date and time in the Windows time zone. [Saved-log launch and receipt](CONTROL.md#open-ssh-diagnostics)

Use `w11term-cli search-ssh-log journal.txt --regex 'request .* failed'` to search a saved snapshot without opening a window. It returns matching lines as JSON with the original line numbers you can pass to `--line`. Add `--context 3` to include nearby entries in the reply. [Saved log search options](CONTROL.md#search-a-saved-ssh-log)

Use `w11term-cli search-ssh-log pair.w11log --side after 'request failed'` to search one log inside a saved comparison. Change `after` to `before` for the other log. You can search the archive directly even if the original files have moved.

If the counts match but events happened in a different order, run `w11term-cli compare-ssh-logs pair.w11log --first-difference`. It reports how many entries matched in sequence and where the two logs first diverged. [Find the first difference in log order](CONTROL.md#find-the-first-difference-in-ssh-log-order)

In the Windows comparison viewer, expand **Log order and step timing**. Choose the document icon beside the first difference to inspect the original line. **Return to SSH log comparison** keeps the result open. The scan uses the applied filter and grouping across all retained entries, independent of the count category and sort order.

The viewer also shows the largest delay and speedup between consecutive matching entries. The line numbers beside each duration open the start and end of that step in the original log. Timing stops at the first difference. Missing or backward timestamps reduce the number of timed steps.

To find a slow retry even when the messages match, run `w11term-cli compare-ssh-logs baseline.txt incident.txt --first-difference`. The [step timing report](CONTROL.md#compare-elapsed-time-between-matching-log-entries) shows where the time between consecutive messages increased or decreased most. It compares only the matching part of the two runs.

For a regression test, run `w11term-cli check-ssh-logs baseline.txt incident.txt --max-step-delay-ms 250`. This permits each gap to grow by up to 250 ms. The check returns 0 on success, 2 for a slowdown over the limit and 1 for a comparison error or incomplete evidence.

Open a match with `w11term --open-health-log-comparison pair.w11log --side after --line 42`. Use the side and original line number from the search result. **Return to SSH log comparison** takes you back to the pair.

To see the individual requests behind a grouped row, use `w11term-cli search-ssh-log pair.w11log --side after --exact-message 'request * failed'`. The search applies the saved grouping rule to each entry and returns the original request IDs.

In **Diagnostics**, choose **More diagnostic file actions** → **Search saved SSH logs…** and select up to 32 snapshots. Search for text or a regex, optionally within a time window. The timeline merges timestamped hits in chronological order. Select a hit to see nearby lines or open its source at the original line. Use **Save timeline…** or **Save entries…** in the **Export** menu to keep the current batch and its context in a reopenable report.

Use `w11term-cli search-ssh-logs journal.txt app-log.txt 'request failed'` to look for the same message across several saved logs. Add `--from` and `--before` for an incident window, using Windows-local times or explicit offsets. Add `--timeline` to read one chronological sequence across the captures, and add `--context 3` to include source lines around each hit. [Multi-file search options](CONTROL.md#search-several-saved-ssh-logs)

Save a timeline page with `--timeline --output-file incident.w11timeline`. Open it in **Diagnostics** to browse the hits and their saved context, then jump to an original log line and return to the report. Use **Filter timeline entries** to narrow the saved rows by bookmark label, message, source filename, or SSH endpoint. Enter a label or source abbreviation, combine terms, or exclude a term with `!`. Choose **Export → Save matching entries as Markdown…** to share the active filter, its hits across all pages, and the sources they reference. **Continue SSH log search** uses the filters stored in a new report to load more hits from the original snapshots. If a snapshot moved, use **Timeline sources → Locate…**, then **Export → Save relinked copy…** to keep the updated path. Use `w11term-cli resume-ssh-log-timeline incident.w11timeline` to continue from a script. Choose **Export → Save as Markdown…** to share the recorded entries, bookmark labels, and saved context in an incident report. Choose **Save portable bundle…** in the same menu to share the timeline with its snapshots. Open the bundle through **Open saved diagnostic…** and choose where to restore it. [Timeline scripting and export](CONTROL.md#search-several-saved-ssh-logs)

Select **Include saved bookmarks** when saving a portable timeline to carry the bookmarked lines with the snapshots. Restore puts each verified `.w11bookmarks` file next to its matching snapshot. In the restored timeline, expand **Timeline sources** and choose **Import bookmarks** for that snapshot. Import verifies the file again and keeps any conflicting labels in your local collection.

Select a timestamped hit and choose **Open another source at this time…** to check a related captured log. w11term verifies the saved source and opens its earliest timestamped line at or after the hit. The viewer shows both times in the Windows time zone. **Return to SSH log timeline** restores the selected hit and page. Use `w11term-cli correlate-ssh-log-timeline REPORT --entry N` to collect the corresponding entries from all saved sources. [Timeline scripting and export](CONTROL.md#search-several-saved-ssh-logs)

In the same menu, choose **Compare all sources at this time** to see the matched lines and time offsets together. The comparison shows each source's latest available timestamp when its capture ends before the selected hit. Open a matching line for more context, then return to the comparison or the original timeline. The comparison's export icon saves the displayed evidence as a Markdown report you can share.

Use **Compare saved diagnostics…** to open two SSH log snapshots as Before and After. Select the document icon beside either filename to open the complete saved log, even if all messages are unchanged. The comparison groups identical messages after removing valid leading timestamps and shows new messages, missing messages, and changes in frequency. Choose **All changes** in the category picker to search all three types together. That view labels each result by how it changed. **Filter messages** searches every page in the selected view and defaults to case-insensitive literal matching. Choose **Regex** or **Match case** as needed, then press **Enter** in the filter field or choose **Apply**. Clear the field and apply again to see every result. In **Message grouping**, press **Enter** in the grouping regex field to apply just that rule. Expand a message and choose **Open Before** or **Open After** to highlight its first occurrence in context. For repeated messages, select **Last occurrence** to jump to the final match in file order. The displayed line numbers change for both snapshots. Timing shifts still compare the first entries. **Back** restores your page, category, filter, expanded message, and occurrence choice. The capture summaries show the source, time range, and any dropped, shortened, or oversized lines. Diagnostics keeps the pair in recent comparisons. You can also launch `w11term --open-health-log BEFORE --compare-with AFTER`.

Choose **Largest change first** under **Sort** to rank the matching messages by the absolute difference between their Before and After counts. Equal changes are ordered by message text. The sort covers every page, including in **All changes**.

Choose **Last occurrence first** to work backward from the end of After. Messages found only in Before follow, starting with the last one in that file. This works with missing or out-of-order timestamps. Expanding a repeated message selects its final occurrence by default. Clear **Last occurrence** to inspect where it began.

Inside an opened Before or After log, use the arrows beside **Occurrence** to step through every repeat of the compared message. The arrows follow the original file order and use the grouping rule from the comparison. Each stop highlights the original entry with its surrounding lines. Find keeps its own search and position.

Under **Message grouping**, enter a regex that matches variable parts such as request IDs, then choose **Apply**. w11term replaces each nonempty match with `*` after removing the leading timestamp, then compares the resulting messages. **Open Before** and **Open After** still show the original lines. Clear the regex and apply again to compare messages by their original text. Markdown reports record the applied regex, and reopenable comparisons save it alongside the original snapshots.

Use **Export log comparison** to save Markdown or JSON. **Export all changes** includes every category in message order. **Export current results** includes all pages of the selected category in the chosen sort order and records the applied filter and its options. Both formats include the source order, capture coverage, and time range in the viewing machine’s Windows time zone. Each bound includes its own date and offset, including across a daylight-saving transition. [JSON report fields](CONTROL.md#ssh-log-comparison-json)

Run `w11term-cli compare-ssh-logs BEFORE AFTER` or pass a `.w11log` bundle to produce the same JSON offline. [CLI options and JSON fields](CONTROL.md#ssh-log-comparison-json)

Run `w11term-cli ssh-health-log --pane ID --output-file snapshot.txt` to capture logs from an already connected SSH pane. Add `--kernel` for kernel records. Use `--last 15m` for an elapsed window or `--today` for the Windows client's local calendar day. Pass `--command-id` and its connection generation to use the time window of a completed shell command. The capture uses a separate SSH channel and leaves the window and sidebar alone. Log entries and range bounds use the Windows client’s time zone by default, with the offset for each date. The output opens in Diagnostics and works with the offline comparison and check commands. [Capture options](CONTROL.md#capture-ssh-log-snapshots)

Add `--boot BOOT_ID` to either a system journal or `--service UNIT` capture to select a Linux boot. You can pass the boot ID from a saved SSH Health history directly. Add `--invocation ID` to a service capture to select a single run by its ID in SSH Health service details.

Use `w11term-cli check-ssh-logs` in CI to limit new or missing messages and increases or decreases in message frequency. [Exit codes and capture coverage](CONTROL.md#check-ssh-log-limits)

To catch a change in startup sequence, run `w11term-cli check-ssh-logs startup.w11log --require-same-order`. Use `--filter` to focus on the steps that matter. Exit code 2 flags a difference. Exit code 1 signals a failed check or insufficient evidence, including a filter that matched neither log.

Choose **Save reopenable log comparison** from the same menu to save one `.w11log` file with both original snapshots in the displayed Before and After order. From a script, use `w11term-cli compare-ssh-logs BEFORE AFTER --archive --output-file comparison.w11log`. The file includes the full log contents. Open it offline with **Open saved diagnostic…**, from recent diagnostics, or with `w11term --open-health-log-comparison PATH`. You can still open a changed message in its source snapshot. [Bundle options](CONTROL.md#save-an-ssh-log-comparison-bundle)

Log comparisons and offline OOM journal reports use private scratch storage under w11term’s standard local Windows data directory. When a process first needs this storage, it reclaims verified scratch files from abandoned w11term runs in bounded batches. Running captures and viewers keep their scratch files until they finish.

Use `w11term-cli unpack-ssh-logs comparison.w11log --output-dir recovered` to recover the original Before and After snapshots for other tools. The receipt records which original name belongs to each file and any saved grouping rule. [Bundle options](CONTROL.md#save-an-ssh-log-comparison-bundle)

## Forward a local port

If a development server on the SSH host listens on `127.0.0.1:8000`, open the command palette in its SSH pane and choose **Forward a local port…**. Enter `8000` as the remote port. Leave the Windows port empty to have Windows assign one, or enter a specific port. Review the Windows and remote endpoints shown above **Start forwarding**. Once the forward starts, choose **Copy address** to use the Windows endpoint in your browser or TCP client. You can close the manager while the forward is running. For example, if Windows assigns port `54210`, visit `http://127.0.0.1:54210/` for an HTTP service.

Both endpoints use IPv4 loopback. Each client connection uses the pane's authenticated SSH connection, and the SSH server must allow local TCP forwarding. Use **Stop** on a forward to close its listener and connected clients. Closing the owning pane or losing its SSH connection also stops its forwards, even when another pane shares that login. You can start a fresh forward after reconnecting. [OpenSSH local forwarding](https://man.openbsd.org/ssh#L)

Choose **More → SSH & profiles → Active port forwards** or find the same action in the command palette to see listeners across the current window, including background tabs. Each row shows its SSH pane, Windows and remote endpoints, and active client count. Copy the Windows address, focus the owning pane, or stop that listener from the list.

The OpenSSH profile importer recognizes loopback port pairs such as `LocalForward 15432 127.0.0.1:5432`. The import preview lists the saved pairs and identifies rules it skips by alias and source line. In the profile's SSH pane, choose **Forward a local port… → Use saved forward… → Windows 15432 → remote 5432** to fill in both ports. Choose **Start forwarding** when you need the connection. Existing and imported pairs default to manual start. [OpenSSH LocalForward](https://man.openbsd.org/ssh_config#LocalForward)

To manage these pairs directly, open **Settings → Profiles → Edit… → Saved local forwards**. Enter the Windows and remote loopback ports and choose **Add saved forward**, or remove an existing pair. Give a pair an optional name such as **Dev dashboard** to identify it in the preset picker, active forwards, and CLI replies. Enable **Start on connect** on the pairs you want to open automatically. Save the profile and open a new session to use the updated list.

If you leave a port pair unfinished, the profile action bar explains which port needs attention, flags a duplicate, or reminds you to add the pair. **Show forward** returns to the fields even when the section is collapsed. **Clear ports** discards just the two input fields. Add or clear the pair before testing, saving or connecting.

Several destinations can share the same Windows port as manual presets. When one already starts automatically, the other checkbox names the destination it would replace. Selecting it switches automatic startup for just that Windows port. Both presets remain available. If an existing profile already has conflicting automatic destinations, the editor flags them and preserves the settings until you change them.

An automatic listener starts after SSH authentication and is restored after reconnect, including in background tabs. **Stop** closes it for the current connection. If the Windows port is already in use, the other saved pairs can still start. Free the port and choose **Retry** beside the error in **Active port forwards** or **Forward a local port…**. This retries just that pair on the original SSH connection and leaves any ports you were typing alone. You can also wait for the next connection.

Scripts can start a loopback forward with `w11term-cli start-local-forward`, list active listeners, and stop a listener by ID. The start reply includes the Windows address, including any port assigned by Windows. To use a saved pair, pass its `--name` to `start-local-forward` or `wait-local-forward`. [Local forward control commands](CONTROL.md#manage-ssh-local-port-forwards)

## Browse existing Herdr terminals

Choose **More → SSH & profiles → Find remote sessions → Browse Herdr terminals on _profile_** for a saved Linux SSH profile with Herdr Core’s `hc` available to remote SSH commands. Select a terminal by its display name and numeric address (such as `t7`). w11term opens a full interactive viewer over that SSH login. The program receives input and resize events, and continues running after the viewer detaches. This explicit command runs `hc connect`, which can start the account’s Core daemon. Session discovery and attachment use existing terminal records. The adapter targets Core’s generation 1 framed protocol from v0.1.21. [Herdr viewer protocol](https://github.com/herdrdev/herdr-core/blob/v0.1.21/schema/README.md#attach-streams)

Reopen a saved workspace or choose **Remote session → Reattach to remote session** to request the same program again. w11term checks the SSH account and host key, persistent Core ID, terminal address and creation time, and the Linux process’s PID, boot ID and start ticks. Verification requires readable `/proc` entries and SSH exec channels. After a disconnect or a kept terminal replacing its program, the viewer shows its state. Choose an existing terminal again when its identity changes.

Herdr can repaint the screen during attachment or after a slow viewer catches up. For the lifetime of these panes, remote clipboard changes, bells, named sounds and notifications stay disabled. Local copy/paste, terminal input, rendering and SFTP remain available.

## Durable Linux shells

In the SSH profile editor, enable **Keep the remote shell running with zmx (Linux)** to let a remote PTY survive a network drop or a w11term restart. The Linux account needs a compatible zmx 1.x executable on its SSH command path and permission to run SSH exec requests. The tested version is 1.0.1. Save the workspace after the first attachment to reopen the same shell and layout together.

From a fresh workspace, choose **More → SSH & profiles → Find remote sessions → Find sessions on _profile_**. w11term authenticates to that SSH account and lists its w11term-managed zmx shells and existing tmux sessions on the account’s default socket. Each row shows the session name, backend and attached client count, plus the window count for tmux or the available command and directory for zmx. Select a row to attach in the browser tab. **Refresh** checks the host again. Discovery works with an ordinary saved SSH shell profile and keeps its usual launch behavior. You can save the selected session in a workspace or save an unselected browser to list that host again on reopen.

Type in the session search box to match a name, session ID, backend, command or directory across all pages. The search also works in **Browse Herdr terminals**. Matching ignores case and treats punctuation literally, so a path such as `/srv/build[2]` can be entered directly. With one matching result, press **Enter** in the search box to attach. With several matches, choose a row. Typing filters the current listing locally. **Refresh** queries the host again and keeps your search.

Turn on **Fuzzy search** for name and command abbreviations and the command palette’s search operators. Try `nghtsh ^tmux$ !archive` to find a tmux session named **Night shift** and exclude archived sessions. Choose **?** beside the search box for more examples.

tmux attaches in its normal full-screen UI on an SSH PTY. Its prefix keys, windows and panes work as they do in a plain SSH attachment. Detach in tmux or use **Remote session → Detach from remote session**. Reattach and workspace restore use the same session ID even after a rename. If the tmux server restarts or the session ends, choose **Remote session → Find remote sessions again** to return to the list. Creation and termination of tmux sessions stay with the remote account. Stock tmux 3.4 on Linux is exercised in CI.

Use **More → Panes → Remote session** to detach, reattach, or end the remote session. Ending requires confirmation. w11term checks the SSH destination, account, host fingerprint and remote session generation before accepting input. If recovery fails, the pane shows the outcome and offers an explicit choice to start a new durable shell or a plain SSH shell. Ordinary game profiles that accept only shell requests can keep using direct SSH.

The Linux trial restored Vim's unsaved buffer, editing mode and current grid. An application using a static kitty image needs to redraw it after reattachment. [Linux trial and reproduction steps](docs/durable-linux-trial.md)

## Player profiles

Dropped transports reconnect in the same tab, with 1/2/4/8/10-second backoff. In an SSH profile, use **SSH retry window (seconds)** to set the total time for automatic retries, including login and shell setup. The default is 300 seconds. The retry window resets after the new shell stays connected for 30 seconds. An open pane keeps the policy it started with. Clear **Reconnect after a network interruption** to disable automatic retry. In JSON, set `"reconnect_window_seconds": 45` inside `player`.

Permanent authentication/trust errors and normal remote process/channel closure stop retrying. Input while disconnected is discarded; raw control writes and SFTP operations fail explicitly instead of being replayed. The latest grid is applied to the new PTY, terminal protocol state resets, and primary scrollback remains. The client returns to the server's prompt; it never sends `BOARD` or replays game commands automatically. Every SSH shell requests `COLORTERM=truecolor`.

In an SSH profile, set **SSH keepalive interval (seconds)** and **Unanswered keepalives allowed** to control when an unresponsive link is dropped. The defaults are 5 seconds and two unanswered probes. An interval of zero turns off the probes. Open a new connection to use an edited policy. In JSON, use `"keepalive": {"interval_seconds": 15, "max_unanswered": 3}`. OpenSSH import reads `ServerAliveInterval` and positive `ServerAliveCountMax` for the destination and each jump host. When just one directive is present, the other uses its OpenSSH default. [OpenSSH server-alive settings](https://man.openbsd.org/ssh_config#ServerAliveInterval)

Set **SSH connection timeout (seconds)** to limit how long a new connection waits for an endpoint. The same budget covers opening the TCP connection or jump channel and completing the SSH key exchange. The timer pauses for first-time host key approval and ends before user authentication. Leave the field blank to use w11term's default limits of 15 seconds to open the connection and 300 seconds for the handshake. In JSON, set `"connect_timeout_seconds": 20` on the destination or an entry under `proxy_jump`. OpenSSH import applies each endpoint's `ConnectTimeout`. A value of zero or `none` uses w11term's default limits. [OpenSSH connection timeout](https://man.openbsd.org/ssh_config#ConnectTimeout)

After key exchange, each jump host and the destination get a separate 60-second budget for SSH authentication exchanges and Windows SSH agent calls. Time spent at a password, passphrase, or verification dialog is outside that budget. A stalled exchange ends the attempt and names the stage that timed out.

Applications that negotiate the [kitty keyboard protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/) can distinguish keypad Enter and Num Lock-off navigation from the main Enter and navigation cluster. With disambiguation enabled, printable keypad digits and operators still type the text produced by the active Windows layout. Report-all mode identifies the physical keypad function, including a localized decimal key, and reports associated text when requested.

Applications that request alternate keys can also recognize shortcuts by their physical position on a standard US PC keyboard. For example, Ctrl+с on a Russian layout can report both Cyrillic `с` and the physical `c` key. The application chooses which identity to bind. Ordinary text follows the active Windows layout. [Kitty alternate key reporting](https://sw.kovidgoyal.net/kitty/keyboard-protocol/#key-codes)

Programs using xterm's `modifyOtherKeys` can select levels 0–3 with `CSI > 4 ; level m`. Level 2 distinguishes Ctrl+I from Tab, and level 3 also reports unmodified keys. With the default format, Ctrl+I at level 2 sends `CSI 27 ; 5 ; 105 ~`. Select `CSI > 4 ; 1 f` to receive `CSI 105 ; 5 u` instead. Query the active level and format with `CSI ? 4 m` and `CSI ? 4 g`, or view them in the Terminal inspector. Function, cursor and physical keypad keys retain their existing encodings. Kitty negotiation takes priority while active. [Xterm keyboard controls](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html) · [Xterm modified-key examples](https://www.invisible-island.net/xterm/modified-keys-us-pc105.html)

Game mode suppresses held-key repeats while preserving the initial press and final release. Normal terminal mode sends negotiated kitty repeat event type 2 and release type 3. The More menu toggles game mode and mute for the active saved profile. **F11** or the More menu toggles borderless fullscreen. Normal window size and position are remembered per profile in `%LOCALAPPDATA%\w11term\windows.json`, clamped to the current monitor on restore. Explicit launch `--cols`/`--rows` takes precedence. The status bar displays columns × rows throughout resizing.

Opening or switching tabs keeps the current window size and position by default, including when you return from a tool such as the syscall trace viewer. A new window still restores its launch profile’s saved placement. To restore each host’s saved size and position as you switch tabs, enable **Settings → Interaction → Restore window size and position on tab switch**. Explicit grid requests still resize the window.

Alternate-screen wheel-to-arrow compatibility is disabled by default in game mode.
`player.alternate_scroll` defaults to `null` (follow game mode); set it to `true` or
`false` to override that policy. The connect form and More menu expose this setting.
Application-requested wheel reports still pass through, Shift keeps the local
override, and alternate-screen history remains the remote application's job.
The bundled `play-6789` and `play-6792` profiles explicitly disable wheel-generated
arrow keys.

The wizard generates Ed25519 device keys in process, stores them under `%LOCALAPPDATA%\w11term\keys`, encrypts private bytes with current-Windows-user DPAPI, and restricts the private file ACL to that user and SYSTEM. The machine name becomes the public comment. Only the public line can be copied by the wizard. These protected files are w11term-specific; OpenSSH cannot read them directly. For a generic host, append the copied public line to `~/.ssh/authorized_keys`.

For a Rustmush profile, select the Rustmush checkbox, generate a device key, and sign in with a password. Once at the game command prompt, choose **More → Game → Enroll this device**. It sends `@sshkey/add`, reads a fresh `@sshkey/list`, and changes future profile authentication to the key only after verifying the exact SHA256 fingerprint. The confirmation shows that fingerprint. **Forget this device** revokes that fingerprint, verifies the server listing, and returns the profile to password authentication. The encrypted local key remains available for reenrollment. `account+character` usernames pass through unchanged. Account creation stays in the server's welcome flow. Do not concurrently drive the same pane while enrollment is running.

BEL and names-only OSC 440 sounds support per-profile mute, `system`/`off`/named bells, and verified asset packs fetched over the existing SFTP connection. The complete server contract—including OSC bytes, manifest limits, and Hello fields—is in [Game client protocol v1](docs/game-client-protocol.md). Sprite/font/help assets are cached without installing or executing them. Set `W11TERM_DATA_DIR` to redirect keys, assets, and window placements for portable configuration or isolated tests; appearance settings retain their own override.

Repeated bells in the same pane play one sound and share an unread Attention Inbox entry such as **Bell ×19**. A two-second pause or a new connection starts another burst. Visual outlines use the separate cooldown below. The control pipe still reports every bell individually.

Turn on **Settings → Interaction → Show a visual bell** to briefly outline the pane that rings in the foreground window. The outline works with audio muted, leaves focus where it is, and appears at most once per second per pane. Bells from hidden panes still appear in the Attention Inbox. The setting is off by default and is stored as `"visualBell": true` under `interaction`.

Example optional profile settings (all fields may be omitted):

```json
"player": {
  "reconnect": true,
  "game_mode": false,
  "alternate_scroll": null,
  "rustmush": false,
  "mute": false,
  "bell": "system",
  "sync_assets": null,
  "remote_sounds": null,
  "device_key": null
}
```

```powershell
cargo run -- --replay C:\path\to\capture.vt
cargo run -- --replay-timed C:\path\to\cockpit.vt
cargo run -- --benchmark
cargo run -- --demo --smoke-seconds 5
```

You can open a raw VT file containing inline images directly with `--replay`.
Raw replay accepts recordings up to 256 MiB and geometry sidecars up to 64 KiB.
Playback displays the recorded terminal output and titles without applying
recorded clipboard requests, sounds, or notifications.
The GUI uses the pane's measured cell grid for captures without recording metadata.
Use `--cols` and `--rows` to choose an initial grid for a particular capture.
For a restored background replay pane with unknown dimensions, showing the pane
or sizing it with `w11term-cli resize` starts playback.

To capture an animation or a resize bug, choose **Start timed recording…** in
the command palette or the tab menu’s **Recordings** submenu. Choose **Stop
recording** on that pane to finish. **Open recording…** opens the selected
`.vt` in a new tab and uses its timing index when available. You can keep
working in your original SSH or PowerShell session during playback. To inspect
a fast animation, choose **Open recording paused…**, then **Next recorded
update** to advance one timestamp at a time. **Pause replay** and **Resume
replay** are available on an active timed recording.
[Recording files and CLI commands](CONTROL.md#vt-recording)

The benchmark measures **only VT parsing and scrollback**. It excludes snapshot creation, rendering, SSH, and input-to-screen latency. Debug-build results are not performance claims. Build with `cargo build --release` for performance work. The release GUI executable does not attach a console.

## Controls

When you save a capture, recording, report or other generated export, w11term suggests a filename with the Windows computer’s local date and time. For example, at 3:07 PM on December 16, 2026, the suggestions include `syscall-trace-261216_1507.strace`, `packet-capture-261216_1507.pcap` and `linux-triage-261216_1507.json`. If the name already exists in the selected local folder, the picker tries `-2`, `-3` and so on before the extension. You can still type any filename. Downloads keep their original names, and a capture’s companion report keeps the capture filename followed by `.json`.

Open **Tab menu → Clipboard** for **Paste**, **Paste raw**, **Copy selection**, and **Select all terminal text**. Press **Ctrl+Shift+A** to select the focused pane’s retained text, including lines above the viewport. Press **Ctrl+Shift+C** to copy it as plain text, or **Esc** to cancel. Selecting leaves the clipboard untouched even when copy-on-select is on. In a full-screen application using the alternate screen, the selection covers that application’s text. For output larger than the 1 MiB clipboard limit, use **Pane layout → Save scrollback as text…**.

Use **Copy pane as image** or **Save pane image…** under **Pane layout** or in the command palette. Both capture the current terminal grid, including graphics and any scrollback currently in view. Copy places a bitmap on the Windows clipboard and Save writes a PNG. The capture excludes selection highlights and surrounding window controls.

Choose **Copy visible pane text** to copy the same viewport as plain text without selecting it first. It joins soft-wrapped rows, trims trailing space on hard lines, and omits unused rows at the bottom.

In the command palette, **Save visible pane text…** writes just the rows in view. **Save selection as text…** writes only the selected range, including selected rows in scrollback. Both freeze the text before the Save dialog opens, omit concealed characters and accept up to 32 MiB. **Save pane text reference…** writes the pinned snapshot with its original line endings, even after the pane has closed. These commands write UTF-8 files and leave the clipboard alone.

For scripts, `w11term-cli save-text --pane ID --viewport shown.txt` saves the same view as the Windows dialog. Choose `--screen` to capture the live screen while someone reads scrollback. Omit both flags to save the full history. [Control reference](CONTROL.md)

To compare terminal output without shell integration, bring the first block of text into view and run **Use visible pane text as reference** from the command palette. In another pane or later in the same pane, run **Compare visible pane text with reference**. Both captures use the text visible at the time you run each command, including any scrolled-back rows. Hidden text marked with SGR 8 is omitted. Each side can contain up to 256 KiB of UTF-8 text.

The reference stays in this window until you replace it, run **Clear pane text reference**, or close the window. Viewing the diff leaves the clipboard and both shells untouched. You can search changed lines, save a text report, or save both complete snapshots in a `.w11diff` and reopen it with **Open saved file comparison…**. Treat saved comparisons as sensitive when your terminal displays private data.

To check against a known-good transcript, run **Use local file as pane text reference…** and choose a UTF-8 file up to 256 KiB. The reference keeps a snapshot with the filename and original line endings. Editing the file later, canceling the picker, or choosing an invalid file leaves that snapshot in place.

Choose **Refresh current** to compare the latest visible output from the same session against the original reference. You can pin either capture for your next comparison without changing the reference in this one. A comparison of a selected range or a reopened archive stays frozen.

Scripts can run `w11term-cli compare-pane-text --pane 2 --against-pane 1 --require-match` or use `--against-file expected.txt`. Add `--save-comparison check.w11diff` to inspect both original captures in the Windows viewer. [Pane comparison commands](CONTROL.md#compare-pane-text)

To check a new session against the saved output of pane 2, run `w11term-cli compare-pane-text --pane 3 --against-comparison check.w11diff --side after --require-match`. Choose `--side before` to reuse the original reference from pane 1. The original sessions can be closed.

For CI without a running GUI, use `w11term-cli compare-text-files expected.txt actual.txt --require-match --save-comparison check.w11diff`. Recheck a file or pane archive with `w11term-cli check-file-comparison check.w11diff --require-match`. Both return exit code 2 for a difference when a match is required. [Offline comparison examples](CONTROL.md#compare-text-files-offline)

Use `--wait 30` to give the target pane up to 30 seconds to match the original reference. The check wakes on committed frames and keeps the original login. A mismatch at timeout exits 2 and can still supply a comparison for the viewer. [Waiting for a match](CONTROL.md#wait-for-a-pane-to-match)

Pane comparisons start with exact text. When it would change the result, **Ignore line endings** treats LF, CRLF and CR alike and ignores a missing final newline. Blank rows, spaces and byte order marks still count. Text reports follow this choice. Reopenable comparisons always keep the original text and reopen in exact mode.

To reuse either side of a live or saved pane comparison, choose the pin beside its name. A check mark confirms the choice. Close the comparison and compare fresh output against that capture. Pinning leaves the open comparison and its saved file unchanged. You can reuse a saved capture after the original session has closed.

To compare only part of the output, select text with the mouse or a screen reader and choose **Use selection as pane text reference** in the command palette. Select the second range and choose **Compare selection with pane text reference**. You can mix a selection with a visible pane capture in either order. Comparing adds no clipboard writes. Mouse selection still follows **Copy on select**.

In **Keyboard copy mode**, press **s** to save the selection as text, **p** to pin it or **d** to compare it with the reference. These keys also work after **Select all terminal text**. Each action reads the full selected range, including offscreen rows, and honors rectangular selection padding. If the terminal changes the selected rows before capture, select them again. Saving accepts up to 32 MiB. Pinning and comparing accept up to 256 KiB per selection.

**Ctrl+Shift+X** or **More → Panes → Input → Keyboard copy mode** lets you select text in the focused pane while its session continues running. Move with the arrow keys or **h/j/k/l**, page with **Page Up/Down**, use **Home/End** or **0/$** for the edges of a row, and **g/G** or **Ctrl+Home/End** for the ends of retained history. Press **v** for character selection or **Shift+V** for whole rows, then **y** or **Enter** to copy plain text. Soft-wrapped rows join in character and line selections. **Esc** cancels and restores your previous viewport. Inside an alternate screen the current grid is available. Remap the activation shortcut under **Settings → Keyboard**.

To copy columns from a table, move to one corner, press **Ctrl+V** or **r** in copy mode, move to the opposite corner, then press **y** or **Enter**. A rectangular selection copies each displayed row on its own line, including across a soft wrap. **Settings → Remove trailing whitespace in block selections** controls whether short rows are trimmed or padded to the selected width. Press the same selection key again to clear the selection, or switch between character, line and rectangular selection while keeping the original anchor.

In copy mode, **w** or **Ctrl+Right** moves to the next word start, **b** or **Ctrl+Left** moves to the previous word start, and **e** moves to the next word end. To copy a path, move to its first character, press **v**, then **e** and **y**. The **Word selection delimiters** setting controls where punctuation splits a word. For example, removing `/` from the delimiters lets you select `/srv/game/zone` as one word. Motions skip whitespace and continue through soft wraps and retained scrollback.

**Ctrl+Shift+H** or **More → Panes → Input → Keyboard hints** freezes the focused viewport and labels its URLs and file paths. Type the letters shown beside a target. **Enter** opens a URL or copies a path, **C** copies either, **Backspace** edits the label, and **Esc** returns to the live pane. URLs use the same link rules as Ctrl+click, including OSC 8 hyperlinks. Paths can include quoted spaces and soft wraps. Keyboard hints and selected paths recognize `src/main.rs:12:8`, MSBuild locations such as `src/App.cs(12,8)`, and Python traceback frames such as `File "src/task runner.py", line 12, in check`. Copying or revealing a file hint uses the filename alone. The SSH preview and log viewer use the reported line.

In a PowerShell or named WSL pane, press **R** to select a file or folder in File Explorer. For example, when a build prints `src/main.rs:12:8`, select its hint and press **R** to highlight `main.rs`. WSL translates the path in the selected distribution, including files on Windows drives mounted there.

In an SSH pane, **R** reveals the selected Unix path in that pane’s SFTP drawer. For a file, press **P** to preview text or a PNG, JPEG or GIF image without leaving w11term. A diagnostic such as `src/main.rs:12:8` shows line 12 with two lines of context on either side. **Show full file** and **Back to source line** switch views without another download. If the line is out of range, the preview explains why and shows the full file. **Edit** opens the entire source for eligible files.

Press **L** to open the full log viewer with the reported line highlighted and ready to copy. If that line no longer exists, the viewer explains why and shows the end of the file. Paths without a line number open on the newest page. Relative paths use the directory the shell reported when hints opened. Absolute paths work without a directory report. [WSL path translation](https://learn.microsoft.com/en-us/windows/dev-environment/wsl-interop#path-translation)

Use **Settings → Hint patterns** to add, edit or remove named regular expressions. For example, an **Issue** pattern with `\bOPS-[0-9]+\b` labels issue numbers such as `OPS-104`. Select its label and press **Enter** or **C** to copy exactly the matched text. When the entire match is a supported URL, **O** opens it. When it is a recognized path, **R** reveals it in File Explorer or SFTP according to the pane.

Patterns match across soft wraps within a visible logical line. Explicit OSC 8 links take priority, followed by custom patterns in saved order, then automatic links and paths. Patterns use Rust regex syntax and must consume at least one character. You can save up to 16 patterns. Each invocation considers up to 512 custom matches across 256 KiB of viewport text and skips logical lines longer than 16 KiB.

Terminal URL destinations can use up to 8 KiB of UTF-8 text. An OSC 8 link with a longer destination or more than 1 KiB of parameters keeps its visible label as text. Keyboard hints include up to 512 explicit links and 256 KiB of their destination text per viewport.

For focus-independent automation, raw SSH input, screen text, PNG capture, and launch geometry, see [External control](CONTROL.md).

Choose **Roster actions → Collect Linux triage…** in an SSH group, or use `w11term-cli linux-triage-many`, to run the 60-second Linux checklist across two to four connected SSH panes. Use **Compare with batch…** in Diagnostics or `w11term-cli compare-linux-triage-batches` to compare saved runs and drill into a host's measurements. [Collect Linux triage across SSH panes](CONTROL.md#collect-linux-triage-across-ssh-panes)

Use **Batch budget actions → Check budgets…** in Diagnostics or `w11term-cli check-linux-triage-batches` to apply one set of regression limits to two saved fleet runs. Both can save the verdict and per-host evidence as JSON. [Check fleet regression budgets](CONTROL.md#check-fleet-regression-budgets)

| Input | Behavior |
| --- | --- |
| Ctrl+Tab / Ctrl+Shift+Tab | Cycle through tabs or type a tab number. Release Ctrl to switch or press Escape to cancel |
| Ctrl+Shift+T | Open another tab using the startup connection or terminal lab |
| Ctrl+Shift+W | Close the selected tab |
| Ctrl+Alt+1 through Ctrl+Alt+9 | Select a tab by its position |
| Drag / double-click / triple-click | Select text / a word / a line; selection is copied automatically |
| Alt+drag | Rectangular selection |
| Right-click | Paste; with auto-copy disabled, copy an existing selection first |
| Ctrl+V / Ctrl+Shift+V / Shift+Insert | Normal paste, using negotiated bracketed-paste mode |
| Ctrl+Alt+V / Clipboard → Paste raw | UTF-8 clipboard bytes, without bracket markers, trimming, newline conversion, or key encoding |
| Ctrl+Shift+A | Select all retained text in the focused pane |
| Ctrl+Shift+C / Ctrl+Insert | Copy the selection as plain Unicode text |
| Ctrl+C with a selection | Copy; without a selection, send Ctrl+C to the remote program |
| Ctrl++ / Ctrl+- / Ctrl+0 | Increase / decrease / reset font size (16 DIPs) |
| Ctrl+mouse wheel | Zoom the font |
| Ctrl+click a URL | Open an HTTP(S) or mail link; links underline on hover |
| Shift+PageUp / Shift+PageDown | Browse scrollback by one visible page |
| Ctrl+Shift+Home / Ctrl+Shift+End | Oldest retained history / return to the live screen |
| Ctrl+Shift+Up / Ctrl+Shift+Down | Previous / next OSC 133 prompt |
| Ctrl+Shift+F | Find text or a regular expression in the current pane’s scrollback |
| Ctrl+Shift+K | Search terminal actions and launch profiles |
| Ctrl+Shift+P | Find a pane by title, profile or SSH destination |
| Enter in find / F3; Shift+Enter / Shift+F3 | Next / previous find result, wrapping at either end |
| Escape in find | Close find and restore terminal keyboard input |
| Mouse wheel | Scrollback using Windows' wheel-line/page preference, including accumulated fractional deltas; remote wheel events when mouse reporting is enabled |
| F11 | Toggle borderless fullscreen |
| F5 in the local lab | Reload the protocol demo |
| Ctrl+L in the local lab | Clear the display |

Hold Shift to select or right-click paste when a remote TUI enables mouse reporting. Selection retains scrolled rows, joins soft-wrapped lines, and copies graphemes without font/color formatting. Native pointer capture lets dragging continue outside the canvas, with automatic scroll at its top/bottom edges.

Use **Settings → Word selection delimiters…** to choose which punctuation separates words for double-click selection and screen-reader word navigation. For example, removing `/` keeps `/usr/bin` together. Leave the field empty to split on whitespace alone. **Save** updates existing panes. **Restore default delimiters** puts the original characters back in the editor so you can review them before saving.

Find searches the current pane’s retained history and visible screen. It starts with a case-insensitive literal search using Unicode lowercase matching. Turn on **Regex** for patterns such as `error\s+[0-9]+`, or **Match case** to distinguish uppercase and lowercase. Matches can span a line wrapped by the terminal and stop at a hard newline. Enter and Shift+Enter move between highlighted matches. Escape closes Find and restores terminal input.

Find, search excerpts, `find-text` and **Notify on next matching line** treat text concealed with SGR 8 as blanks. A selection that includes concealed text leaves the search field unchanged. This affects search only. Terminal recordings can still contain the original bytes.

In the Find text box, press **Up** for an older search and **Down** for a newer one. Down past the newest search restores the draft you were editing. Each pane remembers up to 16 distinct queries with their **Match case**, **Regex** and **Whole word** settings. Navigate to a match or close Find after the results appear to keep a search. Invalid expressions and unedited selections stay out of the list. History lives in memory until the pane closes.

Select a filename or error code and open **Find in scrollback** to search for it. Mouse, keyboard copy mode, and accessibility selections work. Find uses the selected text literally, including punctuation, and keeps the pane’s **Match case** setting. A single line can wrap across several displayed rows. With no eligible selection, Find restores the pane’s previous query and options. **Find next** and **Find previous** continue the previous search.

Turn on **Whole word** to find `error` in `error: denied` while skipping `errors` and `error_count`. It also works with regular expressions, terms starting with punctuation like `--debug`, and **Notify on next matching line**. A soft wrap never creates a word break. Opening Find from a selection clears **Regex** and **Whole word** so you can find that exact text again.

Under **Settings → Keyboard**, you can change or clear **Find in scrollback**, **Find next**, and **Find previous**. For example, clearing **Find next** gives the default F3 key back to the terminal application. The command palette shows the current assignments. Enter and Shift+Enter also navigate while the Find box is open.

In the Find text box, press **Ctrl+Up** for the oldest match or **Ctrl+Down** for the newest. Both shortcuts reach the ends of retained scrollback even when the match count exceeds 10,000. Find keeps up to 10,000 matches at the chosen end for navigation. **Up** and **Down** alone still recall previous searches.

Queries accept up to 4,096 UTF-8 bytes. The match count refreshes as output arrives, and `+` indicates more than 10,000 matches. If a pattern is invalid, the Find bar shows the reason as you edit. Regex search skips logical lines larger than 64 KiB and shows when the results are incomplete. Ordinary scrolling stays anchored to retained rows as new output arrives.

When a pane has scrollback, drag the scrollbar at its right edge to browse history, or click the track above or below the thumb to move one page. While Find is open, marks on the scrollbar show matching rows throughout the retained history. The selected match has its own color and follows Find Next and Previous. Pink marks beside the track locate captured output from commands that exited with a nonzero status. Click one to jump to that output, or use **Previous failed command** and **Next failed command** in the command palette. The marks are on by default and can be hidden under **Settings → Interaction**. Drag to the bottom to follow new output. The scrollbar uses the pane's existing padding and preserves its column count. Assistive technology can use the focused terminal's UI Automation Scroll pattern to read the position, page through history or jump to a percentage.

To browse matches in one pane, click the match count in **Find in scrollback** or press **Ctrl+Enter**. The list opens at the current occurrence and keeps your search options. Move with **Up**, **Down**, **Page Up** or **Page Down**. Press **Enter** to reveal the selected match or **Esc** to return to the original Find bar. You can edit the query in the list without changing the original search until you choose a result.

In **Find in scrollback**, choose **Copy current match** or press **Ctrl+Shift+C** to copy the selected occurrence as plain text. For example, searching for `id=[0-9]+` with Regex on and Match case off can copy `ID=123`. Soft wraps add no newlines. Concealed cells contribute spaces. Matches larger than 64 KiB leave the clipboard unchanged. **Ctrl+C** copies selected text in the search field.

Open the arrow beside the copy icon for **Copy current line**, **Copy all matching lines** or **Save all matching lines…**. Each log entry appears once in screen order even if it wraps or contains several matches. Repeated entries on separate lines stay separate. Both routes mask concealed text and trim trailing spaces.

Copying and saving all matches cover the entire retained buffer, even beyond the 10,000 matches available for navigation. The clipboard holds up to 1 MiB. Saving captures up to 32 MiB as UTF-8 before the dialog opens and leaves the clipboard alone. If a regex skips a long line, or the text exceeds the chosen limit, the operation stops without writing a partial result.

While **Find in scrollback** is open, the star beside the bell marks the start of the selected match. A filled star removes the line’s bookmark. The shortcut assigned to **Toggle scrollback bookmark** does the same while Find has focus. Your search and scroll position stay in place. If resizing puts several marks on one row, use bookmark search to edit them separately.

Use **Toggle scrollback bookmark** in the command palette to mark the current cursor row or, while viewing history, the top visible row. Click a blue mark at the outer edge of the scrollbar, or use **Previous bookmark** and **Next bookmark**. Run the toggle again at the row to remove the bookmark. Each pane holds up to 256 marks and keeps them with retained text as the window resizes. They expire when their rows are discarded or when the terminal connection resets.

Choose **Find scrollback bookmark…** to search the focused pane’s bookmarks by their line previews or row positions. Try `^deploy dplalph !omega` to find a marked line beginning with Deploy that matches the abbreviation for Deploy Alpha and excludes Omega. Literal matches rank ahead of abbreviations, and equally ranked marks appear newest first. Concealed terminal text is omitted. Press **F1** or choose **?** for syntax help, **Enter** to jump to the highlighted result, or **Esc** to return at the current scroll position.

Choose **Find bookmarks across panes…** in the command palette to search the current window’s tabs and split panes. Each result shows the marked line, pane number, SSH destination when available and row position. Combine words from the line with a profile, pane name or tab title. For example, `^deploy omega palette-ssh` narrows a list of deployment checkpoints to one profile. Search leaves your panes in place. **Enter** switches to the source pane and reveals the mark after the terminal confirms it still exists. **Esc** keeps your current view. Press **F5** or choose **Refresh bookmark search** in either picker to update the excerpts and positions after new output or a resize. Refresh keeps your query and stays on the original connection in a focused search.

Give a marked line a name in either search with **F2** or the pencil button. Press **Enter** to save, **Esc** to discard the edit, or save an empty name to keep just the mark. The trash button removes just that bookmark, even if two marks share a row after resizing. The terminal text, active pane and current query stay in place. Names appear beside the original line and can be searched separately, so `^rollout palette-ssh` finds a mark named “Rollout gate” in that profile. Names stay local to the pane and expire with the marked text.

Under **Settings → Keyboard**, assign shortcuts to **Toggle scrollback bookmark**, **Previous bookmark**, **Next bookmark**, **Find scrollback bookmark**, **Find bookmarks across panes**, **Previous failed command** and **Next failed command**. These start unassigned. Window-wide search also works from a utility tab. The other shortcuts apply to the focused terminal. Holding the toggle key changes the bookmark once.

Choose **Previous command output** or **Next command output** from the command palette to step through every retained command that has an output start in scrollback. These actions work even if the shell omits the prompt or exit status. They align the output with the top of the pane where possible, stop at the ends, and affect only the focused pane. Assign keys in **Settings → Keyboard** or use `previous_command_output` and `next_command_output` in the shortcut settings. Both start unassigned.

Choose **Open command in view** in the palette to inspect that output in **Command history**. In scrollback it selects the first visible command, including one whose output began above the top row. At the live edge it selects the newest visible completion. **Return to pane** restores the original scroll position. The optional shortcut is `inspect_command_in_view`.

**Explain command in view with OpenRouter** opens an editable preview for that same capture. Add the command line only if you want to share its arguments. Nothing goes to the model until you review and send. Assign `explain_command_in_view` in Shortcuts for direct access. After a reply, return to the pane and scroll to an earlier result. **Attach command in view to OpenRouter follow-up** adds that capture to the conversation and keeps your unsent question.

**Copy command in view** and **Copy command output in view** use the same selection without opening history or moving the pane. They copy the shell-reported command line or the full captured output, including lines outside the viewport. If the chosen text is missing or empty, the clipboard stays unchanged. Assign `copy_command_in_view` and `copy_command_output_in_view` in Shortcuts to use them from the keyboard. **Copy last command output** still targets the latest completion.

**Save command output in view…** opens the Windows Save dialog for that capture. It freezes the full output before the dialog opens, preserves blank lines and writes plain UTF-8. It leaves the pane’s scroll position and the clipboard alone. You can assign `save_command_output_in_view` in Shortcuts.

The alternate screen has no local scrollback. A TUI receives wheel reports when it enables mouse reporting. For other TUIs, **Alternate-screen wheel keys** enables the arrow-key fallback used by pagers. It defaults to on for standard profiles and off in game mode. Shift+wheel scrolls local primary-screen history and has no effect on the alternate screen. Find on the alternate screen searches its current contents. Returning to the primary screen restores its history position.

When you scroll into the middle of a command’s retained output, its command line appears at the top of the pane. Select it to jump to the start of the output. **Settings → Interaction → Show command context in scrollback** controls this behavior and is on by default.

**OSC 133 semantic prompts.** With shell integration enabled, Ctrl+Shift+Up/Down jumps between prompt starts. **More → Panes → Command history** opens the focused pane’s completed commands, newest first. Type in **Search command history** to match any part of the captured command line, including text beyond its shortened list label. The search ignores case and treats punctuation literally. Check **Include command output** to also search the full retained output. When an output match is found, the preview starts near the first match. Use **Command status** to narrow the results to failed commands, successful commands, or commands whose shell omitted the exit status. Select a command to preview its output and exit status. **Copy command** copies the captured command line. **Copy output** copies its full plain text, joining soft wraps and preserving hard newlines. **Refresh history** selects the latest matching command, and **Return to pane** takes you back to the originating shell. **Copy last command output** is available under **Pane layout**.

Long output has first, previous, next and last page controls below the preview. You can read the whole retained result and select text on each page. During a search, **Return to output match** takes you back to the selected occurrence. Paging leaves the search position, clipboard and live pane alone.

The toolbar stays above the preview as you scroll. **Command** groups manual lookup, insertion and saving a reusable command. **Output** lets you find the original output in the pane or save it. Hover over an icon for its action name.

For the newest completed shell integration block, choose **More → OpenRouter → Explain last command output with OpenRouter**. Before sending, switch between **Visible pane** and **Last command output** above the preview. If you were reading an earlier completed command, **Command in view** also offers its captured output, including lines outside the viewport. All sources share your question and keep their own edits. The refresh icon captures just the selected source again and asks before replacing edits or redactions. Review the new preview before sending. **Include command line** adds the command to the editable preview. Check arguments for secrets. **Remove command line** keeps your output edits. Adding the command again preserves its redactions. You can ask a specific question, read the Markdown answer, review follow-ups against the same snapshot, and switch conversations. Choose [**Reuse a question**](CONTROL.md#reuse-a-question) to ask the same thing about another capture. Use the star to [pin a question](CONTROL.md#pin-a-reusable-question) across restarts without saving the conversation. **Recent analyses** keeps up to eight conversations and edited drafts in the open tab. Unsent drafts stay out of saved copies and Open WebUI exports. After running a check yourself, choose **Attach latest command output**. Type your question or choose **Review command result** to start with an editable suggestion. Check **Prepare a follow-up with this result** during command review to get an editable draft when you return. After **Insert without Enter**, the analysis tab shows when the shell starts and finishes a command. Use **Attach reviewed result** there or **Attach reviewed command result to OpenRouter follow-up** in the original SSH pane to select that exact run even after later commands. Use **Save analysis…** to keep a Windows-protected local copy across restarts. After a follow-up, choose **Update saved copy** to add completed replies under the same name or **Save as…** to keep a separate copy. [OpenRouter workflow and privacy](CONTROL.md#review-terminal-text-with-openrouter)

To investigate a CPU hotspot, open **CPU flame graph**, zoom to the branch you want and choose **Review flame graph with OpenRouter…** beside the file name. The [call path preview](CONTROL.md#view-and-share-the-flame-graph) separates self and inclusive sample counts, keeps recursive frames distinct and stays fixed while you navigate the graph. Check symbol names for sensitive text before sending. Expand **Cited evidence** to jump from the answer to a frame in the original graph. To compare branches in one conversation, change the zoom, choose **Attach CPU frame N to follow-up** and review the new excerpt.

In a Linux performance report, choose **Review report with OpenRouter…** to review numbered measurements and errors from all checks that returned output. The draft favors the selected check and highlights rows behind local findings. It marks missing and shortened output. Check the draft for hostnames, IP addresses and process names before sending. After a reply, choose another check and click the paperclip beside the sample selector. Review the numbered output and errors before sharing them in the same conversation. Expand **Cited evidence** under a reply to check its references against the original local rows. If you close the drawer, **Show source report** brings it back without losing your draft.

To try a suggested shell check from a live SSH analysis, choose [**Run in scratchpad**](CONTROL.md#run-a-check-in-the-ssh-scratchpad) beside the code block. Check the destination and command before choosing **Run on SSH**. To sample the same time interval, select another shell block or use **Add check**. Review up to three commands and run them together on separate SSH channels. Edit the results and include the ones you want to discuss in a follow-up. The model sees them only after you review and send the request.

**Input limit for this analysis** defaults to 256 KiB per input and 1 MiB of total conversation context. You can change it for one investigation. Longer follow-ups can cost more because they resend earlier evidence. **Model settings → Usage on this device** shows token counts, reported charges and estimates. Choose **Set monthly reminder** to see how much of your budget remains before sending. Run [`w11term-cli analysis-usage`](CONTROL.md#set-the-analysis-limit-and-check-costs) to read the same totals as JSON, even with the GUI closed. See [analysis pricing](docs/analysis-pricing.md) for coverage and limitations.

To reuse a finding from a local analysis in a follow-up, open **Saved analyses**, enable **Search transcript text** and preview a result. **Quote matching lines** attaches a passage from a long saved input, reply or attachment. Check the excerpt alongside your question before sending. Use the pencil beside the title in **Preview** to rename a local copy without losing your place.

Press **Ctrl+Shift+F** or use [Find in analysis](CONTROL.md#find-a-passage-in-the-open-analysis) beside a reply to locate a line in the original evidence, an attachment or an earlier exchange. **F3** and **Shift+F3** move through matches. These defaults follow your scrollback shortcut settings. Searching stays local. **New analysis from match** starts a separate draft from the passage and keeps your previous work in **Recent analyses**.

Reopen a saved conversation and choose **Link SSH pane…** to compare it with fresh shell output. Check the endpoint, then attach a command result or screen capture and review it. The link defaults to **Output only**. To try a suggested check, opt into [reviewed command insertion](CONTROL.md#compare-a-previous-analysis-with-a-live-ssh-pane) for this conversation and connection. You review the line, press Enter yourself and choose whether to share its result.

Choose **Model settings → Use OpenAI** to [send directly to OpenAI or a compatible API](CONTROL.md#use-openai-directly). The editable URL defaults to `https://api.openai.com/v1`. Enter a key for this endpoint, then save and choose a model. **Use OpenRouter** switches back. Each service keeps its own Windows-protected credential. Switching keeps your draft and requires a new review. Choose **Make default for new analyses** to remember a provider across restarts.

To [ask a model through Open WebUI](CONTROL.md#ask-an-open-webui-model), choose **Model settings → Use Open WebUI**. On first use, enter the server URL, connection name and Open WebUI API key, then choose **Save and use Open WebUI**. Enter a model ID or choose **Refresh Open WebUI models** and filter by name or ID. Star a model to remember it the next time you choose this connection. Review the destination before sending. This tab can use Open WebUI for questions, follow-ups and second opinions without an OpenRouter key. The selected server controls routing and retention.

Already have a conversation on your own server? Choose **Saved analyses → Open WebUI history…** to browse titles, search, and quote messages from a chosen branch in a new draft or attach them to your current follow-up. The reader can open the active chat in your browser. Choose **Refresh chat** when you return. Existing checks survive an appended reply, and new messages start unchecked. If you edited a prompt or regenerated an answer, choose the branch beside the chat title to revisit it locally. **Find across branches** opens the latest matching passage on the path you choose. **Find in this chat** searches the chosen branch and highlights each occurrence across pages. **Quote excerpt** captures a match with nearby lines from a long message. Select the checked message count to review or remove items from any page. The [history connection](CONTROL.md#read-open-webui-chats) uses a separate API key. You can read chats without an OpenRouter account. When you reopen a conversation from **Recent analyses**, w11term restores its provider and model and requires a new review.

To continue in the browser, choose **Save analysis… → Review Open WebUI copy…**. Check the destination and completed exchanges, then [create a new chat](CONTROL.md#save-a-new-chat-on-open-webui). **Open in browser** takes you straight to that copy. Use [**Check for replies**](CONTROL.md#check-for-replies-after-an-open-webui-export) to review new messages and attach a reply to your unsent w11term draft.

To [read an existing Open Terminal command](CONTROL.md#read-open-terminal-output), choose **Model settings → Open Terminal output**. Enter your Open Terminal URL and, if needed, its session ID and separate key. Filter runs by command, status or exit code, then select one to read its output. Use **Refresh command output** for a single update or **Follow until finished** for updates every three seconds while the tab is active. Both ask before replacing your edits. Stop following to edit or attach a snapshot to an analysis. Including the command is optional. The connection is read-only and closes when you leave the panel.

To compare answers, choose **Get a second opinion** beside the latest response. Pick a model, review the original question and its context, and send the separate request. Read the two answers side by side and continue with either one. The other stays in **Recent analyses**. Search for a phrase in completed exchanges to open the matching reply. Unsent drafts stay out of results. Use the preview arrows to revisit any reply and the paperclip to quote it in your next follow-up.

Choose **Explain output with OpenRouter…** to review the selected command’s exit status and captured output, even after the command scrolls offscreen. The draft omits the command line, directory report and connection details. Output itself can contain sensitive text. Edit or redact the draft before reviewing and sending. Long captures keep the beginning or the area around your search match plus the final lines, with gaps marked. **Back to command history** returns to the filtered history.

Open **Cited evidence** under a reply to check a numbered output line against the original output. Each completed command attached to a follow-up gets a distinct number. **Result 2 · line 7** means line 7 of the second attached command, even after you remove earlier replies. Selecting a reference displays the line and nearby rows locally, including values you redacted before sending. Your draft and command-history filter stay in place. The links work while the original pane retains that command.

Choose **Save output as text…** to write the selected command’s captured output to a UTF-8 file. It uses the same plain text as **Copy output**, including blank lines, and remains available for a read-only source pane.

When a command has an earlier capture, choose **Compare earlier runs** on the Output toolbar. **Previous run** compares with the most recent earlier invocation. **Previous successful run** uses the last earlier exit code of zero. Both choices use the exact command line and reported folder from the same pane and connection. If neither run reported a folder, w11term matches on the command line alone. The search ignores history filters and sort order. Missing output disables that choice. Returning to history keeps your selection and any pinned reference.

From the pane, choose **Compare command in view with previous run** in the palette. In scrollback this follows the first visible command, even if its first line is above the viewport. At the live edge it follows the newest visible completion. **Compare command in view with previous successful run** appears when a different successful baseline is available. Choose **Return to pane** to continue where you were reading.

To compare two captures in the same window, select the first and choose **Use output as reference**. Select a second capture in any pane’s history and choose **Compare with reference**. The view shows both exit statuses and the changed lines with their original line numbers. Choose **Save full differences…** to export all changed lines while both captures are retained.

You can also work directly from the terminal. Choose **Use command output in view as reference** in the palette, switch to another command in the same window, then choose **Compare command in view with reference**. Both panes can be on different hosts. The reference is shared with command history and its window-wide search. It stops working if the original capture is evicted, the source pane closes or the connection changes. Use **Clear command output reference** to remove it, or select a new one. Pinning a palette action saves only the action, never the command or its output.

**Review command differences with OpenRouter…** prepares the two exit statuses and changed lines for local review. The preview uses **Input limit for this analysis** (256 KiB by default). Both sides get space, and a longer side can use the other side’s spare bytes. Change the limit before editing to resize the preview from the same live comparison. Once you edit or redact the preview, the text stays as you left it. The comparison itself still covers at most 256 changed rows and 2,048 bytes per row.

The draft shows original line numbers and marks shortened or omitted content. It leaves out unchanged lines and identifying headers. When sections are too large to align, it skips lines present on both sides, including moved lines and changes in repeat counts. Review the text before sending. After a reply, open **Cited evidence** to check the reference or selected line in its original capture. Nearby rows stay local. Choose **Back to command differences** to inspect the same comparison again.

Choose **Save both command outputs…** in the comparison toolbar to keep both sides in a `.w11diff` file. Reopen it with `w11term --open-file-comparison run.w11diff` after the sessions close. The archive contains the full output, including any sensitive text, and supports up to 256 KiB per side. For larger captures, use **Save full differences…** or save each output separately.

Scripts can use [`compare-command-output`](CONTROL.md#compare-retained-command-output) to compare with the previous run, the last successful run, or a specific capture from another pane. Add `--require-match` to exit with code 2 if the output or exit code differs. The reply omits command lines and output text. Add `--save-comparison run.w11diff` to save a new archive.

After the panes close, run `w11term-cli check-file-comparison run.w11diff --require-match` to check both the output and saved exit codes. Add `--output-only` to check just the text. Older archives without recorded exit codes still use text alone.

To check a new command against a saved result, use `compare-command-output` with `--against-comparison run.w11diff --side after`. Choose `before` to use the original reference instead. Older archives require `--output-only` for this check.

In **Command history**, select a command and choose **Compare earlier runs → Saved comparison…**. The viewer compares your selection to the second capture in the file. Choose **Use first capture** to switch to the original reference. Both sides stay available if the file changes while you review it. The viewer calls out changed exit codes even when the text matches. Close it to return to the same command.

Choose **Compare earlier runs → Local text file…** to check a command against an expected UTF-8 file of up to 256 KiB. The viewer compares text alone. In scripts, use `--against-file expected.txt --expect-exit-code 0 --require-match` to require a successful command as well, or `--against-file expected.txt --output-only` to ignore the exit code.

Choose **Show output in pane** to return to the source pane and scroll to where the selected command’s output began. The location follows the text when the pane is resized. If its start has left scrollback, history stays open and you can still copy or save the captured output.

When the shell reports a working directory, history shows the path captured at the command’s start. **Open command directory** opens an SSH path in the original pane’s file drawer while its connection is available, or opens a supported local path in File Explorer. A later directory change leaves the saved path intact.

Choose **+** beside **Open command directory** to start a fresh shell there. Pick **New tab**, **Split right of source pane** or **Split below source pane**. The original pane keeps its current directory. This works with live direct SSH sessions, interactive PowerShell and named WSL distributions. SSH uses the original login. The command itself stays in history and never runs automatically.

Command history shows the selected capture’s timestamps in the Windows time zone and the elapsed time observed between shell markers. Choose **Slowest first** under **Command order** to compare commands with measured durations. Captures without a start marker show their finish time and sort after timed commands.

Choose **Insert command** to paste the selected one-line command into its source pane for editing. Press Enter in the shell when you are ready to submit it. The action requires a live, writable shell on the same connection. You can still copy commands that contain line breaks or tabs.

Scripts can read the same OSC 133 history with `w11term-cli list-commands` and retrieve one command’s output with `get-command`. Use `w11term-cli find-command-output --pane 2 --status failed --regex 'error|timeout'` to get matching lines with their command IDs and line numbers, even after the output leaves scrollback. Add `--context 2` to include two lines on each side within the same command. [Command history in the control reference](CONTROL.md#completed-shell-commands)

Choose **Pane layout → Save scrollback as text…** to keep the output of a completed build or SSH session. The Save dialog writes a snapshot of the originating pane, including text that has scrolled out of view. The UTF-8 file joins soft wraps and preserves hard line breaks. On the alternate screen it contains the current application grid. Scripts can save the same text with `w11term-cli save-text --pane ID PATH`. [Control reference](CONTROL.md)

Choose **Pane layout → Clear scrollback** to discard the rows above the current screen in that pane and return to its live output. The current screen, cursor and shell stay in place. The action is available when the primary screen has history, including in a read-only pane or after a shell exits. Find and text exports immediately use the remaining rows. You can assign the action a shortcut under **Settings → Keyboard**.

To restart a background shell, right-click its tab and choose **Restart exited pane**. This acts on that tab’s focused pane. For another split, expand the tab in the sidebar and right-click the individual pane, even if a sibling is zoomed. The current shell keeps focus. The action appears only when that pane can restart.

When a direct SSH shell or local program has exited, choose **Panes → Restart exited pane** or find the action in the command palette. It opens a fresh login or local process in the same split, with the same pane ID and retained scrollback. The action becomes available after the previous transport finishes, including any automatic reconnect attempts. Durable sessions use their own reattach actions. Saved remote startup commands require an explicit new launch.

While a direct SSH pane is connecting or retrying, choose **Panes → Stop SSH attempt** or find the same action in the command palette. The pane and its scrollback stay available for **Restart exited pane**. For a background connection, right-click the tab or its individual pane in the sidebar and choose **Stop SSH attempt**. Scripts can read its attempt token from `w11term-cli list` and pass it to `stop-ssh-attempt`.

When a direct SSH pane is waiting between retries, choose **Panes → Retry SSH now** or find it in the command palette. This action also appears when you right-click a waiting tab or sidebar pane. It starts the next retry early in the same pane using the time left in the existing retry window. Scripts can use `w11term-cli retry-ssh-now` with the token from `list` or `events`.

For a connected direct SSH pane, choose **Panes → Disconnect SSH shell…** or find it in the command palette. Confirm to end that shell and any file transfers in the pane. The pane and scrollback stay open, and **Restart exited pane** opens a fresh shell when you want to reconnect. Scripts can disconnect an exact connection generation with `w11term-cli disconnect-ssh-shell`.

Choose **Panes → Notifications → Output notifications** to watch a connected SSH or local shell once, even without prompt integration. **Notify on next terminal output** is useful for a quiet log tail. To catch a stalled build, choose **Notify after 10 seconds without output**, 1 minute or 5 minutes. The timer starts when you arm it and restarts on any incoming terminal bytes, including control sequences and echoed typing. Output from other panes and file transfers has no effect.

For programs that report **OSC 7501** status, choose **Notify when a program needs input** or **Notify when a program finishes** in the same menu. The first watches for a new approval request, question, sign-in or other input request. The second watches for a new **Done** or **Error** report. Repeated updates to the same state, ordinary prompts and a progress bar disappearing do not trigger these alerts.

The alert appears in the **Attention inbox** and leaves your active pane selected. Choosing another output watch replaces the current one. **Cancel output notification** or a disconnect clears it. Output watches are independent of command completion watches. Durable viewers and replays are excluded.

To watch a busy log for a specific message, open **Find** (Ctrl+Shift+F), enter text or a regex and click the bell **Notify on next matching line**. Close Find or change your search without changing the watch. The first completed line with newly printed matching text alerts you once. Color changes and soft wraps are fine. Lines over 64 KiB and empty matches are skipped. To cancel, click the bell again or choose **Cancel matching line notification** from the command palette or **Panes → Notifications → Output notifications**. This watch is independent of the output timer and ends on disconnect.

Choose **Matching terminal line** in the inbox to return to the matching row, even if the log has scrolled past it. If the row is already visible, was rewritten or discarded, or belongs to a previous connection, the pane keeps its current view. The inbox stores no search or log text for this alert.

Choose **Panes → Notifications → Notify when command finishes** before starting a build or while it is running, then switch panes or use another application. Its exit status appears once in the **Attention inbox**. Selecting the entry takes you back to the originating pane. Choose **View command** beside the alert to open that command’s captured output and exit status while it is still in the pane’s history. If another window has focus, the owning window’s taskbar button flashes. Choose **Cancel command notification** to disarm it.

Turn on **Panes → Notifications → Notify on SSH disconnect** to watch the current SSH pane. You can also right-click a tab to watch its last focused SSH pane or right-click an individual pane in the expanded tab sidebar. Both menus show whether the watch is on and keep your current pane active. The Attention inbox reports one disconnect after an established connection ends, then one recovery when that pane connects again. Repeated retries stay quiet. The watch follows the pane through restarts and ends when you turn it off or close the pane. The notices use fixed labels and leave focus alone. In `events`, the corresponding `ssh-connection` entries carry `alert` equal to `disconnected` or `restored`.

To start new panes with this watch on, open **Connection settings** in the SSH profile editor and check **Notify when SSH disconnects or reconnects** (`player.notify_on_disconnect`). It defaults to off and works even if automatic reconnect is disabled. Editing the profile leaves current watches alone. Toggling the watch in a pane leaves the saved default alone.

Turn on **Panes → Notifications → Notify for long commands** to receive an alert whenever a command runs for at least 10 seconds in that pane. It starts off in each new pane and follows that pane through reconnects. An explicitly watched command can still alert sooner. A command that qualifies for both alerts creates one inbox entry.

Both alerts work in direct SSH and local ConPTY sessions with shell integration that emits **OSC 133 C** when execution starts. **OSC 133 D** reports completion and an optional exit code. A fresh prompt can also report completion with an unknown exit code. Local PowerShell profiles can supply these markers with the checkbox above. Disconnecting or resetting the terminal clears the one-shot watch and the current timing. Durable viewers and VT replays can repeat old output and do not offer these actions. [OSC 133 shell integration markers](https://learn.microsoft.com/en-us/windows/terminal/tutorials/shell-integration)

History uses the original command line when the shell reports it as OSC 133 C’s `cmdline_url` field. This preserves multiline input, indentation and quoting even when the prompt reprints the command. Current Fish and the bundled Zsh integration can supply it. If the field is absent, invalid, or exceeds 4,096 UTF-8 bytes, history uses visible text between the B and C markers when available. Output runs from C to D or the next prompt. The pane footer shows an explicit numeric exit status. Each pane retains up to 64 commands and 4 MiB of captured text in memory. A command whose output exceeded 1 MiB or left scrollback before completion shows the reason in its preview. Alternate-screen applications leave shell history intact. A terminal reset or reconnect clears it. [Kitty command-line reporting](https://sw.kovidgoyal.net/kitty/shell-integration/#notes-for-shell-developers)

For a timed command from a connected Linux SSH pane, choose **Logs around command…** in its history preview. Choose **System journal**, **Kernel journal**, **Service journal**, or **Docker logs**. SSH Health opens beside the command output and starts with the seconds covering the command's recorded start and finish, displayed in Windows local time. **Back to command history** closes the sidebar and keeps the selection. Changing commands or tabs, or losing the source connection, closes that log view.

**Service journal** looks for units in the newest 2,048 journal entries from that command's time range. You can find a service that was removed during a deployment. If the scan missed a service or journal access is restricted, choose **Current services** to browse installed and loaded units for the same time range.

Choose **Find command history…** from More or the command palette to search retained SSH and local shell commands across the current window. Search ignores case and matches the full command line, captured working directory, pane name, profile, or SSH address. Use **Command status** to show failures, successes, or commands with an unknown exit status. Results default to **Newest first**. **Slowest first** shows elapsed times and puts captures without timing last. Check **Include command output** to match literal text in retained output and open the preview near the match. **F7** cycles status, **F8** changes order, and **F9** toggles output search. Use the arrow keys and **Enter** to open a result. **Back to search results** restores your query, filters, and selected capture if it is still retained. **Esc** closes the picker and returns to the tab or pane where you started if it is still open. You can assign a shortcut to open the picker under **Settings → Keyboard**.

Start **Find command history…** with `cwd:here` to find commands that started in the active shell’s current directory. A command remains searchable from that directory after its shell moves elsewhere. The same endpoint and folder rules apply as in **Find pane**. Start with `ssh:here` for commands from shells sharing your current login. Try `ssh:here cwd:here cargo` or combine either filter with **Include command output** or **Fuzzy search**. A missing folder report or login gives no matches for that filter. To search for a literal filter name, use `'cwd:here` or `'ssh:here`.

In either command history search, turn off **Fuzzy search** and type `out:error` to find captures whose output contains “error”. This excludes commands that only mention the word in their name, arguments, or folder. Use `out:` alone for all commands with nonempty retained output. In **Find command history…**, try `ssh:here cwd:here out:timed out` to narrow a search to the current login and folder. **F3** and **Shift+F3** step through matches. Removing `out:` restores your previous **Include command output** setting. Start with `'out:` to search for the literal prefix.

In a pane’s **Command history** view, check **Fuzzy search** to match abbreviations and search operators against full command lines. For example, `gst ^git !debug` finds a command such as `git status` and excludes lines containing `debug`. Choose **?** for syntax help. The status filter and selected sort order still apply. Switching back to literal mode restores the previous **Include command output** setting.

In **Find command history…**, highlight a result and choose **Look up command manual** to open its capture with an offline manual for the source pane’s platform.

With **Include command output** enabled, use **F3** or **Shift+F3** to step through matches within the highlighted command’s output. The excerpt shows your position and wraps at either end. **Enter** opens the preview near that occurrence. In the preview, the arrow buttons and the **Find next** and **Find previous** shortcuts (default **F3** and **Shift+F3**) continue through the output. This also works in a pane’s **Command history** with output search enabled. **Back to search results** restores the occurrence you reached for the window-wide query. Changing the pane’s filter leaves that saved search alone. **Copy matching output line** copies the full line containing the selected match, including original spacing, without its line ending. **Copy output** still copies the entire capture.

The arrow beside **Copy matching output line** lets you copy all matching lines or save them as UTF-8 text. Both actions search the selected command’s full output, including lines outside the preview. A line with several matches appears once. Repeated lines remain separate, in their original order. The text uses Windows line breaks between records.

Choose **Show matching output lines** from that arrow to browse numbered excerpts, 32 matching lines per page. The list opens at the selected match. Choose a line to read it in context, or choose **Back to output** to keep your place. Line numbers include intervening blank and unmatched lines. The match count above the list counts individual occurrences.

To explain only the current page of matches, use the OpenRouter icon in the Output toolbar while browsing the list. The paperclip attaches that page to a follow-up in the same session. Both actions prepare an editable preview with the exit status and numbered excerpts. Choose **Back to output** to restore the usual command preview.

To compare two results, select the baseline and press **Ctrl+Enter** or choose **Use output as reference**. Search for another capture in the same window and press **Ctrl+Enter** again to compare. Both search and per-pane history share the reference. **Back to search results** restores the query, filters and selection. Use the **Clear reference** button beside the reference title to start over.

Enable **Fuzzy search** with **F6** to use the command palette’s search operators on commands, working directories, pane names, profiles, and SSH addresses. For example, `^git glg :2290$ !status` finds Git log commands from port 2290 and excludes status matches. **?** or **F1** shows examples. Switch back to literal mode to search retained output. The status and order controls work in both modes.

Choose **Save results as JSON…** or **Ctrl+S** to export the query, filters, and metadata for all result pages in order. The report records which matches came from output and counts results that expired before saving. Use **Save output as text…** in an individual capture to save its output.

The Settings tab exposes auto-copy, block-selection trimming, paste trimming, grid snapping, tab-switcher mode (tab order/MRU/disabled), Ctrl+scroll zoom, URL detection, and remote OSC 52 writes. These switches default to enabled, and the tab switcher defaults to tab order. Copies contain plain text. By default, normal paste removes trailing whitespace at the end of the entire payload when the application receives ordinary input. When the application requests bracketed paste, trailing spaces and newlines are preserved. Raw paste always preserves the original UTF-8 bytes. The resize border snaps to cell boundaries during manual dragging. [Windows Terminal interaction settings](https://learn.microsoft.com/en-us/windows/terminal/customize-settings/interaction)

Under **Settings → Multiline paste warning**, **Automatic** asks before sending multiple lines to an ordinary prompt or using raw paste. It lets a bracketed paste through without the multiline prompt. **Always** asks for multiline text in either mode, and **Never** turns off that prompt. **Warn about large pastes** is an independent switch, enabled by default, for clipboard text over 5,120 UTF-16 code units. A paste that meets both conditions opens one dialog. Confirmation sends the clipboard text captured when you invoked paste to the original pane and connection. Cancel sends nothing. These settings apply to keyboard, menu, and right-click clipboard paste. Scripts using `w11term-cli send-text` keep their existing byte and paste behavior.

**Confirm paste** shows the prepared text after any trimming and before terminal paste encoding. The dialog shows line and UTF-8 byte counts, displays control characters as escapes, and marks any content omitted from the preview.

Remote programs can set the local Windows clipboard with **OSC 52**, without a forwarded control pipe. For example, on the SSH host:

```sh
printf '\033]52;c;%s\a' "$(printf '%s' 'Copied from the remote host 🌍' | base64 | tr -d '\n')"
```

OSC 52 writes are plain text and are capped at 1 MiB and four remote writes per second across the process. Clipboard-read queries receive no response. Background sessions can write by default. Turn on **Limit OSC 52 to the foreground pane** in Settings to accept writes only from the selected pane in the foreground w11term window. The app checks again when it writes to the clipboard. Turn off **Allow remote clipboard copy (OSC 52)** to disable remote writes entirely. Normal UI paste remains distinct from the control CLI's `send-text --no-paste`, which always sends raw bytes. For bytes that cannot be represented as Windows clipboard text, use `--file`, `--stdin`, or `--base64` through the CLI.

The primary device attributes reply (DA1) includes attribute 52 when the pane supports OSC 52 writes. Foreground-only panes advertise support and enforce focus when a write arrives. Disabling remote writes removes attribute 52 on the next query. [Windows Terminal's DA1 extension](https://github.com/microsoft/terminal/pull/19034)

## Architecture

- `terminal.rs`: pinned WezTerm VT engine adapter, keyboard encoding, immutable screen snapshots, and protocol tests. Kitty's full input encoder comes from `wezterm-input-types`; `Terminal::key_down` alone does not implement that protocol.
- `session.rs`: a dedicated terminal thread with its own Tokio runtime. Output has a bounded queue and bounded batches; immutable snapshots replace the previous frame rather than accumulating render work. Replies and keystrokes return to SSH.
- `ssh/transport.rs`: embedded `russh` transport, host verification, private authentication prompts, automatic reconnection, remote PTY, shell, and resize messages.
- `keys.rs` / `prompts.rs` / `enroll.rs`: DPAPI-protected Ed25519 device keys, private native challenges, and verified Rustmush key enrollment/revocation.
- `assets.rs` / `sound.rs`: bounded, hashed SFTP asset synchronization and names-only sound playback outside the parser/UI threads.
- `events.rs` / `recorder.rs`: cursor-based event journals and output-only VT captures with replay geometry.
- `window_state.rs`: per-profile native placement/grid persistence and reversible fullscreen.
- `sftp.rs`: reusable SFTP v3 subsystem on each pane's existing SSH connection; streaming get/put, directory and file handles, metadata, links, and advertised OpenSSH extensions through `w11term-cli sftp`. See [the control API](CONTROL.md) for commands and JSON schemas.
- `options.rs` / `profiles.rs`: CLI, saved profiles, relative key paths, and atomic profile creation.
- `tabs.rs`: stable tab identities, selection, closing, and reorder validation.
- `renderer.rs`: DirectWrite layout cache and Direct2D/Direct3D rendering. Whole images are cached on the GPU and their per-cell source regions are drawn from that cache. Repainting is demand-driven.
- `native_drawing.rs`: a small, documented COM ABI adapter between the Windows binding versions currently used by Canvas and the `windows` crate. It adds color-glyph rendering and source-rectangle image drawing.
- `appearance.rs`: installed-font filtering and per-user font/ligature preferences.
- `interaction.rs` / `clipboard.rs`: interaction preferences, stable-row selection, safe link detection, and a focus-independent plain-text Windows clipboard service with OSC 52 integration.
- `search.rs`: bounded literal matching across soft wraps, Unicode cell-coordinate mapping, match navigation, and OSC 133 prompt navigation. Search runs on the terminal worker and passes only immutable summaries and visible highlights to the UI.
- `app.rs`: native title bar, tab strip, profile flyout/form, appearance Settings, and a shared active-terminal renderer. Frame subscriptions are cancelled and rearmed when the active tab changes.
- `input.rs`: a UI-thread-local input bridge because Reactor 0.100 does not expose the necessary raw keyboard events. It routes terminal input to the active session, releases held keys on the old session before switching, and removes its terminal target for native form/Settings pages. Native popup windows are excluded from interception.

## Current boundaries

Synchronized output (`CSI ? 2026 h` / `CSI ? 2026 l`) commits text and image pixels
together. Parsing, replies and input continue during a hold; a missing end marker
expires after 150 ms. `get-text`, screenshots and `wait-for-text` observe committed
frames. Capture queries and no-op input do not publish another frame. Oversized or
invalid image resources are skipped without disabling a tab, and visible textures
are retained when the GPU budget is full.

Each terminal transport allows up to 1,024 pending automatic replies and 256 KiB
of reply data. If the reader falls behind, the terminal skips new replies that
would exceed either limit. Keyboard, mouse and paste input still use the
ordered transport queue.

The local control pipe uses a protected user/SYSTEM DACL and an explicit mandatory
integrity label matching its process. Lower-integrity clients are rejected; the CLI
also verifies the connected server's PID and user. Run the CLI at the same integrity
level as the GUI. The opt-in elevated regression is
`cargo test --lib native_high_server_refuses_medium_integrity_client -- --ignored`
from an administrator terminal; ordinary tests exercise medium/low isolation.

This is a runnable foundation, not complete terminal conformance or a kitty/Ghostty performance result.

- ANSI/DEC behavior, primary/alternate screens, scrollback/reflow, 256/true color, wide and combining text, basic mouse reporting, bracketed paste, and negotiated kitty key encoding are connected.
- SSH apps using SGR pixel mouse mode (`CSI ? 1016 h`) receive Kitty-compatible pointer-leave reports when the pointer leaves their pane. This lets a TUI clear its hover state when the pointer crosses into a split or moves onto window controls. Captured mouse gestures finish in their original pane. [Kitty mouse-leave protocol](https://sw.kovidgoyal.net/kitty/misc-protocol/#reporting-when-the-mouse-leaves-the-window)
- SSH apps can set, push, pop and query mouse pointer shapes with Kitty `OSC 22`, including the text, hand, crosshair, wait and resize cursors. The mouse uses the hovered pane's shape with independent primary and alternate screen stacks. Windows uses native cursors for the supported names, including several xterm aliases. Capability queries report `0` for `alias`, `copy`, `vertical-text`, `zoom-in` and `zoom-out`. [Kitty pointer protocol](https://sw.kovidgoyal.net/kitty/pointer-shapes/)
- SSH games and TUIs can subscribe to pane size changes with `CSI ? 2048 h`. Each enable immediately returns `CSI 48 ; rows ; columns ; height_px ; width_px t`. Further reports follow changes to the text area, including a pixel-size change with the same cell grid. The dimensions exclude the tab bar, padding and status line. `CSI ? 2048 l` stops reports for that pane. [In-band resize protocol](https://gist.github.com/rockorager/e695fb2924d36b2bcf1fff4a3704bd83)
- iTerm2’s `OSC 1337;ReportCellSize` reports cell dimensions in Windows device-independent pixels and includes the monitor scale, such as `1.25` at 125%. Applications can multiply by the reported scale to recover physical pixels, or query them directly with `CSI 16 t`. [iTerm2 cell-size report](https://iterm2.com/3.6/documentation-escape-codes.html#report-cell-size)
- When an SSH editor saves the shell’s title on entry and restores it on exit, the pane picker and `w11term-cli get-text` show the restored title. Scripts can follow window title changes with `w11term-cli events`. w11term supports xterm’s icon and window title stack, including its ten directly addressable slots and the stack-depth query. [xterm title operations](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html) · [ncurses alternate-screen sequences](https://invisible-island.net/ncurses/terminfo.src.html#tic-xterm+alt+title)
- The terminal displays kitty, sixel and iTerm images. Kitty supports timed or client-selected animation frames, Unicode placeholders and relative placements. `kitten icat --clear` clears visible images, and `kitten icat --clear-all` also clears named images from scrollback on the active screen. The [graphics audit](docs/graphics-audit.md) documents reference fixtures, GPU cache eviction, transfer budgets and protocol coverage.
- Kitty's `OSC 66;w=…;text` assigns a run one to seven grid columns at normal scale. Set `s=2` through `s=7` to scale the width and height together. Set `n=1:d=2` to draw half-size ink within the allocated cells, with `v=1` for a subscript or `v=2:h=2` for centering. The cursor-position probe reports width and scale support. In primary scrollback, text reflows around scaled rectangles on resize. Rectangles too large for the new grid are discarded. [Kitty text sizing](https://sw.kovidgoyal.net/kitty/text-sizing-protocol/)
- Shell integrations can use Kitty's [`CSI 22 J` screen archive](https://sw.kovidgoyal.net/kitty/misc-protocol/#an-escape-code-to-move-the-contents-of-the-screen-into-the-scrollback) to keep the current screen's text and images in scrollback while leaving the cursor in place.
- Kitty's [`CSI Ps + T` reverse scroll](https://github.com/kovidgoyal/kitty/blob/master/kitty/screen.c#L2677-L2709) pulls recent history back into a full-width primary scroll region that starts at the top. Omit `Ps` to restore one row. If the request exceeds the available history, the remaining scroll uses blank rows.
- Kitty indexed-color images use the pane's current palette. Charts and other static images sent as `f=8` or `f=16` follow OSC color changes and Windows theme changes without a retransmission. `f=16` also carries per-pixel opacity. [Kitty indexed color](https://sw.kovidgoyal.net/kitty/graphics-protocol/#indexed-color-data)
- DirectWrite shapes text runs with matching attributes and supports italic, color emoji and five underline styles with independent decoration color. Bidirectional ordering uses the terminal's row direction with a left-to-right default. Selection, search highlights, URL hit testing and cursor placement share the displayed cell map. Copy and control-pipe text retain logical order. Each physical row resolves independently, including soft-wrapped rows. Scaled Kitty text keeps its columns across all rows it spans, with bidirectional ordering applied separately on either side. The replay fixture exercises mixed Hebrew and digits, Arabic joining, a Devanagari conjunct, italic and underline styles. [Replay fixture](tests/fixtures/complex-text.vt)
- Applications can save and restore private terminal settings with XTSAVE and XTRESTORE, including bracketed paste, cursor visibility, mouse reporting, and the active screen buffer. XTPUSHSGR and XTPOPSGR save and restore text styling in nested scopes. XTREPORTSGR reports the styling shared by a rectangle on the active screen. [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
- Applications can temporarily change colors and then restore them with the xterm palette stack. `CSI # P` saves the current overrides and `CSI # Q` restores them. The stack supports ten numbered slots and the `CSI # R` position report. Inherited colors follow the current pane scheme, including a Windows light or dark theme change. Restoring the palette also refreshes existing indexed kitty images. [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html) · [XTerm palette stack implementation](https://github.com/ThomasDickey/xterm-snapshots/blob/master/misc.c#L7938-L8015)
- `OSC 17` and `OSC 19` set the selection background and foreground for a pane. Reset either color with `OSC 117` or `OSC 119`. Selection colors apply to the live mouse or keyboard selection, and copied text stays plain. [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
- Kitty's `OSC 21` can set, reset, or query up to the full 256-color palette in one message, along with the pane's foreground, background, cursor, selection and visual bell colors. Empty cursor colors follow pane foreground and background, and empty selection or bell colors use the normal UI effects. Transparency slots report as unsupported in the opaque Windows surface. `OSC 30001` and `OSC 30101` share the xterm palette stack. [Kitty color control](https://sw.kovidgoyal.net/kitty/color-stack/)

- DEC single-width, double-width, and double-height line renditions work in live panes and PNG captures. Doubled rows use half the normal columns for text, cursor addressing, and selection.
- Applications can mark a label or field as protected with DECSCA and use DECSEL, DECSED, or DECSERA to erase surrounding text. Selective erase preserves protected graphemes and the existing cell and line renditions. The protection flag follows a cell through scrolling and reflow. [VT510 Programmer Information](https://vt100.net/mirror/mds-199909/cd3/term/vt510rmb.pdf)
- Applications can fill a screen rectangle with DECFRA or clear it with DECERA. Fill uses the active character set and rendition. Erase clears the cell rendition and protection. Both keep the cursor and line rendition. [VT420 Programmer Reference Manual](https://vt100.net/mirror/mds-199909/cd3/term/vt420rm2.pdf)
- Applications can copy a text rectangle within the active screen with DECCRA. Overlapping copies preserve the original source text and cell styling. The destination keeps its line rendition, and the cursor and Kitty image placements stay in place. [VT420 Programmer Reference Manual](https://vt100.net/mirror/mds-199909/cd3/term/vt420rm2.pdf)
- Applications can change or toggle visual attributes with DECCARA and DECRARA. DECSACE switches between a wrapped range and an exact rectangle. These operations preserve text, color, protection, and image placements. The active pen and cursor position are unchanged. [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
- DECIC and DECDC insert or delete columns from the cursor's column through the right scrolling margin. They affect every row in the scrolling region and keep independent Kitty placements in place. [VT420 Programmer Reference Manual](https://vt100.net/mirror/mds-199909/cd3/term/vt420rm2.pdf)
- DEC back and forward index (`ESC 6` and `ESC 9`) move the cursor by one column. At the corresponding horizontal margin inside the scrolling region, they shift text by one column and keep the cursor on the margin. [VT420 Programmer Reference Manual](https://vt100.net/mirror/mds-199909/cd3/term/vt420rm2.pdf)
- ECMA-48 horizontal scrolling (`CSI Ps SP @` and `CSI Ps SP A`) shifts the scrolling region left or right from its left margin. It follows xterm's cursor-in-region rule, keeps the cursor still, and preserves independent Kitty placements. [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html) · [XTerm implementation](https://github.com/ThomasDickey/xterm-snapshots/blob/master/util.c#L1075-L1185)
- Applications can overline text and spaces with SGR 53 and clear the overline with SGR 55. The stroke follows the foreground across the full width of each grapheme. Underlines can use their own color at the same time. [ECMA-48, §8.3.117](https://ecma-international.org/publications-and-standards/standards/ecma-48/)
- Applications can swap the pane's default foreground and background with DEC reverse-screen mode (`CSI ? 5 h`), restore them with `CSI ? 5 l`, and query the current mode with `CSI ? 5 $ p`. Explicit RGB and indexed colors keep their values. SGR 7 still swaps the colors of an individual cell. Pane previews and PNG captures use the same colors as the window. [Xterm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
- Applications can select a blinking or steady block, underline, or bar with DECSCUSR, or toggle blinking on the current shape with `CSI ? 12 h` and `CSI ? 12 l`. An editor can query the current style with DECRQSS and restore it on exit. A focused pane fills the application block cursor and draws the character in the cursor's text color. Other panes show the block as an outline, so you can see which split has keyboard focus. A blinking cursor in the focused terminal follows the Windows caret interval. Disabling caret blinking in Windows keeps it steady. Pane previews and control-pipe PNGs use the outlined block throughout its blink cycle. [Cursor-style sequences](https://ghostty.org/docs/vt/csi/decscusr) · [Windows caret timing](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getcaretblinktime)
- CTC (`CSI Ps W`) can set or clear a horizontal tab stop and clear the shared table. DECST8C (`CSI ? 5 W`) restores stops at columns 9, 17, 25 and onward. Forward and backward tabbing use the installed stops and clamp at the line limits. [ECMA-48](https://ecma-international.org/publications-and-standards/standards/ecma-48/) · [DEC VT510 programmer reference](https://vt100.net/mirror/mds-199909/cd3/term/vt510rmb.pdf)
- Applications can save horizontal tab stops with a DEC presentation-state query (`CSI 2 $ w`). w11term replies with the current one-based columns in a DECTABSR report. The application can later restore the saved list with `DCS 2 $ t … ST`. [DEC VT510 programmer reference](https://vt100.net/mirror/mds-199909/cd3/term/vt510rmb.pdf)
- Remote programs can query the current text attributes with the DECRQSS rendition request (`DCS $ q m ST`). The reply describes the style that newly printed text would receive at that point. For example, Vim sets a curly underline, queries the rendition, and resets it in a single write. w11term returns `0;4:3m` for that query. [Vim’s undercurl probe](https://github.com/vim/vim/blob/master/src/term.c#L5184-L5191) · [xterm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
- Windows input methods compose at the focused pane's caret. Committing sends the composed text once. The UI Automation Text and Text2 patterns expose the current viewport, selection and caret to assistive technology. See [IME behavior and manual checks](docs/ime.md).
- When output scrolls a screen reader's text range out of view, its UI Automation client can bring the retained range back to the top or bottom of the focused pane. This preserves the selection and keyboard focus.
- Screen readers can search a word that wraps onto the next row. Line navigation follows the displayed rows, and paragraph navigation follows hard line breaks. A wrapped selection reports a separate bounding rectangle for each visible row it covers.
- Keyboard tests exercise press, repeat, release, game-mode repeat suppression, keypad functions and alternate physical positions for printable keys.
- The [workspace and SSH roadmap](docs/terminal-workspaces-roadmap.md) covers native splits, a graphical SFTP drawer, durable remote sessions, terminal fidelity and accessibility, local PowerShell via ConPTY, and subsequent RustMUSH features.

## Verify

For visible typing-latency comparisons against WezTerm and Windows Terminal, see [the loopback SSH / Typometer setup](bench/README.md).

```powershell
cargo fmt --all --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features
```

The integration tests start ephemeral **loopback-only** SSH servers with generated test keys. They verify both public-key and keyless authentication, PTY/shell setup, terminal query replies, keyboard roundtrip, and resizing without accessing a user server or credential. Unit tests cover profiles, fragmented UTF-8/VT traffic, alternate-screen restoration, reflow, bracketed paste, and kitty image/key state.

Pull requests run the Rust suite and native Windows tests, including GUI automation, record/replay, ConPTY beside SSH, and a relocated release-package launch. The Rust job reports line coverage for `src/` and uploads LCOV and per-file JSON reports. Native GUI scenarios run in a separate job. Linux jobs check durable PTY recovery and compare graphics against upstream kitty. The Actions run includes the tested Windows x64 ZIP and checksum for download. [CI workflow](.github/workflows/windows-ci.yml)

A merge into `main` reruns these checks at the merged commit. After they pass, GitHub publishes that run's verified ZIP and checksum under a `build-<commit>` release tag. **Latest** follows the newest verified commit on `main` even when older builds finish later. Re-running the workflow preserves an existing published release. [GitHub Releases](https://github.com/conclavio/w11term/releases)

The optional `ui-smoke` feature exercises the real native control lifecycle using only local terminal labs: independent tab buffers, switching, reordering, closing a background tab, Settings, and profile-form validation. It does not save a profile or connect to a server:

```powershell
cargo build --features ui-smoke
$env:W11TERM_UI_SMOKE = '1'
.\target\debug\w11term.exe --demo
Remove-Item Env:W11TERM_UI_SMOKE
```

Reactor 0.100 currently fails native startup when a menu owner is wrapped in a tooltip. The title-bar buttons therefore use accessible names without an outer tooltip wrapper.

Set both `W11TERM_UI_SMOKE=1` and `W11TERM_SEARCH_SMOKE=1` with an isolated `W11TERM_SETTINGS_PATH` to exercise native find-box focus, the wheel callback, history matching/highlights, next-result navigation, independent tab state, focus restoration, and closing find. Like the other UI smoke, it uses only local labs and closes its own window.

Set `W11TERM_UI_SMOKE=1` and `W11TERM_PLAYER_SMOKE=1`, with isolated
`W11TERM_SETTINGS_PATH` and `W11TERM_DATA_DIR`, to exercise the real trust and
masked/echoing authentication dialogs, fullscreen roundtrip, normal-grid retention,
and Rustmush wizard defaults without contacting a server or changing the clipboard.
Loopback integration tests cover actual password/MFA/host-key handshakes,
reconnection without offline-input replay, asset hashing/cache reuse, enrollment
and revocation, event-driven waits, audio events under mute, and VT recording.

An optional live probe opens a remote PTY through the production session and VT engine, waits for terminal output, and disconnects. It sends no shell commands and follows the same host-verification rules:

```powershell
cargo run --example ssh_probe -- --profile root
cargo run --example ssh_probe -- --profile play-6789
cargo run --example ssh_probe -- --profile play-6792
```

To verify parallel SSH checks against an authorized Linux test account, set `W11TERM_TEST_SSH_DESTINATION` to `user@host:port`, `W11TERM_TEST_SSH_IDENTITY` to a private key path and `W11TERM_TEST_SSH_HOST_KEY` to the independently verified `SHA256:` fingerprint. Run the opt-in test with

```powershell
cargo test --locked --test reviewed_ssh_group -- --ignored --exact reviewed_checks_overlap_on_linux --nocapture
```

This test opens a shell and three exec channels on one connection. It runs short `vmstat`, `mpstat` and `pidstat` samples and discards their readings on the server. If a utility is absent, its channel reads a corresponding `/proc` file twice instead. The test uses server uptime to verify that all three intervals overlap, reports which utilities were present and makes no model requests.

With the same test settings, verify the source of **Collect SSH Health** on a live Linux system.

```powershell
cargo test --locked --test reviewed_ssh_group -- --ignored --exact scratchpad_health_readings_on_linux --nocapture
```

This opens one verified shell and takes two Health samples about a second apart. It checks the connection, uptime and any reported boot ID, verifies that CPU counters advanced and confirms both samples excluded process collection. It sends nothing to a model and prints no readings.

On a Linux host running systemd with at least one inspectable timer and a visible parent and child process, you can also check the data behind the SSH Health lookups.

```powershell
cargo test --locked --test reviewed_ssh_group -- --ignored --exact health_inventory_links_on_systemd_linux --nocapture
```

This reads one process sample and the loaded and installed timer lists on the verified connection. It checks for a parent and child in the same sample and validates exact names of inspectable timers. It changes no units and prints no process or timer names.

To exercise a larger original capture, use the same SSH settings on a host where you can run the Linux performance checklist.

```powershell
cargo test --locked --test reviewed_ssh_group -- --ignored --exact larger_triage_capture_on_linux --nocapture
```

This allows 256 KiB each for stdout and stderr on each of the ten checks. It saves and reloads a temporary local report, compares the samples and verifies that the next capture starts at 16 KiB. The report can contain process names and kernel messages. The test prints no readings and sends nothing to a model.

The terminal core is vendored from commit `e2a98e1b8af156988ad0ac778658ac27b60a55fb` with embedding fixes and extensions; see `vendor/wezterm-term/PATCHES.md`. The escape parser is also vendored at that revision for animation controls and extended placement parameters. The other shared crates remain pinned to that revision. `Cargo.lock` pins the resolved dependency graph. Treat upgrades as compatibility changes and rerun protocol and visual checks.

## License

w11term's original project code is licensed under [Apache-2.0](LICENSE). Vendored `wezterm-term`, `wezterm-cell`, and `wezterm-escape-parser` remain MIT-licensed, with their upstream copyright and license notices preserved. Other dependencies retain their respective licenses. See [NOTICE](NOTICE) for attribution.

Control requests have separate ordinary-command and long-poll capacity. Overload
returns a JSON `busy` error; that request was not executed. `sftp get` accepts
`--max-bytes N` to cap a scripted download. Cancelling an SFTP caller does not
invalidate unrelated handles; transport errors and actual operation timeouts do.

Remote named sounds and automatic asset fetching follow the profile's game/rustmush
mode unless `player.remote_sounds` / `player.sync_assets` explicitly override it.
The connect wizard and tab menu expose both controls. Ordinary SSH profiles default
them off; the bundled play profiles explicitly enable them. BEL remains independent.

Native profile-editor regression (isolated configuration and loopback SSH only):

```powershell
cargo build --features ui-smoke --bin w11term --example echo_server
.\tests\profile-ui-smoke.ps1
```

### Test login sync on real Linux

Use a dedicated, unprivileged Linux test account with OpenSSH, SFTP, Bash 5.1 or newer, `flock` and the usual Linux core utilities. This check **writes the approved bundles and startup hooks into the test home** and leaves them in place. Keep the SSH key and test profile outside the repository. The script uses temporary Windows settings and a separate window for each login.

1. Create a separate catalog containing just one direct SSH profile. Use an identity file, a verified SHA-256 host key and a home of `/home/<user>`.
2. Approve the pinned built-in Bash starter, download the Linux essentials or admin builds, and approve the tools with Bash PATH management for `.local/bin`. Save the profile.
3. From a regular Windows PowerShell 7.3+ session, point the script at the directory containing both Windows binaries and the private catalog.

```powershell
.\scripts\test-ssh-setup-live.ps1 -BinaryDirectory target\release -Profiles C:\fixtures\ssh\profiles.json -Profile smoke
```

For a clean account, add `-ExpectFreshInstall` to require all three changes on login one. Login two must report all three current. Both logins check the resolved ripgrep launcher, run it, and verify the command, output and exit code through OSC 133. The script uses the existing Windows download cache and does not require any live SSH credentials in CI.

Add `-CheckWorkspace` to test four more SSH logins. The first two open a single tab through the Windows UI and CLI with its startup command skipped. The third skips all workspace commands on direct launch. The fourth restores the same workspace normally. The script checks that a fixed `printf` marker appears only on the normal restore and verifies that all four shells start in `/tmp`.
