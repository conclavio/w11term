# Set up SSH and local profiles

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Create and test an SSH profile](#create-and-test-an-ssh-profile)
- [Quick Connect and recent connections](#quick-connect-and-recent-connections)
- [Import OpenSSH aliases and configure jump hosts](#import-openssh-aliases-and-configure-jump-hosts)
- [Authentication and host trust](#authentication-and-host-trust)
- [PowerShell and WSL](#powershell-and-wsl)
- [Manage profiles and choose a startup profile](#manage-profiles-and-choose-a-startup-profile)
- [Find and launch a saved profile](#find-and-launch-a-saved-profile)

<a id="tabs-and-profiles"></a>

## Create and test an SSH profile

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

## Quick Connect and recent connections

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

## Import OpenSSH aliases and configure jump hosts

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

## Authentication and host trust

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

## PowerShell and WSL

Choose **+ → Windows PowerShell · Local** to start a local shell or **More → Panes → Split right with profile** to put it beside an SSH session. PowerShell 7 appears separately when installed. Under **Settings → New local shell profile…**, choose an executable, its arguments and an optional starting directory. Each argument is a separate value, so paths with spaces need no extra quoting. The same profiles work with `--profile`, `--tab` and `w11term-cli open --profile`.

Use the folder icons beside **Executable** and **Starting directory** to browse from the current paths. Relative folders start beside the profiles file. Choosing a path updates only the draft.

The local profile editor keeps **Save profile** and **Cancel** in view as you scroll. The footer shows which required field is missing. Expand **Terminal and appearance** to change scrollback, color scheme, text size or tab color. Cancel discards the draft.

Installed Windows Subsystem for Linux distributions appear as **WSL: <distribution>** local profiles. Open them from **+**, split with them from the pane menu or command palette, or save them in a workspace. Each starts in the distribution user's home directory. w11term reads the current user's registrations when it loads the profile catalog and leaves Docker Desktop and Rancher Desktop helper distributions out of the menu. [WSL launch options](https://learn.microsoft.com/windows/wsl/basic-commands)

Copy up to 64 files or folders in Explorer, switch to an interactive PowerShell or named WSL pane, then press **Ctrl+Shift+V**. For example, type `git diff -- ` first to compare two copied files. The paths appear as individually quoted arguments. Review the command and press Enter when ready. Clipboard text takes precedence. SSH, raw paste and **Paste as one line** use text only.

You can also drop files or folders from Explorer onto a pane. A drop focuses that pane. Both gestures use the selected WSL distribution’s `wslpath` for Windows drive paths and accept Explorer paths inside that distribution. To upload a file over SSH, drop it on the SFTP file drawer. [WSL path translation](https://learn.microsoft.com/windows/dev-environment/wsl-interop#path-translation)

For current-directory splits, command history and completion alerts in an interactive local PowerShell, choose **Settings → Edit…** for that profile, check **Enable PowerShell integration**, save, and open a fresh pane. The setting defaults to off. It works with Windows PowerShell and PowerShell 7 and can also be set with `"powershell_integration": true` on a local profile. The bundled `shell-integration.ps1` runs under the shell’s normal script policy, wraps its existing prompt and PSReadLine reader for that process, and leaves the profile file and keyboard bindings alone. The checkbox is available for interactive launches with supported startup switches. Profiles that run a script or a command keep their configured invocation.

History shows 0 for success and the native exit code when PowerShell supplies a changed, nonzero `$LASTEXITCODE`. A failed cmdlet and a native program that repeats the preceding nonzero code can look identical to the shell hook. History reports 1 for that case. The hook preserves the shell’s own `$?` and `$LASTEXITCODE` values.

Saved workspaces record the local executable, arguments and directory. Opening the workspace launches a fresh process in that directory. Closing the pane terminates its local process tree. Remote SSH panes keep their own shell, input stream and SFTP connection.

## Manage profiles and choose a startup profile

In **Settings → Profiles**, use **Filter profiles** to find a profile by name or SSH address, then choose **Edit…**. The filter accepts the profile pickers’ search operators. Try `fltnrth :2222$ !staging` to find **Fleet North** on port 2222 and exclude Staging, or choose **?** for examples. Use the up and down arrow buttons to arrange SSH and local shell profiles together. Each move takes one step in the full catalog order, even while the list is filtered. The **+** menu, split submenus, command palette, and remote session browser use that order. Changes are saved immediately in `profiles.json` and appear in other open windows when you switch to them.

Use **Search settings** to find controls by label or terms such as `copyOnSelect`, `OSC 52`, or `startup workspace`. Settings and Keyboard support the palette’s search operators. Try `^appearance$ cgu` for **Cursor guide** or `cmdplt ^f7$` for **Command palette** assigned to F7. Choose **?** for examples. You can edit settings directly in the filtered list. **Keyboard** carries over the shortcut query, and **Back to settings** restores the original search.

In the same section, set **Startup profile** to a saved SSH or local shell profile. The choice applies to launches without a target and becomes the fallback when you choose a startup workspace. Choose **Terminal lab** for the built-in demo. Explicit launches use their requested target.

Use the pin button beside an SSH or local profile to keep that profile in the **+** menu. Pinned profiles follow the catalog order. Open **Other profiles** or use **Find Profile…** for the rest. The pins are saved in the current profile catalog and follow profile renames.

In an SSH or local profile editor, **Scrollback lines** sets how many rows the terminal can keep above the primary screen. The default is 10,000. Set it to zero to keep only the current screen, or enter up to 32,767 for longer build logs. A wrapped line can occupy several rows. Find and **Save scrollback as text…** use the retained rows. Open a new pane from the edited profile to use its limit. Reconnecting or restarting a shell in an existing pane keeps that pane’s limit. The JSON setting is `"scrollback_lines": 2000`.

When creating or editing an SSH profile, **SSH terminal type (TERM)** selects the terminfo name sent with each new PTY. Existing profiles use `xterm-256color`. Choose `xterm-sixel` for a host running Venti with Sixel graphics, or choose **Custom…** to enter a terminfo name supported by the host. This setting is stored as `"terminal_type": "xterm-sixel"` for the Sixel preset. Direct shells and PTY-based zmx and tmux attachments request `COLORTERM=truecolor`. A process already running inside a durable session keeps its existing environment.

## Find and launch a saved profile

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

See also [Install and roll out SSH dotfiles](../control/dotfiles.md).
