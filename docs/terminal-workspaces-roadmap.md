# Native workspaces and durable SSH sessions for w11term

**Proposed design · 20 November 2026 · w11term baseline `001cddb`**

A Windows user should be able to put a remote editor beside a build log, open a file drawer for either host, and add a local PowerShell pane to the same workspace. On a Linux host with session persistence enabled, reopening the workspace should also return the user to the editor or build that was already running. Windows owns layout, input and rendering. Native SSH profiles connect directly through russh. ConPTY provides a separate path for launching local console programs.

## Ship order

| Release | User-visible result | Remote requirement |
| --- | --- | --- |
| 1. Native splits and named workspaces | Split, focus, resize or zoom a pane and reopen a saved layout. | Ordinary SSH. Panes may connect to different hosts. |
| 2. SFTP drawer and SSH profiles | Browse and transfer files beside a terminal, reuse SSH aliases and connect through a jump host. | The existing SSH connection and the host’s SFTP subsystem for file operations. |
| 3. Optional durable Linux sessions | Return to the same running program after network loss, Windows sleep or a w11term restart, including from a fresh workspace. | zmx owns each PTY and lists its sessions for the authenticated Linux account. |
| 4. Terminal fidelity and Windows accessibility | Compose text with a Windows IME, read terminal content with Narrator, and render a wider range of text and graphics correctly. | Applicable to every terminal pane. |
| 5. Local PowerShell via ConPTY | Open a Windows shell beside a remote session from the same profile picker. | Runs entirely on Windows. |

RustMUSH cockpit reattachment follows the general-purpose roadmap. A Windows machine and an ordinary Linux SSH host suffice to exercise all five releases.

