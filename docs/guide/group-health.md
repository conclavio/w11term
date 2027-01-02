# Check a fleet and watch a rollout

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Compare SSH host groups](#compare-ssh-host-groups)
- [Find failed services](#find-failed-services)
- [Check a rollout baseline](#check-a-rollout-baseline)
- [Watch a rollout](#watch-a-rollout)
- [Collect Linux triage across hosts](#collect-linux-triage-across-hosts)

## Compare SSH host groups

In an SSH host group, use **Roster actions → Check SSH Health…** to compare CPU, RAM, one-minute load, root filesystem space and free inodes for the checked hosts shown by the current filter. Each host gets a reading or its own error. The check uses two samples per host on separate SSH tool channels, so you can keep using the shells while it runs. **Refresh readings** collects again, and **Cancel health check** stops an in-progress check.

Choose **Least available space on /** to find hosts closest to running out of space on their root filesystem. Each row shows available space and the percentage used, excluding reserved blocks. **0 B available** means the host reported no usable space left. **Root (/) unavailable** means the check had no usable reading for that mount. Select a host name to open SSH Health beside its shell and inspect individual mounts under **Disk**.

Choose **Fewest free inodes on /** to find hosts that may run out of file entries even with disk space to spare. **Inodes exhausted** means the root filesystem reported zero free inodes. Hosts without a count sort below measured hosts. Open a host and expand **Disk** to investigate which directories use the most inodes.

Choose **Shortest uptime** to see which hosts have been up for the least time. The group uses the uptime from each host’s last sample. A host reporting zero seconds sorts first, and failed probes appear after the measured hosts. Refresh to update the readings.

When you compare two reports, **Uptime lower by** shows how much less uptime the current sample reports than the baseline. Check the order of the reports and the host identity before investigating a possible restart. Older reports without uptime still open normally. Uptime does not change the rollout verdict.

You can also sort by CPU, percentage of RAM used, or one-minute load. Hosts without a reading for the selected metric appear below measured hosts. Return to the group tab to see the same readings and sort order.

Choose **Save Health report…** after a check finishes to save a versioned JSON report in the displayed order. The file includes each checked host's identity, Windows-local sample time, raw CPU, memory, load, available root disk space and inode counts, or the error that prevented a reading.

Use **Compare with baseline…** after a check finishes to compare it with a saved group Health report. It matches the SSH username, host, and port across checks and shows changes in CPU percentage points, used RAM and one-minute load. When both reports include root space, the comparison also shows how much available space the host gained or lost. A negative value means less space remains. The free inode change works the same way when both readings have counts. You can set rollout limits independently for space and inode consumption. The comparison flags repeated endpoints, failed probes, and hosts present in only one report.

## Find failed services

Choose **Roster actions → Check failed services…** to ask systemd for failed system services on each checked, visible pane. Hosts with failures come first, followed by unavailable hosts and then hosts reporting no failures. A failed query, missing systemd, incomplete reply or more than 256 failed units on one host shows **Unavailable** for that host. A clean result covers only system services.

Select a failed unit to inspect its current service details in SSH Health on the original pane. **Show more** reveals additional failures on that host. The group tab retains the last check while you investigate. A service may have recovered since the check. If SSH reconnected, check again before opening details.

When only some of the checked hosts have confirmed failures, **Select affected** returns to the roster with just those hosts checked. It excludes hidden, healthy and unavailable hosts. The command draft stays unsent and unchanged. Use **Restore draft** to recover the original selection and filter, including hidden checks. If a selected pane closes or an affected host reconnects, review the roster and check again.

**Check again** repeats the read for the same selection. If the selection changed, go back to the roster and review it first. **Cancel check** or **Back to host group** stops outstanding reads. This check uses up to four SSH tool channels at once and leaves the interactive shells alone.

## Find unhealthy containers

Choose **Roster actions → Check unhealthy containers…** to read Docker inventories on checked, visible hosts. A container needs attention if Docker reports it as unhealthy, restarting or dead. An exited container alone does not trigger a warning. **No containers need attention** includes an empty inventory. A missing Docker CLI, access error, malformed result or more than 256 affected containers on a host produces **Unavailable**.

Choose a container to inspect it in SSH Health using its full ID on the original connection. Return to the group tab for the other results. If a host reconnects, use **Check again** before inspecting it. **Select affected** narrows a mixed roster to hosts with confirmed problems, keeping the command draft unsent. **Restore draft** restores the prior selection and filter.

This check runs on demand using up to four SSH tool channels. **Cancel check** and **Back to host group** stop outstanding reads. The check does not restart containers or request elevated privileges.

## Check a rollout baseline

Before a rollout, choose **Rollout baseline → Capture current readings** from the finished Health check. After the rollout, choose **Check against rollout baseline…** from the roster or Health report. This takes fresh readings and opens the comparison and its watch controls. The baseline stays available while the group tab is open. Use the same checked, shown SSH panes and endpoints for the follow-up check.

Use **Choose rollout policy…** under **Rollout baseline** to keep the verified limits with that baseline. Follow-up checks apply those limits automatically, even after the policy file moves. Change or clear the policy in the same menu.

Use **Rollout baseline → Save rollout setup…** to save the baseline readings and selected policy together. To resume in a new tab or after restarting w11term, check and show the same SSH addresses, with one pane per address. Open the setup with **Roster actions → Restore rollout baseline…**. The roster shows the saved timestamp, sampled host count, and policy. Choose **Check against rollout baseline…** to take fresh readings and apply the saved limits. The restore action also accepts plain group Health reports.

From the saved setup in Diagnostics, **Open new SSH group…** lets you review matching local profiles and open a fresh group with the baseline and policy already loaded.

To review a setup's readings and policy before connecting, choose **Diagnostics → Open saved diagnostic…**. When a group tab is open, **Use in SSH group…** also checks the live roster and lets you apply the reviewed setup.

Use **Open saved diagnostic…** in Diagnostics to review a saved group Health report, or **Compare saved diagnostics…** to choose a baseline and current report. The offline comparison can apply policies and save a check report. Recent diagnostics remembers the two files in order. [Open reports from the command line](../control/group-health.md#compare-saved-ssh-group-health-reports)

Choose **Open policy…** in that comparison to apply the same saved thresholds as the CLI. Each host shows the observed increase, limit, and result for every configured metric. **Change policy…** reevaluates the same readings, and **Clear policy** returns to the deltas alone. [Create a group Health policy](../control/group-health.md#save-and-reuse-group-health-policies)

Choose **New policy…** or **Edit policy…** to set the thresholds in Windows. Leave unused limits blank and choose **Save and apply…** to write the policy file and evaluate the current comparison.

To catch a deployment that fills the root filesystem, set **Maximum drop in available space on / (MiB or B)**. Enter `512` for 512 MiB or `4096 B` for an exact byte limit. A loss equal to the limit passes. Freeing space also passes. A missing reading in either report makes this check inconclusive.

Use **Save check report…** beside the applied policy to save the verdict, effective limits, and per-host results in the same JSON format as `check-ssh-group-health`.

Open a saved check report from **Open saved diagnostic…** or **Recent diagnostics** to review its overall verdict, thresholds, and host results without the source reports or policy file. Filter to **Exceeded**, **Inconclusive**, or **Passed** to focus on the hosts you need. [Reopen a group Health check report](../control/group-health.md#reopen-a-saved-group-health-check)

Use **Compare saved diagnostics…** with two saved check reports to review changes by SSH endpoint. The comparison shows regressions, recoveries, sampling gaps, and roster changes. [Compare Health checks from the CLI](../control/group-health.md#compare-saved-ssh-group-health-checks)

Use `w11term-cli compare-ssh-group-health BEFORE AFTER` to compare two saved group reports offline. The default is JSON. Use `--format markdown` for a report you can share. [CLI options](../control/group-health.md#compare-saved-ssh-group-health-reports)

Use `w11term-cli ssh-group-health-snapshot --window ID --tab ID` to collect a report from an open group's checked, shown hosts. Add `--output-file PATH` to save the report for a later comparison. [CLI options](../control/group-health.md#collect-an-ssh-group-health-snapshot)

Use `w11term-cli check-ssh-group-health BEFORE AFTER` with CPU, RAM, load, root space or free inode limits to use those saved reports as a regression check. The JSON records each host's outcome, including cases where a reading is missing. [CLI options and exit codes](../control/group-health.md#check-saved-ssh-group-health-reports)

For example, a deployment that creates many small files could use up the remaining inodes long before it fills the disk. In the policy editor, set **Maximum drop in free inodes on /** to a whole count, or use `--max-root-inode-drop 500` in the CLI to allow up to 500 fewer free inodes per host. Enter 0 to flag any decrease. Leave it blank to skip this check.

Use `w11term-cli check-live-ssh-group-health` to collect a fresh reading from a running group's checked hosts and check it against a saved baseline. Add `--setup FILE` to use the baseline and limits saved together by **Save rollout setup…**. [Live check options](../control/group-health.md#check-a-live-ssh-group-against-a-baseline)

## Watch a rollout

Use `w11term-cli watch-live-ssh-group-health` to repeat a baseline check after a rollout. It stops when a limit is exceeded, reports gaps in sampling, and can save each round as a verdict for Diagnostics. [Watch a live group](../control/group-health.md#watch-a-live-ssh-group-after-a-rollout)

In a live group's comparison, apply a policy and choose **Watch Health…** to run the same check from Windows. Set the sample count and interval, then start the watch. It keeps collecting when you switch to another tab. Choose a completed round to see its host verdicts or select **Save round report…** to reopen it in Diagnostics. **Cancel watch** leaves completed rounds available in the watch.

When a Windows watch exceeds a limit or ends inconclusively, it adds one entry to the **Attention inbox** and leaves your active tab in place. Open the entry to inspect the affected round while it is still retained by the watch.

On a live round with a breach, choose **Group hosts over limits** to investigate those hosts together. The new **Over limits** tab has just the affected SSH panes checked and a blank command box. The original group keeps its selection, draft and watch. Passing and inconclusive hosts stay out. If an affected pane closed, reconnected or left the checked selection, run a fresh watch before grouping. Saved rounds cannot open live sessions.

Choose **Save watch…** to keep the policy, watch state, and every completed round in one JSON file. Open it in Diagnostics to review the rounds after the live watch closes. A file saved during collection shows the rounds completed when you chose Save.

Scripts can write the same file with `watch-live-ssh-group-health --evidence-file PATH`, summarize it offline, and extract an individual round as a check report. [CLI evidence options](../control/group-health.md#watch-a-live-ssh-group-after-a-rollout)

Use **Compare saved diagnostics…** to compare two watch archives. Diagnostics shows when each host first breached a limit, how many completed rounds included it, and whether both watches used the same baseline and limits. Search by host name or SSH address and filter by observed breaches or gaps in host evidence. **Swap Before and After watches** changes the order and recalculates the repeat gate. The CLI can export the full comparison as JSON or Markdown. [Watch comparison commands](../control/group-health.md#watch-a-live-ssh-group-after-a-rollout)

Use **Export watch comparison** to save the full comparison or the shown hosts as Markdown. Choose **Save watch comparison…** in the same menu to keep both watches in one file that reopens after the source files move. The CLI can extract either original watch from that archive. [Portable watch comparisons](../control/group-health.md#watch-a-live-ssh-group-after-a-rollout)

Choose **Inspect Before watch** or **Inspect After watch** to browse the original rounds from a comparison. A host’s breach button opens the recorded round with that host first. Back returns to the comparison with its filter restored.

Turn on **Show peak increases** to see the largest CPU, RAM and load increases and the largest drops in available root space and free inodes that each watch measured under its configured limits. Each peak shows its measurement coverage and opens the original round, including peaks from passing rounds. In the space and inode drop charts, positive values mean consumption and negative values mean recovery.

Choose **Compare host history…** to see both watches' readings and policy limits for a host. **Round number** lines up rounds by their saved order. **Elapsed time** spaces the readings by their recorded completion times, with each watch's first recorded round at zero. Select a time to see which rounds were recorded at that exact offset. Use **Inspect Before round** or **Inspect After round** to see a recorded round. If the round contains the selected host, its entry appears first. **Back to host history comparison** restores the metric, alignment, and selected reading.

Use `w11term-cli save-ssh-group-health-policy` to reuse the same limits across live and offline group checks. [Group Health policies](../control/group-health.md#save-and-reuse-group-health-policies)

## Collect Linux triage across hosts

Choose **Roster actions → Collect Linux triage…** in an SSH group, or use `w11term-cli linux-triage-many`, to run the 60-second Linux checklist across two to four connected SSH panes. Use **Compare with batch…** in Diagnostics or `w11term-cli compare-linux-triage-batches` to compare saved runs and drill into a host's measurements. [Collect Linux triage across SSH panes](../control/triage.md#collect-linux-triage-across-ssh-panes)

For a single run, use **Copy host metrics** in the batch view or [summarize a saved batch](../control/triage.md#summarize-a-single-saved-batch) from a script. Both keep hosts in capture order and leave gaps for missing readings.

Use **Batch budget actions → Check budgets…** in Diagnostics or `w11term-cli check-linux-triage-batches` to apply one set of regression limits to two saved fleet runs. Both can save the verdict and per-host evidence as JSON. [Check fleet regression budgets](../control/triage.md#check-fleet-regression-budgets)
