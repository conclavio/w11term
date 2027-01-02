# Upload and download with SFTP

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Track transfers](#track-transfers)
- [Replacement policy](#replacement-policy)
- [Copy paths and download files](#copy-paths-and-download-files)
- [Upload folders and files](#upload-folders-and-files)
- [Keyboard actions and atomic uploads](#keyboard-actions-and-atomic-uploads)

## Track transfers

Enable **Preserve modification times** in the SFTP drawer to keep the server’s reported modification times on downloaded files and folders. This covers search results, batches, and verified or resumed downloads. Entries without a reported time keep their local write time. Scripts can select the same behavior with `--preserve-mtime`. [SFTP control commands](../control/sftp.md#run-sftp-operations)

If a drawer transfer finishes while another pane is active or the drawer is closed, the **Attention inbox** gets one result for the transfer or batch. Select the result to open the originating pane’s SFTP drawer.

Open **SFTP transfers** from the More menu or command palette to see active drawer uploads and downloads across the current window. The tab shows the current item and byte progress for each transfer. Cancel a transfer from the list or use **Open SFTP drawer** to visit its pane.

**Recent transfers** keeps the last 20 results in that window, newest first. Each result shows its outcome and the original transfer message. Closing an SSH pane keeps its recent results, including any Explorer action for a saved file or folder. Closing the window clears this history.

Expand **Transfer item details** to see what happened to each attempted upload or download at the top level. The details show selectable Windows and remote paths, the item outcome, and any byte count reported by the transfer. A folder is one item. Large batches show the first 64 completed items and always include the item that stopped the batch, if any. The report counts any remaining items that never started.

For a completed item, **Show remote entry** returns to the originating pane and selects its current path in the SFTP drawer while the original pane and SSH connection are available. **Show in File Explorer** beside a completed batch download selects that exact saved item. **Open download folder** still opens the batch’s destination folder.

If a transfer stops, expand its details. **Show remote source** selects the download source. **Inspect destination folder** opens the parent of an attempted upload so you can check for a missing or partial file. Neither action retries a transfer. These shortcuts require an absolute remote path, the original SSH connection and an idle SFTP drawer.

Choose **Save as JSON…** beside **Recent transfers** to save the current window’s displayed results, newest first. The versioned report includes transfer IDs and finish times, SSH accounts and addresses, Windows and remote paths, outcomes, saved download locations, and the available item details. It captures the history when you choose Save and remains readable after the panes close.

Scripts can list, cancel, and wait for drawer transfers with `w11term-cli sftp list-transfers`, `cancel-transfer`, and `wait-transfer`. [SFTP control commands](../control/sftp.md#control-drawer-transfers)

After a file or folder is saved, choose **Show download in File Explorer** in the drawer or beside its inbox result to select it. Use **Open download folder** for a batch that saved at least one item. Each inbox result keeps its own destination so you can find earlier downloads.

For a saved SSH profile, open **More folder actions → Default download folder → Choose default download folder…** and select a folder on a local Windows drive. File, directory, and marked-item download dialogs for that profile open in the chosen folder, including downloads from search results. You still choose the destination for every transfer. Select **Use Windows default folder** to clear the preference. Windows also uses its usual starting folder if the saved folder is unavailable.

Use **More folder actions → Default upload folder** to choose a separate starting point for file and folder upload pickers. Pick the source items in each dialog. Each submenu can open its saved folder in File Explorer, and **Use Windows default upload folder** clears the upload preference.

## Replacement policy

**Replace existing files** starts off. Downloads publish the local destination after the transfer completes. An interrupted upload can leave a partial file on the server, and the drawer reports that outcome. A new SSH connection clears the previous directory and overwrite choice.

## Copy paths and download files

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

## Upload folders and files

Copy files or folders in Explorer. Choose the remote destination in one of two ways.

- For the current SSH prompt, open the command palette and choose **Upload copied items to SSH shell directory…**. This requires a directory reported by the active SSH shell (OSC 7). If the path resolves elsewhere, open that folder in SSH Files and check the destination there.
- For a different folder, open it in **SSH Files** and choose **More folder actions → Upload copied items…**.

Check the account, remote directory and every Windows path before choosing **Upload copied items**. The review keeps the path list even if you copy something else. It reads the files at upload time. Folders include their contents. This action never removes the originals or replaces existing files, even if **Replace existing files** is on. A collision stops the queue and leaves earlier uploads in place.

Choose up to 64 items with distinct names on Windows drive paths. For network shares, use the file picker. Pasting in the SSH terminal itself still handles only text.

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

## Keyboard actions and atomic uploads

When a file row or drawer control has keyboard focus, use the keyboard to operate that control. For example, press **Space** on a file row to select it. Click the terminal pane, or choose **Done** in the filename filter, to resume typing into the shell while the drawer stays open.

Choose **Go to folder…** to enter a remote directory directly. An absolute path such as `/var/log` works even if the starting directory could not be listed. Relative paths start in the displayed directory. The SFTP server resolves `.`, `..` and symbolic links. Enter spaces, quotes and dollar signs literally. If the folder cannot be opened, the drawer keeps the previous listing and selection.

Use **Back** and **Forward** to revisit folders opened in the current SSH pane, including folders visited while following the shell. For example, after jumping from a project to `/var/log`, choose **Back** to return to the project. Opening a different folder from there starts a new history branch. Refreshing the listing or trying a path the server cannot open preserves your place. Reconnecting starts a fresh history.

Choose **Find visited SFTP folder…** in the command palette to search up to 32 distinct folders you’ve opened in the current SSH pane. Try `^/srv/ bldout !archive` to match a folder such as `build-output`. The list keeps visits from earlier Back and Forward branches and puts the newer visit first when matches tie. Enter opens the folder on the same SSH connection, even when the drawer is closed. Reconnecting clears the list.

With a saved SSH profile, select a visited folder and press **Ctrl+Enter** or click the star to add or remove its bookmark. **Bookmarked** appears beside saved paths. Your filter, selected path and current listing stay in place. In **Find SFTP bookmark…**, the same shortcut removes the selected bookmark.

Choose **Cancel transfer** to stop the current upload or download and skip the rest of that batch. The drawer waits for the server to acknowledge an in-flight request. A cancelled download leaves an existing local file intact. A cancelled direct upload can leave a partial file once it opens its final destination. The drawer reports the remote path and acknowledged byte count. The SSH shell and subsequent transfers remain available.

Enable **Upload files atomically** before selecting or dropping regular files to stage them next to their remote destinations. Each file is published after all writes and the close are acknowledged. Replacing an existing regular file also requires **Replace existing files** and the server's OpenSSH atomic rename extension. New files start with private permissions. Replacements keep reported ownership and ordinary mode bits, and get a new inode. After a connection loss, the reported temporary path may still exist. If the rename was already sent, refresh to check the destination before retrying.

Choose **Filter filenames…** and type part of a name to search the entire directory listing, including later pages. Matching ignores case and treats punctuation literally. Filtering uses the listing already in memory. **Done** returns keyboard input to the terminal and keeps the results visible. **Clear filter** brings back all entries. Refresh keeps your filter in the current directory, and opening another directory starts with its full listing.

Check **Fuzzy search** to use palette-style operators in that listing. Try `bld .log$ !old` to find build logs and exclude old files. Results follow the current folder sort. Choose **?** for examples. Refresh keeps the search mode, and a different directory starts in literal mode.
