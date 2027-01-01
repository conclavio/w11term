# Distribute and verify files across hosts

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Upload and compare files](#upload-and-compare-files)
- [Compare with a template](#compare-with-a-template)
- [Automate deployment checks](#automate-deployment-checks)
- [Download files and export variables](#download-files-and-export-variables)

## Upload and compare files

Choose **Roster actions → Upload files…** to send local files by SFTP to the checked hosts shown in the roster. For one file, enter the full remote path, including the filename. For several files, enter an existing absolute remote directory. Each file keeps its local name, and the group reports an outcome for each host and file. Existing files are kept, and a collision leaves other files eligible to upload. Review the recipients and choose **Upload to _n_ hosts**. A host that reconnects during review needs a fresh review. The group offers cancellation while uploads are active.

After a mixed upload, choose **Select fully uploaded hosts** to prepare a follow-up for just the hosts that received every file. A host with even one failed, skipped or cancelled file stays out. The command draft is unchanged and nothing runs automatically. The action checks that each recipient is still checked, shown and on its original SSH login. **Restore draft** brings back the original filter and selection, including hidden hosts.

Choose **Roster actions → Compare file…** to check the same absolute path on 2 to 64 checked, visible SSH panes. Review the hosts and choose **Compare on … hosts**. w11term reads up to four hosts at once over SFTP, groups identical UTF-8 files by their exact bytes and shows each host's version and file size. The limit is 256 KiB per regular file. Line endings count. Missing files, unreadable files and replaced connections are listed separately. **Compare again** reads the same path on the reviewed connections. Return to the roster to include a reconnected host. No shell input or local file copies are needed.

For binaries or larger files, select **Compare by SHA-256** before starting. w11term streams each regular file through the existing SFTP channel and calculates its SHA-256 locally, up to 64 MiB per host. Review the total transfer limit before starting. Results group files by size and full digest. You can select the digest text, change the reference host and filter the results. **Compare again** keeps the first digest beside the new one on changed hosts. The hash report retains no file contents.

Choose the folder icon **Show in SSH Files** beside a readable result to select the current file on that host. This lists its directory over the original SSH login. The remote file may have changed since the check. Return to the host group tab to keep working with the same filter and snapshots, or choose **Compare again** to refresh them.

For two different versions up to 256 KiB each, select **Reference host** and **Compare with**, then choose **Read text differences**. w11term reads only those two files again over SFTP. The viewer opens when both files are UTF-8 and their sizes and SHA-256 digests still match the report. If a file changed, the original results stay visible. Choose **Compare again** to refresh them.

To check a deployment against a known build, paste its 64-digit checksum into **Expected SHA-256** in the results or choose **Choose local file…**. w11term hashes that Windows file once. Changing the expectation checks the captured digests without another SFTP read. The summary and filter separate matches, mismatches and unavailable files. **Compare again** keeps the same expected digest even if the Windows file changes. Pick it again to capture a new digest, or clear the field to return to comparing hosts.

When each host has its own configuration, choose **Compare with saved report…** in the text or SHA-256 results menu. Pick a trusted JSON report from the UI or `ssh-group-file-snapshot`. The remote path and set of SSH addresses must match exactly, with one pane per address. Pane numbers and tab order can change. w11term compares each host with its latest saved size and SHA-256 and displays the saved time in your local time zone.

In a text comparison, filter to **Changed since saved report** and choose **View saved change** to inspect the changed lines. The report contains only fingerprints. The viewer can show the old version when its size and SHA-256 match text already captured in the first check, current check or local reference. When no text matches, the row explains why the old version is unavailable. This lookup never opens a file or contacts a server.

**Changed since saved report** shows confirmed differences. **Unverified against saved report** shows hosts missing either reading. Loading or clearing the baseline uses the files already captured. **Compare again** keeps the baseline alongside the first reading and any expected digest. **Clear saved baseline** removes that comparison. Saving the current report leaves the imported baseline out, so keep both JSON files to repeat the review.

## Compare with a template

For a local configuration template, choose **Compare with local text file…** from the results dropdown after a text comparison. Select a UTF-8 file up to 256 KiB. **Different from local file** shows just the mismatched hosts, even when every server has the same configuration. Choose a host in **Compare with** and use **View differences** to see the local file on the left and the host’s file on the right. Both are captured copies. Line endings and a UTF-8 byte order mark count.

**Compare again** refreshes the remote files and keeps the same local copy. Choose the template again to load local edits. **Clear local reference** restores the host pair. The full JSON report includes the expected SHA-256 and match results and omits the template name and contents. A reopenable `.w11diff` includes both texts and their labels.

When text versions differ, choose **Reference host** and **Compare with**, then **View differences**. The first two distinct versions are selected initially. Switching the reference to the other selected host reverses the comparison. The viewer uses the captured files, even if a server has changed since the check. You can filter the changed lines, inspect surrounding text, save the full differences or save the two complete files in a reopenable `.w11diff`. Treat that archive as sensitive if either file contains secrets.

After **Compare again**, the version numbers describe the latest files. Each row also shows what changed on that host since the first check. Choose **View change** to compare that host's first and latest file, even after all the hosts agree. Cancelling a refresh keeps the previous report. **Back to host group** clears the captured files from this view.

Use the dropdown beside the summary to show only readable files that differ from the reference, hosts that changed since the first check (including lost or recovered access), or unavailable hosts. Switching the reference updates the list immediately. The filter only changes the rows you see. The summary and **Compare again** still cover all reviewed hosts.

To follow up on a subset, filter the comparison and choose **Select only these … hosts**. Only those panes stay checked. This also clears checks hidden by the original roster filter. The command draft stays in place and nothing is sent. If one of the chosen connections has changed, w11term keeps the selection intact and explains why. Before submitting, **Restore draft** returns to the saved draft, filter and checks.

From the results dropdown, choose **Save full report as JSON…** to record every reviewed host, including rows hidden by a results filter. The file contains the remote path, pane names and addresses, reviewed connection generations, file sizes, SHA-256 digests, version numbers and availability. Text comparisons include the digest of the exact captured UTF-8 bytes. Repeated checks include first and current fingerprints, completion times in the client's time zone and per-host changes. An expected digest, if set, is included with the match result for each readable host. The export omits file contents, raw server errors and the local comparison file path. Treat host details and digests as sensitive.

## Automate deployment checks

Capture the same SHA-256 report from a running window with `ssh-group-file-snapshot`. It reads the checked, shown hosts even when another tab is active. [Capture options and limits](../control/group-files.md#capture-one-file-across-an-ssh-group)

For a one-step check, run `w11term-cli --pid 12345 check-live-ssh-group-files --window 1 --tab 9 --path /opt/app --local-file .\build\app`. It returns the same verdict and exit codes without creating a snapshot on disk. Both the local build and its file path stay on the client.

Check the saved JSON offline with `w11term-cli check-ssh-group-files`. For example, a deployment job can require two specific hosts and compare every captured file with a Windows build.

```powershell
w11term-cli --pid 12345 ssh-group-file-snapshot --window 1 --tab 9 --path /opt/app --output-file .\ssh-group-files.json
w11term-cli check-ssh-group-files .\ssh-group-files.json --require-path /opt/app --require-address ops@east:22 --require-address ops@west:22 --local-file .\build\app
```

Use `--expected-sha256 HEX` or `--local-file PATH` to supply an independent expectation. Without an explicit expectation or baseline, the offline checker uses the recorded digest when present, or requires every readable file to agree. Repeat `--require-address` to check for specific hosts. Add `--exact-roster` to require exactly those hosts, one pane per address. The live checker verifies this before reading remote files. `--require-unchanged` also requires a readable first capture for each host and checks it against the latest. `--output-file PATH` writes the verdict to a new JSON file.

Use `--baseline prior.json` on either file checker for hosts with intentionally different configurations. Each host must match its own saved file. The live checker requires the exact saved SSH addresses before reading any remote files. [Compare with per-host baselines](../control/group-files.md#check-files-against-a-per-host-baseline)

For a rolling deployment, add `--attempts 6 --interval 10` to a live check with a complete baseline or an exact roster and a known build. The CLI stops at the first complete match and reports each attempt in one verdict. [Wait for a rollout](../control/group-files.md#wait-for-a-rollout)

Exit 0 means every required check passed. Exit 2 means a difference was found, even if some hosts were unavailable. Exit 1 covers malformed input, a different remote path, or incomplete evidence without a confirmed difference. Inspect `complete` and `missing_addresses` in the verdict for coverage. The offline checker reads only the report and any explicitly chosen local file. It checks internal consistency and cannot authenticate a report or confirm the current state of a server.

## Download files and export variables

Choose **Roster actions → Download files…** to collect files from the checked hosts shown in the roster. Enter one absolute remote file path per line, pick a local parent folder, and review the hosts. w11term skips blank lines and repeated paths. It creates a new `ssh-group-download-*` folder and names each completed file by pane ID and, for a batch of several paths, the path's position among the distinct entries. It includes the original filename where Windows permits it. The report shows each host and remote file, its status, and the local filename if it downloaded. Cancelling discards incomplete downloads and keeps completed files.

Choose **Roster actions → Export group variables…** to set Polysh-compatible environment variables in the checked, shown SSH shells. Review the command for each host and choose POSIX shell or Fish syntax. `POLYSH_NR_SHELLS` is the reviewed host count, `POLYSH_RANK` starts at zero in roster order, `POLYSH_NAME` is the SSH hostname, and `POLYSH_DISPLAY_NAME` is the roster label. Each host needs a fresh prompt. If the reviewed prompts or recipients change, review again. The variables are available to later commands in the same shell and need to be exported again after reconnecting to a fresh shell. [Polysh control commands](https://github.com/innogames/polysh#control-commands)
