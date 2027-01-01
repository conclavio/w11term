# Compare SFTP files and deployments

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Compare files](#compare-files)
- [Compare folders](#compare-folders)
- [Check deployments across hosts](#check-deployments-across-hosts)

## Compare files

To check a deployment while a file is open, choose the circular arrow (**Check for changes**) in its text or Markdown preview. w11term reads the same path once over SFTP and compares the whole file with the captured version, even when Find is showing an excerpt. **Compare again** keeps that original version as the reference. **Return to preview** shows the latest successful read. If the first read fails, the old preview and Find selection stay available for retry. Neither action changes your pane or window reference.

When the file has changed, choose **Since last read** to check for the next change. For example, after comparing an initial configuration with a deployment, you can compare that deployment with a hotfix. A successful read makes the deployment the new baseline for **Compare again**. A failed read keeps the previous comparison and its baseline intact. This action is only available for **Check for changes**.

Choose **Local diff…** above a text preview to see changed lines with their original remote and local line numbers. The comparison includes line endings, final newlines and UTF-8 byte order marks. It compares a local UTF-8 file up to 256 KiB with the remote snapshot already displayed. Choose **Return to preview** to go back to the remote file.

To compare two remote text files, open the first preview and choose **Set** in the **Pane reference** row. Browse to the second file and choose **Compare selected with reference…**, or use **Compare with reference…** in the search results. The view shows both paths and uses the captured reference text. The reference belongs to the SSH pane and expires when it reconnects. Use **Clear comparison reference** when you’re done.

To compare files across SSH panes, choose **Set** in the first preview’s **Window reference** row. Open a preview in another SSH pane in the same window and choose **Compare** beside the window reference. The diff identifies both SSH destinations and paths. The window reference keeps the captured text after the source pane closes, until you replace or clear it.

To check the same configuration on another server, open the command palette in the target SSH pane and choose **Compare SFTP file with window reference…**. Review both SSH destinations and the suggested remote path. Change it if the file lives elsewhere, then choose **Compare files**. The target file is read only after confirmation. The source stays as captured, even if its pane has closed.

When a window reference is pinned, **Compare with window reference…** is also available for a selected file and in file search results. It reads the selected file and opens the diff directly. The Files drawer shows the pinned destination and path and lets you clear the reference.

To adapt a working configuration, choose **Edit copy** when the files differ. The editor opens the captured reference, local file or earlier baseline as an unsaved draft for the current remote path. It includes the whole file, even lines hidden by filters. Check the source and destination, make your edits, then choose **Save**. If the target has changed since the comparison, the editor keeps your draft and leaves the remote changes intact. Finish or discard an existing draft first. Offline comparisons are read-only.

After a deployment, choose **Compare again** in a pane or window reference diff. Only the current file is read again. The reference stays as captured. **Return to preview** shows the last successfully read version. If a refresh fails, the previous comparison stays visible with an explanation.

File preview diffs, saved comparisons, and the **Compare text** view in folder reports show up to 256 changed lines per page. Use the arrows beside the range to move one page, or **First** and **Last** to jump to either end.

**Filter changed lines** searches the complete text of added and removed lines across all pages. Matching is literal and case-insensitive. Clear the field to return to your earlier position. **Compare again** reapplies the filter to the new comparison. Reports and saved comparisons always include the full result.

With the filter focused, **Enter** opens the first change on the current page and **Shift+Enter** opens the last. Press them again to step forward or backward through the matching changes. Navigation stops at the ends.

**Show context** starts at the first change on the current page. Step through changes across page boundaries to see the full selected line, its original number, and up to two neighboring lines on each side from the corresponding snapshot. **All changes** returns to the page containing that change. Navigation never rereads either file.

Choose **Open line** on a change in the previewed file to explore that line in the captured source. You can search the file and use **Back to diff** to return to the same filtered change. **Return to preview** still restores your earlier Find selection. This shortcut applies to **+ Current** in remote comparisons and **− Remote** when comparing with a local file. It stays hidden if the preview uses different line numbering.

In a text-preview comparison, choose **Analyze…** to review just the current page of changes or the context on screen. The editable copy keeps the side labels, line numbers and any ellipses. It leaves out the file names, paths, connection details and search query. [Analysis](analysis.md) lets you edit the copy before adding it to a new question or an eligible conversation. Sending requires a separate review.

After reviewing a text preview or file diff in Analysis, use the title bar’s **Back** arrow to return to the SSH pane. Your search, selected line and diff filter stay in place. Switching to the pane yourself works too. The preview uses the captured text, even if either file has since changed. Reconnecting clears the preview.

Choose **Save full differences…** in a text-preview comparison to save the complete changes between the captured files. The report identifies both sides and includes lines that the preview clips or omits. You can use it for a Windows file, a pane reference, or a reference from another SSH host.

For timestamped logs, **Ignore timestamps** compares the message after a leading date and time with an explicit zone. Brackets and one following space or tab are optional. Dates inside a message and times without a zone remain significant. Use **Ignore line endings** for Windows and Linux files. Each option appears when it can change the visible differences, including in combination with the other. The filter stays in place. Text reports follow the selected options and keep the original timestamps and endings on changed lines.

Choose **Save reopenable comparison…** to keep both captured text snapshots and their source labels in a `.w11diff` file. Use **Open saved file comparison…** in the command palette to review it offline and export its full differences again. The archive keeps the original line endings and always reopens in exact mode.

Open a file or pane comparison with `w11term --open-file-comparison check.w11diff` to skip the startup profile and review the captures without a shell. You can also drop the archive onto **Diagnostics overview** or [open it in a running window from a script](../control/text.md#compare-pane-text). These paths add the archive to **Recent files**. The command palette's **Open saved file comparison…** keeps it out of Diagnostics history.

Choose **Analyze…** in a saved comparison, a pane text comparison or an SSH group file comparison to review the displayed changes. A standalone archive opens an editable draft in the same window without launching a shell. The draft uses **Removed** and **Added** in place of source names. You can attach it to an eligible conversation that has no linked pane or start a separate analysis.

In Analysis, choose **Back** to reopen the comparison at the same change. The filter, comparison options and both captured texts stay intact, even if the archive changes on disk. Close the comparison to continue editing your draft. To capture fresh pane text, return to the original panes and compare them again.

## Compare folders

To compare remote folders, open the first folder and go to **More folder actions → Compare folders**. Choose **Set folder as comparison reference…**, browse to the second folder, and choose **Compare folder with reference…** from the same menu. The report compares relative paths, entry types, and regular-file sizes and modification times. Entries with missing metadata and otherwise matching symbolic links appear under **Needs inspection**. Filter the complete result by change type and by a case-insensitive substring of the relative path. Use **Previous differences** and **Next differences** to browse the filtered results. The scan reads directory metadata and can see changes made while it runs. A stopped scan, an unreadable folder, or a scan that exceeds the limits leaves the previous reference in place. The reference lasts until you clear it, close the pane, or reconnect.

To compare folders across SSH panes, capture the first folder, then choose **More folder actions → Window folder reference → Pin folder reference**. In the second pane, run **Compare SFTP folder with window reference…** from the command palette. Review both SSH destinations and keep or edit the suggested path. **Compare folders** scans metadata, including subfolders. If the server resolves the path to a different folder, review that path and enter it explicitly. You can also browse to the folder and choose **Compare with window folder reference…**. The report and JSON export identify both SSH destinations. File text and SHA-256 comparisons read each side over its original connection. The pinned metadata remains available after the source pane closes. To compare live contents after its connection ends, capture and pin a fresh reference.

To restore a file listed as **Only in reference**, choose **Copy missing file…**. Review the source and destination hosts, full paths and byte count, then choose **Copy file**. This works for live remote comparisons in one pane or across panes, including binary files up to 32 MiB. The copy skips links and refuses to replace an existing name. A successful copy refreshes the report.

For a nested file, w11term checks the destination without writing to it. If folders are missing below the comparison root, review each relative folder path and choose **Create folders and copy**. Only those folders and the selected file are requested. The folders use mode `0700` and the file uses `0600`. If the folder list changes, review it again. Stopping an approved copy can leave newly created folders in place. Use **Back to comparison** to refresh the report before retrying.

w11term reads the live source over SFTP and checks its size and reported modification time against the scan. Those checks cannot detect every edit with the same metadata. The bytes pass through memory on Windows without creating a local download. The destination receives a private file with new timestamps, so it may still show a metadata difference. If a disconnect interrupts publication, check the destination before retrying. A temporary file may remain in that folder.

Choose **Set Windows folder as reference…** to capture a folder from the Windows file picker. Then use **Compare folder with reference…** on a remote folder. The Windows snapshot stays in w11term and uses exact relative path spelling and timestamps at SFTP’s one-second resolution. Junctions and other reparse points appear as entries without traversing their targets. Choose the Windows folder again to capture later changes.

In a folder report, choose **Compare contents** for a file, then **Compare text → Analyze…**. The editable copy contains only the displayed changes or the selected side’s context. Neither file is read again. Switch back to the same SSH pane to pick up at that change. Reconnecting clears the report.

Choose **Analyze page…** in Files or in a saved JSON report to review up to 40 rows from the current filter and page. The draft includes relative paths, displayed metadata and the last recorded SHA-256 outcomes. It omits folder roots, SSH details, search terms, full digests and file contents. Check the relative names before sending.

In Analysis, use the title bar’s **Back** arrow to return to a folder report. It restores the filter, page and selected change without rescanning. For live comparisons in Files, Back selects the original SSH pane. Selecting that pane yourself also restores the report. Closing the pane or reconnecting ends the return link.

For saved reports, live deployment checks and reports inside deployment ZIPs, **Back** reopens the report over Analysis. Close it to continue editing your draft. The return link belongs to the current conversation and expires when you start or switch to another one.

For a deployment check, choose **Show policy findings → Analyze findings…**. This copies the overall result, observed and changed path counts, change limit and the current page of up to eight findings. Relative paths are included. A source mismatch or missing SSH destination is described without the expected or recorded values. The policy file name stays local. Use **Back** to review another page or return to the comparison.

Use **Save folder reference…** under **Compare folders** to keep a metadata baseline in a `.w11folder` file. For a captured SSH folder, **Save folder reference with SHA-256…** lets you select files to hash and include in the archive. On a later connection, choose **Open saved folder reference…** and **Compare folder with reference…**. The report identifies the saved source and shows when it was saved in your Windows time zone.

Choose **Save comparison as JSON…** to write the captured report to a file. The versioned report includes the SSH account and endpoint, both folder paths and their origins, the comparison totals, every difference, and files with matching metadata in path order regardless of the current filters. File sizes are in bytes and modification times are Unix seconds. A missing side or unavailable metadata is represented by JSON `null`. Use **Open saved folder comparison…** in the command palette to browse the saved differences, matching files, and recorded SHA-256 checks offline. Older reports can still be opened with their saved differences and checks.

Use `w11term-cli compare-sftp-folders` to capture a report from two open SSH panes and optionally hash selected files on both sides. Use `check-sftp-folder-comparison REPORT` offline to enforce a changed-path budget or require recorded SHA-256 matches. [Scripted folder comparisons](../control/deployment.md#capture-a-live-sftp-folder-comparison)

Use `save-sftp-folder-check-policy` to keep the same path filters, digest requirements, and expected SSH sources across repeated checks. Apply the file with `check-sftp-folder-comparison --policy`. [Saved check policies](../control/deployment.md#reuse-a-folder-comparison-policy)

Use `check-sftp-deployment` to evaluate a policy against an open SSH pane and a saved folder baseline in one command. Add `--report-file` to retain the comparison for review. [Live deployment checks](../control/deployment.md#check-a-live-sftp-deployment)

## Check deployments across hosts

In an SSH host group, check the hosts you want to verify and choose **Roster actions → Check deployments…**. Enter the shared absolute SFTP folder path, choose a saved baseline and policy, then select **Run deployment check**. The review lists the checked hosts shown by the roster in its current sort order and pins their SSH connections. Each host reports its own outcome. Use **Review findings** on a host to see its policy threshold, digest checks, and up to 64 findings from that run. Under **Evidence output**, choose a folder for individual `pane-ID.json` reports or choose a ZIP for the whole run. The results offer **Open evidence ZIP** after the archive is saved. [Scripted batch checks](../control/deployment.md#check-several-sftp-deployments)

Choose **Analyze results…** to compare the checked hosts in one editable preview. Match **Host 1**, **Host 2** and the other numbers to the results list. The preview separates failed checks from hosts that exceeded policy, flags incomplete findings and groups repeated findings by host number. It includes the regression gate when an earlier run was compared. Server names, raw errors and evidence file names stay local. Check the relative paths before sharing.

In **Review findings**, choose **Analyze findings…** to review one host’s captured status, counts, change limit and up to 64 findings. The editable copy flags omitted findings. It includes relative paths and leaves out host labels, SSH destinations, folder roots, policy names and local evidence paths. You can add it to a question with no linked pane or start a new one. Use **Back** in Analysis to return to that host’s findings without running the check again. This also works without an evidence file.

In that review, use **Deployment settings → Save settings…** to reuse the baseline, policy, remote folder, timeout, and any selected earlier evidence ZIP. The app and CLI check the earlier ZIP's saved SHA-256 before scanning hosts. **Load settings…** fills a fresh review so you can confirm the current hosts and choose an evidence destination before running. [Reusable deployment settings](../control/deployment.md#reuse-deployment-check-settings)

Use **Evidence output → Choose earlier deployment ZIP…** to compare each new check in the current roster review with that earlier run. The results show the regression gate and open the reports from both captures, including when you run without an evidence destination. [Compare a live roster check](../control/deployment.md#compare-a-live-roster-check)

Scripts can add `--compare-with EARLIER_ZIP --require-no-regressions` to `check-sftp-deployments` to scan and compare in one command. The JSON reply includes both the current policy outcome and the regression gate. [Live deployment gate](../control/deployment.md#compare-a-live-roster-check)

For a portable record of a CLI batch, use `check-sftp-deployments --evidence-bundle` to save the target outcomes and their comparison reports in one ZIP. Choose **Open deployment evidence…** in the command palette to verify the ZIP and review its reports offline. The run time appears in Windows local time. Scripts can verify the same ZIP with `summarize-sftp-deployment-evidence`. [Portable deployment evidence](../control/deployment.md#share-deployment-batch-evidence)

Choose **Analyze deployment…** in the verified ZIP to review the recorded outcome, counts by status, changed path counts and report availability. Match target numbers to the viewer. The editable copy leaves out destinations, paths, pane IDs, filenames, errors and individual findings. A passed check can still lack a saved report. Use **Back** to inspect a target with **Open report** and choose which findings to add to your question. Use **Edit original text** and **Edit excerpt** to switch between the summary and your attachment before sending.

Choose **Compare deployment evidence…** in the command palette to review two saved ZIPs side by side and open either run's captured reports. Scripts can run the same comparison with `compare-sftp-deployment-evidence BEFORE_ZIP AFTER_ZIP --changes-only --format text`. The comparison pairs exact SSH destinations and folders across pane IDs and checks that the baseline and policy match before classifying regressions or recoveries. [Compare saved deployment runs](../control/deployment.md#compare-saved-deployment-runs)

Choose **Analyze comparison…** to review the displayed targets and their before and after outcomes. **Changes only** hides unchanged targets in both the viewer and the editable copy. The regression gate always covers both full runs. Target numbers stay the same as you change the filter. The copy omits SSH destinations, paths, pane IDs, policy names, archive names and error details. Use **Back** to reopen the captured comparison with its filter intact.

Add `--require-no-regressions` in scripts to require complete paired evidence and stop a rollout on a newly exceeded policy. The app shows the same result, and the CLI still writes the comparison report when the gate fails. [Deployment regression gate](../control/deployment.md#compare-saved-deployment-runs)

Use **Save comparison bundle…** to share both deployment runs as one `.w11deployment` file. Open it from the command palette or with the CLI to review the captured reports after the original ZIPs have moved. [Portable deployment comparisons](../control/deployment.md#share-a-deployment-comparison-bundle)

**Diagnostics overview** remembers verified deployment files and the original ZIPs in recent comparisons. Pin a file to keep it handy or reopen it with **Find saved diagnostic…**. [Deployment evidence in Diagnostics](../control/deployment.md#reopen-deployment-evidence-from-diagnostics)

Use `save-sftp-folder-reference` to retain a known-good remote inventory with selected SHA-256 digests. Compare a deployment against the archive with `compare-sftp-folders --reference-file` or open it in Files and choose **Verify SHA-256** on a paired file. [Saved deployment baselines](../control/deployment.md#compare-against-a-saved-sftp-folder-baseline)

Choose **Show in drawer** beside a difference with a current remote entry to open its containing folder and select it. The drawer selects symbolic links themselves. If the entry is gone or its type or containing path has changed, the comparison stays open so you can scan again. When the action opens a subfolder, **Back** returns to the folder you compared.

Choose **Compare contents…** on a paired file, or use **Compare file contents…** and enter its exact relative path. **Compare text** reads both live files and shows their line differences. Each file can be up to 256 KiB of UTF-8 text. Save the full differences as text or keep both snapshots in a reopenable `.w11diff` file. **Compare SHA-256** can find byte changes even when the file size and modification time match. Each file may be up to 32 MiB for that check. Both actions accept live Windows and remote references.

Select **Files with matching metadata** in the comparison filter to browse regular files with equal reported size and modification time. **Back to comparison** restores the filter and page after a per-file comparison.

The comparison remembers the last completed SHA-256 check for each path until you choose **Compare again** or close the report. The JSON export lists those checks separately from the metadata differences, with both digests, a result, and the completion time in Unix seconds.

Choose **Verify files on this page…** to check every row on the current page that has a regular file on both sides. The dialog shows progress and any per-file errors. **Stop page verification** keeps completed checks and leaves the remaining files unchecked.

Use the comparison filter’s **SHA-256** options to find paired files whose contents differ, whose contents match, or whose check has yet to complete. These options cover files with both matching and changed metadata and work with the relative path filter.
