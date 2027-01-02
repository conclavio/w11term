# Browse, search and organize remote files

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Open the SFTP drawer](#open-the-sftp-drawer)
- [Bookmarks and shell directories](#bookmarks-and-shell-directories)
- [Search and filter files](#search-and-filter-files)
- [Rename and copy entries](#rename-and-copy-entries)
- [Properties, permissions and checksums](#properties-permissions-and-checksums)

## Open the SFTP drawer

In **Settings → Keyboard**, assign a shortcut to **SFTP files** to show or hide the drawer from a connected SSH terminal. It starts unassigned. The shortcut leaves active transfers and dialogs alone. **Open files here** is a separate command that navigates to the shell’s current directory.

You can jump here from terminal output. Hold **Ctrl** and click an underlined SSH path to select it, or click a diagnostic like `src/worker.rs:42` to preview the indicated line. [Keyboard hints and links](controls.md#keyboard-hints-and-links) also work with quoted paths and soft wraps.

On an SSH pane, open **SFTP files** from the title bar or **More → Panes**. The drawer keeps Back, Forward, Up, Refresh, Find, Upload, and Download available above the file list. Select a directory and choose **Open folder**, or select a file and choose **Download…**. **More folder actions** opens bookmarks, folder creation and upload, and folder reports. You can also drag files and folders together from Explorer onto the drawer to upload them into the displayed directory. The footer shows confirmed bytes and cancellation during a transfer. Transfers stay attached to the originating pane when you switch tabs.

Select a row and open **Selected entry actions** beside Download for commands such as Properties, Preview, Rename, and Delete. File type and the current selection determine which commands are available. The Open folder button sits beside the path.

**Back** and **Forward** reload the remote folder and restore that visit’s filename filter, fuzzy mode and page. You can also use the mouse Back and Forward buttons while browsing folders. Files follows the selected name to its new page if the entry still has the same type. If it disappeared or changed type, nothing is selected. A fresh visit to another folder starts unfiltered. Bulk transfer marks stay with the original listing. Reconnecting clears this history.

**Refresh** keeps your place in the current folder. If the selected item disappears, Files stays on the nearest available page. **Up** selects the directory you just left in its parent, so you can see its neighbors or open it again.

Click the path above the list to jump directly to a parent folder. From `/srv/app/logs`, choosing **Up 2 · /srv** selects `app/` in `/srv`. One **Back** returns to the previous folder, filter and selection. The menu shows the nearest 12 parents and always includes the root of an absolute path.

The same menu lets you jump several visits **Back** or **Forward** without opening the folders in between. Look for the filter and page beside each path to distinguish two visits to the same folder. The arrows still reach the visits you skipped. Opening a new folder replaces the forward history.

For a shell command, click the path and choose **Copy for shell → Current folder** or **Selected entry**. Paste the result as one argument in a POSIX shell. Spaces, apostrophes, wildcards and dollar signs stay literal. Files refuses shell copies containing invisible or control characters. Nothing is sent to the terminal. **Copy directory path** and **Copy selected path** still give you the plain path for other uses.

In **Select entries…** mode, **Copy for shell → Marked entries** copies one argument per mark in listing order, including marks on other pages and outside the current filter. Check the count in the menu before copying. If any path is unsafe to paste or the result would exceed 1 MiB, the clipboard stays unchanged.

To build a command without using the clipboard, open the path menu in an SSH shell and choose **Command draft**. Append the current folder, selected entry, or marked entries. The [composer](controls.md#compose-a-command) opens with one quoted argument per path. If the draft was empty, it starts with `ls -ld --` so you can inspect the entries or edit the command. Press **Esc** to keep the draft and add more paths from another folder on the same connection.

Appending works with simple commands such as `stat --` or `grep -n 'missing file'`. For a pipeline, substitution, or unfinished quote, use **Copy for shell** and place the arguments yourself. If the selection changes or the line would exceed 4,096 UTF-8 bytes, the draft stays intact. Nothing reaches the terminal until you choose **Insert**.

The **Sort files** dropdown below the list shows the current sort. Expand **File options** for shell-directory following, overwrite, and timestamp or atomic upload preferences. The collapsed header shows when following or overwriting is on.

Choose **More folder actions → Filesystem space…** to check the filesystem containing the displayed remote folder. The report shows total and used capacity, space available to unprivileged users, any reserved free space, and the server’s read-only flag when set. **Refresh space** reads a new snapshot over the same SSH connection. The server must support the OpenSSH `statvfs` extension. [OpenSSH filesystem statistics](https://github.com/openssh/openssh-portable/blob/V_10_2_P1/PROTOCOL#L2206-L2262)

If creating a file fails despite free space, check **Inodes available to unprivileged users**. New files and directories need inodes. The report shows available, used and total counts, plus any reserved inodes. A zero available count triggers a warning. **Inode counts unavailable** means the server supplied no usable inode limit or returned inconsistent counts. The byte totals remain available.

Choose **More folder actions → Folder contents…** to total the reported lengths of regular files in the displayed folder and its subfolders. The scan reads SFTP metadata and skips symbolic links. Sparse files count by their logical length, and each hard-linked name counts separately. The scan reports missing sizes and unreadable folders, and labels the total partial if it skips unmeasurable entries or reaches the existing scan bounds of 128 folders, 16,384 entries, or 24 nested levels. **Stop scan** keeps the partial totals, and **Measure again** starts a fresh scan.

**Largest files measured** lists up to ten regular files from the entire scan, largest first. Each row shows the path relative to the folder you measured and the file’s logical size. Equal sizes sort by path. A partial scan ranks only the files it measured.

Choose the folder icon **Show in drawer** to select a file in its containing folder. w11term checks the folder and file type again before navigating. If the path no longer leads to a regular file, the report stays open so you can **Measure again**. When you open a subfolder this way, **Back** returns to the folder you measured.

Choose **Select entries…** to mark files or folders across pages, sorts, and filters. **Mark all matches** adds every file and folder that matches the current filter across all pages. The drawer shows how many existing marks are outside the filter. **Clear marks** clears the whole selection. **Download marked** saves the selected entries to a local folder. An existing destination, transfer error, or cancellation stops the batch and keeps items already saved. **Move marked entries…** moves them to another folder on the same SSH connection. The drawer refreshes the source listing and keeps untouched entries marked. Use **Stop after current move** to skip the remaining queued moves.

## Bookmarks and shell directories

Choose **More → Panes → Current directory → Open files here** to open the drawer at the directory the focused SSH shell reported. For example, the OSC 7 URI `file://server.example/home/me/my%20project` opens `/home/me/my project` on that pane’s connection. The URI must specify an absolute path and either the pane’s SSH host or an empty host. With iTerm2 shell integration, the paired report supplies the absolute path as literal text. An absent, invalid or foreign-host report opens the usual SFTP working directory.

You can also right-click an SSH tab or a pane in the expanded tab sidebar and choose **Open files here**. This shortcut appears only for a valid reported folder. It selects that pane and visits the folder once. A stale menu cannot open a replacement connection’s home directory.

To keep a remote directory for another session, open it in the SFTP drawer and choose **Bookmarks… → Bookmark this folder**. Select its path to reopen it over the current SSH connection, or choose **Remove** beside the path. Bookmarks belong to the saved profile, SSH account, host, port and verified host key. If a bookmarked directory has moved, the drawer shows the error and keeps the previous listing.

From a connected SSH profile, choose **Find SFTP bookmark…** in the command palette to search those folders. Try `^/srv/ bldout !archive` to find a folder such as `build-output` under `/srv` and exclude archive paths. The search uses local bookmarks. Enter opens the selected folder in SFTP, including when the drawer is closed. Press **F1** for syntax help or **Esc** to return to the current pane.

In **Find SFTP bookmark…** or **Find visited SFTP folder…**, press **Shift+Enter** for a new shell tab in the selected folder, **Alt+Right** to split right or **Alt+Down** to split below. These actions require a direct SSH shell and reuse its authenticated connection. They leave the SFTP listing and browsing history alone. The server must allow SSH exec and expose the same folder in the shell.

On a direct SSH shell, **Open shell here** opens a right-hand split in the directory displayed by the SFTP drawer. You can browse to a folder or reopen a bookmark even when the running shell does not report its working directory. The new shell reuses the authenticated SSH connection, and the original pane keeps its running program and file selection. The server must allow SSH exec and expose the selected path to the shell.

For other layouts, choose **More folder actions → Shell in this folder** and select **New tab**, **Split right** or **Split below**. Each uses the current login and the folder shown in the drawer. When the login matches a saved profile, **Save Windows shortcut…** in the same submenu creates a `.lnk` for that folder. Opening the link starts a fresh SSH login.

In the same submenu, **Duplicate profile…** opens a copy of the matching SSH profile with the listed folder as its starting directory. This works even when the remote shell doesn't report its current directory. You can review the copy or cancel before saving.

Check **Follow shell directory** under **File options** to track later directory changes from that shell. The drawer waits for active transfers and file pickers to finish, then reads the latest reported directory when visible. It ignores invalid and foreign-host reports. Opening a folder manually or revealing a file turns following off for that pane.

## Search and filter files

Use the pin icon beside a regular file up to 32 MiB to [copy it into another SSH pane](#rename-and-copy-entries) without leaving the search results. The full path identifies the pinned file when names repeat. Select its pin again to clear it. The icon is hidden while marking multiple results.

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

After revealing a match or following a link from its Properties, use the window’s **Back** arrow to return to the same query and results page without rescanning. If you browsed further, Back first retraces those folders. **Back to search results** jumps straight to the results. The arrows inside Files still browse folder history. **Find files…** starts a new search from the current folder. Closing the drawer or reconnecting ends the saved search.

The filename field takes keyboard focus when search opens or you return to the results. With that field focused, **Enter** starts the search and **Escape** returns to the file listing.

Use **Search result type** to find only files, folders, or symbolic links. Choose a type and leave the filename field empty to match any name of that type. Only matching entries count toward the 200-result limit. A file search still descends into real subfolders.

Choose **Properties…** beside a search result to inspect its current metadata without leaving the results. For regular files, you can also calculate or copy the SHA-256 digest and use it for a verified download.

Choose **Preview text…** on a regular file to read its UTF-8 contents, or choose **Edit** in the preview to make an explicit save. **Resume draft** is available from the results if you close the editor with a draft.

Choose **Rename…** beside a file, folder, or symbolic link. The dialog shows the exact source path and renames it within the same remote folder. The search refreshes after success, so the renamed entry appears if its new name still matches.

Choose **Delete…** beside a result and confirm its SSH destination, type, and full remote path. Only files, symbolic links, and empty folders can be deleted. Deleting a link leaves its target intact. After the server confirms deletion, w11term refreshes the current search and keeps marks on unrelated results.

Choose **Shell in containing folder** to open a right split on the same authenticated SSH connection with that folder as its working directory. The search stays open in the source pane.

Choose **Copy path** beside a search result for its absolute remote path, or **Copy all paths** for one path per line from every retained results page. Paths are plain text and keep their spaces, Unicode, and literal names. Copy paths containing line breaks individually.

On a direct SSH connection, use the pencil beside **Copy path** to add one result to the [command draft](controls.md#compose-a-command). The pencil beside **Copy all paths** or **Copy filtered paths** adds every matching path across pages. In selection mode the pencil beside **Download marked** uses all marks, including those outside the current filter. Check the count before adding them.

The editor quotes each path separately in the current sort order. An empty draft starts with `ls -ld --`. Press **Esc** to return to the same results, filter and marks. If a path is unsafe or the complete line exceeds 4,096 UTF-8 bytes, the original draft stays intact. No clipboard or shell input is involved.

Use **Filter cached results** to search by fuzzy filename or narrow by a relative path such as `^logs/`. It searches every returned page without accessing the server. **Copy filtered paths** and **Mark filtered results** apply to the visible matches across pages. Previously marked results stay selected, and the view counts marks outside the filter. **Clear result filter** restores the full results.

Choose **Select results…** to mark files and folders from any results page. **Mark all results** adds every file or folder returned by the current search. **Clear marks** clears the selection without closing the results. **Download marked** asks for a new local folder name and keeps the paths relative to the search root. A marked folder includes its subtree, including any separately marked descendants. The new folder appears after the download completes. Cancellation or a transfer error discards the staged download.

**Move marked results…** reviews the selected paths and moves them to one folder on the same SSH connection. All entries keep their names. Unmark descendants of a marked folder and move entries with the same name in separate batches. While moves are queued, choose **Stop after current move** to let the active request finish and skip the rest. The batch also stops after the first failure. It reports the number of confirmed moves and refreshes the search. Confirmed entries stay moved. Entries still at their original paths keep their marks after a successful refresh.

In **Sort files**, choose **Newest first** to find a recent log or capture, or **Largest first** to find the largest regular files. Folders stay first. **Newest first** uses the reported modification time within each group. **Largest first** keeps folders alphabetical and puts files with a reported byte count ahead of other entries. **Sort by name** restores alphabetical order. Changing the sort uses the cached listing and keeps the selected filename in view, including when it moves to another page. Each pane starts with name sorting and keeps its own choice.

The list shows regular-file size and the server-reported modification time in the Windows time zone, using the offset that applies on the date of the file timestamp. In a narrow drawer, the details move below the name. An empty file shows **0 B**, and a dash marks unavailable metadata. Use **Refresh** to update the cached values after a transfer or a change on the server.

Choose **New folder** and enter a name to create a directory under the displayed remote path. After the server confirms creation, the drawer refreshes and selects the new folder. If the name already exists, the drawer shows the server’s error. **Replace existing files** applies to file transfers.

## Rename and copy entries

To copy a file between SSH sessions, select a regular file up to 32 MiB in **Files** and choose **Pin file for copy**. In the same window, switch to the destination pane or tab, open the target folder and choose **More folder actions → Copy pinned file here…**. Check both SSH accounts, fingerprints, paths and the size, then select **Copy file**. You can reuse the pin for another destination or choose **Clear pinned file**.

Keep the original SSH pane connected. Pinning remembers the path, size and available modification time. A file with the same size and timestamp can still change. Only after confirmation does w11term read the current bytes over SFTP, relay them through memory on this PC and request a private file with the original name. An existing entry stops the copy. **Stop copy** requests cancellation. If the final rename already completed the copy remains. Check the destination before retrying an interrupted transfer.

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

## Properties, permissions and checksums

Choose **Properties…** on a file, folder or symbolic link to read its current metadata. The dialog shows the remote path, entry type, size in bytes, octal permissions, numeric owner and group, and modification and access times in the Windows time zone. Unreported fields are marked **Not reported**. For a symbolic link, the dialog shows the link’s own attributes and asks the server for its target path. This also works for a dangling link.

Choose **Open link target** in a symbolic link’s Properties to let the SFTP server resolve it. A directory opens in the drawer. A regular file is selected in its containing folder. If the server cannot resolve the link or list the destination, the drawer keeps the link’s Properties open and shows the error. If opening the target changes folders, **Back** returns to the source folder. **Back to search results** restores the search if you opened Properties from a result. [SFTP path resolution](https://datatracker.ietf.org/doc/html/draft-ietf-secsh-filexfer-02#section-6.11)

Choose **Edit permissions…** in the Properties of a regular file or directory with a reported mode. Enter three or four octal digits and choose **Apply permissions**. Three digits are equivalent to a leading zero. The drawer rechecks the entry’s type, mode and ownership on the same SSH connection, sends only the new mode, and shows the resulting mode reported by the server. This edit applies to the selected entry. The server’s permissions policy still applies.

w11term uses OpenSSH’s `lsetstat` extension when available to avoid following the final symbolic link. Other servers use SFTP v3 `SETSTAT`, which addresses the entry by path after the recheck. If the acknowledgement is lost, reopen Properties to check the remote mode. [OpenSSH protocol](https://github.com/openssh/openssh-portable/blob/V_10_2_P1/PROTOCOL#L2304-L2324) · [SFTP v3 attributes](https://datatracker.ietf.org/doc/html/draft-ietf-secsh-filexfer-02#section-6.9)

In a regular file’s properties, choose **Calculate SHA-256** and then **Copy SHA-256**. w11term reads the file over the existing SFTP channel and hashes it locally without saving a copy. Close the calculation to cancel. The digest describes the bytes read and covers the whole file. Reported size or modification-time changes during the read cause an error. **Compare with local file…** shows whether a local file matches the displayed digest and requires no second SFTP read. Choose **Use for verified download** to prefill that digest and optionally enable **Resume interrupted download** before choosing a destination.

See also [SFTP operations and transfers](../control/sftp.md).
