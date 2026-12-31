# Forward ports and reconnect to remote sessions

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Forward a local port](#forward-a-local-port)
- [Browse existing Herdr terminals](#browse-existing-herdr-terminals)
- [Durable Linux shells](#durable-linux-shells)

## Forward a local port

When a remote program prints a link like `http://localhost:8000/app?view=logs#tail`, **Ctrl+Shift+click** the link in its SSH pane. You can also select the URL in [Keyboard hints](controls.md#keyboard-hints-and-links) and press **T**. Check the SSH destination and remote port in **Local port forwards**. If a matching listener is already running in this pane, use its **Copy forwarded URL** icon. Otherwise choose **Start forwarding** first.

If Windows assigns port `54210`, the icon copies `http://127.0.0.1:54210/app?view=logs#tail`. The path, query and fragment may contain private tokens. **Copy address** copies just `127.0.0.1:54210`. Neither action opens a browser. The shortcut accepts HTTP and HTTPS links to `localhost` and `127.0.0.1` without credentials. It uses port 80 or 443 when the link omits the port. HTTPS certificates still need to match the Windows address.

If a development server on the SSH host listens on `127.0.0.1:8000`, open the command palette in its SSH pane and choose **Forward a local port…**. Enter `8000` as the remote port. Leave the Windows port empty to have Windows assign one, or enter a specific port. Review the Windows and remote endpoints shown above **Start forwarding**. Once the forward starts, choose **Copy address** to use the Windows endpoint in your browser or TCP client. You can close the manager while the forward is running. For example, if Windows assigns port `54210`, visit `http://127.0.0.1:54210/` for an HTTP service.

Both endpoints use IPv4 loopback. Each client connection uses the pane's authenticated SSH connection, and the SSH server must allow local TCP forwarding. Use **Stop** on a forward to close its listener and connected clients. Closing the owning pane or losing its SSH connection also stops its forwards, even when another pane shares that login. You can start a fresh forward after reconnecting. [OpenSSH local forwarding](https://man.openbsd.org/ssh#L)

You can also start from [Open files and handles](processes.md#descriptors-and-sockets) in SSH Health. Choose the forwarding icon beside a TCP listener on `127.0.0.1`. Review the remote port and the automatic Windows port, then choose **Start forwarding**. **Restore previous ports** brings back an earlier draft if the shortcut changed either field. Use **Back to SSH Health** or the toolbar Back arrow to return to the same handles. An active forward stays open.

Choose **More → SSH & profiles → Active port forwards** or find the same action in the command palette to see listeners across the current window, including background tabs. Each row shows its SSH pane, Windows and remote endpoints, and active client count. Copy the Windows address, focus the owning pane, or stop that listener from the list.

To keep a working pair, choose the **Save forward to profile** icon beside **Copy address** in either forwarding view. It opens the owning pane's saved SSH profile at the new pair. If Windows assigned the port, the preset keeps that exact number. Give it an optional name and choose **Save changes**. **Start on connect** is off by default. Return to **Local port forwards** to use the updated picker. Editing the preset leaves the running listener and its clients connected.

The icon appears for unsaved pairs on a matching saved profile. Finish any pending profile edits first. If you change the SSH destination, reopen the connection before saving a forward there.

The OpenSSH profile importer recognizes loopback port pairs such as `LocalForward 15432 127.0.0.1:5432`. The import preview lists the saved pairs and identifies rules it skips by alias and source line. In the profile's SSH pane, choose **Forward a local port… → Use saved forward… → Windows 15432 → remote 5432** to fill in both ports. Choose **Start forwarding** when you need the connection. Existing and imported pairs default to manual start. [OpenSSH LocalForward](https://man.openbsd.org/ssh_config#LocalForward)

To manage these pairs directly, open **Settings → Profiles → Edit… → Saved local forwards**. Enter the Windows and remote loopback ports and choose **Add saved forward**, or remove an existing pair. Give a pair an optional name such as **Dev dashboard** to identify it in the preset picker, active forwards, and CLI replies. Enable **Start on connect** on the pairs you want to open automatically. Save the profile and open a new session to apply changes to automatic startup and CLI presets.

If you leave a port pair unfinished, the profile action bar explains which port needs attention, flags a duplicate, or reminds you to add the pair. **Show forward** returns to the fields even when the section is collapsed. **Clear ports** discards just the two input fields. Add or clear the pair before testing, saving or connecting.

Several destinations can share the same Windows port as manual presets. When one already starts automatically, the other checkbox names the destination it would replace. Selecting it switches automatic startup for just that Windows port. Both presets remain available. If an existing profile already has conflicting automatic destinations, the editor flags them and preserves the settings until you change them.

An automatic listener starts after SSH authentication and is restored after reconnect, including in background tabs. **Stop** closes it for the current connection. If the Windows port is already in use, the other saved pairs can still start. Free the port and choose **Retry** beside the error in **Active port forwards** or **Forward a local port…**. This retries just that pair on the original SSH connection and leaves any ports you were typing alone. You can also wait for the next connection.

Scripts can start a loopback forward with `w11term-cli start-local-forward`, list active listeners, and stop a listener by ID. The start reply includes the Windows address, including any port assigned by Windows. To use a saved pair, pass its `--name` to `start-local-forward` or `wait-local-forward`. [Local forward control commands](../control/system.md#manage-ssh-local-port-forwards)

## Browse existing Herdr terminals

Choose **More → SSH & profiles → Find remote sessions → Browse Herdr terminals on _profile_** for a saved Linux SSH profile with Herdr Core’s `hc` available to remote SSH commands. Select a terminal by its display name and numeric address (such as `t7`). w11term opens a full interactive viewer over that SSH login. The program receives input and resize events, and continues running after the viewer detaches. This explicit command runs `hc connect`, which can start the account’s Core daemon. Session discovery and attachment use existing terminal records. The adapter targets Core’s generation 1 framed protocol from v0.1.21. [Herdr viewer protocol](https://github.com/herdrdev/herdr-core/blob/v0.1.21/schema/README.md#attach-streams)

Reopen a saved workspace or choose **Remote session → Reattach to remote session** to request the same program again. w11term checks the SSH account and host key, persistent Core ID, terminal address and creation time, and the Linux process’s PID, boot ID and start ticks. Verification requires readable `/proc` entries and SSH exec channels. After a disconnect or a kept terminal replacing its program, the viewer shows its state. Choose an existing terminal again when its identity changes.

Herdr can repaint the screen during attachment or after a slow viewer catches up. For the lifetime of these panes, remote clipboard changes, bells, named sounds and notifications stay disabled. Local copy/paste, terminal input, rendering and SFTP remain available.

## Durable Linux shells

In the SSH profile editor, enable **Keep the remote shell running with zmx (Linux)** to let a remote PTY survive a network drop or a w11term restart. The Linux account needs a compatible zmx 1.x executable on its SSH command path and permission to run SSH exec requests. The tested version is 1.0.1. Save the workspace after the first attachment to reopen the same shell and layout together.

From a fresh workspace, choose **More → SSH & profiles → Find remote sessions → Find sessions on _profile_**. w11term authenticates to that SSH account and lists its w11term-managed zmx shells and existing tmux sessions on the account’s default socket. Each row shows the session name, backend and attached client count, plus the window count for tmux or the available command and directory for zmx. Select a row to attach in the browser tab. **Refresh** checks the host again. Discovery works with an ordinary saved SSH shell profile and keeps its usual launch behavior. You can save the selected session in a workspace or save an unselected browser to list that host again on reopen.

Type in the session search box to match a name, session ID, backend, command or directory across all pages. The search also works in **Browse Herdr terminals**. Matching ignores case and treats punctuation literally, so a path such as `/srv/build[2]` can be entered directly. Typing filters the current listing locally. **Refresh** queries the host again and keeps your search.

Use **↑** or **↓** in the search box to highlight a session, then press **Enter** to attach. **Page Up** and **Page Down** jump through longer lists. **Esc** clears the highlight and keeps the query. You can also click a row. With a single match for a nonempty search, **Enter** attaches directly. Editing the search, switching search modes, clicking a page button or refreshing the list clears the previous selection.

Turn on **Fuzzy search** for name and command abbreviations and the command palette’s search operators. Try `nghtsh ^tmux$ !archive` to find a tmux session named **Night shift** and exclude archived sessions. Choose **?** beside the search box for more examples.

tmux attaches in its normal full-screen UI on an SSH PTY. Its prefix keys, windows and panes work as they do in a plain SSH attachment. Detach in tmux or use **Remote session → Detach from remote session**. Reattach and workspace restore use the same session ID even after a rename. If the tmux server restarts or the session ends, choose **Remote session → Find remote sessions again** to return to the list. Creation and termination of tmux sessions stay with the remote account. Stock tmux 3.4 on Linux is exercised in CI.

Use **More → Panes → Remote session** to detach, reattach, or end the remote session. Ending requires confirmation. w11term checks the SSH destination, account, host fingerprint and remote session generation before accepting input. If recovery fails, the pane shows the outcome and offers an explicit choice to start a new durable shell or a plain SSH shell. Ordinary game profiles that accept only shell requests can keep using direct SSH.

The Linux trial restored Vim's unsaved buffer, editing mode and current grid. An application using a static kitty image needs to redraw it after reattachment. [Linux trial and reproduction steps](../durable-linux-trial.md)
