# Install and roll out SSH dotfiles

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Preview and apply SSH dotfiles](#preview-and-apply-ssh-dotfiles)
- [Restore or disable SSH dotfiles](#restore-or-disable-ssh-dotfiles)
- [Sync dotfiles on SSH connect](#sync-dotfiles-on-ssh-connect)
- [Create bundles from remote files or history](#create-bundles-from-remote-files-or-history)
- [Audit and update saved profiles](#audit-and-update-saved-profiles)
- [Pin an approved version](#pin-an-approved-version)

## Preview and apply SSH dotfiles

From a connected SSH pane, open **More → Command reference → Apply SSH dotfiles**. The panel starts with the profile's bundle and shell if set. You can also choose a local bundle and Bash, Zsh, or Fish as the target. Zsh accepts an optional startup directory. Select **Review dotfiles changes** to see the account, resolved SFTP home, planned file changes, and any conflicts. Check that the resolved directory is the shell account's home, then select **Apply reviewed dotfiles** on the same connection. A changed bundle or remote startup file requires another review. Applying updates the managed startup files for future shells and leaves the profile's login-sync settings in place.

Expand **Environment fragment changes** or **Prompt fragment changes** to review the lines that will be added and removed. Expand a proposed **Startup hook** to see the generated block in context of its target path. The review omits unrelated startup-file contents. If the active managed fragments cannot be verified, the review identifies that condition and shows the proposed lines. A verified active fragment that changes after review makes the confirmation stale.

`sftp --pane ID preview-dotfiles BUNDLE.json --shell bash|zsh|fish` shows how a Windows bundle would fit into the startup files for an open SSH pane. The preview reads the remote filesystem over the pane's SFTP connection. Use it when the SFTP starting directory is the login shell's home, and check the returned `home`. Pass `--zdotdir RELATIVE_DIR` for a custom Zsh directory or `--fish-config-dir RELATIVE_DIR` for a custom Fish directory. Use the same option for the reviewed apply, hook repair, and version switch.

Save a UTF-8 JSON bundle with `version` set to `1`. The optional `environment` fragment is shared by Bash and Zsh. Set `bash`, `zsh`, or `fish` for the prompt, aliases, and interactive setup specific to that shell. Fish reads its own `fish_environment` fragment and uses Fish syntax in both sections. Each fragment supports up to 16 KiB. The preview computes planned file hashes with LF line endings and a final newline on nonempty fragments.

```json
{
  "version": 1,
  "environment": "export EDITOR=vim\n",
  "bash": "PS1='ops \\u@\\h> '\n",
  "zsh": "PROMPT='ops %n@%m> '\n",
  "fish_environment": "set -gx EDITOR vim\n",
  "fish": "function fish_prompt\n    printf 'ops> '\nend\n"
}
```

```powershell
$bundle = '.\Fleet dotfiles.json'
$preview = & $ctl --pid 12345 sftp --pane $pane preview-dotfiles $bundle --shell bash | ConvertFrom-Json
$preview.result.sftp
# Review the home, files, and proposed hooks before running apply.
$review = $preview.result.sftp.review
& $ctl --pid 12345 sftp --pane $pane apply-dotfiles $bundle --shell bash --review $review
```

In `result.sftp`, `directories_to_create` names missing managed directories and `files` gives the absolute paths, proposed actions, and before/after SHA-256 hashes. For Bash, the preview selects the first existing login file in the order `.bash_profile`, `.bash_login`, `.profile`, and plans a new `.profile` if none exists. It also previews `.bashrc`. Zsh previews `.zprofile` and `.zshrc`. Startup entries include the exact `hook` block. A changed or duplicated marker block is a `hook-conflict`, and modified version files or selectors get their own conflict status. The `supports_atomic_replace` field reports whether the server offers the OpenSSH atomic replacement extension.

Fish defaults to `~/.config/fish/config.fish`. In the Fish configuration directory field, enter the existing directory holding `config.fish`, relative to the SSH home. For example, if `XDG_CONFIG_HOME` is `$HOME/settings`, enter `settings/fish`. A review can create the default startup directories or add `config.fish` to an existing custom directory. The hook loads the Fish environment on startup and loads the prompt fragment in interactive shells. [Fish configuration files](https://fishshell.com/docs/current/language.html#configuration-files)

Pass the returned `review` token to apply on the same pane with the same bundle, shell and optional `--zdotdir`. If either the plan or the SFTP connection changed, preview again. Apply checks for conflicts and atomic replacement support before writing. It stages fragments in a directory named for `bundle_sha256` under `~/.config/w11term/dotfiles/`, installs the startup hooks, then switches the shell’s active bundle with a single file rename. New shells use that version. A failed activation can leave staged files, which a fresh preview can reuse. Older bundle directories are retained.

Apply replies with `shell`, `home`, `bundle_sha256` and the ordered `changed_files`. An unchanged bundle returns an empty list. A missing fragment becomes an empty managed file. Direct pipe clients can send `{"op":"preview-dotfiles","shell":"bash","bundle":{"version":1,"bash":"PS1='ops> '"}}` with the normal SFTP request fields. Use `"op":"apply-dotfiles"` plus the returned `"review"` for the reviewed installation.

Install and switch previews include `fragment_changes`. Its `baseline` is `verified`, `inactive`, or `unavailable`, and each entry in `fragments` includes its `role` and complete managed `before` and `after` text. A null side has no verified text for that state. An empty string is an empty managed fragment. Disable previews have null proposed text, and resuming a held version shows matching before and after text.

To recover an edited or missing startup hook, choose **Review startup hook repair** in the dotfiles installer and confirm **Repair reviewed startup hooks**. The review shows changed lines inside a replaced block and the full block for a missing hook. Repair uses the selected shell and Zsh startup directory, preserves the surrounding file text, and keeps the active version and update policy. Duplicate, incomplete, or nested w11term markers block repair. Changes to existing files require the server's atomic rename support.

Scripts use `preview-dotfile-hooks --shell bash|zsh|fish [--zdotdir RELATIVE_DIR]` and `repair-dotfile-hooks --shell bash|zsh|fish --review TOKEN` with the same optional `--zdotdir` for Zsh. The preview includes `ready` and `files`, with the old managed block in `replaced_hook` and replacement in `hook`. Repair returns `changed_files`. A failed or interrupted repair requires a fresh review.

## Restore or disable SSH dotfiles

In **Command reference → Apply SSH dotfiles**, choose the shell and its startup directory, then open **Dotfile versions**. Select a retained version and choose **Review dotfile restore** followed by **Restore reviewed dotfiles**. To disable managed fragments, use **Review disabling managed dotfiles** followed by **Disable reviewed dotfiles**. Both actions pause automatic dotfile sync for that shell on the remote account.

Choose **Review resuming automatic dotfile sync** and then **Resume automatic dotfile sync** to allow an approved profile to sync on its next SSH connection. After a restore, the currently selected version stays active. After disabling, managed fragments stay inactive until a bundle is installed. To apply a particular local bundle immediately, return to the installer and review it there.

Use `list-dotfile-versions --shell bash|zsh|fish` to get a shell's SFTP home, active hash, selector state and up to 64 retained versions. The active version appears first, followed by the most recently modified directories. After resuming from disabled, the selector state is `awaiting-sync` until a bundle is installed. The listing identifies candidate directories. **Review dotfile restore** verifies the selected bundle's contents and startup hooks.

Use `preview-dotfiles-switch SHA256|disabled|automatic --shell bash|zsh|fish` to review a switch on the pane's SFTP connection. The preview includes the current `active_bundle_sha256` and the proposed `bundle_sha256`. A null value represents disabled or inactive dotfiles. Pass the same `--zdotdir` used to install Zsh hooks in a custom directory.

```powershell
$versions = & $ctl --pid 12345 sftp --pane $pane list-dotfile-versions --shell bash | ConvertFrom-Json
$preview = & $ctl --pid 12345 sftp --pane $pane preview-dotfiles-switch $previousBundle --shell bash | ConvertFrom-Json
$preview.result.sftp
# Review the currently active and proposed bundles.
& $ctl --pid 12345 sftp --pane $pane switch-dotfiles $previousBundle --shell bash --review $preview.result.sftp.review
```

Use the same two commands with `disabled` to stop loading managed dotfiles in new shells, or with `automatic` to lift a hold from a restore or disable. Switching only changes the selector. The startup hooks and retained files stay available for the next review. Restoring a version or lifting its hold checks that the retained fragments match their bundle hash and that both startup hooks are installed. A stale token or edited fragment prevents the change. The reply reports `shell`, `home`, `target`, the selected `bundle_sha256` or null, and `changed`.

Direct pipe clients use `{"op":"list-dotfile-versions","shell":"bash"}` to list the versions and `{"op":"switch-dotfiles","shell":"bash","target":{"kind":"disabled"}}` for preview. To target a bundle, provide `"target":{"kind":"bundle","sha256":"SHA256"}`. To lift a hold, use `"target":{"kind":"automatic"}`. Include the returned `"review"` to publish the switch.

Select an active or older version in **Dotfile versions** and choose **Save selected dotfile bundle** to write a new Windows JSON manifest. The manifest contains the verified environment and prompt fragments for the selected shell. Choose that shell when reviewing the saved manifest for another SSH account. The destination must be a new file.

For the profile that opened the connected pane, choose **Review saved dotfiles in this SSH profile** after saving. The profile editor shows the saved digest, verified host-key fingerprint, SFTP home, shell, and optional Zsh startup directory. **Approve dotfiles sync** checks that the manifest still reproduces the saved version. This handoff selects **Pin approved dotfile version** by default. Choose **Save profile changes** to use it on the next connection.

Scripts use `sftp --pane ID export-dotfile-bundle SHA256 LOCAL.json --shell bash|zsh|fish`. The result includes `shell`, `home`, `bundle_sha256`, and the saved `local` path. Direct pipe clients send `"op":"export-dotfile-bundle"` with `shell`, `bundle_sha256`, and an absolute Windows `local` path.

## Sync dotfiles on SSH connect

In **Settings → Edit profile → SSH dotfiles**, choose **Create…** under **Dotfiles bundle** and fill in the fragments you want to manage. Use the shared environment for Bash and Zsh and the separate Fish environment and startup fields for Fish. **Save dotfiles bundle** writes a new local file and selects it in the profile. To change an existing bundle, select it and choose **Revise…**. Save the revision to a new file. Profiles that use the original file continue to use it until you approve and save the revision for those profiles. The two icons on the right open **Roll out to saved profiles** and **Review rollout receipt**. In a narrow editor, hover over each icon for its label.

In either editor, **Import shell fragment** appends a local UTF-8 file to the section you choose, including extensionless files such as `.profile`, `.bashrc`, and `.zshrc`. It accepts a UTF-8 BOM and converts CRLF to LF. Review or edit the combined text before saving. Each combined fragment can be up to 16 KiB.

Use **Add shell setup** to append the bundled Bash, Zsh, or Fish setup after the existing startup fragment. Choose **Directory reporting only** when your prompt already emits semantic markers, or choose **Directory and prompt integration** to enable directory reporting, prompt navigation, command history, and completion alerts. The inserted code stays editable. Selecting another mode for the same shell replaces an intact generated block. Saving writes a new bundle that you can review and approve for SSH sync.

Use `save-dotfiles-bundle` to build the same bundles offline. `--environment-file` imports into the shared Bash and Zsh environment. `--bash-file`, `--zsh-file`, `--fish-environment-file`, and `--fish-file` import into the corresponding fragments. Repeat a file option to append multiple files to that fragment in order. The importer accepts UTF-8 with an optional BOM, normalizes CRLF to LF, and applies the same combined 16 KiB limit as the editor.

Pass `--from-bundle PATH` to start from an existing bundle. Imports append to its selected fragments, and the command preserves untouched fragments. You can also request `--shell bash|zsh|fish --setup directory|full` with or without imports. The CLI inserts or updates that setup block after reading the requested files. With `--output-file PATH` it saves a new file and returns its absolute path. Omit that option to print the bundle JSON. Review the result before approving it for an account.

```powershell
& $ctl save-dotfiles-bundle --environment-file '.\.profile' --bash-file '.\.bashrc' --zsh-file '.\.zshrc' --output-file '.\fleet.json'
& $ctl save-dotfiles-bundle --fish-file '.\config.fish' --shell fish --setup full --from-bundle '.\fleet.json' --output-file '.\fleet-with-fish-setup.json'
```

Use `inspect-dotfiles-bundle BUNDLE` to validate a local bundle and list its available shells and their `bundle_sha256` values in `result.shells`. These are the per-shell digests used for profile pins and retained remote versions. The reply contains no shell fragment text. Add `--shell bash|zsh|fish` to check one shell. With `--sha256 HEX` it exits with code 1 if that shell’s digest differs from the expected value.

```powershell
$before = & $ctl inspect-dotfiles-bundle '.\fleet.json' --shell bash | ConvertFrom-Json
$digest = $before.result.shells[0].bundle_sha256
& $ctl inspect-dotfiles-bundle '.\candidate.json' --shell bash --sha256 $digest
```

Use `compare-dotfiles-bundles BEFORE AFTER` to compare two local bundles. It reports `result.changed` and lists the shells present in either file in `result.shells`. Each entry has a `change` of `added`, `removed`, `changed`, or `unchanged` and the `before_bundle_sha256` and `after_bundle_sha256` values. A null digest means the bundle has no fragments for that shell. `changed_fragments` names the affected roles, `environment` and `prompt`.

The comparison uses the normalized text w11term would install. JSON formatting, CRLF versus LF, and a missing final newline on nonempty text produce the same result. Select one shell with `--shell`. Add `--include-text` to see the exact normalized `before` and `after` text of each changed fragment. A successful comparison exits with code 0 even when it finds changes.

```powershell
$comparison = & $ctl compare-dotfiles-bundles '.\fleet.json' '.\candidate.json' --shell bash | ConvertFrom-Json
$comparison.result.shells
```

## Create bundles from remote files or history

From the full text preview of an SSH file, **Use in dotfiles editor** brings a snapshot into the connected profile's draft. It opens a new bundle draft if there is no editor open for that profile. Choose the first and last lines and use **Append SSH lines** to select the destination fragment. Select lines outside existing w11term startup blocks. Saving creates a local bundle. Using the bundle on login still requires profile approval and saving.

For just command history and directory tracking, open **Settings → Edit profile → SSH dotfiles**. With no bundle selected or approved, select your shell and choose **Set up Bash integration**, **Set up Zsh integration** or **Set up Fish integration**. The button creates a local JSON file under `shell-integration` beside the profiles file. It reuses an identical file, refuses a changed file, and selects **Pin approved dotfile version**. The draft can use a matching SSH connection to fill missing account details. Review the proposed script with **Preview locally**. Creating the preset changes only the local draft and bundle file.

**Review on SSH…** and **Apply reviewed dotfiles** preserve verified managed settings with a built-in starter, including in the full profile editor. Login sync always uploads the selected local bundle. If you approve the starter alone, **Replace settings on login** confirms that the local script will replace the managed environment and prompt for the displayed account once you save the profile and reconnect. To keep your managed settings, choose **Cancel replacement**, review and apply the integration on SSH, then choose **Save installed bundle…** when offered.

You can also start from **Command history → Review script…** on a direct writable SSH login with no dotfile sync. Choose the shell, then **Review Bash startup files…**, **Review Zsh startup files…**, or **Review Fish startup files…**. This uses a separate one-time draft even on a saved login. Reviewing the script this way leaves the clipboard and the current shell alone. If sync is enabled, edit the profile’s bundle instead.

In **SSH setup** on an unsaved connection, choose a shell and select its **Review integration** action. For example, **Review Bash integration…** prepares the local bundle, fills the verified key and SFTP home and opens the startup plan on this login. Choosing a shell alone leaves the disk and server unchanged. To use your own bundle, browse for it first.

With no bundle selected, **Check login shell** suggests the account’s default Bash, Zsh or Fish in either SSH setup or the full profile editor. It appears only with a matching live, writable SSH login. A previous connection test alone cannot run the check. It uses one separate SSH exec channel with a four-second limit and no terminal input. The command asks Linux for the login shell associated with the current user ID. Only a supported shell name or an unsupported result comes back. This can differ from a shell you started by hand. If the host denies exec, lacks `getent` or returns unexpected text, choose the shell manually. Changing the selection cancels any pending suggestion. The check performs no installation or SFTP review.

If an active w11term version already exists for that shell, the built-in action verifies its fragments, keeps the environment and adds or updates just the shell integration block in the prompt. Review shows the resulting version. The local starter file contains only the built-in script. Apply checks both the starter and the remote version again. The shortcut stops if updates are paused, disabled or awaiting sync, if the active files fail verification, or if the hook block is ambiguous or too large. Check **Dotfile versions** or revise the source bundle in the full profile editor.

After **Apply reviewed dotfiles**, **Save installed bundle…** appears when the installed version contains more than the starter. Choose a new Windows JSON file before opening a fresh shell or leaving the review. w11term reads the exact installed version again over SFTP, verifies its contents and refuses to overwrite an existing file. The managed environment and prompt may include secrets in plain text. Choose a private location. Cancelling leaves the starter selected.

The new file is selected and pinned in the current draft. To use it at login, choose **Back to profile**. In compact SSH setup, choose **Show full profile**. Review the file and approve sync separately before saving the profile. Saving the bundle alone leaves sync off.

If another drawer hides a dotfile or tool installation in progress, return to the original setup or profile tab and choose **Resume SSH review**. This brings the same review back so you can see progress or read the result. It does not repeat the installation.

Selecting a manifest manually or using profile sync installs a complete bundle. If another profile already syncs this account, add the same setup to its bundle before reconnecting to keep the change.

For a one-time installation, choose **Review on SSH…** beside the local preview. Choose the bundle and shell first. If the draft matches a verified SSH login, review can fill the missing server key and SFTP home for you. A different key or home blocks the installation. Editing the bundle while the home lookup runs cancels the pending review. The side panel checks the actual startup files on that login over SFTP. You can correct a field and choose **Review on SSH…** again without closing the panel. Changing only a startup directory keeps a checked version pin on the same bundle and shell. Check the account, home and changes, then choose **Apply reviewed dotfiles** to install them for new shells. **Back to profile** closes the review and keeps your edits. Applying sends no terminal input, leaves the running shell alone and does not save or enable profile sync. If an older bundle is already approved for login, update or disable that approval before reconnecting if you want to keep the one-time change.

After a successful Apply, choose **Open fresh SSH shell** to try a new tab on the reviewed login. This requests the account’s default shell and leaves the original pane and unsaved editor open. The tab has no saved profile, automatic reconnect, bundle sync, startup directory override or new profile forwards. If the SSH server refuses another shell, w11term does not fall back to a new login. The server selects the shell and which startup files it reads. Run `echo marker-test` in the new tab to check command history.

After a built-in shell setup, the fresh pane checks its own marker stream. A prompt or a command start alone cannot confirm history. Once a command with a recorded start and readable command text completes, choose **View history**. This reuses any existing history tab for the pane, preserving its search. The check hides in the alternate screen and during scrollback. It does not follow a new login or run a test command for you.

With the **Dotfiles bundle** field empty, **Reuse…** lists saved SSH profiles that use this shell. Pick a profile to select its local file. The editor keeps the destination profile’s home, key, and startup directories. It checks any saved version against the selected fragments and defaults to pinning the reviewed content. The two profiles share a file, and each needs its own approval.

For a custom setup, choose your own bundle and shell in **SSH dotfiles**. When both the key and home are missing, the account lookup appears beside **Approve dotfiles sync**. Fill those fields first, then approve separately. If the account is disconnected and **Remote SFTP home** is blank, choose **Verify SSH account and home** to sign in once and fill the verified host key and home directory. This asks SFTP to resolve its starting directory. It opens no shell and changes no remote files. If you already entered a home and the key is missing, **Verify SSH host key** signs in to fill just the key. It leaves your path unchanged and skips SFTP. If SFTP is unavailable, the verified key is still available and you can enter the home manually. With a matching SSH session in this window, **Use connected SSH account** uses the authenticated server key and asks SFTP for the home directory. It fills empty fields without approving or saving. When the home is already set or only **Test connection** has verified the server, **Use verified host key** fills just the key. To enter it manually, use the destination **Host key** from **More → Terminal → Terminal inspector**. Put that SHA256 value in **Dotfiles host-key fingerprint** below **Remote SFTP home**. This binds startup file changes to the intended server and account. The dotfiles fingerprint field can stay blank when the profile already has that fingerprint pinned. Review the displayed account and host, select **Approve dotfiles sync**, then save the profile. To stop syncing on future connects, select **Disable sync** and save. Use the manual `switch-dotfiles` command to select `disabled` on the server as well.

Setting up both dotfiles and tools on a disconnected profile only requires one account check. In the second section, choose **Reuse verified SSH account** or **Reuse verified SSH account for tools** to fill the blank fields from that check. The result stays in the open draft until you change the connection or run another test. Each bundle still needs its own approval. A regular **Test connection** verifies the SSH login without requesting an SFTP home.

Use **Preview locally** to see the selected shell’s proposed digest and line changes. The preview compares with that shell’s currently approved local bundle when available. For a pinned approval, the old file must still match its pin. If the original cannot be verified, the preview shows the proposed fragments. Once you preview a bundle, approval checks that the selected shell still matches the previewed digest, even if you leave the pin checkbox clear.

## Audit and update saved profiles

Use `audit-dotfiles-profiles` to check all saved SSH profiles offline. It uses the normal profile catalog and resolves bundle paths beside that catalog. Use `--profiles PATH` for a different catalog or `--profile NAME` for one saved SSH profile. Entries in `result.profiles` report `matches-pin`, `pin-mismatch`, `follows-file`, `bundle-error`, `invalid-settings`, `disabled`, or `not-run`. The last status covers durable and RustMUSH profiles, which use their own shell startup. The report checks local files and configuration. The authenticated account, remote home, and startup hooks are checked on the SSH connection.

Add `--candidate BUNDLE` to compare a proposed revision with the local file for each configured direct SSH profile. The candidate comparison identifies equivalent content, changed content, unavailable shells, or a missing current baseline. `candidate.matches_pin` is true or false when the profile has a pin and the candidate supplies its shell. The audit returns digests and metadata and leaves profiles untouched.

```powershell
$audit = & $ctl audit-dotfiles-profiles --candidate '.\fleet-revision.json' | ConvertFrom-Json
$audit.result.profiles | Where-Object status -eq 'pin-mismatch'
```

Use `rollout-dotfiles-profiles` to adopt a reviewed local revision in one or more saved SSH profiles with existing dotfile approval. Select each profile explicitly with `--profile`. The preview lists the previous approval, the candidate digest for that shell, and the pin that would be saved. It preserves the configured shell, account, host key, home, and startup directory. Pinned profiles receive the new digest and profiles that follow the file keep that policy.

```powershell
$rollout = @('rollout-dotfiles-profiles', '--candidate', '.\fleet-revision.json', '--profile', 'East', '--profile', 'West')
$preview = & $ctl @rollout | ConvertFrom-Json
$preview.result.profiles
```

After reviewing the result, repeat the same selection with `--review` and the returned token.

```powershell
& $ctl @rollout --review $preview.result.review
```

Both steps use the normal profile catalog unless you supply `--profiles PATH`. The report identifies each baseline as a matching pinned version, an unpinned file on disk, or unavailable. It includes the digest for a readable baseline. The apply step rechecks the selected approvals, baseline digests, and candidate shell digests and writes all updates in a single catalog replacement. Changes to those inputs require a new preview. Profiles without an existing valid approval and revisions missing any selected shell cannot be applied. The rollout edits the local catalog. Sync runs when a new ordinary SSH session opens with the updated profile.

In the Windows editor, select the revision under **SSH dotfiles** and choose **Roll out to saved profiles**. Check the saved profiles you intend to update. **Review selected rollout profiles** shows their accounts, previous bundle paths and pins, proposed shell digests, and expandable environment and prompt line changes. If the baseline is missing or no longer matches its pin, the review shows the proposed lines. **Apply reviewed rollout** saves that selection with the same stale-input checks as the CLI.

While the Windows rollout result is open, **Review rollback** lists the bundle paths and pins the rollback would restore. **Apply reviewed rollback** restores the batch together. Each selected approval must still match the completed rollout. If a bundle changes after the rollback preview, review it again before confirming.

Choose **Save rollout receipt** in the Windows result to keep a JSON file you can use after closing the editor. The receipt includes the local catalog and bundle paths and the profile names and approval metadata. For a CLI rollout, save the JSON reply from the successful apply for the same purpose.

The Windows editor and CLI authenticate the receipt against the w11term data directory and Windows account that created it. Use that directory and account when reopening the receipt for a new rollback review. Older receipts without authentication and receipts from another data directory or account remain readable as JSON. To restore prior approvals from those receipts, select each original dotfile bundle and its affected profiles, then review and apply a new rollout.

To reopen either receipt in Windows, go to **Settings → Edit profile → SSH dotfiles → Review rollout receipt**. Choose a receipt for the profile catalog the window uses. Review the previous paths, pins, and bundle status, then choose **Apply reviewed rollback** to restore the listed approvals.

`rollback-dotfiles-profiles` accepts either receipt and previews the previous bundle paths and pins for the profiles that rollout changed. It uses the catalog recorded in the reply and rejects the whole batch if any of those approvals have since changed. The preview reports whether each previous bundle is available and whether it matches its saved pin. Rollback restores the prior approvals even if a previous bundle is missing. Login sync checks the restored approval and bundle when a new SSH session opens.

```powershell
# For a Windows rollout, use the saved receipt and skip the first line.
& $ctl @rollout --review $preview.result.review | Set-Content -Encoding utf8 '.\rollout-reply.json'
$rollback = & $ctl rollback-dotfiles-profiles '.\rollout-reply.json' | ConvertFrom-Json
$rollback.result.profiles
```

After reviewing the restored approvals, apply the rollback with its own token.

```powershell
& $ctl rollback-dotfiles-profiles '.\rollout-reply.json' --review $rollback.result.review
```

## Pin an approved version

Select **Pin approved dotfile version** before approving to record the digest of the selected shell's environment and startup fragments. If the local bundle later produces a different digest, login sync skips the update and the SSH shell still opens. Approve and save the revised bundle to update the pin. Clear the checkbox, approve, and save to follow future edits to the local bundle. Existing approvals keep following the file until you pin them.

The same approval can be set in the profile's `dotfiles` object in `profiles.json`. A relative bundle path resolves beside the profile catalog. An optional `bundle_sha256` field stores the pin shown in the editor. Set `zdotdir` for a custom Zsh directory or `fish_config_dir` for a custom Fish directory under the approved home. If you move an existing configuration, review startup hook repair at the new location before resuming automatic updates.

```json
{
  "bundle": "Fleet dotfiles.json",
  "shell": "bash",
  "host": "dev.example.net",
  "user": "operator",
  "port": 22,
  "fingerprint": "SHA256:REPLACE_WITH_VERIFIED_HOST_FINGERPRINT",
  "home": "/home/operator"
}
```

On an ordinary SSH shell launch or reconnect, w11term checks that the verified host, account, port, fingerprint, and SFTP home match this approval. It then reads the local bundle and stages updates before requesting the shell. Sync verifies the currently active files and hooks before replacing their selection. The operation has a ten-second deadline, and a skipped or timed-out sync leaves opening the SSH shell available.

**More → Command reference** shows the dotfile sync outcome for the active SSH connection. Open **Apply SSH dotfiles** for the reason when sync is skipped or unconfirmed. A rollback or disabled selector appears as **Paused by manual selection** on the next login. The `dotfiles-sync` event remains available to scripts. Game sessions, durable attachments, and explicit workspace startup commands use their own startup paths, and the installer explains why login sync was skipped for those sessions.

A reviewed manual switch holds the chosen bundle on later logins, including when you choose `disabled`. Use a fresh manual preview and `apply-dotfiles` with the bundle you want to return to automatic sync.
