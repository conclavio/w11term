# Check SSH group Health and rollout watches

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Collect an SSH group Health snapshot](#collect-an-ssh-group-health-snapshot)
- [Compare saved SSH group Health reports](#compare-saved-ssh-group-health-reports)
- [Check saved SSH group Health reports](#check-saved-ssh-group-health-reports)
- [Check a live SSH group against a baseline](#check-a-live-ssh-group-against-a-baseline)
- [Watch a live SSH group after a rollout](#watch-a-live-ssh-group-after-a-rollout)
- [Save and review a watch](#save-and-review-a-watch)
- [Inspect journals for a rollout](#inspect-journals-for-a-rollout)
- [Repeat a rollout watch](#repeat-a-rollout-watch)
- [Compare rollout watches](#compare-rollout-watches)
- [Save and reuse group Health policies](#save-and-reuse-group-health-policies)
- [Reopen a saved group Health check](#reopen-a-saved-group-health-check)
- [Compare saved SSH group Health checks](#compare-saved-ssh-group-health-checks)

## Collect an SSH group Health snapshot

Use `list-ssh-groups` to find the window and tab IDs, then collect a snapshot from the checked hosts shown by that group's current roster filter. The command captures the roster order and connection generations at launch and leaves the active pane in place.

```powershell
w11term-cli --pid 12345 ssh-group-health-snapshot --window 1 --tab 9 --output-file .\current-health.json
```

Without `--output-file`, the control reply includes the report in `result.snapshot`. Saving returns `result.snapshot_path` and requires a new destination. Both forms produce the same versioned report as **Save Health report…**. The command samples up to four hosts at once. Use `--timeout SECONDS` to set the shared collection deadline from 1 to 300 seconds. The default is 30 seconds. Failed or unfinished hosts appear as error rows alongside completed readings.

Successful samples include `reading.uptime_seconds` from the final reading, rounded down to whole seconds. A value of `0` is valid. Reports saved with `sort` set to `shortest_uptime` list measured values in ascending order, followed by failures. Older reports can omit uptime.

When the probe reports capacity for the visible root mount (`/`), `reading.root_space` contains `total_bytes`, `used_bytes` and `available_bytes`. Use `available_bytes` directly because the filesystem may reserve blocks. The displayed percentage rounds `100 × used_bytes / (used_bytes + available_bytes)` up to a whole number and is omitted when the denominator is zero. Older reports and hosts without a root reading omit `root_space`. Reports saved from Windows with `sort` set to `root_available` list the smallest available byte counts first and missing readings last.

`reading.root_inodes` contains `total` and `free` counts for the visible root mount. Zero free inodes means exhaustion. A missing field means no usable count was available. Windows reports with `sort` set to `root_free_inodes` list the fewest free inodes first and missing readings last.

Direct clients can send `"verb":"ssh-group-health-snapshot"` with `window_id`, `tab_id`, optional `timeout_seconds`, and an optional absolute Windows `output_file`.

An inline reply also includes `result.roster_token`. Send that value as `expected_roster` on a later request to require the same selected panes and SSH endpoints before probes begin. A token is scoped to the running process and survives a change in display order or host labels.

The setup-aware CLI also sends `expected_rollout_roster`. It is the SHA-256 of the compact JSON array of unique SSH endpoint tuples `[user, host, port]`, sorted by username, normalized host, and numeric port. ASCII hostname letters are lowercased, and IPv6 addresses are normalized. The server checks this value against the selected endpoints before collecting any readings.

## Compare saved SSH group Health reports

Use saved reports from **Save Health report…** or `ssh-group-health-snapshot`. Run the command with the baseline file first.

In Windows, choose **Compare saved diagnostics…** and select the baseline first, then the current report. Use **Open saved diagnostic…** to review a single report. Both work without an SSH session. To open the comparison directly or target a running window, use either of these commands.

~~~powershell
w11term --open-group-health-report .\before.json --compare-with .\after.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-report --file .\before.json --compare-with .\after.json
~~~

```powershell
w11term-cli compare-ssh-group-health .\before.json .\after.json
w11term-cli compare-ssh-group-health .\before.json .\after.json --format markdown --output-file .\health-comparison.md
```

JSON is the default. The versioned comparison lists hosts in the current report's order, followed by baseline-only hosts. For matched readings, it reports `cpu_delta_percent_points`, `memory_used_delta_bytes`, and `load_one_minute_delta` as current minus baseline. A missing CPU measurement produces `null`. When both readings include root capacity, comparisons and check reports also include `root_available_delta_bytes`. A negative delta means less space is available on `/`. When both readings include inode counts, `root_free_delta_inodes` reports the signed change in free inodes. An omitted delta means the counts could not be compared.

When both samples include uptime, `uptime_delta_seconds` is current minus baseline in comparison and check JSON. Negative changes also appear in the Markdown report. Check the report order before investigating a possible restart. Uptime has no effect on policy limits or exit codes.

Separate statuses identify failed readings, ambiguous endpoints, and hosts present on only one side. Markdown displays completion times in Windows local time. `--output-file` requires a new path and returns it in a JSON reply on success.

## Check saved SSH group Health reports

Use `check-ssh-group-health` to apply limits to two saved group Health reports offline. Provide at least one inline limit or use a saved policy. The same limits apply to each matched SSH endpoint.

```powershell
w11term-cli check-ssh-group-health .\before.json .\after.json --max-cpu-increase-pp 10 --max-ram-increase-mib 512 --max-load-increase 0.250 --output-file .\group-health-check.json
```

CPU limits are in percentage points, RAM limits are in whole MiB of used memory, and load limits accept up to three decimal places. The check treats a decrease as zero increase and rounds load increases to the nearest thousandth. An increase equal to its limit passes.

Use `--max-root-space-drop-mib 512` to allow a rollout to consume up to 512 MiB of available space on `/` per host. The CLI takes a whole number of MiB. Checks compare the exact bytes in `reading.root_space.available_bytes` before and after. A gain in space counts as a zero drop. A missing reading is inconclusive. No disk limit applies unless requested.

In the JSON result, `limits.root_available_drop_bytes` is the maximum loss and `hosts[].checks.root_available_drop_bytes` records `maximum`, `observed` and `outcome`. The signed `root_available_delta_bytes` still reports the current value minus the baseline, so a negative delta means space was consumed.

Use `--max-root-inode-drop 500` to allow up to 500 fewer free inodes per host on `/`. A loss above that limit fails the check. A gain counts as zero consumption. Set the limit to 0 to catch any loss. If either reading lacks counts, the inode check is inconclusive. Omit the flag to leave inode counts out of the verdict.

Policies store this whole count in `limits.root_free_drop_inodes`. The same field under `hosts[].checks` records the observed drop, maximum and outcome. Watch comparisons report the peak drop and coverage under `peaks.root_free_drop_inodes`. The signed `root_free_delta_inodes` still describes the change in free inodes, so a decrease is negative.

Exit code 0 means every requested measurement was present and met its limit. Exit code 2 means a limit was exceeded, even if some other readings were inconclusive. Exit code 1 covers an inconclusive check or an input or output error. Checks are inconclusive when a requested measurement is missing, an endpoint occurs more than once in either input, or a host appears in only one input. A valid check always emits a JSON report, including per-host limits, observations, and outcomes. With `--output-file`, the report goes to a new file and the JSON reply identifies its path.

## Check a live SSH group against a baseline

Use `list-ssh-groups` to find the window and tab. Select the hosts in that group's roster, then run the check against a previously saved group Health report.

```powershell
w11term-cli --pid 12345 check-live-ssh-group-health --window 1 --tab 9 --baseline .\before.json --max-cpu-increase-pp 10 --max-load-increase 0.250 --output-file .\rollout-check.json
```

The command validates the baseline, limits, and any output path before asking w11term to sample the checked, shown hosts. Use `--timeout SECONDS` to change the shared sampling deadline from its default of 30 seconds. The check uses the same report and exit codes as the offline command. It writes JSON to standard output by default or saves it to a new file with `--output-file`.

## Watch a live SSH group after a rollout

In Windows, finish a group Health check before the rollout and choose **Rollout baseline → Capture current readings**. Return to the roster to work on the rollout. **Check against rollout baseline…**, available from the roster or Health report, takes fresh readings from the same checked, shown SSH panes and opens the comparison. Apply a policy and choose **Watch Health…** to continue sampling. Replace or clear the retained baseline from the Health report.

Use **Save Health report…** to keep the readings for scripts or a later app session. In the later session, select the matching SSH addresses in the roster and choose **Roster actions → Restore rollout baseline…**. Restoration uses SSH username, host and port to match the report to the checked, shown panes. It requires one pane per address and completes from the saved report before any new probes run.

**Choose rollout policy…** keeps the selected file's validated limits with the current baseline. Each fresh check against that baseline applies the retained limits automatically. **Watch Health…** uses the comparison's applied policy. **Change rollout policy…** and **Clear rollout policy** control what future checks use. A replacement baseline starts with its own policy choice.

With a policy selected, choose **Rollout baseline → Save rollout setup…** to save both inputs in one JSON file. **Restore rollout baseline…** accepts this file and applies its limits to the first fresh comparison. The `w11term-ssh-group-health-rollout-setup` version 1 document contains the ordinary group Health report in `baseline` and the display `name` and exact `limits` in `policy`. It embeds the readings and limits so reopening it does not require either source file.

Use **Diagnostics → Open saved diagnostic…** to review the setup's baseline readings, sampled host count, and policy limits before connecting. Setups opened or saved in Windows appear in Recent Diagnostics and can be pinned there.

When an SSH group tab is open in the same window, choose **Use in SSH group…** in the setup viewer. The roster review identifies addresses missing from the checked, shown roster and any extra checked addresses. With an exact match, **Apply rollout setup** opens the selected group and retains the reviewed baseline and policy. **Refresh roster review** checks the current selection again if the group changes. Fresh probes start when you choose **Check against rollout baseline…**.

If every saved address has one matching pane in the group's roster, **Match roster and apply setup** can check the setup's hosts and uncheck the others. The review shows the changes and tells you if roster filters need clearing to reveal all matching panes. If several panes share a required address, choose one in the roster before applying the setup.

Choose **Open new SSH group…** to resume a saved rollout after restarting w11term. Review each address, choose a profile where several match, and use **Refresh local profiles** after adding or changing a profile. **Open group with setup** starts the reviewed SSH sessions in a new group tab and loads the saved baseline and policy. Choose **Check against rollout baseline…** when you want fresh readings.

```powershell
w11term --open-group-health-rollout-setup .\rollout.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-rollout-setup --file .\rollout.json
```

Create the same setup offline from a saved report and either a policy file or inline limits. The output path must be new. Inspection verifies the setup and reports the exact limits, every baseline address and its sample status, the baseline SHA-256 used in later check reports, and the address roster SHA-256 used for live checks.

```powershell
w11term-cli save-ssh-group-health-rollout-setup --baseline .\before.json --policy .\rollout-policy.json --output-file .\rollout.json
w11term-cli save-ssh-group-health-rollout-setup --baseline .\before.json --max-load-increase 0.250 --output-file .\rollout-inline.json
w11term-cli inspect-ssh-group-health-rollout-setup .\rollout.json
```

To reopen a setup from a script, get the target window ID with `list-ssh-groups`. A `--dry-run` reply includes `launchable` and a `hosts` list with each `endpoint`, its eligible `candidates` and its selected `profile`. A unique profile is selected automatically. A null `profile` means the address needs a match or a choice. Repeat `--profile NAME` to choose one profile for each ambiguous address.

```powershell
w11term-cli --pid 12345 open-ssh-group-health-rollout-setup --window 1 --setup .\rollout.json --dry-run
w11term-cli --pid 12345 open-ssh-group-health-rollout-setup --window 1 --setup .\rollout.json --profile 'West backup'
```

The launch validates the file and current profiles before opening a new background group. It returns the group tab ID and ordered members with their profile, endpoint, tab and pane IDs. The group starts with the saved baseline and policy. Use the returned group tab ID with `check-live-ssh-group-health` or `watch-live-ssh-group-health` when you want fresh readings.

Direct clients send `"verb":"open-ssh-group-health-rollout-setup"` with `window_id`, an absolute `setup` path, an optional array of `profiles` and optional `dry_run`.

Use `--setup` to reuse the same file in scripts. The setup supplies both the baseline and the limits. For a live check or watch, use the GUI and CLI from the same build. The checked, shown roster must match the setup's SSH usernames, hosts, and ports before any probes run. For an offline check the current report must contain the same addresses. Each address must occur once. A setup cannot be combined with a separate baseline, a policy file, or inline limits. The watch records the setup's policy name in its evidence.

```powershell
w11term-cli check-ssh-group-health --setup .\rollout.json .\after.json
w11term-cli --pid 12345 check-live-ssh-group-health --window 1 --tab 9 --setup .\rollout.json
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --setup .\rollout.json --samples 12 --evidence-file .\watch.json
```

Use `--retained-setup` when the group already has a baseline and policy. Each command copies the baseline and policy attached to the group when the command starts, so you can move the original files. The first sample and each watch round verify that the same retained panes are checked and shown. If the selection changes during a watch, it stops and keeps the completed rounds in the requested evidence file.

```powershell
w11term-cli --pid 12345 check-live-ssh-group-health --window 1 --tab 9 --retained-setup
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --retained-setup --samples 12 --evidence-file .\watch.json
```

Direct clients can send `"verb":"get-retained-ssh-group-health-rollout-setup"` with `window_id` and `tab_id`. The reply returns the `baseline`, `policy` and `roster_token` without taking a reading. Pass that token as `expected_roster` on each `ssh-group-health-snapshot` request to check the same pane selection.

In a live group's Health comparison, apply a policy and choose **Watch Health…**. Set the sample count and interval and choose **Start watch**. The watch uses the loaded baseline and policy, and each round has a 30-second deadline. Switching tabs leaves it running. Choose a completed round to inspect and save its report. **Cancel watch** or **Back to Health comparison** stops collection. Completed rounds remain available when you reopen the watch from the same comparison.

A native watch posts one **Attention inbox** entry if it exceeds a limit or ends inconclusively. Open it to review the breached round, the first incomplete round, or the error that stopped collection. The inbox keeps the alert summary when its watch is replaced or closed.

## Save and review a watch

Choose **Save watch…** from the native watch to keep its schedule, policy limits, baseline digest, and completed verdicts as one JSON evidence file. An export taken while collection is running freezes the completed rounds and records its in-progress state. Canceled or failed watches carry the same round evidence and their stop state. Open the evidence with **Open saved diagnostic…** or one of these commands.

```powershell
w11term --open-group-health-watch .\ssh-group-health-watch.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-watch --file .\ssh-group-health-watch.json
```

Watch evidence uses kind `w11term-ssh-group-health-watch`. The `watch` object records the captured state, and `rounds` contains the individual check reports in sampling order. New version 2 archives also include the original `baseline_report`. Diagnostics checks that the embedded report matches the baseline digest and that the rounds agree with the archived baseline, limits, and aggregate verdict. Existing version 1 evidence remains readable. The evidence file is limited to 128 MiB.

```powershell
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --baseline .\before.json --policy .\rollout-policy.json --samples 12 --interval 5 --output-directory .\rollout-health --evidence-file .\rollout-health\watch.json
```

The watch starts immediately and takes 2 to 60 snapshots against the same baseline and limits. `--interval` waits 1 to 60 seconds after each completed round and defaults to 5. `--timeout` sets the deadline for each round. The watch ends if the next snapshot would target different checked, shown panes or SSH endpoints. It leaves terminal focus where it is.

Standard output is JSON Lines. Each `sample` record includes its one-based `index` and the complete check `report`. The final `finished` record includes `samples_completed`, `samples_requested`, `outcome`, and `reason`. The watch reports `all_samples` when it reaches its sample count and `limit_exceeded` when it stops at a breach. A snapshot failure reports `snapshot_failed`. A local check or sample output failure reports `collection_failed` with the round error. Use Ctrl+C to stop collecting.

Exit 0 requires every requested round to pass. A breach stops collection with exit 2. A missing reading is retained as inconclusive and subsequent rounds still run. A watch with an inconclusive round or a snapshot failure exits 1 unless a breach has already settled the result. With `--output-directory`, the command creates a new directory and writes each completed verdict as `sample-01.json`, `sample-02.json`, and so on. These files remain available for Diagnostics or `compare-ssh-group-health-checks` after the watch stops.

Add `--evidence-file` to publish a new evidence file at settlement. It can sit beside the per-round files. Snapshot and collection failures save the completed rounds with status `failed` and exit 1. A round counts as complete after its requested per-round file and JSON Lines record have been written. If stdout fails, the CLI still attempts to save the evidence and reports the failure on stderr. Ctrl+C saves the completed rounds with status `canceled`, emits a final record with reason `canceled`, and exits 130 when output succeeds.

```powershell
w11term-cli summarize-ssh-group-health-watch .\rollout-health\watch.json
w11term-cli extract-ssh-group-health-watch-round .\rollout-health\watch.json --round 2 --output-file .\round-02.json
```

Both commands validate the complete evidence file offline. The summary lists the saved state, schedule, limits, and each round's completion time and host verdict counts. Extraction uses one-based round numbers and emits a standalone Health check report on standard output or writes it to a new file.

Choose **Host history…** on a host in a saved or rechecked watch round to follow that SSH endpoint across all recorded rounds. The view shows the current review policy, completion times in your Windows time zone, and measured changes from the baseline. Select a round to open it with the host first. **Back to watch round** restores the round you were already viewing.

Choose CPU, RAM used, one-minute load, **Root (/) space drop** or **Root (/) inode drop** in the history chart. Each column represents a recorded round in order. Bars show the change from the zero baseline, blank columns indicate missing measurements, and a separate line marks the selected metric's limit when the active policy sets one. For space and inode drops, bars above zero show consumption and bars below zero show recovery.

```powershell
w11term-cli ssh-group-health-watch-host-history .\watch.json --host ops@web:22
w11term-cli ssh-group-health-watch-host-history .\comparison.json --side after --host 'ops@[::1]:2200' --output-file .\host-history.json
```

The CLI reports the recorded policy, original timestamp offsets, and exact measurement deltas. A round with no entry for that endpoint has `"host":null`. A recorded host with an unavailable reading keeps its status and errors. The history includes completed rounds only and also reports how many rounds were requested.

Use `check-ssh-group-health-watch` to apply the recorded policy, a different saved policy, or inline limits to the measurements already collected. It evaluates every recorded round, including metrics the original policy did not check, and reports the first breach plus the checked host results for each round. Exit 0 requires that all requested rounds were recorded and pass. Exit 2 means a recorded round breaches the chosen policy. Exit 1 covers incomplete evidence, inconclusive readings, and errors. A looser policy cannot establish that rounds skipped after an early stop would have passed. The JSON report keeps the original watch summary and the policy used for this check.

```powershell
w11term-cli check-ssh-group-health-watch .\watch.json --policy .\revised-policy.json
w11term-cli check-ssh-group-health-watch .\comparison.json --side after --max-load-increase 0.3 --output-file .\review.json
```

In Windows Diagnostics, open a saved watch or inspect either watch in a comparison. Choose **Check with another policy…**, then edit the limits or use **Open policy…** to load a policy file. **Check recorded rounds** shows the verdict, opens the first breach when one exists, and lets you inspect the other rounds. **Save recheck report…** exports the same JSON as the CLI. **Back to saved watch** restores the recorded policy and the round you were viewing.

## Inspect journals for a rollout

To investigate a saved round, use the active matching SSH pane or choose a connected pane under **Journal around this round**. A round opened from a host's breach or peak lists only panes with that host's verified SSH account, address, and port. Choose **System journal**, **Kernel journal**, or **Service journal**. A separate SSH channel reads the window centered on the recorded round completion. **Window length** defaults to five minutes and offers presets from one second to 15 minutes. **Back to watch round** restores the round, host order, policy, source choice, and window length. An explicitly selected connection stays in use as you switch panes. Losing the journal's connection returns to the watch.

**Service journal** starts with the services found in the round's journal entries. Filter by unit name and choose a service to open its journal for the same window. Use **Severity** to narrow the entries. **Current services** lets you look up an installed unit while keeping the original round window for its log.

Expand **Compare journals** to compare the current round against an earlier round on the same host or another host in the current round. **Before watch journal** offers earlier rounds containing the selected SSH endpoint and connected panes whose distinct endpoints appear in the current round. It starts on the nearest earlier round when one is available. Choose the journal source and severity, then select **Compare round journals**. Both sides use the visible **Window length**. You can save the result as a `.w11log` bundle and use **Back to watch round** to restore your selection.

For a service journal, choose **Find services in watch windows** to scan up to 2,048 entries per side. The picker indicates where each service appeared and fills the exact unit when you choose one. Editing the service field narrows the suggestions. Changing the round, selected connection, or window length clears results for the old scope.

In **Compare host history…**, select a pair by round number or elapsed time. The journal pane picker starts on the active SSH pane if its verified account, host, and port match both rounds. You can choose another matching connected pane in the same window. Service discovery and journal capture use the chosen connection without moving terminal focus. If that connection ends, select a connected pane again. Choose a system, kernel, or service journal plus the minimum severity, then select **Compare watch journals**. Service comparisons take an exact systemd service instance such as `worker@demo.service`. The two windows default to five minutes, each centered on its own recorded completion. The comparison shows new, missing, and changed messages. Save a reopenable `.w11log` archive to keep both snapshots, round labels, and journal filters. **Back to watch host history** restores the selected rounds, alignment, metric, and journal settings.

Choose **Window length** to adjust both windows. If they overlap, the comparison view warns that the same entries may appear on both sides. For a service journal, choose **Find services in watch windows** to scan the newest 2,048 journal entries on each side. The picker labels every service as seen in Before, After, or both and shows unavailable or capped windows. Changing the window length clears the scan results. Type in the service field to narrow the suggestions or enter an exact unit yourself. Choosing a suggestion fills that field. Select **Compare watch journals** to capture the filtered logs.

To capture a comparison from a script, pass a saved watch comparison archive and one recorded round number from each side. The authenticated SSH account, host, and port of each pane must appear uniquely in its corresponding round. Both sides use `--pane` by default. Set `--after-pane` and optionally `--after-connection-generation` to use a second connection. Each capture is centered on that round's completion. Use `--window DURATION` to set both window lengths from `1s` through `15m`. The default is `5m`. Use `--kernel`, `--service UNIT`, or `--timer UNIT` to select the source, and `--severity all|notice|warning|error|critical` to filter both sides. The command preserves the current pane and Diagnostics view, and saves a new `.w11log` bundle only after both reads succeed.

```powershell
w11term-cli compare-ssh-watch-journals --pane 4 --watch-comparison .\watch-comparison.json --before-round 2 --after-round 1 --window 30s --service worker.service --severity warning --output-file .\watch-logs.w11log
w11term-cli compare-ssh-watch-journals --pane 4 --watch .\saved-watch.json --before-round 1 --after-round 2 --window 30s --kernel --output-file .\same-watch-logs.w11log
w11term-cli compare-ssh-watch-journals --pane 4 --after-pane 7 --watch .\saved-watch.json --before-round 2 --after-round 2 --window 30s --severity warning --output-file .\same-round-hosts.w11log
w11term-cli compare-ssh-watch-journals --pane 4 --watch-comparison .\watch-comparison.json --before-round 2 --after-round 1 --include-source-watches --output-file .\incident.w11log
w11term-cli verify-ssh-watch-journals .\incident.w11log
w11term-cli compare-ssh-logs .\watch-logs.w11log --category all
```

Use `--watch PATH` to take both round numbers from one saved watch. Supply distinct endpoints when both sides select the same round.

Use `--include-source-watches` to embed the exact watch or paired watch archive used to choose the journal windows. Verify the result offline with `verify-ssh-watch-journals` and no separate watch paths. This option creates a version 3 `.w11log`.

The control verb is `compare-ssh-watch-journals`. It accepts `pane`, optional `connection_generation`, `after_pane`, and `after_connection_generation`, an absolute path in either `watch_comparison` or `watch`, an absolute `output_file` path, positive `before_round` and `after_round` numbers, and a `source` with `kind` set to `system`, `kernel`, `service`, or `timer`. Service and timer sources also require `unit`. The optional `severity` defaults to `all`. The optional `window_seconds` is an integer from 1 to 900 and defaults to 300. The optional boolean `include_source_watches` defaults to `false`. The receipt includes `pane`, `connection_generation`, and `endpoint` for Before, plus `after_pane`, `after_connection_generation`, and `after_endpoint` for After. It also records the source, severity, both round numbers, both resolved ranges in Unix seconds, the window length, whether the time ranges overlap, `source_watches_attached`, and the bundle path.

## Repeat a rollout watch

With an embedded baseline, choose **Repeat with this policy…** from the recheck result to preview a fresh watch under the checked limits. Review the archived roster in an existing group or choose profiles for a new group. The repeat keeps the original baseline, sample count, interval, and round timeout. Closing the roster review returns to the recheck result.

Choose **Review rollout setup…** in a saved watch with an embedded baseline to reuse its baseline and policy directly. The review can apply the setup to an open SSH group or start a new group from local SSH profiles. Connections and roster changes require approval. **Back to saved watch** restores the selected round, including when you opened the watch from a comparison archive.

Choose **Save rollout setup…** to keep a separate file, even when collection stopped before the first round. The CLI can also recover a setup from version 1 evidence when you supply the original baseline report. The report must match the archived digest.

```powershell
w11term-cli extract-ssh-group-health-watch-setup .\watch.json --output-file .\rollout.json
w11term-cli extract-ssh-group-health-watch-setup .\older-watch.json --baseline .\before.json --output-file .\rollout.json
```

Use `--repeat-watch` to run the archived baseline, limits, sample count, interval, and timeout again. The checked, shown hosts must match the addresses sampled in the saved watch. For evidence without completed rounds, use the baseline's addresses. A repeat needs one pane per address and a consistent archived roster across completed rounds. Use `--baseline` with the digest-matching original report for version 1 evidence.

Add `--repeat-policy PATH` to apply a saved Health policy while keeping the archived baseline, SSH roster, and timing. It works in an existing tab or with `--open-group`. A fresh-group `--dry-run` includes the policy it would use. A saved comparison shows any changed limits so the original and revised repeat can be reviewed together.

To repeat directly from a comparison archive, pass `--side before` or `--side after` with `--repeat-watch`. The selected watch supplies the baseline, roster, timing, and recorded policy. Use `--use-shared-policy` to apply the comparison's saved shared policy instead. It requires a saved shared policy and cannot be combined with `--repeat-policy`. If you save a new comparison with `--comparison-file`, Before contains the selected watch as originally recorded, After contains the fresh repeat, and the new archive carries the shared policy when you used it for the repeat.

In Windows, open a saved watch with an embedded baseline and choose **Repeat watch…**. Select an open SSH group. When its checked, shown addresses match the archive, choose **Start repeated watch**. If the group contains the archived hosts and the selection differs, the review previews the checkbox and filter changes. Choose **Match roster and repeat** to apply those changes and start the watch. Missing addresses and addresses with multiple candidate panes need manual review. Refresh the review if the group changes. The watch uses the archived settings while keeping the group's retained rollout baseline, and can be saved as separate evidence.

After a repeated watch stops, choose **Compare with original…**. Before shows the saved watch and After shows the repeat. You can inspect either watch, export Markdown, or save a comparison archive containing both watches. The comparison uses the original watch as it was when you opened it, so you can still compare after moving the source file. Choose **Back to repeated watch** to return to the live watch results.

To repeat after restarting w11term, choose **Open new watch group…** in that review. Choose one local profile per archived address, then select **Open group and repeat**. The new group waits up to two minutes for all those SSH connections before taking its first reading. You can switch tabs or complete SSH prompts while it waits. **Cancel queued watch** leaves the opened sessions available. Changing the group's checked, shown panes before the first reading stops the queued watch.

```powershell
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --repeat-watch .\watch.json --evidence-file .\repeat.json
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --repeat-watch .\watch.json --comparison-file .\comparison.json
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --repeat-watch .\comparison.json --side after --use-shared-policy --comparison-file .\next-comparison.json
```

Use `--comparison-file` with either repeat mode to save Before and After in a single archive. To also save the repeat on its own, pass `--evidence-file` with a separate new destination. The archive keeps the original as read at startup and the completed rounds even if the repeat stops early, collection fails, or you press Ctrl+C. The CLI attempts the requested evidence and comparison outputs independently. The final record lists only published paths. A publication failure exits 1 and reports the error, with reason `publication_failed` when collection had no prior failure. Open the archive in Diagnostics or use the CLI to compare or extract its watches offline.

Use **`--open-group`** to repeat from the CLI when the original group is gone. Omit `--tab`. Use `--dry-run` to preview the matching local profiles and `--profile NAME` to resolve an ambiguous address. The actual run opens only the archived addresses in a background group, emits a `group_opened` JSON record with the new tab and panes, then waits for their SSH connections before the first sample. Set `--connect-timeout` to change the 120-second wait. The archived round timeout still applies to each sample. A connection timeout ends the watch with zero rounds and preserves the opened group so you can inspect its sessions.

```powershell
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --repeat-watch .\watch.json --open-group --dry-run
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --repeat-watch .\watch.json --open-group --profile 'West backup' --evidence-file .\repeat.json
```

Direct control clients can send `open-ssh-group-health-watch-roster` with `window_id`, `name`, an `addresses` array, optional `profiles`, and optional `dry_run`. Use the launch reply's `roster_token` as `expected_roster` on each `ssh-group-health-snapshot` request. Set `wait_connected_seconds` on the first snapshot to wait for every connection in that roster before measuring it.

The CLI compares two completed or partial watch archives offline and writes JSON or Markdown.

```powershell
w11term-cli compare-ssh-group-health-watches .\before-watch.json .\after-watch.json
w11term-cli compare-ssh-group-health-watches .\before-watch.json .\after-watch.json --format markdown --output-file .\watch-comparison.md
w11term --open-group-health-watch .\before-watch.json --compare-with .\after-watch.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-watch --file .\before-watch.json --compare-with .\after-watch.json
```

The comparison matches SSH endpoints by account, host, and port. It counts passed, exceeded, inconclusive, and absent host results across each watch's completed rounds. An absent round has no check row for that endpoint. A zero-round watch records no observations. Each side includes the first breach's round number, completion time, and original checks if a breach was observed. JSON keeps the recorded timestamp offset. Diagnostics and Markdown display the client machine's local time. The comparison reports whether the baseline SHA-256 and policy limits match, and shows each watch's results under its own limits. A valid comparison exits 0 even when a watch recorded a breach.

Add `--require-passing-repeat` to use a comparison as a rollout gate. Before supplies the baseline, numeric limits, sample count, interval, round timeout, and SSH roster. If Before recorded no rounds, the gate can use its embedded baseline roster or a verified matching baseline from After. After must sample the same roster in every round. Each After round must finish later than Before's last round, or later than Before's save time when Before recorded no rounds. A completed passing repeat exits 0. A comparable repeat that stopped on a breach exits 2. The gate exits 1 when the inputs changed, After has rounds that finished too early, the roster could not be verified, or the repeat is incomplete or inconclusive. The comparison shows the gate in Diagnostics and Markdown and includes a `repeat_gate` object in JSON. The flag also works with a portable comparison archive.

```powershell
w11term-cli compare-ssh-group-health-watches .\comparison.json --require-passing-repeat
```

## Compare rollout watches

Use `--require-no-regressions` to gate on newly exceeded hosts. This gate requires the same inputs, matching verified SSH rosters, and later After rounds. A host with a recorded breach on both sides can still pass this gate. Exit 2 means a host went from passing every planned Before round to exceeding a limit in After, even if evidence for another host is incomplete. Exit 0 requires at least one verified pair and conclusive outcomes for every host in the verified roster. Exit 1 covers mismatched inputs or order, unresolved hosts without a verified regression, and command errors. The **Regression gate** in Diagnostics and Markdown uses the same verdict. JSON includes `regression_gate` with `outcome`, `verified_pairs`, `regressions`, and `issues`. It includes `unresolved_hosts` when roster-wide counts can be verified. Choose one rollout flag per invocation. Both work with portable archives.

```powershell
w11term-cli compare-ssh-group-health-watches .\comparison.json --require-no-regressions
```

Pass `--policy PATH` or inline Health limits to recheck both sides under the same policy. The comparison shows the recorded verdicts alongside the rechecked verdicts. Host counts, peaks, and both rollout gates use the shared policy. An archive restores its saved shared policy when opened. Pass different limits to override it, or use `--recorded-policies` to compare the original verdicts. Either choice can be saved as a new archive.

In Windows Diagnostics, use **Choose shared policy…** in the watch comparison toolbar to open a saved Health policy. Breach and peak links open the matching round and host under that policy. **Use recorded policies** restores each watch's saved verdicts. Markdown export includes the active policy and its verdicts.

Choose **Swap Before and After watches** to exchange the sides and recalculate both gates in that order. The view keeps the current search, evidence filter, and shared policy. Round links and exports follow the new order, and a swapped archive can be saved as a new comparison. Use `--swap` on the CLI with two watch files or a comparison archive.

Use **Host evidence** to find hosts with breaches in After only, Before only, or both watches. **No observed breach** can also include hosts with missing or inconclusive results. **Gaps in Before**, **Gaps in After**, and **Gaps in either watch** find hosts with inconclusive outcomes, missing host entries in recorded rounds, or a watch with zero recorded rounds. The watch summary shows how many planned rounds completed. Each filter uses the active policy and combines with host search. Both rollout gates evaluate the full comparison regardless of the shown host count.

Choose **Regressed** for hosts that passed every planned Before round and exceeded at least one After round. **Recovered** requires a Before breach and a pass in every planned After round. The watch baselines, effective policy limits, sample count, interval, and timeout must match. A breach is conclusive even when it stops the watch early. An unrecorded round, missing host, or inconclusive reading prevents a passing result for that host. Other hosts' coverage does not affect this comparison. Swapping Before and After reverses the direction of the change.

Use **Host order** to sort the shown hosts by SSH address, host name, most After breaches, or most After gaps. The last two orders rank counts across recorded After rounds. Equal values follow SSH address order. The selected order applies to the shown-host report and uses the current After watch after a swap.

In the CLI, use `--host-query TEXT` for case-insensitive words in the host name or SSH address and `--host-evidence FILTER` for the same evidence choices. Values are `all`, `any-breach`, `after-only`, `before-only`, `both-breached`, `no-breach`, `regressed`, `recovered`, `either-gap`, `after-gap`, and `before-gap`. Use `--sort ssh-address|host-name|after-breaches|after-gaps` for the same ordering options. Choose comparison JSON or Markdown for these options. Each JSON host row includes `before_outcome`, `after_outcome`, and `change`. Reports with a host filter or sort also add `host_selection` with the query, evidence filter, sort order, shown and total host counts, source names, and the scope of both gates. Markdown uses the same format as **Export shown hosts as Markdown…**.

```powershell
w11term-cli compare-ssh-group-health-watches .\comparison.json --host-evidence after-gap --sort after-gaps --format markdown
```

Use **Repeat watch** in the comparison and choose **Repeat Before watch…** or **Repeat After watch…**. The selected watch needs an embedded baseline. The review shows the policy, schedule, and matching SSH hosts before you start in an open group or choose profiles for a new group. A shared policy active in the comparison applies to the repeat and to the next **Compare with original…**. With recorded policies selected, the repeat uses the chosen watch's recorded policy. In either case the next comparison keeps that watch as its original evidence.

```powershell
w11term-cli compare-ssh-group-health-watches .\comparison.json --policy .\revised-policy.json --format markdown
```

**Show peak increases** in Diagnostics displays each host's highest observed increase for every metric covered by the watch's policy. The JSON `peaks` object and Markdown report include the same data. A zero is a measured result. An unmeasured metric shows a null peak and its zero coverage. Each peak records how many of the completed rounds measured that metric, the earliest round that reached the peak, and that round's completion time. Select a peak in Diagnostics to inspect its original round, even if the host passed that round.

Choose **Compare host history…** on a host in the comparison to view its Before and After readings on the same scale. Select CPU, RAM used, one-minute load, **Root (/) space drop** or **Root (/) inode drop**, then choose a round to read both local timestamps and verdicts. Columns align by recorded round number. Each watch keeps its own baseline and schedule, and a missing round or reading leaves a gap. An active shared policy applies to both charts. With recorded policies selected, each chart marks its own limit.

Choose **Save host comparison as JSON…** to export both watch histories for that host. In the CLI, add `--host` to the comparison command. The report includes both schedules, original timestamps, exact measurement deltas, and the effective policy for each watch. With a shared policy, each host entry also includes its recorded verdict. A recorded round with no matching host has `"host":null`. Use `--require-passing-repeat` on the whole group comparison to evaluate the rollout gate.

```powershell
w11term-cli compare-ssh-group-health-watches .\comparison.json --host ops@web:22 --output-file .\host-comparison.json
```

Use **Export watch comparison** on a pair of watches or a reopened archive. **Export full comparison as Markdown…** includes all hosts. **Export shown hosts as Markdown…** includes the filtered host rows, source labels, active policy, search and evidence filter, and the number of shown hosts. The Markdown identifies the repeat gate as a result for the full comparison.

Choose **Save watch comparison…** in the same menu to keep both original watches and any active shared policy in one archive. Saving checks that the source still matches the comparison you opened. After saving, **Open saved diagnostic…** reopens the archive independently of the original files. Choose another shared policy or **Use recorded policies** to save a new copy with that choice. Archives with a shared policy use format version 2 and require a build that supports it.

```powershell
w11term-cli compare-ssh-group-health-watches .\before-watch.json .\after-watch.json --format archive --output-file .\watch-comparison.json
w11term-cli compare-ssh-group-health-watches .\watch-comparison.json --format markdown
w11term-cli extract-ssh-group-health-watch .\watch-comparison.json --side after --output-file .\after-watch.json
w11term --open-group-health-watch-comparison .\watch-comparison.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-watch-comparison --file .\watch-comparison.json
```

Version 1 archives use kind `w11term-ssh-group-health-watch-comparison-archive`. They keep Before and After in the chosen order, carry the source file names, and preserve the embedded watch documents and exact number tokens. Each watch is still limited to 128 MiB. The archive reader validates both watches, including when extracting a single side.

From either comparison view, inspect the Before or After watch to browse its original rounds. A host’s breach button opens the corresponding round and puts that host first. Back restores the comparison and its host filter. If a source file or the comparison archive changes while the comparison is open, reopen it before drilling into the new data.

## Save and reuse group Health policies

Use `save-ssh-group-health-policy` to write limits to a new JSON file. Both the offline and live checks accept the same file through `--policy`. Each invocation accepts either a policy file or inline limits.

~~~powershell
w11term-cli save-ssh-group-health-policy --max-cpu-increase-pp 10 --max-ram-increase-mib 512 --max-load-increase 0.250 --output-file .\rollout-policy.json
w11term-cli check-ssh-group-health .\before.json .\after.json --policy .\rollout-policy.json
w11term-cli --pid 12345 check-live-ssh-group-health --window 1 --tab 9 --baseline .\before.json --policy .\rollout-policy.json
~~~

Version 1 policies use the kind `w11term-ssh-group-health-policy`. The policy file and the resulting check report both record the effective `limits` in hundredths of a CPU percentage point, bytes of used memory, bytes of root space lost, counts of free inodes lost, and thousandths of one-minute load.

The Windows group Health comparison also accepts this file through **Open policy…**. It evaluates the two reports already shown and displays each metric's limit and outcome. Choose **Change policy…** to apply a different saved policy to the same comparison.

Use **New policy…** or **Edit policy…** in the comparison to create or revise a policy. The editor accepts CPU percentage points with up to two decimals, whole MiB or exact bytes for RAM and root space, a whole count for the inode drop, and load with up to three decimals. Leave a field blank to skip that metric. **Save and apply…** saves a policy that the CLI can also read with `--policy` and applies it to the reports already shown.

In the comparison, **Save check report…** writes the displayed policy result in the `w11term-ssh-group-health-check` JSON format described above. It uses the readings and limits that were in view when you opened the Save dialog.

## Reopen a saved group Health check

Choose **Open saved diagnostic…** and select a check report from Windows, `check-ssh-group-health`, or `check-live-ssh-group-health`. Diagnostics shows the overall verdict, baseline and current scope, effective limits, and per-host checks. The outcome filter lets you inspect failures and missing readings separately. The report opens independently of its sources and policy file.

~~~powershell
w11term --open-group-health-check .\group-health-check.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-check --file .\group-health-check.json
~~~

## Compare saved SSH group Health checks

In Diagnostics, choose **Compare saved diagnostics…** and select two check reports in Before and After order. Recent diagnostics keeps the pair. **Changes only** shows changes in verdict or roster membership. The same comparison is available offline from the CLI.

~~~powershell
w11term-cli compare-ssh-group-health-checks .\before-check.json .\after-check.json --changes-only
w11term-cli compare-ssh-group-health-checks .\before-check.json .\after-check.json --format markdown --output-file .\review.md
w11term --open-group-health-check .\before-check.json --compare-with .\after-check.json
~~~

Hosts are matched by SSH username, host, and port. With matching limits and baseline, Passed to Exceeded is a regression and Exceeded to Passed is a recovery. Inconclusive transitions and missing or added hosts have their own statuses. When either the baseline or limits differ, matched hosts show both verdicts with a **Not comparable** status.

New check reports include the SHA-256 of the baseline data serialized by w11term. Whitespace in the source file does not affect the digest. When either saved check predates that digest, the comparison uses the recorded baseline group name and completion time and labels this match in the output.

The **Memory** section compares saved host swap-in, swap-out, and major page fault rates. **Process major page faults** ranks the measured process groups by the largest rate seen on either side. A group combines the processes with that exact name, with coverage shown for each snapshot. A partial rate is labeled **At least** and the comparison gives a delta only when both scans and matching groups are complete. In a single snapshot, the section ranks measured PIDs.