The [Windows folder sharing roadmap](#mount-selected-windows-folders-on-a-linux-ssh-host) covers read-only mounts and per-folder write access.

The [SSH host groups roadmap](#ssh-host-groups) covers running the same command across live remote shells from a single Windows tab.

The [SSH diagnostics roadmap](#ssh-diagnostics) covers packet capture, syscall tracing, Linux performance triage, and flame graphs. The [LLM assistance roadmap](#llm-assistance) covers reviewing selected terminal evidence and drafting Bash commands.

The [SSH host dashboard](#ssh-host-dashboard) brings live health, processes, services, containers, and logs beside the interactive terminal.

The [SSH shell setup](#ssh-shell-setup) brings your dotfiles and command-line tools to a Linux account. The [command reference](#command-reference) puts short manuals beside the terminal.

## Current capabilities

Each terminal tab has its own session, scrollback, search state and programmable control surface. Scripts can target a background session by ID, write raw bytes, wait for a regex, read committed screen text, capture PNGs and record VT output. The same authenticated SSH connection also supports SFTP. Profiles already support creation, editing and renaming, plus key, agent, password and keyboard-interactive authentication. [Current features](../README.md#tabs-and-profiles) · [Control and SFTP API](../CONTROL.md)

Today the pane registry publishes each terminal tab’s ID, and the UI watches frames from the selected tab. Reconnect opens a fresh SSH session and remote PTY. Window placement and local scrollback can survive events that end the remote foreground program. The renderer supports synchronized text and image updates, static kitty image replacement and sixel. Animated images display their first frame. The existing image audit covers replacement, deletion and resize. The loopback typing measurements cover a different workload from graphics or split-pane rendering. [Pane registry and frame watcher](../src/app.rs) · [SSH transport](../src/ssh/transport.rs) · [Graphics audit](graphics-audit.md) · [Benchmark scope](../bench/README.md)

## Terminal comparison

| Terminal | Relevant capability | Implication for w11term |
| --- | --- | --- |
| Windows Terminal | Native pane navigation, resizing and zoom. Stable 1.25 supports kitty keyboard. Sixel ships, and the kitty graphics implementation was an open PR on the comparison date. | Follow its Windows pane interactions. Expect the graphics gap on Windows to narrow. [Panes](https://learn.microsoft.com/en-us/windows/terminal/panes) · [Stable release](https://github.com/microsoft/terminal/releases/tag/v1.25.2733.0) · [Graphics PR](https://github.com/microsoft/terminal/pull/20872) |
| kitty | Named sessions can recreate layouts, working directories and programs. Its graphics protocol specifies animation, relative placements and images anchored to text. | Borrow saved layout recipes and use kitty as a reference for rendering fixtures. [Sessions](https://sw.kovidgoyal.net/kitty/sessions/) · [Graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/) |
| WezTerm | A plain SSH split can open another session channel on one login. A remote mux domain can preserve running panes and present them in the native GUI. | Offer connection reuse and durable attachment as distinct choices. [SSH](https://wezterm.org/ssh.html) · [Multiplexing](https://wezterm.org/multiplexing.html) |
| Alacritty | Vi-mode selection and regex hints let users select or act on screen text from the keyboard. | Build on literal find with keyboard selection of paths, IDs and URLs. [Features](https://alacritty.org/) |
| Ghostty | Version 1.4 reports complete kitty graphics coverage, including animation and relative placements. | Use the same VT fixtures in kitty, Ghostty and w11term to compare observable behavior. [1.4 release](https://ghostty.org/docs/install/release-notes/1-4-0) |
| Warp | Users can navigate command blocks and copy their output. Its newer SSH extension has a Windows-client limitation. | Use existing OSC 133 boundaries for **Copy last command output** and retain the exit status supplied by the shell. [Blocks](https://docs.warp.dev/terminal/blocks) · [SSH extension requirements](https://docs.warp.dev/terminal/warpify/ssh) |
| Ptyxis | Searchable tab overview and a terminal inspector for hyperlinks and mouse coordinates. | Add a searchable session picker as workspaces grow. A capability inspector would help diagnose TUI behavior. [Features](https://devsuite.app/ptyxis/) |
| Tabby | Nested splits, configurable keyboard chords, jump hosts and SSH forwarding. | Prioritize jump-host setup and remappable pane shortcuts for users whose editors claim the same keys. [Terminal and SSH features](https://github.com/Eugeny/tabby#terminal-features) |
| Wave | An opt-in remote job manager keeps the shell and scrollback through link loss and client restarts. Its UI distinguishes attached and detached sessions. | Expose whether reconnect will open a shell or return to a running one. Make ending a durable session explicit. [Durable sessions](https://docs.waveterm.dev/durable-sessions) |
| MobaXterm | An SSH session opens with a graphical drag-and-drop SFTP browser. | Surface the SFTP operations w11term already performs over the active connection. [Features](https://mobaxterm.mobatek.net/features.html) |

## Release 1 · Native splits and named workspaces

Give each terminal a process-local pane ID that remains stable when the pane moves, changes focus or is zoomed. A terminal tab owns a layout tree. Its leaves refer to panes and its branches store a horizontal or vertical split and divider proportion. A workspace saves the tab order, tree, profile references and focused leaf. On reopen, each leaf gets a fresh local ID. A durable remote session reference, when present, identifies what that leaf should reattach to.

Each visible pane needs its own grid, frame subscription, selection and pointer coordinates. Keyboard input goes to the focused pane. Release held keys on the old pane when focus moves. Zoom temporarily gives one leaf the full tab and restores the previous proportions on exit. Hiding a pane leaves its SSH session running. **Split on this SSH connection** requests another channel on the same authenticated connection when the endpoint, identity and trust settings match. Server refusal leaves an exited pane with the error. **Open profile** remains an independent login, including when opening another profile in a split.

Preserve the existing control API’s meaning of `--pane`. Keep one focused terminal marked `active` and expose tab membership and visibility separately. Retain the current single-pane resize behavior. For a visible split, adjust the layout to satisfy the requested cell grid or return a clear geometry error. File transfers, screenshots and raw writes directed at another pane must leave focus where the user put it. [Current control contract](../CONTROL.md#waiting-geometry-tabs-and-events)

**Search the window’s tabs.** Find terminal and utility tabs by their current display title or tab position, including tabs beyond the visible strip. Switch to the tab’s remembered pane and keep Escape available to dismiss the search.

**Acceptance.** Open two loopback terminals with distinct output. Move the divider, zoom and restore a pane, and continue addressing both original IDs from the CLI. Verify each reported grid and PNG, keyboard input on the focused side, and uninterrupted output on the other. Reopen the saved workspace and check its profiles, proportions and focus.

## Release 2 · SFTP drawer and SSH profiles

Open the drawer for a specific pane and show the host and remote directory above the file list. Start with browse, upload, download, drag-and-drop and transfer progress. Use the existing SFTP worker and overwrite policy. Bind each transfer to its original pane even if the user changes tabs or focus. Use the SFTP working directory by default. Following the shell’s current directory is a separate feature and needs a remote directory report. [SFTP semantics](../CONTROL.md#sftp)

Add duplicate and delete to the profile editor. Import common OpenSSH host settings and support `ProxyJump` with host-key verification for each hop. Show users which settings were imported and flag unsupported directives. [OpenSSH configuration](https://man.openbsd.org/ssh_config)

**Acceptance.** Transfer a file while typing into another pane and verify the bytes at the destination. Exercise an overwrite refusal, a disconnect during upload and a server that declines SFTP. The drawer should report the outcome, including a possibly partial upload, and the terminal should remain usable when only SFTP fails. Connect through a test jump host and verify the destination’s host key independently.

## Release 3 · Durable Linux sessions

There are three separate recovery promises. A **saved workspace** can reopen the same profiles and geometry. **SSH reconnection** can establish a fresh login after the network returns. **Durable attachment** returns to the original shell, working directory and foreground process because a process on the Linux host kept the PTY alive. A background service on Windows could keep a connection open after the GUI exits, but it cannot provide target-side durability during a network outage.

| Option | Mechanism and fit |
| --- | --- |
| Eternal Terminal | SSH bootstraps a separate encrypted TCP transport. The peers track sequence numbers and catch up missed bytes after reconnecting. ET 7.1 also supports named sessions. It is the reference for recovering from a Wi-Fi change mid-command. [Protocol](https://github.com/MisterTea/EternalTerminal/blob/master/docs/protocol.md) · [7.1 release](https://github.com/MisterTea/EternalTerminal/releases/tag/et-v7.1.0) |
| zmx | A host-side process owns each named PTY, forwards live bytes and maintains a terminal model for reattachment. It leaves the layout to Windows. **First trial** for one durable shell per native pane over ordinary SSH. [Architecture](https://zmx.sh/architecture) · [SSH workflow](https://zmx.sh/ssh) |
| Herdr Core | Explicitly browse and attach existing Linux terminals through `hc connect` over native SSH. The Windows viewer renders the screen, forwards input and resizes, and verifies the selected Core, terminal and process on reattach. [Versioned attach protocol](https://github.com/herdrdev/herdr-core/blob/v0.1.21/schema/README.md#attach-streams) |
| Zellij | Version 0.46 exposes a Rust library for building a Zellij distribution with bundled configuration, layouts and plugins. The documented entry point runs that application. Stock remote Zellij is a useful TUI compatibility target. Its attention inbox and pane previews also translate to a native workspace. [Distribution API](https://zellij.dev/documentation/distributions.html) · [0.46 release](https://zellij.dev/news/terminal-inbox-session-previews/) |
| tmux control mode | Exposes pane output, IDs and layout changes to external clients. The strongest reason to build an adapter is to open sessions users already run in tmux. [Control mode](https://github.com/tmux/tmux/wiki/Control-Mode) |
| Venti | Venti 0.2.0 selects graphics by terminal name. With w11term’s SSH defaults (`TERM=xterm-256color`, `COLORTERM=truecolor`), Venti selects no graphics. For Sixel forwarding, choose `xterm-sixel` under **SSH terminal type (TERM)** in the profile editor and open a new session. Enable `general.graphics = true` in Venti. For a one-off run, launch `TERM=xterm-sixel venti` on the remote host. [Venti’s terminal selection](https://github.com/programmersd21/venti/blob/v0.2.0/src/util/outer_term.rs) |

The Linux mux CI job runs the [stock Zellij 0.46.0](https://github.com/zellij-org/zellij/releases/tag/v0.46.0) and [Venti 0.2.0](https://github.com/programmersd21/venti/releases/tag/v0.2.0) binaries behind a temporary loopback SSH server. An alternate-screen application inside each mux receives a typed character, a resize from 100 × 30 to 126 × 38, and a right-arrow key. The Venti fixture draws a red Sixel beside a text label and redraws it at the new pane center on resize. Windows CI replays the captured bytes through w11term’s terminal engine and checks the label, image cell, color and absence of a stale placement. It also compares every query reply the SSH peer received with the bytes w11term itself generates, including the Zellij Kitty and synchronized-output probes. The default Venti run checks text and suppression of graphics. Zellij runs with the stock distribution and a single test pane.

To reproduce on x86-64 Linux with OpenSSH client/server, sudo, Bash and Python 3.11 or later, run `bash tests/durable/run-mux-linux.sh artifacts`. Copy the capture directory to Windows, set `$env:W11_MUX_CAPTURES` to its path, and run `cargo test --locked --test remote_mux -- --ignored`.

Make durability opt-in per profile. Distinguish **Detach**, **Reattach** and **End remote session**. Scope the saved remote reference to its host and user. If the helper is unavailable or the saved session has expired, report that and offer **Start new shell**. Some attach commands also create a session when the name is missing. The trial must detect that case before reporting successful recovery. SFTP can reopen on the new SSH connection independently of the shell.

**Decision test.** Start an editor with an unsaved buffer and record the remote shell PID. Drop the transport, reconnect, then restart w11term and repeat. Verify the PID, buffer, current grid and first keystroke. Repeat with an alternate-screen TUI and a static image. Reconstructing a display must avoid replaying old clipboard writes, bells, sounds or user input. Use these results to choose a backend and document exactly what it restores.

## Release 4 · Terminal fidelity and Windows accessibility

Add Windows IME composition and candidate positioning for the focused pane. Expose terminal text, selection and caret through a Windows UI Automation text provider so Narrator can navigate output. Improve complex-script shaping, bidirectional layout, italic and underline rendering. Expand kitty graphics fixtures to cover animation timing, relative placements and placeholders across scroll and resize. [Windows Terminal accessibility design](https://github.com/microsoft/terminal/blob/main/doc/terminal-a11y-2023.md) · [Current graphics coverage](graphics-audit.md)

**Acceptance.** Compose and commit text with a Windows IME while switching between panes, read a terminal selection with Narrator, and compare representative text and image fixtures against reference renders. Check that idle panes stay idle and a continuously updating pane leaves its neighbor responsive.

**Visual bell.** Offer a brief outline on the originating visible pane, independent of bell audio, with a per-pane rate limit and the same inbox history for hidden panes.

## Release 5 · Local PowerShell via ConPTY

Add **Local PowerShell** to the same **+** and split menus as SSH profiles. A local profile identifies a Windows executable, its arguments and an optional starting directory. Offer PowerShell 7 (`pwsh.exe`) when installed and Windows PowerShell (`powershell.exe`) under its own label. A saved workspace records which executable to launch. Reopening it starts a fresh local process.

Choose the backend when opening the pane. An SSH pane exchanges terminal bytes directly with its russh channel, preserving the existing path for kitty graphics, keyboard negotiation and raw control writes. A local pane launches its child attached to a Windows pseudoconsole. w11term reads ConPTY’s output pipe into the same VT engine and renderer, writes terminal input to its input pipe, and passes cell-grid changes to `ResizePseudoConsole`. Only local sessions incur ConPTY’s translation and I/O costs. Keep SFTP and remote reattachment scoped to SSH panes. [Windows pseudoconsole lifecycle](https://learn.microsoft.com/en-us/windows/console/creating-a-pseudoconsole-session) · [Grid resizing](https://learn.microsoft.com/en-us/windows/console/resizepseudoconsole)

**Acceptance.** Split a live SSH tab and select **Local PowerShell**. Verify that typing, Ctrl+C, resize and exit reach the intended pane, and that closing the local shell cleans up its child and pipe handles while the SSH session continues. Drive the remote pane through the CLI during local output and compare its received bytes and captured image with the direct-SSH fixture. Restore the layout and verify the local pane opens in its configured directory.

## Mount selected Windows folders on a Linux SSH host

A saved SSH profile can mount selected NTFS directories through stock Linux SSHFS. Read-only is the default. Each writable folder requires an explicit choice in the Windows picker. Linux can create and edit files, rename entries, and remove files or empty directories. A real Linux guest exercises both access modes and holds a descriptor across transport loss and reconnection. [Folder sharing](../README.md#share-a-windows-folder-with-linux)

Let an SSH profile share one or more folders chosen with the Windows folder picker. For example, the profile could mount `C:\Projects\sprites` at `~/windows/sprites` when it connects. A Linux editor or build can then use ordinary filesystem paths. Show each share’s host, mount point, access mode and mount status in w11term, with an **Unmount** action. Sharing starts disabled. Each folder defaults to read-only, with write access granted separately per folder.

Use a separate SSH exec channel on the authenticated connection, without a PTY. Linux runs SSHFS in its documented `-o passive` mode, which carries SFTP requests on standard input and output. w11term serves those requests from a Windows directory handle scoped to the selected folder. FUSE supplies the Linux mount. This design requires SSHFS, permission to use FUSE and permission to run the mount command on the host. It needs neither a Windows filesystem driver nor an inbound listener. If the mount fails, show the reason and keep the shell usable. [SSHFS manual, passive mode](https://github.com/libfuse/sshfs/blob/ba33bab77006cfb81cbd6ecc44a8fc2728d24793/sshfs.rst#L150-L154)

Bind each share to the verified host and SSH account. Refuse drive roots and use a user-owned, empty Linux mount point with SSHFS’s default owner-only access. Programs running as that Linux user can access the mount. Enforce read-only mode and containment on Windows for every operation, including rename and link handling. Path traversal, Windows device paths, alternate data streams and junctions must never give the remote host access outside the selected tree. On unmount or connection loss, close the export and invalidate its handles. A reconnect may remount configured folders after host verification. An interrupted write must surface an error and must never be silently replayed.

**Acceptance.** Mount a temporary Windows folder on a real Linux FUSE host. Read a file through the mount, verify that a sibling folder stays inaccessible even through a junction, and verify that read-only mode rejects changes. Enable writes for that folder and exercise create, rename and delete from Linux. Drop the SSH connection during I/O, reconnect, and check that old handles fail, the configured share remounts and the terminal still accepts input. Also exercise explicit unmount and a host without SSHFS.

## SSH host groups

Polysh keeps an interactive SSH shell on each host. Its prompt summarizes which shells are ready, its roster lets the operator add hosts and change the active set, and its output identifies the originating host. Each shell keeps its working directory and environment across commands. [Polysh prompt, output and host controls](https://github.com/innogames/polysh#prompt)

Add a native **SSH host group** tab. Start with live SSH panes across the current window and use their profile and `user@host:port` to identify each target. Give the group a single-line command field, a checkbox per target and an explicit **Send to _n_ hosts** action. Keep each terminal independently focusable for authentication, interactive applications and host-specific follow-up. The command field sends on submission, and each pane retains its own shell and scrollback.

1. **Select and send.** Show connection and prompt state separately. Use observed OSC 133 or OSC 633 shell markers for prompt readiness and command completion. A fresh input marker gives the pane a prompt token. Manual input or group submission consumes it, so a partially edited line cannot receive a second command. In the session worker, recheck the token and connection generation along with read-only, authentication and alternate-screen state. Carry the generation through the SSH write queue so late writes cannot enter a replacement channel. Show **Prompt unverified** until a fresh prompt is detected and report rejects by host.
2. **Follow results.** Keep a bounded, host-labeled command view in the group tab. Show delivery, running, completion and exit status independently. Summarize progress across all recipients and filter visible results by outcome. Treat successful delivery to the SSH channel as separate from remote command completion. Use existing command history for marked output and link each result to its original terminal. Copy the viewed submission as a plain-text report with all host statuses and the available output. Load a previous or saved command for review and save reusable drafts to the shared command library. A slow or disconnected host leaves the other shells usable.
3. **Recall and extend groups.** Save named groups by SSH profile, including from the visible roster selection, and open their shells together from the group tab or command palette. Add and pause individual members during a session. Filter the roster by profile, pane name or address and change the visible selection in bulk. Show readiness for the current selection and let the operator select only the ready hosts shown. Scope sends and interrupts to selected hosts shown in the roster, and require verified running state for interrupts. Offer an optional per-profile prompt matcher for equipment shells that lack shell integration. Reuse the existing native SSH transport, host verification and authentication for every member.
4. **Show interleaved output.** Follow verified shell output in a single newest-first view during a submission. Label each line by host, bound retention, and show gaps. Pause the view without pausing the shells and focus the originating pane from a line. The per-pane command history retains the full transcript while its capture is available.
5. **Bring in host lists.** Paste profile names, hosts, or SSH addresses and expand a numeric hostname range. Resolve unambiguous saved profiles, report duplicates and ambiguous entries, and open checked targets only after a preview. Revalidate the reviewed profile matches before connecting. One-time addresses use the supplied default user when needed and the existing SSH authentication and host-key flows.
6. **Recover exited hosts.** Reconnect a single shown host or the checked hosts shown by the roster filter once their previous sessions have ended. Reuse the existing pane and scrollback. A fresh SSH login requires a new verified prompt, and previous submissions remain available for review.
7. **Prepare retries from results.** Load the original command for review and select visible original recipients with a confirmed nonzero exit or withheld delivery. Keep the previous draft and roster scope restorable. Require an explicit send and recheck each recipient’s current prompt.
8. **Set up prompts from the roster.** Offer the bundled shell integrations and a pane-local appliance prompt regex. Keep changes through reconnects in that pane. Invalidate fallback readiness and wait for a newly printed match when the regex changes.
9. **Upload one file to selected hosts.** Review one local file, a full remote file path, and the checked hosts shown in the roster. Bind each upload to the reviewed SSH connection and use exclusive SFTP creates to preserve existing files. Limit concurrent transfers and report each host’s progress and final result. Let the operator cancel outstanding transfers.
10. **Target by wildcard.** Let operators switch the roster filter to whole-name, case-insensitive patterns. Combine name, profile, hostname and SSH address patterns with explicit exclusions. Preserve hidden checks and scope recipient actions to the visible roster. An invalid pattern yields an empty scope until corrected.
11. **Save a submission report.** Export the viewed run as UTF-8 with every host outcome and its retained command output. Capture the report when the operator opens the Save dialog and write it atomically at the confirmed destination.
12. **Collect one file from selected hosts.** Download an explicit remote path into a fresh local folder. Use pane-specific filenames and the reviewed SSH connection for each fetch. Publish complete files as they finish, preserve existing files, and report failures and cancellations per host.
13. **Compare submission results.** Group hosts by verified exit code and full captured output. Show small groups first, identify the first different line relative to the largest group, and link each result to its retained command history. List pending hosts and incomplete captures separately. Refresh the comparison on request.
14. **Keep multiple groups open.** Open saved groups in dedicated tabs with separate drafts, rosters and results. Scope each named roster to its launched and imported panes, with an explicit window-wide view. Keep an independent window-wide roster available for ad hoc groups and return to the most recent group from its terminal.
15. **Edit live roster membership.** Review existing SSH panes in the window and add or remove them from a named tab. Keep membership separate from the send selection, retain command drafts and results, and revalidate panes at apply time.
16. **Reuse live connections when opening a saved group.** Review one connection choice per profile and open new panes for the remaining profiles. Suggest a unique matching pane and let the operator choose among duplicates. Revalidate saved profiles and approved SSH generations before opening the named tab.
17. **Update a saved group from its live roster.** Review profile additions and removals for the named tab's original group. Deduplicate profiles, preserve their saved order, and explain unavailable panes. Require a fresh review when the roster changes and protect saved group edits made elsewhere.
18. **Reuse named recipient selections.** Save checked, shown profiles as a recipient set within their named group. Apply a set to the same live shells when each profile resolves to exactly one roster pane. Keep a missing or ambiguous set from changing the current selection, and keep applying a set separate from sending a command.
19. **Apply recipient sets from the keyboard.** Search the command palette for a set in the current named group and press Enter to apply it. Validate the same saved definition and live roster before changing the checked panes.
20. **Export the checked host list.** Preview and export one literal address per shown, checked endpoint in roster order. Preserve explicit users and ports, deduplicate equivalent addresses, and use the same text for clipboard and file export.
21. **Import host lists from disk.** Open UTF-8 or BOM-marked UTF-16 host files directly in the editor. Apply the same size and review requirements as pasted text, and keep the draft when a read fails or is cancelled.
22. **Read Polysh-style host patterns.** Accept ordered comma-separated numbers, descending intervals, multiple numeric groups, and inline comments. Check the combined expansion against the import limit before showing any addresses.
23. **Reuse connections from imported host lists.** Preview the exact open-pane matches for saved and one-time targets. Default to a fresh pane and let the operator choose individual matches or select all unique matches. Recheck profiles and approved SSH connections before opening any fresh panes.
24. **Save a reviewed import as a group.** Link saved profiles in the checked order and offer editable names for profiles created from one-time addresses. Revalidate the checked hosts and persist the group and new profiles in one update.
25. **Upload several files to the checked hosts.** Review the selected files and an existing remote directory. Upload sequentially on each approved SSH connection, keep the host concurrency limit, and show success, collision, or cancellation for each destination.
26. **Collect several files from the checked hosts.** Review a list of absolute remote paths and a local folder. Show the outcome for each host and file and give files with the same name distinct destinations in the batch folder.
27. **Export ranked group variables.** Preview the Polysh variable assignments for checked, shown SSH shells in roster order. Offer POSIX and Fish syntax, require the reviewed fresh prompts, and retain the exact per-host commands and results.
28. **Record interleaved command output.** Write the selected submission's retained and incoming marked output to a new UTF-8 file in arrival order. Keep recording when the live display is paused or another tab is active. Report capture gaps and flush the queued lines when recording stops.
29. **Record from dispatch.** Prepare an exclusive text destination and subscribe before sending. Recheck the reviewed command, hosts, and prompts after the picker closes, then accept only output from acknowledged deliveries.
30. **Finalize recordings started at dispatch.** Keep the file open while any reviewed host still has a queued or observed command. Drain the last marked output and save once all hosts settle, including while a terminal tab is active. Keep the explicit Stop action for an early finish.
31. **Include host outcomes in recordings.** After writing the final output line, list delivery and shell results for all reviewed hosts in roster order. Keep acknowledgements, refusals, unconfirmed delivery, and exit status distinct. For early stops, report only the states known when the recording closed.
32. **Revisit saved recordings.** Keep completed recording paths with their submission. Let the operator select an earlier file, copy its path, or reveal it in File Explorer from results or live output.
33. **Save structured submission results.** Export a versioned JSON snapshot with every reviewed recipient, delivery and execution state, reported exit code, and retained output. Preserve per-host environment assignments and distinguish full output, previews, and unavailable captures.
34. **Follow up on a distinct result.** Load the original command and check the panes that returned the selected output and exit code. Show how many remain visible in the roster, recheck that scope, and keep prior work restorable. Require an explicit send with fresh prompts.
35. **Search recent group commands.** Keep the last 50 distinct submitted lines in each group tab. Search the full lines even after their detailed results expire. Load a match as a draft without changing the roster or sending to any shell.
36. **Show per-host command timing.** Use the observed shell markers to time attributed commands, update running results live, and include the elapsed or completed duration in text and JSON snapshots.
37. **Sort results by shell time.** Rank running and completed hosts by observed duration while honoring the result filter. Keep untimed results last and preserve the original order in exports.
38. **Find live output by text and host.** Filter the retained live or paused feed by literal text and SSH pane. Show the match count and keep recording all output.
39. **Share the shown live output.** Copy or save a text excerpt of the matching retained lines in display order, with source labels and retention notices.
40. **Notify when a run finishes.** Arm a submission for one Attention inbox entry after all recipients settle. Include final success and attention counts and link to the retained run.
41. **Inspect changed output lines.** Compare a distinct result with the reference group and show added and removed lines with their original line numbers and exit codes. Bound the work and display for large results.
42. **Choose a comparison reference.** Use any complete result group as the baseline for line summaries and diffs. Keep the chosen host across refreshes when its output is available, and offer a return to automatic selection.
43. **Save a full comparison.** Export the selected reference and result as a text diff with both exit codes and their original line numbers. Include all changed lines beyond the on-screen excerpt and identify large sections that could not be aligned.
44. **Create a group from OpenSSH aliases.** Filter and check aliases in the config preview. Review their resolved destinations and jump routes, reuse exact saved profiles, and save the group and any new profiles together.
45. **Launch a subset of a saved group.** Review checked profiles or a saved recipient set before opening a named roster. Choose when to reuse an existing connection, recheck the included profiles and set on confirmation, and keep the full saved membership for later launches.
46. **Review a group launch from the keyboard.** Find a saved group or recipient set in the command palette. Check the offered membership before opening a review, and use that same tab for the live roster after approval.
47. **Name new OpenSSH profiles during group import.** Give a conflicting alias its own profile name, validate checked names across filters, and save the reviewed group and profiles together.
48. **Find and order saved group members.** Filter by profile name or SSH address, change all matching checks across pages, and move selected profiles in the group’s saved launch order.
49. **Search a saved group launch.** Find reviewed hosts by profile name or SSH address, update the matching scope across pages, and preserve the search and approved choices on refresh.
50. **Export saved group addresses before connecting.** Preview the full saved group or the included launch profiles in saved order. Copy or save the same portable addresses offered by live-roster export.
51. **Save included launch profiles as a recipient set.** Name the full checked selection, recheck its saved profiles during the catalog update, and return to the same launch review with the new set selected.
52. **Choose connections for launch matches together.** Use fresh panes or select unique live matches for included profiles across pages. Preserve explicit choices when reuse is ambiguous.
53. **Update a recipient set before connecting.** Review additions and removals against a chosen set and confirm the update against its saved membership.
54. **Manage recipient sets before connecting.** Rename an existing set or confirm its deletion while keeping the current launch choices.
55. **Filter the live roster by host state.** Combine live SSH and prompt state with the name filter. Keep hidden selections and recheck the visible scope before dispatch.
56. **See the last command output in the roster.** Opt in per tab to see each shown host’s most recent completed capture and exit status. Open the exact capture in command history.
57. **Require all selected recipients to be ready.** Wait for a verified prompt from every visible, checked host before offering a normal or recorded send. Recheck the reviewed prompts on dispatch.
58. **Copy the visible roster as text.** Include host addresses, pane IDs, selection, and current states for checked and unchecked hosts shown by the active filters.
59. **Sort the visible roster.** Order the display and copied report by tab, label, check state, or readiness. Use tab order for dispatch and ranked assignments.
60. **Save roster defaults for a named group.** Remember sort order, output previews, and the all-recipient readiness setting across launches. Move those defaults with a group rename.
61. **Add saved profiles to a live roster.** Search and check profiles across pages, review fresh or reused connections, and recheck the chosen profiles before adding them. Preserve the group’s draft, filters, and current send selection.
62. **Show connection progress in the roster.** Display initial connections, automatic retry attempts, and manual reconnects as distinct live states. Include those states in roster filtering and copied reports.
63. **Show SSH failures in the roster.** Give ended SSH attempts a failure state with a short diagnostic, filter failed panes together, and let operators retry when a pane can reconnect.
64. **Open pending SSH prompts from the roster.** Show host-key verification and sign-in states separately. Open the first visible pending prompt in roster order and recheck its identity on click.
65. **Disconnect selected SSH shells.** Review the checked, shown connections before ending them. Recheck each approved connection generation and keep the panes, scrollback, and roster selection available for reconnect.
66. **Use roster actions from the command palette.** Copy the shown hosts, open the next pending prompt in roster order, reconnect selected hosts, and review a disconnect from the keyboard. Use the active group's filters and recheck the same recipients and connections as the roster buttons.
67. **Count matching hosts by live state.** Follow the active group and host query. Show the count in each state and how many matches are visible under the state filter.
68. **Search and focus a shown SSH host.** Open a pane picker scoped to the current roster. Show a preview and recheck the group membership and filters before focusing the pane.
69. **Stop selected SSH attempts.** Stop pending handshakes, authentication prompts, or automatic retries for checked hosts shown by the roster. Keep the panes available for manual reconnect and reject requests after the shell becomes ready.
70. **Report SSH lifecycle changes to the control pipe.** Include the pane’s current SSH phase and journal its transitions. Report the final phase with the restart token so scripts can handle stopped or failed panes directly.
71. **List SSH phases across all panes.** Include the current phase and restart token in each SSH pane’s control-list entry. Read existing terminal metadata without copying screen rows for each pane.
72. **Close ended SSH panes.** Review the checked, shown panes whose attempts have ended. Claim the reviewed exit before closing each pane, so a concurrent restart keeps it open. Respect pinned tabs and retain neighboring splits.
73. **Recall recent group commands with Ctrl+R.** Open the current tab’s searchable command history from the keyboard. Enter recalls the selected command into the draft for review.
74. **Preview the current terminal line in the roster.** Use each shown host’s live primary screen even when a pane is scrolled back. Mask concealed cells and keep the preview opt-in.
75. **Duplicate a saved SSH group.** Copy its ordered profiles, recipient sets, and roster defaults to a new name. Recheck the reviewed source and save the copy atomically.
76. **Share a saved SSH group definition.** Export the group name, ordered profile names, recipient sets, and roster defaults as versioned JSON. Review its local profile matches and recheck their settings when saving the imported group.
77. **Map imported members to local profiles.** Let the operator choose a distinct local profile for each file entry, preserve the member and recipient-set order, and recheck the chosen profile settings when saving.
78. **Open a saved SSH group in its own window.** Start the saved roster and its own fresh SSH panes together using the normal profile verification and authentication paths.
79. **Open a reviewed group subset in its own window.** Launch only the included profiles or selected recipient set with fresh panes. Recheck the review and keep the partial roster from replacing the saved membership.
80. **Limit simultaneous logins for a reviewed SSH group.** Let the operator choose a limit for fresh connections, show queued panes in the roster, and allow a queued attempt to be stopped.
81. **Save a group login limit.** Let the operator keep the reviewed limit for later launches, including direct launches in a tab or window.
82. **Queue bulk SSH reconnects.** Use the saved limit for **Reconnect selected**, share slots across batches in the same roster, and keep the stopped attempt and its scrollback in its original pane.
83. **Limit logins for imported hosts.** Set a limit in the host list or saved-profile review before opening new panes. Use the roster's saved limit as the starting point when there is one.
84. **Notify when group logins finish.** Watch the reviewed pending attempts and post one Attention entry after all settle, even when another tab is active. Keep later attempts separate.
85. **Bound SSH shell setup waits.** Time out stalled session-channel opens and terminal setup replies so a remote host cannot hold a login slot or wait in the roster indefinitely.
86. **Inspect the hosts behind a login alert.** Retain their original outcomes and diagnostics in the inbox and link back to the original panes.
87. **Export a login report.** Copy or save the captured outcomes and diagnostics as text from their Attention inbox entry.
88. **Retry failed logins from a report.** Review the original failures that still have a restartable pane in the group. Recheck the attempts at confirmation and use the roster's login queue.
89. **Limit parallel commands within a submission.** Queue checked, ready hosts in roster order, recheck each prompt when its slot becomes available, and allow cancellation before sending. The same limit applies to recorded runs.
90. **Save a group command limit.** Store the chosen command concurrency with the roster defaults so it follows group launches, copies, and portable definitions.
91. **Stop queued commands on failure.** Optionally withhold the remaining commands when a host settles without confirmed success. Preserve the results of commands already sent.
92. **Pause and resume a rolling run.** Hold unsent commands while inspecting results, and resume against the reviewed prompts. Continue to apply the submission's stop-on-failure setting.
93. **Require canary approval.** Run a command on one selected host and withhold the rest until the canary reports exit 0 and the operator approves. Respect the original prompt checks, parallel limit, and recording.
94. **Notify when a canary finishes.** Offer an opt-in Attention Inbox entry that opens the run for approval or failure review, with a separate alert for full run completion.
95. **Preview command dispatch order.** Show the checked, visible recipients in the actual queue order, including the canary, unavailable hosts, and the parallel limit. Freeze the order on submission.
96. **Reorder a rollout.** Move ready recipients earlier or later in a finite queue preview. Keep the canary first, preserve roster sorting, and use the custom order for one submission.
97. **Pace command dispatch.** Give each run an optional minimum gap between SSH sends. Enforce it alongside the parallel limit and canary gate, with a visible waiting state while the queue is running.
98. **Save dispatch pacing for a named group.** Remember its interval across launches, copies, renames, and portable definitions. Read existing definitions without an interval as no delay.
99. **Keep dispatch settings with command results.** Show the run's effective parallel limit, pacing, stop-on-failure, and selected canary in results, reports, and recordings.
100. **Record queue decisions.** Keep an elapsed-time timeline of pauses, resumes, canary decisions, and stops. Include the bounded timeline in results, reports, and recording summaries.
101. **Skip an individual queued host.** Withhold a reviewed command from one unsent recipient. Keep the remaining queue and separately report the skipped host.
102. **Expire unsent commands.** Set a deadline from submission that applies while a queue is paused or awaiting canary approval. Report the expiry and let already dispatched commands finish.
103. **Find recipients in command results.** Search historical recipient names and SSH addresses alongside the outcome filter. Scope interrupts and retries to the matching rows, and keep full-run counts and exports.
104. **Share filtered command results.** Copy the displayed recipient rows or save them as text or JSON. Preserve their order and identify how many original recipients the report covers.
105. **Read retained group runs from the CLI.** Discover group tabs across the process and read a scoped run's dispatch policy and recipient outcomes without changing focus. Use the original pane and command IDs to retrieve retained shell output.
106. **Wait for a group run from the CLI.** Return a final result snapshot when every recipient settles, including while the group is in the background. Report timeouts and runs that leave retained history.
107. **Read a live group roster from the CLI.** Report scoped hosts, checked and shown status, and prompt readiness with the same filters and sort as the group tab. Leave the active view in place.
108. **Wait for checked hosts to be ready from the CLI.** Wait for verified prompts on the original checked, shown panes. Return the current roster when they are ready and report a changed selection or timeout.
109. **Find a retained group run.** Search by full command text or exact run number, including repeated commands. Jump directly to the selected results while keeping the draft and roster selection.
110. **Compare a host across group runs.** Pick an earlier capture for the same pane and SSH address, show output changes with original line numbers and exit codes, and export the full diff.
111. **Compare two group runs across hosts.** Summarize changes to output, exit status, and participation. Open a specific host's diff and return to the same comparison.
112. **Share a group run comparison.** Copy the summary or export versioned JSON with both runs, counts and every host classification.
113. **Find group runs across tabs.** Show live progress for retained runs in the window. Search by tab title, command and run number, and open the original run without changing its draft or checked hosts.
114. **Find hosts in a run comparison.** Search by label or SSH address and narrow the view by classification. Keep the filters when returning from a host diff and preserve full comparison exports.
115. **Search group output with a pattern.** Offer regular-expression and case-sensitive matching alongside the host filter. Report invalid patterns and export the same retained lines shown in the view.
116. **Switch runs within live output.** Carry the query and host scope across retained submissions. Show when the selected host is absent, and keep each recording attached to its original run.
117. **Retain output per host on busy runs.** Reserve bounded history for each emitting pane. Use it for the selected host's live, paused, and exported output while keeping the combined feed in arrival order.
118. **Show search context from the matching host.** Include nearby retained lines, label context separately, and copy or save the resulting excerpt in the same order.
119. **Read group output chronologically.** Offer oldest-first order and elapsed capture times in the retained view, clipboard, and file exports.
120. **Wait for SSH group output from the CLI.** Search retained lines and subscribe to new marked output from a scoped run. Report the host, line, and capture time to automation.
121. **Resume group output waits from a line ID.** Wait for the next marker in the same run and report gaps in the combined or pane-specific retained feed.
122. **Read retained group output in batches.** Return ordered host-labeled lines, retention gaps, and a cursor the next read or wait can use.
123. **Follow group output from the CLI.** Stream retained and incoming lines in order over one connection, with a final settlement cursor and explicit history gaps or errors.
124. **Notify on a live group output match.** Arm a one-shot alert using the current search and host filter. Show the matching host and a short excerpt in the window's Attention inbox, linked to the original run.
125. **Review the output around an alert.** Open the exact matched line and nearby retained output from its source pane. Keep the saved alert excerpt available after the live history expires.
126. **Review and cancel armed output alerts from run results.** Show the saved query, match options, and host scope in both live output and results, with a cancel action in each view.
127. **Find armed output alerts across tabs.** Search the window by query, host scope, group title, command, or run number, and open the owning run without losing its active Live output view.
128. **Arm an output alert before sending a command.** Review the recipients and search rule together, then attach the one-shot matcher before the first host can emit output.
129. **Record a run and alert on its output.** Choose a file from the send-with-alert review and attach both the full recorder and the one-shot matcher before dispatch.
130. **Save reusable output alert rules.** Name a query and its matching options from Live output or send review, then load it into a new run with the current host scope.
131. **Alert on missing expected output.** Check a pre-armed query across all selected hosts until settlement. Distinguish confirmed absence from incomplete delivery or capture.
132. **Require expected output from each recipient.** Track the hosts that match independently, and identify hosts with missing or unverified output in the run results.
133. **Report per-recipient output checks.** Preserve matched, missing, and unverified outcomes in copied results, saved reports, and the CLI run detail.
134. **Submit SSH group commands from the CLI.** Validate an explicit list of ready panes in an existing group, then return a run ID for settlement and output queries. Preserve the active tab and the group's draft and selection.
135. **Arm output checks on CLI submissions.** Attach a literal or regular-expression expectation before dispatch and report whether each named host produced it.
136. **Open saved SSH groups from the CLI.** Launch the saved roster in an explicit window with its own login limit and defaults. Return the new group's ID and ordered pane IDs while leaving the active tab in place.
137. **Discover saved SSH groups from the CLI.** Read a window's current catalog and return exact group names, ordered profiles, saved defaults, and launch eligibility.
138. **Record SSH group output from CLI submissions.** Prepare a new transcript before dispatch and surface the final writer status in the run reply.
139. **Export retained SSH group reports from the CLI.** Save the full JSON or text run report, including captured output, from an explicit background group tab.
140. **Wait for explicitly named SSH panes.** Use the same pane IDs for readiness and command submission so UI filters and checks can change independently.
141. **Control SSH dispatch queues from the CLI.** Pause, resume, or stop unsent commands on a retained run and return its queue state and remaining count.
142. **Approve SSH canary runs from the CLI.** Report the canary pane while the gate is active. Require explicit approval of that pane after a verified successful exit before releasing the remaining hosts.
143. **Choose an SSH canary per CLI submission.** Select a named recipient as the canary for a single run. Apply the same approval gate to recorded and unrecorded commands.
144. **Skip an unsent SSH host from the CLI.** Withhold a command from one pane in a retained run while the rest of the queue continues under its existing policy.
145. **Preview SSH group commands from the CLI.** Validate a submission and show the planned recipients and dispatch policy before sending or opening a recording.
146. **Interrupt a verified SSH group command from the CLI.** Address one running recipient by window, tab, run, and pane. Recheck the command and connection immediately before sending Ctrl+C and report the write separately from the shell's exit.
147. **Report SSH group success through the CLI exit status.** Opt into a nonzero status for a completed run with any unsuccessful recipient while keeping its full JSON report.
148. **Set SSH parallelism per CLI submission.** Apply a positive in-flight limit to one run while preserving group defaults, prompt checks, and existing queue controls.
149. **Set the SSH dispatch interval per CLI submission.** Pace sends with millisecond resolution and keep the group's configured delay for other runs.
150. **Set SSH queue expiry per CLI submission.** Give unsent recipients a run-specific deadline while allowing dispatched commands to finish.
151. **Choose whether an SSH group run stops after failure.** Override the group's failure policy for a CLI submission while preserving the canary approval gate.
152. **Wait for SSH canary approval from a script.** Return the pending gate and exact canary pane after a verified successful exit without approving the run.
153. **Inspect unsent SSH retries from the CLI.** List only recipients whose commands were withheld, with the original command and the current readiness of each pane.
154. **Retry reviewed unsent SSH commands from the CLI.** Resubmit the source command to explicitly named eligible panes and link the new run to each original recipient to prevent duplicate retries.

**Acceptance.** Open two loopback SSH shells on different tabs, with the same SSH user and hostname but different ports, plus a local PowerShell. Select one SSH shell and verify that it alone receives the submitted line. Enable the other and verify both accept an identical command and report their own output and exit status. Switch one shell to an alternate screen or reconnect it during submission and verify its result explains why the line was withheld. After reconnect, verify that no previous submission appears on the new shell.

## SSH diagnostics

Open **More → Diagnostics** to choose a tool or see the connected endpoint in **Diagnostics overview**. Review the verified host, target interface or binary, output destination, duration, and size limit before starting. Run the tool over a sibling channel on the pane's existing authenticated transport. Send progress and the stop reason to the Windows UI, and transfer finalized artifacts through SFTP. A server-side deadline and cleanup lease bound the job even if Windows disconnects.

The overview's **Activity** list follows jobs started from the app in the current window. It keeps their original SSH endpoint visible when the active pane changes, and each entry opens that tool or the original syscall viewer tab. A finished capture includes its local artifact path and stop reason when available.

### Packet capture and Wireshark

Save the capture inputs to a settings file for repeated measurements. Load it in the Windows panel or pass it to the CLI for a new review on the selected SSH connection. [Capture settings](../CONTROL.md#capture-linux-packets-and-open-wireshark)

- Choose an interface, an optional capture filter, and a snap length. Review the effective `tcpdump -i IFACE -nn -p -s SNAPLEN -w -` arguments and packet limit before starting. For rolling capture, use the stdout stream and place complete pcap records into a bounded set of private files so the capture keeps tcpdump’s existing privilege handling. Rotate before a record exceeds a file’s budget. Show the number of overwritten files and save the retained packets in capture order. Stop cleanly so tcpdump can flush its output and report packet drops. [tcpdump manual](https://github.com/the-tcpdump-group/tcpdump/blob/master/tcpdump.1.in) · [Rolling capture controls](../CONTROL.md#capture-linux-packets-and-open-wireshark)
- Use a private job directory on disk or an operator-selected, verified `tmpfs` mount. Check available capacity and reserve headroom before starting. Enforce bytes and file-count budgets per capture and across concurrent captures on the host. For RAM-backed capture, use a filesystem quota or a bounded writer with headroom for the final record. Show the reason when the selected location cannot meet the budget and let the operator choose a disk location.
- Download completed captures to a local staging path. Check the captured size and, when available, a remote checksum before publishing the local file. Open the published capture with the configured Windows Wireshark executable using `-r` and the local path. Keep **Save capture** available when Wireshark is absent. Clean up remote artifacts after a verified transfer or when the retention period expires. [Wireshark command-line options](https://www.wireshark.org/docs/wsug_html_chunked/ChCustCommandLine.html)

### Syscall capture and Windows viewer

- Start a selected binary with explicit arguments and working directory under `strace`. Use `-f -o TRACE` to retain an original, PID-tagged stream across descendants. Its single sink enforces a strict total byte budget while retaining order for per-process views. Support importing separate `-ff` files for traces collected outside w11term. Use `-ttt` for timestamps, `-T` for syscall duration, `-yy` for descriptor details, and a bounded `-s` string length. Stop terminates the command and traced descendants, then saves the collected output. Offer file, process, and network presets and report incomplete output explicitly. [strace manual](https://github.com/strace/strace/blob/master/doc/strace.1.in)
- Open completed traces or import existing traces into a Windows diagnostics tab. Group repetitive adjacent calls by process, syscall, resource, and outcome. Show counts and elapsed time, and expand groups to the original lines. Promote process transitions, file opens and closes, unusual delays, and errno results. Keep expected fallback errors visible and distinguish them from failures with no successful fallback in the observed trace.
- Rank syscalls by cumulative or longest recorded duration, call count, and error count in the viewer and its offline CLI. Show timing coverage and link the slowest occurrence of each syscall to the source records. Scope the summary to one PID when needed.
- Give each open handle a lifetime through `openat`, socket or pipe creation, duplication, inherited handles, and closure. Distinguish a reused descriptor number from the earlier handle. Track shared descriptor tables and close-on-exec. A file view should show which processes opened it, what they did with it, and where each handle was closed. Preserve unknown or incomplete events as such.

### Compare a working run with a failing run

Align the traces by executable and process lineage, then by syscall, resource, and sequence within each process. Map transient PIDs and descriptor numbers to their logical identities. Show added or missing calls, changes in return values or errno, count differences, and the first meaningful divergence. Show timing as elapsed time from run start or a paired event, plus per-call duration deltas. Let users expand uncertain matches and inspect the two original trace lines.

**Packet and syscall ship order.** Start with capture, transfer, cleanup, and Wireshark launch. Add bounded strace capture and offline viewing with handle tracking next. Follow with side-by-side comparison.

**Acceptance.** Capture a known loopback exchange on a Linux fixture and open the verified file in Windows Wireshark. Exercise the RAM budget and disconnect the client mid-capture to verify bounded storage, a stopped job, and cleanup. Trace working and failing runs of the same binary with shifted clocks and different descriptor numbers. Verify the comparison identifies the path of a failed file open, changed result, and relative timing. Include a reused descriptor and a repetitive read loop to check lifecycle tracking and expansion to raw evidence.

### Linux performance triage in 60 seconds

Add **Run 60-second triage** for the selected Linux SSH pane. Capture load and uptime, recent kernel messages, and the CPU, process, memory, disk and network observations from Brendan Gregg and the Netflix Performance Engineering team’s checklist. Run `uptime`, the tail of `dmesg`, interval samples from `vmstat`, per-CPU `mpstat`, `pidstat`, extended `iostat`, a `free` snapshot, both network views from `sar` (`DEV` and `TCP,ETCP`), and a bounded batch-mode `top`. [Linux Performance Analysis in 60,000 Milliseconds](https://www.brendangregg.com/Articles/Netflix_Linux_Perf_Analysis_60s.pdf)

Give the collection a shared remote deadline and limit concurrency and bytes. Align interval samples to the collection window and distinguish since-boot averages from live measurements. Record each command, sample times, exit status, and raw output. Show missing utilities, permission failures, timeouts, and unreadable samples alongside the successful checks. Summarize utilization, saturation, and errors by resource, with a link from each observation to its evidence. Save and reopen the report on Windows. From a busy process, offer to start a targeted CPU profile.

### CPU profiles and flame graphs

Start with a selected PID and a bounded Linux `perf record` call-stack capture. Let the operator review the verified target, sampling frequency, call-stack mode, and duration. Report perf errors, symbolization, and lost-sample warnings. Run `perf script` on the host and fold its bounded output into a local artifact. Follow with capture of a newly launched command and an option to retain and transfer the raw profile separately. Reuse the diagnostic job’s timeout, storage, and cleanup rules. [CPU Flame Graphs](https://www.brendangregg.com/FlameGraphs/cpuflamegraphs.html)

Render the folded stacks locally with zoom, symbol search, sample counts, and each frame’s share of samples. Frame width represents sample weight. Keep unresolved frames visible and offer an export for sharing. Ship the triage collector and offline report first, then CPU capture and viewing.

**Acceptance.** Use a Linux fixture with a known CPU hotspot, a missing utility, and a denied kernel-log read. Check that the report distinguishes each outcome and ends within its deadline. Confirm the flame graph finds the hotspot, preserves its callers and counts, and reopens offline on Windows.

## SSH host dashboard

Put **Health** in a collapsible, resizable right sidebar with a dark native Windows design. Show the selected SSH profile and verified endpoint at the top, including the port when it distinguishes hosts. Keep the terminal visible so an operator can work while checking the host. Remember the sidebar width, support per-monitor DPI, and give each icon a keyboard-accessible label. Cyberdog is the reference for moving from an overview to the affected process or service and then to its logs. [Cyberdog dashboard and sidebar](https://github.com/pickywawa/cyberdog#server-health-dashboard)

### Tool-only SSH channels

Open health probes on a sibling SSH session channel using an exec request without a PTY. Reuse the active pane’s authenticated connection and verified jump-host route, as Diagnostics does. The SSH shell and each tool channel have independent input, output, and flow-control windows. Decode tool output off the UI thread and publish it to the sidebar. If the server declines exec, surface that in the sidebar while the interactive session continues. [SSH channel mechanism](https://datatracker.ietf.org/doc/html/rfc4254#section-5) · [Existing Diagnostics channel](../src/ssh/triage.rs)

Allow one health sample in flight per transport. Collect small snapshots at a fixed minimum interval with a deadline, output limit, and backoff after failures. Stop sampling when the sidebar hides. Tie each request to the selected pane and connection generation, cancel it when the pane or connection changes, and discard late results. A live log follow gets its own cancellable channel with bounded ingestion and batched rendering. Shell and tool channels share transport bandwidth and remote CPU, so verify shell response under load before increasing sampling or streaming rates.

### Health details

- **CPU.** Expand the total into individual logical CPUs with utilization from two samples and a short history. Show a ranked list of processes by interval CPU usage on demand. Identify each row by process and PID and state that 100% represents one logical CPU so multithreaded processes can exceed it.
- **Memory.** Expand into total, available, applications, cache and buffers, and swap. Keep the figures consistent with the kernel's available-memory estimate and label overlapping counters. Rank processes by resident memory and mark that shared pages can appear under multiple processes.
- **Disk.** List all mountpoints reported for the SSH session, including filesystem type and capacity when available. Expand a mountpoint to request a cancellable, depth-limited size scan in that filesystem and rank the largest immediate directories. Follow a selected directory deeper on demand. Keep scans off the refresh timer, bound their elapsed time and output, and show partial results when a path is slow or unreadable.
- **Disk I/O.** Show Linux block-device read and write rates, busy time, and current requests in flight. Use the Health sample interval and start a new baseline when a device changes or its counters reset. Browse mountpoints by the kernel-reported device number and reuse the directory size scan with the mount identity checked on the server. Open the host-wide storage process ranking on demand and report counter access, sample coverage, and PID continuity.
- **Network.** Show receive and transmit rates, errors, and drops for each interface over the latest comparable sample interval. Keep loopback, bridges, and physical interfaces separate so shared traffic can be inspected at each layer. Open a packet capture draft for the selected interface and retain its SSH connection through review.
- **Interval timeline.** Saved histories and recordings align CPU, RAM, interface RX/TX and disk read/write peaks on a common time axis. A shared pointer, selection and baseline connect the plots. Drag across any plot to preview a range on all charts and select it on release. Full range summarizes the peaks between the two markers, with per-series coverage, local peak times, and Markdown export. Expand the CPU heatmap to compare individual cores with the host and jump straight to the busiest core. The pressure plot aligns reported CPU, memory or I/O stall averages with demand and opens at the selected pressure peak. The range summary, Markdown and analysis preview include the active pressure series. Per-device selectors keep replacement devices separate. Interval reviews keep the charted readings within the existing limits and label them in the preview. Follow-ups can attach another interval or filtered comparison from the same open history. An optional full-range review adds a chronological series of the plotted metrics with explicit gaps. Cited intervals restore the column and chart sources from the latest matching review without moving the pinned baseline. The analysis heading restores the latest shared Health selection with its charts, baseline and filters even when a reply has no citations.

### Logs and remote files

Open logs as a read-only document with a monospace font, line numbers, selection, timestamp and severity highlighting, and literal or regex find. Build on the SFTP drawer's existing tail preview, follow and pause controls, and rotation handling. With follow off, preserve the reader's position and show that new lines arrived. Follow resumes at the end, and rotation or truncation is marked in the document. Index line offsets on disk, search the source away from the UI thread, and render only the visible range so a million lines stay navigable. Keep the SSH endpoint, log source, and search scope visible. [Existing SFTP tail preview](../src/app/file_drawer/preview.rs)

Add **Modified** alongside the size already shown in the SFTP listing, using the cached directory metadata. Let Name keep the most space. At narrow widths, use a compact secondary line for metadata, and mark unreported values. Use the existing cached sort orders and keep selection on the same file. For Markdown previews, add **Source** and **Preview** using the same fetched snapshot. Keep editing on Source and render headings, lists, tables, code fences and links in Preview. Remote images and embedded HTML render as inert content by default.

Windows Reactor already exposes native Expander, TreeView, ItemsRepeater and WebView2 controls. Start the Health tree with native controls. Benchmark a virtualized native text view for logs before selecting the renderer. A locally bundled editor in WebView2 is an option if it meets the same memory, search, keyboard, and rendering checks. Keep the log reader, SSH transport, and terminal independent of the viewer. [WinUI collection virtualization](https://learn.microsoft.com/en-us/windows/apps/develop/ui/controls/items-repeater) · [WebView2 in WinUI](https://learn.microsoft.com/en-us/windows/apps/develop/ui/controls/webview2)

### Ship order

1. **Health and resource breakdowns.** Ship the read-only overview with expandable CPU, memory, and mountpoints. Show the last successful refresh and distinguish a stale sample from a current one. Add on-demand process rankings and directory size drill-downs next, with separate collection limits. Export the current sample as a versioned JSON report with its SSH endpoint, local sample time, and coverage.
2. **Searchable logs.** Add the document view with follow controls, then link exact log sources from read-only systemd and Docker views. Add service or container changes later, with the exact target and action shown before submission.
3. **Remote files.** Add inline listing metadata and Markdown Source and Preview modes. Build desktop VS Code handoff on the SFTP drawer’s existing remote editor. Let the operator review and upload changes, check for remote conflicts and preserve file encoding and line endings. [Existing SFTP save logic](../src/sftp/editor.rs) · [Cyberdog editor workflow](https://github.com/pickywawa/cyberdog#built-in-editor)
4. **Vault references in SSH profiles.** Store references in profiles and resolve them when connecting. Start with Windows credential storage and add an external provider after the authentication flow is established. [Cyberdog vault integrations](https://github.com/pickywawa/cyberdog#secret-vault-integrations)

**Acceptance.** Delay a health reply on a loopback SSH fixture and verify the same connection still echoes input on its interactive channel before the tool reply arrives. Run the fixture with exec rejected and with oversized tool output, and verify the shell continues independently in both cases. Switch between two SSH endpoints and a local PowerShell pane during a refresh. Verify that no late result changes the selected host, and that hiding the sidebar ends background work. Compare typing latency with ordinary sampling and under a noisy log follow.

Use an eight-CPU sample with two busy CPUs and verify the collapsed average and expanded readings. Exercise a mount with an unreadable subtree and cancel a scan before expanding another mount. Find a match near the end of a million-line log, append and rotate it with follow off, then resume following without affecting the shell. Verify file metadata and both Markdown modes at 150% Windows scaling with a narrow drawer.

## LLM assistance

Add optional Windows-side OpenRouter settings. Store the user’s API key with Windows credential protection, load the model catalog, and let the user choose a model. Show the destination and chosen model before sending, expose available provider privacy controls such as Zero Data Retention routing, and give a clear error when the requested routing policy cannot be met. Show token usage when the service returns it. [OpenRouter model catalog](https://openrouter.ai/docs/api/api-reference/models/get-models) · [OpenRouter data controls](https://openrouter.ai/docs/guides/get-started/sovereign-ai)

- **Explain terminal output.** Start from selected text or the visible pane the user chooses to share. Show an editable preview of the outgoing excerpt and let the user remove secret values or sensitive paths. Keep terminal text and diagnostic artifacts as quoted evidence. Remote output can contain instructions intended for the model, so keep command execution outside the model’s capabilities.
- **Draft a Bash command.** Accept a description of the task and show the suggested command, its assumptions, and expected effects. Offer copy or insertion into an editable command line. The user decides whether and where to submit it.
- **Review a performance report.** The analysis opens beside the local report. Review findings and one sample, then attach another check to a follow-up with the paperclip. **Cited evidence** opens the original output or error row with surrounding context for references matched to the reviewed material. The model can flag anomalies and missing measurements. The user checks its interpretation against the local report.

### Analysis conversations

The native analysis tab accepts a selection, a visible pane, the latest completed OSC 133 block, a chosen command from history, or a diagnostic report. Review the evidence and optionally add the command and a question. Continue with the same snapshot or reopen a recent analysis. The [review workflow](../CONTROL.md#review-terminal-text-with-openrouter) keeps up to eight recent conversations and edited drafts in tab memory. Search submitted questions across current, recent and saved analyses, then reuse one against fresh evidence. [Pin reusable questions](../CONTROL.md#pin-a-reusable-question) independently of transcripts in a separate Windows-protected file. Preview and quote any reply from another recent analysis or ask a second model the same question and compare the two answers. **Save analysis…** also keeps named, Windows-protected copies across restarts. The local library supports search, quoting matching lines in a follow-up, resuming under the current model settings and renaming or deleting a saved copy. **Update saved copy** appends completed follow-ups after verifying that the stored conversation is unchanged. A different branch can be saved separately.

[Find in analysis](../CONTROL.md#find-a-passage-in-the-open-analysis) searches the current conversation without saving it. Each local match shows its source, line number and full message. Drafts stay outside the search. **New analysis from match** opens an independent review with just the matching passage. The prior thread stays in Recent analyses. Search across Recent analyses opens the latest matching exchange in each conversation, with a local one-line preview.

Detached conversations can link to a direct SSH shell for new evidence. The operator confirms a specific pane and connection. Manual links default to output only. Enabling command review allows individual suggestions to be inserted without Enter. Branching, switching analyses or unlinking clears that permission. Saved copies stay detached, and old command references never resolve against a newly linked pane. [Link an SSH pane](../CONTROL.md#compare-a-previous-analysis-with-a-live-ssh-pane)

The native Open WebUI reader is available under **Model settings** and **Saved analyses**. A separate Windows-protected connection can browse and search chat titles, then fetch a selected conversation. The reader opens the active server chat in the browser on request. Manual refresh preserves selections for appended replies and asks before replacing a changed branch. Checked messages become editable quotes in a new analysis or a follow-up. Both require review before sending. **Save analysis… → Review Open WebUI copy…** prepares the completed path as a new server chat. The operator must inspect the destination and explicitly confirm creation. The confirmation offers **Open in browser** for that chat on the reviewed server. It carries no API key or terminal link. **Check for replies** reads that chat on demand and compares its active branch with the exported messages. Only new messages appear for review and quotation. Local saves, imports and follow-ups leave server history untouched.

The [Open WebUI chat API](https://docs.openwebui.com/reference/api/chats/) returns a message tree. The reader opens the active path first and can show earlier answers and edited prompts from the same download. A local search across paths opens a matching passage in the reader. Quotes stay scoped to the selected path. Switching branches does not modify the chat on the server. OpenRouter remains the default. The operator can [select Open WebUI for this analysis tab](../CONTROL.md#ask-an-open-webui-model) directly from **Model settings** without opening the history browser. A manual ID or a searchable list from that server selects the model. Starring an ID remembers it for this connection without changing the default provider. Questions, follow-ups and second opinions use its completions endpoint with a separate review bound to that exact connection. Recent conversations restore the provider and model used in that tab. A removed connection never redirects a follow-up. Saving server history stays a separate action.

**Implemented** — For a conversation linked to a direct SSH pane, **Review command** opens a single suggested shell line for editing. The operator confirms the exact destination and inserts it at the original OSC 133 prompt without Enter. The analysis tab tracks shell start and completion markers even when the SSH pane is hidden. **Attach reviewed result** appears for a matched capture. Otherwise a status explains why the result is unavailable. A per-insertion option stages only the matched output when the analysis is active. It never takes focus, submits a question or includes the command line automatically. The follow-up editor suggests an editable question based on the attachment type and reserves its size in the context budget. The exit status remains useful even for silent commands. The link requires the shell to report the same command at that prompt. The loopback test covers cancellation, a prompt changing during review, delivery beside a second pane and choosing between two identical runs. Keep [Open Terminal](https://docs.openwebui.com/features/open-terminal/) server tools separate. The model has no SSH credentials, control pipe or execution access.

## SSH shell setup

Use a single SSH profile to bring your shell setup and tools to a Linux account. Under **Settings → Edit profile**, configure **SSH dotfiles** for prompt and shell startup fragments and **SSH tools** for your pinned executables. Review and approve each bundle for the remote account. On an ordinary SSH connect or reconnect, w11term syncs the approved dotfiles first and then syncs the tools over SFTP before starting the shell. Each step reports its own outcome. A skipped sync still lets the shell open. [SSH dotfile sync](../CONTROL.md#sync-dotfiles-on-ssh-connect) · [SSH tool sync](../CONTROL.md#sync-a-tool-bundle-on-ssh-connect)

The SSH dotfiles editor can create a bundle locally or revise an existing bundle in a new file. It edits Bash and Zsh startup fragments and their shared environment, plus two separate Fish fragments. Choosing the new file leaves the profile's saved approval in place until the new selection is approved and saved.

**Import shell fragment** appends an existing local shell file to the selected editor section for review before saving a bundle. [Import local dotfiles](../CONTROL.md#sync-dotfiles-on-ssh-connect)

From an SSH text preview, **Use in dotfiles editor** carries an excerpt to the connected profile's bundle draft. Select the line range and destination fragment before saving. [Import an SSH excerpt](../CONTROL.md#sync-dotfiles-on-ssh-connect)

For an already connected SSH pane, **More → Command reference → Apply SSH dotfiles** reviews and applies a bundle on that connection. The review shows the target home, managed files, startup hooks, and conflicts. Open a new shell to use the installed fragments. [Reviewed dotfile installation](../CONTROL.md#preview-and-apply-ssh-dotfiles)

Install and version reviews show which lines change in the managed environment and prompt fragments. The install review also shows the generated startup hooks it will add. [Dotfile content review](../CONTROL.md#preview-and-apply-ssh-dotfiles)

**Review startup hook repair** restores an edited or missing Bash, Zsh, or Fish hook while keeping the active dotfile version and the surrounding startup text. [Startup hook repair](../CONTROL.md#preview-and-apply-ssh-dotfiles)

**Dotfile versions** lists the active and retained versions for Bash, Zsh, or Fish. Review and restore a previous version, or disable managed fragments for the account. Both pause automatic sync. Resume it from the same panel to let approved profiles sync on reconnect. [Dotfile version history](../CONTROL.md#restore-or-disable-ssh-dotfiles)

Select a version and save its verified fragments as a Windows bundle for reuse in another SSH profile. [Save a retained version](../CONTROL.md#restore-or-disable-ssh-dotfiles)

From the same pane, **Review saved dotfiles in this SSH profile** carries the saved bundle and authenticated target into the profile editor for approval. [Review a saved bundle](../CONTROL.md#restore-or-disable-ssh-dotfiles)

Pin an approved dotfile version to keep reconnects on that shell's reviewed content. If the local bundle changes, the shell still opens and the login status explains why sync was skipped. [Pin a profile version](../CONTROL.md#sync-dotfiles-on-ssh-connect)

From that pane, **More → Command reference** shows both login sync results for the current connection. **Apply SSH dotfiles** shows the reason when dotfiles sync was skipped or unconfirmed. The command manual can show the managed launcher path. With Bash, Zsh, or Fish PATH management enabled, the new prompt can find the selected tools by name. [Managed SSH utilities](#managed-ssh-utilities) · [Command reference](#command-reference)

**Acceptance.** Use a profile with both bundles enabled on a clean Linux account. At the first prompt, verify that the managed prompt is active and that `command -v` resolves a bundled utility to the expected launcher under `~/.local/bin`. Reconnect and verify both sync results and the same prompt and launcher.

## Command reference

Open **More → Command reference** for a Tealdeer-style side panel. Search by command, subcommand, or task, or look up a command selected in the pane. Task search reads page descriptions and example labels for the chosen platform and common pages. Each page shows common invocations and links to upstream documentation when available. Copy an example or edit its placeholders before inserting it into the active shell. Submitting the command takes a separate Enter in the terminal. [Tealdeer](https://github.com/tealdeer-rs/tealdeer)

English tldr-pages are bundled for offline lookup. The platform defaults to Windows for local shells and Linux for WSL and SSH. Use the platform dropdown for a different remote OS. **Update pages** keeps a usable cache if refreshing fails, and **New private page** adds a local manual for the selected platform. w11term bundles pages for `diskwatch`, `mdd`, and `netwatch` alongside the upstream collection. [tldr-pages client specification](https://github.com/tldr-pages/tldr/blob/main/CLIENT-SPECIFICATION.md)

**Saved pages** brings frequently used manuals back by command and platform. Keep a private and a bundled variant in the list together, reopen them offline after a restart, and remove shortcuts from the panel.

Use **Import Markdown…** in the private page editor to review a local manual as a draft and save it for the chosen command and platform.

Use **Export Markdown…** to share a copy of the current private manual draft as UTF-8 Markdown.

Review removal of a saved private manual before archiving its Markdown. The offline catalog immediately shows the bundled fallback when one exists.

Open **Archived versions…** in the editor to review past versions for the current command and platform, newest first. Recover a version into the editable draft before saving it.

**Find saved manual…** searches saved page titles, commands, and platforms from the command palette. Opening a result restores that exact page beside the current pane.

Save an edited example to the shared **Saved commands** library from Command reference. Open the example editor offline, choose a name for the exact line, and recall it from the palette or a group later.

Fill named values and choose flag spellings in a manual example. A repeated placeholder uses one value across the command. Review the preview and apply it to the editable draft before saving or inserting the example.

Look up a retained command from **Command history**. Use the source pane's platform and the longest matching command prefix so an invocation such as `git log -5` opens its subcommand manual beside the recorded output.

Look up a manual directly from a result in **Find command history…**. The manual opens beside the highlighted capture, and **Back to search results** restores the search.

**Look up selected command** applies the same command matching to highlighted shell text and honors the platform dropdown. Selections without an exact manual stay available for task search.

Follow a **See also** link to another offline manual. Links prefer the chosen platform and fall back to Common. **Back to previous manual** restores the previous page and search result.

Use `w11term-cli command-reference` for exact offline lookup or ranked task search from a shell. It reads the same bundled or cached pages and private overrides as the side panel. [CLI examples](../CONTROL.md#offline-command-reference)

Use `open-command-reference` over the control pipe to open an offline manual in a chosen w11term window while you keep working in the foreground. The target pane supplies the preferred platform unless the request specifies one. [Control options](../CONTROL.md#offline-command-reference)

**Acceptance.** Look up a shared command and a platform-specific command in local PowerShell and a Linux SSH pane with the page update service unreachable. Search for a task in the bundled and private manuals. Check that the examples come from the correct platform, an override is visible, and inserting an example leaves it ready for the user to edit.

## Managed SSH utilities

Open **Settings → Edit profile → SSH tools** to choose a preset, select individual tools, or build a bundle from local Linux executables. **Linux essentials** includes `rg`, `jq`, `dust`, and `hyperfine`. **Linux admin tools** also includes `bandwhich`, `diskwatch`, `mdd` (mddog), `ncdu`, and `netwatch`. The Windows manifest records the binary’s SHA-256 for each build. Preset manifests also identify the upstream artifacts. [Bundle downloads and presets](../CONTROL.md#download-a-pinned-ssh-tool-bundle)

Use **More → Command reference → Install SSH tools** on a connected pane to review, install, or restore a bundle. The preview selects an x86-64 or ARM64 build for the verified Linux account and shows compatibility information, destinations, and conflicts. The installer transfers and verifies the chosen executables over the existing SFTP connection, then publishes them under the account’s home with launchers in `~/.local/bin` by default. User-owned launchers are preserved. Retained versions support rollback. Selecting an installed command shows its launcher path and bundle name beside the reference page for that pane. [Reviewed install and rollback](../CONTROL.md#install-or-roll-back-a-reviewed-ssh-tool-bundle)

Built-in Linux manuals offer **Review installing** for the selected command. Review the SSH target and the executable hash, download the pinned build for the detected architecture if needed, and confirm installation. Other active tools in the built-in bundle keep their exact binaries and launcher directory. [Command-page installer](../CONTROL.md#install-or-roll-back-a-reviewed-ssh-tool-bundle)

Use **Bundle versions → Save pinned bundle on Windows** to capture the active Linux builds as a verified local manifest. **Review in this SSH profile** opens a review for the authenticated account, ready for approval and saving. [Save an installed release](../CONTROL.md#install-or-roll-back-a-reviewed-ssh-tool-bundle)

Use that saved manifest or the original bundle to repair missing or damaged executables. The reviewed install identifies the affected commands and restores their exact pinned builds. [Repair an installed release](../CONTROL.md#install-or-roll-back-a-reviewed-ssh-tool-bundle)

Select a command from **Installed SSH tools** to review removing it. The new release keeps the remaining pins and pauses automatic updates. Use **Bundle versions** to restore the previous release. [Remove a managed tool](../CONTROL.md#install-or-roll-back-a-reviewed-ssh-tool-bundle)

In **Bundle versions**, review and permanently delete an inactive release to reclaim space on the SSH host. The review shows the file names and their total size before confirmation. [Delete an inactive release](../CONTROL.md#install-or-roll-back-a-reviewed-ssh-tool-bundle)

**Manage PATH for new shells** reviews Bash, Zsh, or Fish startup-file changes for the installed bundle. It can append the verified launcher directory after existing entries or remove its managed blocks while preserving the surrounding settings. [Manual PATH management](../CONTROL.md#install-or-roll-back-a-reviewed-ssh-tool-bundle)

With profile approval, a connection can sync a bundle before opening the shell. **Manage Bash PATH**, **Manage Zsh PATH**, or **Manage Fish PATH** appends the launcher directory after existing entries so tools already on the account's `PATH` keep precedence. The command-reference panel shows the sync result and offers PATH repair or resuming updates after a reviewed rollback. Scripts can also review an addition to an active tool bundle and keep its existing binaries and launcher directory. A new version from an addition pauses login sync until automatic updates are resumed. [Sync approval and PATH behavior](../CONTROL.md#sync-a-tool-bundle-on-ssh-connect)

**Acceptance.** Install a small bundle on clean Linux x64 and arm64 fixtures and run the intended commands from the next shell prompt. Exercise an incompatible binary and an existing user-owned command. Verify the selected executable through `PATH`, that repeat sync skips unchanged bytes, and that rollback restores the previous managed version.

## Subsequent features for RustMUSH

**Resume the cockpit through the game gateway.** The port-22 `sshdoorway` terminates the player’s SSH connection and opens a separate upstream SSH connection to the instance. Its current teardown closes the upstream channel when the player drops. That is what lets the game apply linkdead rules. The per-instance gateway owns the SSH TUI and can also serve players who connect directly on 6789 or 6792. Use the doorway to forward an authenticated resume request and let the instance restore the character and view. This also allows a reconnect to arrive through a different doorway generation. [Doorway teardown](https://github.com/conclavio/rustmush/blob/5e697833a/crates/mush-sshdoorway/src/server.rs#L1472-L1482) · [Deployment and routes](https://github.com/conclavio/rustmush/blob/5e697833a/deploy/sshdoorway/README.md)

**Restore the current view and control state.** Issue an opaque, expiring resume reference for a specific authenticated player, character and pane. The shared SSH username `play` cannot identify a player. After a drop, the game applies its normal grace and seat-ownership rules. A returning w11term supplies its current grid, and the gateway redraws the authoritative cockpit and HUD. RustMUSH’s web path already authorizes character resume and can replay sequenced game events. Its SSH TUI currently receives live events. Preserve useful message history separately from one-shot effects such as past sounds and clipboard writes. [Web resume](https://github.com/conclavio/rustmush/blob/5e697833a/crates/mush-gateway/src/web_bridge.rs#L570) · [SSH replay boundary](https://github.com/conclavio/rustmush/blob/5e697833a/crates/mush-net-ssh/src/tui/app.rs#L395-L405) · [Existing w11term game protocol](game-client-protocol.md)

**Acceptance.** Drop a seated pilot while a turn key is held. Reconnect the same character inside grace through both supported routes and confirm seat reclamation, a fresh frame at the new size and correct input on the first keypress. After grace, show the game’s actual outcome, including the player-controlled `BOARD` path for eligible tanks. Also verify that a second account cannot resume that pane, that a queued turn or sound never fires on return, and that the base Windows workspace works against a server with no game extensions. [RustMUSH cockpit reconnection tests](https://github.com/conclavio/rustmush/blob/5e697833a/crates/mushd/tests/sim_lenses/sim_cockpit.rs#L829-L857)
