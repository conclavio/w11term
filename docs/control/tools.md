# Install and roll out SSH tools

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Download a pinned SSH tool bundle](#download-a-pinned-ssh-tool-bundle)
- [Preview a managed SSH tool bundle](#preview-a-managed-ssh-tool-bundle)
- [Install or roll back a reviewed SSH tool bundle](#install-or-roll-back-a-reviewed-ssh-tool-bundle)
- [Sync a tool bundle on SSH connect](#sync-a-tool-bundle-on-ssh-connect)
- [Profile settings and audits](#profile-settings-and-audits)
- [Roll out a revised manifest](#roll-out-a-revised-manifest)

## Download a pinned SSH tool bundle

In **Settings → Edit profile → SSH tools**, select a preset or pick individual utilities under **Custom tools**. Choose **Download** to prepare Linux builds for both x86-64 and ARM64 on Windows. The arrow beside **Download** lets you choose a single architecture instead. The download runs in the background and selects the prepared manifest when it finishes. Choose **Review on SSH…** to install once, or review locally, approve sync and save the profile. Each selection and preset revision has its own local manifest, so earlier approvals keep their pins until you select and approve a new version.

If you don’t know which build a server needs, open the arrow and choose **Select manifest only**. This selects the full manifest on Windows without downloading any tools. With a matching SSH tab connected, choose **Review on SSH…** and inspect the proposed builds before choosing **Download missing Linux builds**. Each option uses the same manifest and checks its original bytes in local and connected reviews. Review and download never approve login sync.

Below the manifest, choose **Create…** to build a manifest from raw Linux executables on Windows. Give the bundle and each command a name, then pick the local executable. You can add an x86-64 and an ARM64 build under the same command name. w11term detects the architecture and computes the SHA-256 pin. The launcher directory defaults to `.local/bin` under the remote home. Save to a new manifest file, then review and approve it in the profile. Keep the source executables at their saved locations so installation can verify the pins.

Choose **Revise…** to load the current manifest. When the editor is narrow, the Browse, Create and Revise buttons show icons with tooltips. Add or remove a build, or use **Replace** to pin a new local executable of the same architecture in the same fallback position. A revision keeps the other entries and their existing pins and download sources. **Save bundle revision** writes a separate manifest. Review and approve it, then save the profile to use the revision on connect.

**Linux essentials** includes `rg`, `jq`, `dust`, and `hyperfine`. **Linux admin tools** adds `bandwhich`, `diskwatch`, `mdd` (mddog), `ncdu`, and `netwatch`. The presets and custom selections share the `linux-essentials` bundle name and `.local/bin` launchers for updates and rollback. Profiles that connect to the same account update the same active set. Omitted launchers become dormant and can be restored by rollback. Linux `x86_64` and `aarch64` are supported. Omit `--architecture` to fetch both. Use manual preview and apply for a first transfer that needs more than the login sync deadline.

```powershell
& $ctl fetch-tool-bundle --example '.\Linux essentials.json'
& $ctl fetch-tool-bundle '.\Linux essentials.json' --architecture x86_64
& $ctl fetch-tool-bundle --example '.\Linux admin tools.json' --preset admin
& $ctl fetch-tool-bundle '.\Linux admin tools.json' --architecture x86_64
& $ctl fetch-tool-bundle --example '.\My Linux tools.json' --tools 'rg,jq,mdd'
& $ctl fetch-tool-bundle '.\My Linux tools.json'
```

Each build in a version-1 manifest can use a `download` object in place of `path`. Set `format` to `raw` for a single executable. For `tar-gz` or `zip`, also set `member` to its path inside the archive and `archive_sha256` to the hash of the complete archive. The build's top-level `sha256` always pins the executable, and the client verifies its Linux ELF architecture before caching it. [Essentials pins](../../examples/tool-bundles/essentials.json) · [Admin additions](../../examples/tool-bundles/admin-additions.json)

Fetch the builds on Windows before using the manifest in a preview or SSH profile. w11term caches verified executables by SHA-256 in `%LOCALAPPDATA%\w11term\tools\cache\v1`. Preview and profile sync reverify the cached bytes and use them offline. To update a pin, edit the manifest and run the fetch command again.

## Preview a managed SSH tool bundle

Use a downloaded bundle or keep the Linux executables on Windows and point a version-1 bundle at them. Relative local build paths resolve beside the manifest. Pin the SHA-256 of each executable. Use the optional `release` URL to record its source. Supply an `x86_64` build, an `aarch64` build, or both. The default `bin_directory` is `.local/bin` under the remote home.

```json
{
  "version": 1,
  "name": "my-tools",
  "tools": [
    {
      "name": "rg",
      "builds": [
        {
          "architecture": "x86_64",
          "path": "linux-x86_64/rg",
          "sha256": "e62198eb19b136b88c330af83647b5a962cb99b6b1f066758568f12de1974849",
          "release": "https://github.com/BurntSushi/ripgrep/releases/download/15.2.0/ripgrep-15.2.0-x86_64-unknown-linux-musl.tar.gz"
        },
        {
          "architecture": "aarch64",
          "path": "linux-aarch64/rg",
          "sha256": "c14cdb389f34e504d69e386cfc67d5c5d9a730a990de03ca6910b2a15e30386a",
          "release": "https://github.com/BurntSushi/ripgrep/releases/download/15.2.0/ripgrep-15.2.0-aarch64-unknown-linux-musl.tar.gz"
        }
      ]
    }
  ]
}
```

```powershell
& $ctl --pid 12345 sftp --pane $pane preview-tool-bundle '.\Fleet tools.json'
```

The preview uses the pane's verified SSH connection. A read-only SSH exec probe identifies Linux, architecture, home, and the exec environment's `PATH`. The preview checks the same home over SFTP, verifies local file hashes and ELF headers, and selects the first verified self-contained build for each command. For dynamic builds it reports the interpreter, linked libraries, and glibc requirements it could read, including a missing loader or insufficient glibc when detectable. The report shows planned destinations, directory and launcher conflicts, and executable files found earlier in the probed `PATH`. Interactive shell startup files can change that search order.

A build reports `download_needed: true` when it matches this host and its cached executable is missing or differs from its SHA-256 pin. The flag is absent for a local path, a different architecture, an unreadable file or a verified executable that cannot run on this host.

## Install or roll back a reviewed SSH tool bundle

From a connected SSH pane, open **More → Command reference → Install SSH tools**. Choose a Windows manifest or use the bundle from the pane's profile. Select **Review bundle** to see the resolved home, architecture, launcher paths, PATH status, and any blocking conflicts. **Install reviewed bundle** applies that review on the same connection. The installation runs alongside the SSH shell and uses the manual SFTP deadline.

If a download can resolve every missing command, check the listed URLs, archive members and hashes, then choose **Download missing Linux builds**. This also works from **Review on SSH…** in the profile editor. w11term fetches only the first eligible build per missing command for this server’s architecture. It verifies the Windows cache and reviews the full bundle again on the same SSH connection. Editing the manifest invalidates the review. Downloading leaves remote files and profile settings alone. Confirm installation separately once the new review is ready.

The progress line shows the current command, architecture and build number, including checks of cached files. **Cancel tool download** stops preparation or dismisses a pending SSH recheck. A late reply cannot authorize installation. Already verified files remain in the Windows cache for the next review. Leaving the installer also cancels a pending download.

To repair an installed release, select the Windows manifest with the same bundle and executable pins. **Review bundle** identifies missing, changed, and non-executable files. **Repair from reviewed bundle** restores the verified Windows builds. Repairing the active release keeps its update policy. Repairing a retained release also activates it. A missing or invalid release manifest and unexpected file types block repair. Replacing an existing file requires OpenSSH atomic rename. Run a fresh review to continue after an interrupted repair.

From the manual for a built-in Linux tool such as `jq` or `rg`, choose **Review installing jq** or the corresponding action for that tool. The review shows the SSH account, launcher, retained tools, and the pinned build for the host's architecture. Choose **Download pinned Linux build** if the Windows cache needs the executable, then confirm **Install reviewed jq**. The install adds the command to the shared built-in bundle and preserves its active binaries. A new release pauses that bundle's automatic updates until you resume them from **Bundle versions**.

After a manual install or a review of an already installed built-in tool, choose **Manage PATH for new shells**. Pick Bash, Zsh, or Fish. For a custom `ZDOTDIR` or Fish configuration location, enter the directory relative to the remote home. **Review PATH setup** shows the startup files, managed blocks, and any default Fish startup directories it would create. **Apply reviewed PATH setup** appends the verified bundle's launcher directory after your existing PATH entries for new shells. This is a one-time change to the connected account and requires no profile approval.

To undo it, choose **Review PATH removal** and then **Remove reviewed PATH blocks**. The review shows exactly which managed blocks will be removed. Other startup content, the files themselves, and the installed tools are preserved. An edited, duplicate, or incomplete block stops the reviewed removal. Profiles configured to manage this directory can add it again during their next connection.

Open **Bundle versions** to see the releases still stored under the SSH account, with the active version marked. Choose a retained release and select **Review rollback** to verify its binaries and compare it with the active release. The review shows which commands would return, become inactive, change their pinned build, or keep their pin. It includes the SHA-256 and size of each relevant executable. **Restore reviewed version** switches to that release and pauses automatic updates for the bundle. Launchers for commands absent from the restored release become dormant.

Select the active release and choose **Save pinned bundle on Windows** to use those exact builds in a profile. w11term verifies the executables against the installed release and saves them with a manifest in `tool-bundle-snapshots` beside the profile catalog. The manifest contains the installed architecture. **Review in this SSH profile** opens the original pane's saved profile and reviews the manifest against the authenticated account. Choose **Approve tool sync** and **Save profile changes** to use it on the next login. You can also copy the manifest path and select it under **Edit profile → SSH tools**. If updates are paused, review and resume them from **Bundle versions** after saving the profile. Keep the manifest and its sibling executables together.

Review the destinations, PATH status, and selected builds. When the report has `ready: true`, pass its `review` token back to the same pane. The commands below use the default JSON response from `w11term-cli`.

```powershell
$plan = (& $ctl --pid 12345 sftp --pane $pane preview-tool-bundle '.\Fleet tools.json' | ConvertFrom-Json).result.sftp
& $ctl --pid 12345 sftp --pane $pane apply-tool-bundle '.\Fleet tools.json' --review $plan.review
```

Installation verifies the uploaded files over SFTP and publishes the version under `~/.local/share/w11term/tools/<name>/versions/<sha256>/`. It adds launchers to the bundle's `bin_directory`, preserving entries already owned by the account. Add that directory to the shell's `PATH` if the preview reports it missing. Keep the bin directory fixed across versions of one named bundle. The installer reuses a verified copy when the requested version is already present and copies unchanged tools from the active version when building a new one. The `previous_bundle_sha256` in an update reply identifies the version to restore.

The same CLI commands review and apply repairs. The preview adds `repairs` with each executable's expected `pin`, observed `before` state, and `reason`. The apply reply lists `repaired_tools` and reports `automatic_sync_paused`. A repair can succeed with `changed: false` when the active selector already chose the repaired version.

Use `preview-tool-bundle-add BUNDLE.json` and `add-to-tool-bundle BUNDLE.json --review TOKEN` to add tools to the named bundle. The review shows the retained executables and checks their hashes. The addition keeps the active bundle's launcher directory and each existing tool's exact binary, including when the input names an existing tool. It uses the manifest's launcher directory when creating a bundle. A new version pauses automatic sync for that bundle so an older profile manifest cannot remove the added tools on reconnect. Use **Bundle versions** to review a rollback or resume automatic updates.

From **Installed SSH tools**, select a command and choose **Review removing** for its bundle. **Remove reviewed SSH tool** activates a release that keeps the other commands and their exact executable pins. The removed command's managed launcher becomes dormant, including when you remove the last tool. Previous releases remain available for rollback, and automatic sync pauses until you resume it. User-owned launcher paths are left in place. Scripts can use `preview-tool-bundle-remove NAME TOOL` and `remove-from-tool-bundle NAME TOOL --review TOKEN`.

```powershell
$addition = (& $ctl --pid 12345 sftp --pane $pane preview-tool-bundle-add '.\Extra tools.json' | ConvertFrom-Json).result.sftp
& $ctl --pid 12345 sftp --pane $pane add-to-tool-bundle '.\Extra tools.json' --review $addition.review
```

Direct pipe clients use `"op":"add-to-tool-bundle"` with a `bundle` object and include the returned `review` to apply the addition on the same SFTP connection.

w11term keeps up to 32 SFTP writes in flight while uploading a tool. Before publishing a staged version or activating a retained one, it checks the manifest and file metadata through SFTP and verifies each executable against its approved SHA-256. It can calculate those hashes on the verified SSH host with `head` and `sha256sum`. When that command is unavailable or returns an unusable report, w11term reads the files over SFTP to calculate the hashes. A mismatched executable blocks activation.

```powershell
$restore = (& $ctl --pid 12345 sftp --pane $pane preview-tool-bundle-rollback my-tools $previousSha256 | ConvertFrom-Json).result.sftp
& $ctl --pid 12345 sftp --pane $pane rollback-tool-bundle my-tools $previousSha256 --review $restore.review
```

Rollback uses the retained remote files. The client checks their hashes and executable permissions before activating them. Launchers for commands omitted from the active version remain dormant so older versions can restore them. Installation and rollback require the host's `flock` command and SFTP symlinks. Switching an active version requires OpenSSH's atomic rename extension. Run a fresh preview after changing the manifest, moving to another pane or connection, or retrying an interrupted operation.

The rollback preview includes `changes` in command-name order. Each row has an `action` of `add`, `remove`, `change`, or `keep`, plus `before` and `after` pins with `sha256` and `bytes`. A missing pin is `null`. The before pins come from the active release manifest so the review is available even if an active executable needs repair. `changes` is `null` if the active selector is invalid.

To remove an inactive release permanently, select it in **Bundle versions**, choose **Review release deletion**, and confirm **Delete reviewed release**. The review lists the managed files and their total size. The active release and unrecognized files are protected. If cleanup is interrupted, refresh the versions and review the remaining files again. An inactive release that has lost its manifest can only be deleted if its directory is empty.

For scripts, use `preview-tool-bundle-prune NAME SHA256` followed by `prune-tool-bundle-release NAME SHA256 --review TOKEN`. The preview reports `files`, `remaining_bytes`, and `incomplete`. The result reports `removed_bytes`.

## Sync a tool bundle on SSH connect

Open **Settings → Edit profile → SSH tools**. Choose the manifest. If the editor offers an account lookup beside **Review locally**, use it first or enter the missing fields. Local review never signs in for you. With this account connected in the same window, **Use connected SSH account for tools** fills the server key and asks SFTP for the home directory. When disconnected, choose **Verify SSH account and home for tools** to sign in and read the SFTP home without launching a shell. A successful **Test connection** also lets you choose **Use verified host key for tools** and enter the home manually. A pinned profile fingerprint still works. Check the destination before review. Filling these fields does not install tools or approve changes. Select **Manage Bash PATH**, **Manage Zsh PATH**, or **Manage Fish PATH** to append the launcher directory after the shell's existing PATH entries. Then select **Review locally**, confirm the account and launcher directory, choose **Approve tool sync**, and save.

With the manifest field empty, **Reuse…** lists tool bundles from other saved SSH profiles. The editor checks the saved tool bundle name, launcher directory and any pinned manifest hash in local and SSH reviews. A change as small as one extra space can invalidate a manifest pin. The new profile defaults to pinning the reviewed file and retains its own SSH account, home and PATH settings.

From a writable direct SSH pane you can also choose **Set up SSH tools…** or **Set up SSH dotfiles…** in the command palette. These shortcuts reuse the selected pane’s connection. Finish existing profile edits before using a shortcut. On an unsaved login, **SSH setup** opens just the selected section using the authenticated route. The read-only **Verified SSH host key** comes from this login. You can select the fingerprint to copy it. Review checks the SFTP home automatically. **Show full profile** restores both editable fields with any values collected during review. The one-time draft omits forwarding, sync approvals and startup commands. Check the proposed changes before installing once. Finish the review before choosing **Close setup** or **Show full profile**. The full editor retains the account and your selected bundle and lets you name the profile and approve future sync. If the original session reconnects, return to the pane and open setup again.

For tools on an unsaved login, choose a preset and select **Review on SSH…**. This creates or reuses a pinned Windows manifest and checks the connected Linux host. **Download missing Linux builds** fetches the missing builds for that architecture. Check the refreshed plan before choosing **Install reviewed bundle**. The menu beside **Review on SSH…** also lets you select the manifest alone or download builds for one or both architectures. To use a custom manifest, choose its file first. Clear the path to see the presets again.

For a connected review, choose **Review on SSH…** with the matching writable SSH tab open. This fills missing account fields from the verified login, probes Linux on a separate channel, and checks the SFTP home. Check the architecture, executable hashes, launcher paths and conflicts. If the plan is ready, the full editor also enables **Approve tool sync** for that manifest. Choose **Back to profile**, check the sync and PATH settings, approve and save. A missing build or a conflict keeps the connected review from enabling approval. After editing the manifest or destination, review it again.

For a one-time installation, **Install reviewed bundle** can replace the active release. It leaves the profile and startup files alone. An existing login sync policy can restore a different release later. **Back to profile** returns to your edits.

After installation, **Manage PATH for new shells** starts with the draft’s shell and startup directory, or Bash if PATH setup was manual. Confirm that the shell actually uses that directory. Choose **Review PATH setup** to see the startup files for this installed release. Only **Apply reviewed PATH setup** writes those changes. You can also review removal of the managed blocks. Both actions leave profile sync settings unchanged. Changes take effect in new shells.

Choose **Open fresh SSH shell** in the installer to try the tools in a new tab. If you reviewed PATH, choose **Back to tool installer** first. This requests the account’s default shell on the same authenticated connection. The profile editor and original shell stay open. w11term sends no test command and does not rerun profile setup. Choose a startup file that your default shell reads.

If the manifest changes, review it again. Changing an approved name, launcher directory or pinned file requires local review and new approval. Switching SSH connections or editing the destination also requires a new SSH review.

The review lists the commands and their available architectures. Expand a command to see each build's local path or download URL, executable SHA-256, and archive member and SHA-256 when applicable.

New approvals pin the exact manifest file by default. If the file changes, w11term skips tool and PATH sync and still opens the SSH shell. Review, approve, and save again to sync a revision. Choose **Follow changes to the tool manifest** before review to let this profile follow edits to the file. Existing approvals with no pin already follow the file.

## Profile settings and audits

Profiles can store the same approval under `tool_bundle`. Paths to local manifests resolve beside the profile catalog. The approved `name` and `bin_directory` come from the manifest and bind later updates to that destination. Use `add_to_path.shell` with `bash`, `zsh`, or `fish`. For a custom startup directory, use `add_to_path.zdotdir` for Zsh or `add_to_path.fish_config_dir` for Fish.

Set the optional `manifest_sha256` to the SHA-256 of the entire manifest file to pin it. In PowerShell, use `(Get-FileHash '.\Fleet tools.json' -Algorithm SHA256).Hash`.

```json
{
  "bundle": "Fleet tools.json",
  "name": "my-tools",
  "bin_directory": ".local/bin",
  "host": "dev.example.net",
  "user": "operator",
  "port": 22,
  "fingerprint": "SHA256:REPLACE_WITH_VERIFIED_HOST_FINGERPRINT",
  "home": "/home/operator",
  "add_to_path": { "shell": "bash" }
}
```

In Windows, open **Settings → Profiles → Audit SSH tool profiles**. Filter by profile name or SSH address, or choose **Show only tool sync issues**. Expand a profile's manifest details to see the path and any current and pinned digests. **Edit SSH tools** opens that profile's SSH tools editor. Use **Refresh audit** after saving changes.

Under **Audit scope**, choose one architecture or **Verify all manifest architectures** to check local executable files and the download cache. Expand the build details for each architecture to see verified and missing files, hash or ELF errors, and commands that have no build for that architecture. The issues filter includes profiles where an architecture has a command with no verified local build. **Refresh audit** repeats the selected check.

Run `audit-tool-profiles` to check saved SSH tool approvals offline. It uses the normal profile catalog unless you pass `--profiles CATALOG`. Add `--profile NAME` to check one saved SSH profile. The report includes the pinned and current manifest digests. Its statuses are `matches-pin`, `pin-mismatch`, `follows-file`, `manifest-error`, `manifest-scope-mismatch`, `invalid-settings`, `disabled`, and `not-run`. A separate `path_error` flags locally detectable errors in the optional Shell PATH approval. The command exits successfully when it can produce a report, even when rows contain problems. The audit reads the catalog and manifests. Login checks the authenticated account, remote home, executable builds, and startup files.

```powershell
$audit = & $ctl audit-tool-profiles | ConvertFrom-Json
$audit.result.profiles | Where-Object status -eq 'pin-mismatch'
```

Add `--verify-builds` to verify the pinned SHA-256 and Linux ELF format and architecture of local executables and cached downloads. It checks the architectures declared in each approved manifest. Add `--architecture x86_64` or `--architecture aarch64` to target one architecture, including one absent from the manifest. Each `build_checks` entry reports whether every command has at least one verified build for that architecture. An empty build list means that command has no matching build. Individual builds report `verified`, `missing`, or `error` in manifest order. The check uses the installation budget of 256 MiB per architecture per manifest. It opens no SSH connections and fetches no assets. Login checks remote interpreter and library availability.

```powershell
$audit = & $ctl audit-tool-profiles --verify-builds --architecture aarch64 | ConvertFrom-Json
$audit.result.profiles | Where-Object {
    $_.build_checks | Where-Object { !$_.locally_available }
}
```

In the Windows audit, select a build verification scope and choose **Prepare pinned downloads** on a profile. This caches its HTTPS builds for that scope before you connect, including downloads in custom manifests. w11term rechecks the saved approval and the manifest shown in the audit before fetching, then refreshes the local readiness results. Local executable entries can be checked separately in the same audit.

Use `prepare-tool-profiles` to cache the approved downloads for several saved profiles without launching w11term or connecting to SSH. Name each profile explicitly. Omit `--architecture` to prepare every declared download architecture.

```powershell
& $ctl prepare-tool-profiles --profile East --profile West --architecture aarch64
```

The command reports each profile in request order, with a status of `prepared`, `no-downloads`, or `failed`. A failed profile makes the command exit with code 1 and the JSON report is still available on stdout. Verified downloads remain in the shared cache for retry. The profile catalog stays read-only during preparation.

## Roll out a revised manifest

Use `rollout-tool-profiles` to adopt one revised manifest in multiple saved SSH profiles. Select each profile explicitly. Each must already approve the candidate's bundle name and launcher directory. The preview lists the candidate's SHA-256 and any detectable additions, removals, and build changes. A missing or changed baseline is marked separately. Pinned profiles receive the new manifest hash, and profiles that follow the file keep that setting.

In Windows, open **Settings → Profiles → Audit SSH tool profiles → Roll out tool manifest**. Pick the revision, check the profiles you want to update, and choose **Review selected tool rollout**. **Apply reviewed tool rollout** updates the reviewed selection.

By default, the Windows review checks local files and cached executables for every declared architecture. Expand an architecture to see which commands have verified builds. When a pinned download needs preparation, choose **Prepare candidate x86-64 downloads** or **Prepare candidate ARM64 downloads** to fill the Windows cache and refresh the results. **Check candidate builds** refreshes the review after you repair a local file. The separate apply step saves the profile bindings.

Set **Candidate build requirement** before opening the review to require verified builds for x86-64, ARM64, or every declared architecture. The review shows why Apply is unavailable until each required command has a verified build. Apply rechecks the required files before saving the batch.

From the rollout result, choose **Review tool rollback** to see the manifest paths, pin policies, and file status for each profile. **Apply reviewed tool rollback** restores the previous approvals together. Choose **Save tool rollout receipt** to keep a receipt for later, then reopen it from **Open tool rollout receipt** in the audit. The Windows audit and CLI use the same receipt format. The audit opens receipts for its current profile catalog.

Use the w11term data directory and Windows account that created the receipt to authenticate it and start a new rollback review. Older receipts without authentication and receipts from another data directory or account remain readable as JSON. To restore prior approvals from those receipts, select each original manifest and its affected profiles, then review and apply a new rollout.

```powershell
$rollout = @('rollout-tool-profiles', '--candidate', '.\Fleet revision.json', '--profile', 'East', '--profile', 'West')
$preview = & $ctl @rollout | ConvertFrom-Json
$preview.result.profiles
& $ctl @rollout --review $preview.result.review | Set-Content -Encoding utf8 '.\tool-rollout-reply.json'
```

Use `--profiles CATALOG` to select another catalog. The apply step rechecks the candidate, readable baselines, and selected approvals before writing the entire batch. It changes the manifest bindings in the catalog. The revised tools sync when those profiles open a new ordinary SSH connection.

Add `--verify-builds` to include local executable and cache readiness under `candidate_builds`. Use `--require-ready` to make apply require at least one verified build per command in the chosen scope. Omit `--architecture` to check every architecture declared by the candidate. Pass the same policy and architecture flags for preview and apply. If a build needs repair, prepare its bytes and retry with the same review token while the manifests and saved approvals still match.

```powershell
$rollout += @('--require-ready', '--architecture', 'x86_64')
$preview = & $ctl @rollout | ConvertFrom-Json
$preview.result.candidate_builds
if ($preview.result.candidate_builds.ready) {
    & $ctl @rollout --review $preview.result.review
}
```

To undo the batch, pass the saved apply reply to `rollback-tool-profiles`. It previews only the profiles the rollout changed and uses the catalog recorded in the receipt. The review lists the previous manifest and pin and shows whether the file is available, still matches its pin, and names the approved launcher destination. A reviewed rollback can restore a binding whose old file is missing. The command rejects the batch if a selected approval no longer matches the applied rollout or a reviewed manifest changes before confirmation.

```powershell
$undo = & $ctl rollback-tool-profiles '.\tool-rollout-reply.json' | ConvertFrom-Json
$undo.result.profiles
& $ctl rollback-tool-profiles '.\tool-rollout-reply.json' --review $undo.result.review
```

On an ordinary SSH connect or reconnect, w11term checks the verified endpoint and SFTP home, syncs the approved bundle, and then opens the shell. An unavailable or unconfirmed sync still allows login. The 20-second deadline covers the bundle and PATH work together. The `tool-bundle-sync` event reports the bundle outcome and, when configured, the PATH outcome. Bash and Zsh use the login and interactive startup files. Fish uses one block in the selected `config.fish` and retains the command order of the existing PATH list. An edited block requires a fresh review. Game sessions, durable attachments, and explicit workspace startup commands use their own startup paths. [Fish PATH variables](https://fishshell.com/docs/current/tutorial.html#path)

**More → Command reference** shows the last login sync for the selected SSH connection. Open **Install SSH tools** for the PATH result and any error detail. Manual installs and rollbacks show their own results in the installer and version history.

When the login PATH update is skipped, **Review PATH repair** checks the approved startup files over the current SSH connection. The review shows each file and the current and proposed text for any managed block it would replace. **Apply reviewed PATH repair** validates the review and writes the changes for new shells. Replacement requires one complete marker pair and preserves the text around it. Duplicate or incomplete marker pairs require manual correction.

A manual rollback, addition, or removal pauses automatic bundle updates. To hold the current release, select it in **Bundle versions**, choose **Review update pause**, and then **Pause automatic updates**. The same release stays installed and future SSH logins skip sync for that bundle on the account. To re-enable sync, select the active release marked **Updates paused**, choose **Review update resumption**, and then **Resume automatic updates**. Approved profiles can sync the bundle on their next SSH connection. Installing a different release manually or repairing the current one preserves the pause. This applies to the profile editor, Command reference and CLI. **Disable tool sync** stops automatic updates from that profile.

For scripts, use `preview-tool-bundle-pause NAME SHA256` followed by `pause-tool-bundle-updates NAME SHA256 --review TOKEN`. The pause review applies to the reviewed active release and reports `automatic_sync_paused`. The corresponding resume commands are `preview-tool-bundle-resume` and `resume-tool-bundle-updates`.

```powershell
$resume = (& $ctl --pid 12345 sftp --pane $pane preview-tool-bundle-resume my-tools $activeSha256 | ConvertFrom-Json).result.sftp
& $ctl --pid 12345 sftp --pane $pane resume-tool-bundle-updates my-tools $activeSha256 --review $resume.review
```
