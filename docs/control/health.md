# Collect SSH Health snapshots and history

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Collect an SSH Health snapshot](#collect-an-ssh-health-snapshot)
- [Read or wait for a RustMUSH HUD field](#read-or-wait-for-a-rustmush-hud-field)
- [Wait for an SSH Health threshold](#wait-for-an-ssh-health-threshold)
- [Check saved SSH Health snapshot budgets](#check-saved-ssh-health-snapshot-budgets)
- [Save retained SSH Health history](#save-retained-ssh-health-history)
  - [Capture the kernel journal for a saved OOM increase](#capture-the-kernel-journal-for-a-saved-oom-increase)
  - [Share a recorded OOM incident](#share-a-recorded-oom-incident)
- [Record SSH Health for a fixed duration](#record-ssh-health-for-a-fixed-duration)
- [Compare saved SSH Health histories](#compare-saved-ssh-health-histories)
- [Check saved SSH Health history budgets](#check-saved-ssh-health-history-budgets)
  - [Check saved memory activity budgets](#check-saved-memory-activity-budgets)
  - [Check saved disk timing budgets](#check-saved-disk-timing-budgets)
- [Check OOM kills in a saved SSH Health history](#check-oom-kills-in-a-saved-ssh-health-history)
- [Record process storage I/O for a fixed duration](#record-process-storage-io-for-a-fixed-duration)
- [Read the journal around a process storage peak](#read-the-journal-around-a-process-storage-peak)
- [Check saved process storage history budgets](#check-saved-process-storage-history-budgets)
- [Check saved SSH descriptor peaks](#check-saved-ssh-descriptor-peaks)

## Collect an SSH Health snapshot

When the host supplies comparable timing counters, each block device's `interval.timing` object includes `read_wait_micros` and `write_wait_micros` for completed requests, and `average_queue_thousandths` for the mean requests in flight over the interval. Unavailable readings are `null`, including wait times when no request of that direction completed. Older snapshots and intervals without any timing omit the object.

Run `w11term-cli ssh-health-snapshot --pane ID [--connection-generation N] [--processes] [--process-io] [--output-file PATH]` against a connected Linux SSH pane. The command takes two bounded readings on sibling SSH channels and waits one second between them. The interactive pane remains available and the command leaves focus and the sidebar alone. Add `--processes` to include process CPU and resident memory, or use `--process-io` to include those readings and process storage I/O.

The reply includes `pane` and `connection_generation`. It includes the versioned `snapshot` object by default. With `--output-file`, it writes the snapshot to a new JSON file and returns `snapshot_path`. The file opens in the SSH Health viewer and uses Windows-local offsets for both sample timestamps. A requested generation must match the pane's current authenticated connection. Closing or replacing that connection interrupts collection.

The optional `mount_coverage` and `capacity_coverage` fields describe the disk sections independently. Mount inventory can be `complete`, `partial`, or `unavailable`. Capacity also supports `timed_out`. Incomplete scans can still include usable `mounts` and `space` readings. Older snapshots may omit both fields.

Each entry in `mounts` can include `inodes` with integer `total` and `free` counts from the same local filesystem reading as `space`. A missing or null object means unavailable. Only a positive total with zero free indicates exhaustion. Snapshot comparisons calculate inode changes only for matching mounts with two valid observations.

`memory.activity` contains the available swap-in and swap-out rates in millipages per second and the major page fault rate in millifaults per second. Divide the integer values by 1,000 for the rates shown in the app. For example, 190 means 0.190 pages/s or faults/s, according to the field. The counters are independent, so a reset or missing value can leave one rate unavailable while another remains measured. Each rate requires comparable samples on the same known Linux boot. [Linux virtual memory counters](https://man7.org/linux/man-pages/man5/proc_vmstat.5.html)

The `memory` object includes `oom_kills_since_boot` and `oom_kills_since_previous_sample`. The interval count needs two readings with a known matching boot ID and a nondecreasing counter. Missing or incomparable values are `null`. The Memory panel’s journal link uses the Windows time from the start of the earlier probe to the end of the later probe. The Windows and Linux clocks should agree when matching those times to the journal.

The direct request uses `verb: "ssh-health-snapshot"` with `pane`, optional `connection_generation`, optional booleans `processes` and `process_io` (both default false), and optional absolute `output_file`. When collected, `snapshot.processes.storage_io` includes `readable_processes`, `interval_seconds`, and `baseline_partial`. Each process entry then has a `storage_io` object with `read_bytes_per_second` and `write_bytes_per_second`, or `null` if its rate is unavailable. The interval and baseline coverage are `null` when the samples cannot be compared.

With either process flag, each process entry also includes `major_millifaults_per_second`. Divide by 1,000 for major page faults per second. A rate requires two comparable samples for the same PID and process start time. An unavailable rate is `null`.

## Read or wait for a RustMUSH HUD field

Connect a character in a RustMUSH SSH pane on a server that supports the `tui snapshot` exec request. The welcome screen can accept SSH while the game still refuses snapshots. Each probe opens a short-lived SSH channel alongside the shell. It leaves the keyboard, focus and screen alone.

Inspect the server's fields first. These examples wait for TUI mode or for two panel feeds using the [RustMUSH snapshot fields](https://github.com/conclavio/rustmush/blob/7620f32fb20ec6be37c26f6f8aadb797ce3c9c61/crates/mush-net-ssh/src/tui/app/snapshot.rs).

```powershell
$reply = w11term-cli rustmush-tui-snapshot --pane 4 | ConvertFrom-Json
if (-not $reply.ok) { throw $reply.error }
$reply.result.snapshot
$generation = $reply.result.connection_generation
w11term-cli wait-for-rustmush-tui --pane 4 --connection-generation $generation --pointer /mode --equals tui --timeout 10
w11term-cli wait-for-rustmush-tui --pane 4 --connection-generation $generation --pointer /panels/connection/panelFeedCount --equals-json 2
```

The JSON Pointer starts inside `snapshot`. Use `/panels/advertisedPanels/0` for the first advertised panel. Escape a slash in a key as `~1` and a tilde as `~0`. A pointer must begin with `/` and fit in 1,024 UTF-8 bytes. Choose `--equals` for literal text or `--equals-json` for a JSON string, number, boolean or null. A missing field never matches, even with `--equals-json null`.

The wait checks as soon as the connection allows. Subsequent probes start 500 ms after each miss for the first four retries, then spread out on longer waits. Each wait uses at most 32 probes. Probes share a 200 ms minimum spacing with one-shot snapshots. Each consumes one of the [server's 256 auxiliary channel opens per connection](https://github.com/conclavio/rustmush/blob/7620f32fb20ec6be37c26f6f8aadb797ce3c9c61/crates/mush-net-ssh/src/server.rs). A short-lived state between samples may go unseen. The timeout defaults to 30 seconds and accepts 1 to 3,600 seconds. Even without a generation argument the wait stays on the original connection. A timeout, failed probe, invalid snapshot or disconnected pane ends the wait with an error.

Both replies include `pane`, `connection_generation` and the full `snapshot`. The wait returns the first match and the number of `samples` including that match. The pipe verbs are `rustmush-tui-snapshot` and `wait-for-rustmush-tui`. For a wait, send the expected value in its original JSON type.

```json
{"verb":"wait-for-rustmush-tui","pane":4,"connection_generation":2,"pointer":"/mode","equals":"tui","timeout_seconds":10}
```

## Wait for an SSH Health threshold

`w11term-cli [--pid PID] wait-for-ssh-health --pane ID [--connection-generation N] --metric METRIC [--mount PATH | --interface NAME | --device NAME] [--at-least THRESHOLD | --at-most AMOUNT] [--consecutive N] [--timeout SECONDS] [--output-file PATH [--processes] [--process-io]]`

Wait for Linux to report that all non-idle tasks stalled on I/O for at least 0.50% of the last ten seconds. Save the first matching sample for comparison with a healthy snapshot.

```powershell
$file = "io-stall-$(Get-Date -Format yyMMdd_HHmmss).json"
$reply = w11term-cli wait-for-ssh-health --pane 4 --metric io-full --at-least 0.50 --timeout 120 --output-file $file | ConvertFrom-Json
if ($reply.ok) { $reply.result.hit }
```

| Metric | Threshold |
| --- | --- |
| `cpu`, `core` | Total CPU or any single logical CPU, 1–100 whole percent |
| `disk-busy` | Percentage of the interval a block device spent handling I/O, 1–100 whole percent. Use `--device NAME` for one device or omit it for the busiest device each interval. |
| `disk-read-wait`, `disk-write-wait` | Average wait per completed read or write on `--device NAME`. Use `--at-least` in positive milliseconds with up to three decimal places. |
| `ram`, `swap`, `root` | Used RAM, swap or root filesystem, 1–100 whole percent |
| `ram-available` | Available RAM at or below `--at-most SIZE`. Use a whole byte count or a binary unit such as `1GiB`. |
| `swap-in`, `swap-out`, `major-page-faults` | Swap pages or major faults per second at or above `--at-least RATE`. Use a positive decimal such as `0.2`. |
| `root-inodes` | Inodes in use on `/`, 1–100 whole percent, rounded down. 100 means no free inodes. |
| `mount`, `mount-inodes` | Space or inodes in use at `--mount PATH`, 1–100 whole percent. Space rounds up like `df`. Inodes round down. |
| `mount-free` | Available bytes at `--mount PATH`, at or below `--at-most SIZE`. Use a whole byte count or a binary unit such as `5GiB`. |
| `mount-free-inodes` | Free inodes at `--mount PATH`, at or below `--at-most COUNT`. Use a whole number. |
| `cpu-some`, `memory-some`, `memory-full`, `io-some`, `io-full` | Linux pressure stall average over 10 seconds, 0.01–100 percent with up to two decimal places |
| `oom` | Omit `--at-least`. Wait for an increase in the kill count on the same boot |
| `network-rx`, `network-tx` | Received or transmitted bytes per second on `--interface NAME` at or above `--at-least RATE`. Use a positive whole byte count or a binary unit such as `10MiB`. |
| `packet-problems` | Use `--interface NAME` to wait for a new kernel receive or transmit error or drop. Omit thresholds and `--consecutive`. |

The command uses the [Health watch rules](../guide/health.md#pause-on-a-spike) on its own SSH tool channel. It samples immediately and then about every five seconds without opening Health, changing focus, pausing graphs or creating inbox alerts. A matching first reading counts for gauges. CPU, disk I/O, memory activity, OOM and all three network metrics require two comparable readings. Missing data never matches. A short spike can fall between samples.

Wait until available RAM is 1 GiB or less. Omit `--mount`, `--device` and `--interface`.

```powershell
w11term-cli wait-for-ssh-health --pane 4 --metric ram-available --at-most 1GiB --timeout 120
```

Use whole bytes, including zero, or whole multiples of KiB through EiB. The CLI and the dashboard use Linux `MemAvailable`. If Linux omits it, both estimate available RAM by adding free memory, buffers and cache. They cap the result at total RAM. The hit reports `available_bytes` and `limit_bytes`.

Wait for the host to swap out at least 0.2 pages per second for two consecutive intervals. One page over exactly five seconds meets this threshold.

```powershell
w11term-cli wait-for-ssh-health --pane 4 --metric swap-out --at-least 0.2 --consecutive 2 --timeout 120
```

Use `swap-in` for pages read from swap or `major-page-faults` for major faults per second. All three require a positive number with up to three decimal places and no unit suffix. A missing or reset counter breaks the streak for that metric. Each rate needs two readings from the same known Linux boot.

On the pipe, send a positive integer `limit_thousandths` for these rates. For example, `200` means 0.2 pages or faults per second. The hit reports the final interval’s `rate_thousandths` and `limit_thousandths`.

This example waits until `vda` is busy at least 75% of the time for three consecutive intervals.

```powershell
w11term-cli wait-for-ssh-health --pane 4 --metric disk-busy --at-least 75 --device vda --consecutive 3 --timeout 120
```

A disk can be slow even at low utilization. This example waits for completed reads on `vda` to average at least 2.125 ms in each of two consecutive intervals.

```powershell
w11term-cli wait-for-ssh-health --pane 4 --metric disk-read-wait --device vda --at-least 2.125ms --consecutive 2 --timeout 120
```

Use `disk-write-wait` for writes. The `ms` suffix is optional. An interval with no completions in the selected direction or missing timing counters breaks the streak. The hit identifies the device by `major` and `minor`. It gives the final interval average and threshold in microseconds as `wait_micros` and `limit_micros`.

All three disk I/O metrics require a valid boot ID and a nonzero disk sequence number. Older hosts can show busy time in a snapshot but lack the identity information needed to satisfy a wait.

Use the exact kernel name from `block_io.devices[].name` in `ssh-health-snapshot` (pipe field `device`). A name such as `vda` or `nvme0n1` starts with an ASCII letter or digit and can contain up to 63 ASCII letters, digits and `._-!+` characters in total. The first valid match pins the boot, name, major and minor numbers and disk sequence. Start a new wait after reboot or device replacement.

Only `disk-busy` lets you omit `--device` to check the busiest measured device each interval. Different devices can satisfy successive intervals. The hit identifies the final device by `major` and `minor`, with its busy `percent` and the `limit`. To investigate a high reading, check wait times and queue depth in the [snapshot](#collect-an-ssh-health-snapshot).

For example, wait for `eth0` to receive at least 10 MiB per second for three consecutive intervals. Use `network-tx` to check outgoing traffic.

```powershell
w11term-cli wait-for-ssh-health --pane 4 --metric network-rx --interface eth0 --at-least 10MiB --consecutive 3 --timeout 120
```

Each rate is the average for one interval. The CLI accepts `10MiB`, `"10 MiB/s"` or `10485760` for the same rate. The hit includes `ifindex`, `bytes_per_second` and `limit_bytes_per_second` for the final matching interval.

To detect a new packet error or drop on the same device, omit the rate.

```powershell
w11term-cli wait-for-ssh-health --pane 4 --metric packet-problems --interface eth0 --timeout 120
```

For all three network metrics, use the exact interface name from `ssh-health-snapshot` (pipe field `interface`). Names are case-sensitive and limited to 15 UTF-8 bytes. Even `any` and numeric names match only a device with that name. The first valid reading pins the boot ID, name and kernel interface index. Start a new wait after a reboot or interface replacement. Existing counts and counter resets do not trigger a hit.

The `packet-problems` hit contains `ifindex` and the increases in `receive_errors`, `receive_drops`, `transmit_errors` and `transmit_drops` over the matching interval. The interface name stays out of the hit. A saved snapshot includes the names and readings for all sampled interfaces.

Use `w11term-cli wait-for-ssh-health --pane 4 --metric root-inodes --at-least 95 --timeout 120` to detect inode pressure even when the root filesystem has space for more data. A match returns `hit.metric` of `root-inodes` with `percent` and `limit`. The separate `root` metric measures disk space.

For a separate volume, look up its exact mount point in `ssh-health-snapshot`. For example, wait for the volume mounted at `/data archive` to reach 90% usage on two consecutive readings.

```powershell
w11term-cli wait-for-ssh-health --pane 4 --metric mount --mount "/data archive" --at-least 90 --consecutive 2 --timeout 120
```

All four mount metrics require `--mount` (pipe field `mount`). Use an absolute UTF-8 Linux path with no trailing slash except for `/`. The path is matched literally against the sampled mount table. A subdirectory or a path with different capitalization won’t match. The first visible match pins the mount ID, path, filesystem type, device and available boot identity for that wait. Missing readings or a different mount at the same path break the consecutive count. If the volume was replaced, start a new wait. A percentage hit includes `mount_id`, `metric`, `percent` and `limit`. A saved snapshot includes the mount paths.

To check how much a volume can still hold, use an absolute limit. These examples wait for 5 GiB or less of available space on `/var` and for 1,000 or fewer free inodes on `/`.

```powershell
w11term-cli wait-for-ssh-health --pane 4 --metric mount-free --mount /var --at-most 5GiB --timeout 120
w11term-cli wait-for-ssh-health --pane 4 --metric mount-free-inodes --mount / --at-most 1000 --timeout 120
```

Both accept zero to wait for exhaustion. For space, the CLI accepts whole bytes and whole multiples of binary units from KiB through EiB (use `1536MiB` for 1.5 GiB). The comparison uses available space, excluding blocks reserved for privileged users. The probe measures local filesystems only. An unavailable measurement, including a negative available-space value, never counts as zero. Hits include the numeric `mount_id`, the metric and either `available_bytes` and `limit_bytes` or `free_inodes` and `limit_inodes`.

To ignore isolated spikes, use `--consecutive` with a positive whole number of readings. For example, wait for three high RAM readings in a row and capture the processes present at the third.

```powershell
w11term-cli wait-for-ssh-health --pane 4 --metric ram --at-least 90 --consecutive 3 --timeout 120 --processes --output-file high-ram.json
```

The default is one. For longer runs, a missing or nonmatching reading, changed boot ID, repeated or decreasing uptime, or a gap of at least ten seconds in server uptime breaks the run. CPU, disk I/O, memory activity and network metrics need a fresh baseline after a gap. For `core`, any core may meet the threshold on each reading. Omit `--consecutive` for `oom` and `packet-problems`, which match on the first increase. Usage between samples can vary.

The pipe accepts the optional integer `consecutive`. When greater than one, the result includes `consecutive` for the matching run and `samples` for all probes including baseline and misses. Allow more than five seconds per interval. For example, three RAM readings need a timeout above ten seconds. Three CPU, disk I/O, memory activity or network throughput readings need more than fifteen seconds because the first probe establishes a baseline.

The timeout defaults to 30 seconds and accepts 1–3600. The wait fails on timeout, probe error or a changed SSH connection. Supply `--connection-generation` from `wait-ssh-connected` to reject a reconnect that occurred before the wait started.

The pipe verb is `wait-for-ssh-health`. Send `pane` and `metric`. Percentage metrics use `limit_basis_points` in hundredths of a percent. For example, 75% RAM is `7500` and 0.50% I/O pressure is `50`. For `disk-read-wait` and `disk-write-wait`, send `device` and a positive integer `limit_micros` in microseconds. For `network-rx` and `network-tx`, send `limit_bytes_per_second` as a positive integer. Send `at_most` as a nonnegative integer in bytes for `ram-available` and `mount-free`, or as an inode count for `mount-free-inodes`. Omit all limits for `oom` and `packet-problems`. Optional fields are `connection_generation`, `timeout_seconds` and an absolute `output_file`.

The result includes `pane`, `connection_generation`, `sampled_at`, `samples` and a `hit` with the [health spike fields](events.md) for the metric. A successful file save adds `snapshot_path`. The new file holds the exact SSH Health snapshot without process details by default. On a first-sample hit, interval measurements are unavailable. A timeout creates no file and existing files are never replaced.

To see which programs were busy during a spike, add `--processes` when saving a snapshot. Use `--process-io` for CPU, resident memory and storage rates together. For example, `w11term-cli wait-for-ssh-health --pane 4 --metric core --at-least 90 --timeout 120 --process-io --output-file hot-core.json` captures the processes running when a logical CPU reaches 90%.

These options request process data on **every** probe, including the one before the hit. This adds work on the host and saves process names and IDs in the file. The pipe fields are `processes` and `process_io` (booleans). Both require an output path. A first-sample hit can show memory but has no earlier sample for rates. New processes, reused PIDs and unreadable counters can also leave rates unavailable.

## Check saved SSH Health snapshot budgets

Run `w11term-cli check-ssh-health BEFORE AFTER` with one or more of `--max-cpu-increase-pp N`, `--max-memory-drop-mib N`, and `--max-io-full-increase-pp N` to enforce regression budgets. A single self-contained comparison file also works. CPU checks aggregate utilization. Memory checks the loss of available memory. I/O checks the increase in the 10-second full-stall average. Percentage-point limits accept up to two decimals. Memory limits use whole MiB.

For process storage I/O, collect both snapshots with `ssh-health-snapshot --process-io` or save them while the **Storage I/O** sort is active. Use `--max-process-read-increase-bps 'worker name=1048576'` or `--max-process-write-increase-bps 'worker name=524288'`. Each limit uses whole bytes per second and sums all processes whose name exactly matches, including case. Repeat a flag for another process. A lower After rate counts as zero increase.

For major page faults, collect process readings with `ssh-health-snapshot --processes` or save a live snapshot while SSH Health is sampling processes. Use `--max-process-major-fault-increase-per-second 'worker name=0.625'` to check the group’s fault rate increase. The inclusive limit takes up to three decimal places. The JSON report expresses it in millifaults per second.

For a process budget to pass, both reports need complete scans of the processes visible to the SSH account and a measured rate for every matching process. An absent group, missing interval, or partial Before reading leaves the budget inconclusive. A partial After rate can prove an exceedance when its measured increase already exceeds the limit. Process checks include the exact name in `process`. When applicable, `before_lower_bound` or `after_lower_bound` marks a reported group sum as a lower bound and `minimum_observed` gives the increase established by a complete Before reading and a partial After reading.

Exit code 0 means all requested readings were available and within their limits. Exit code 2 means at least one measured change exceeded its limit. A stale snapshot gives exit code 1. Missing data gives exit code 1 when no available reading proves an exceedance. The JSON report includes the before and after readings, observed increase or loss, and each check outcome. Values use bytes for memory, bytes per second for process storage, and hundredths of a percentage point for CPU and I/O pressure. Add `--output-file PATH` to save the report on any of these outcomes.

With `--kind syscall-trace`, use `--working-report PATH` to attach the capture report for a single `--file` trace. Use `--failing-report PATH` for a single `--compare-with` trace. The viewer checks each report against the bytes it loads and includes the capture outcome and preset from the first view. Direct `open-diagnostic` requests use `working_report` and `failing_report` with absolute paths. The same flags work with `w11term --open-syscall-trace` when launching a diagnostic window directly.

For a CPU profile, pass `--before-report PATH` with `--open-cpu-profile` or `open-diagnostic --kind cpu-profile --file PATH`. Pass `--after-report PATH` with the profile supplied to `--compare-with`. Direct `open-diagnostic` requests use absolute `before_report` and `after_report` paths. The viewer opens with the verified sampling settings and remembers the report paths in Recent Diagnostics. If a supplied report fails verification, the open fails and a control request returns the verification error.

The same `--before-report` and `--after-report` options work with `--open-packet-capture` and `open-diagnostic --kind packet-capture`. The packet viewer verifies each supplied report before showing the capture or comparison. It remembers the verified report paths. If verification fails, the control request returns the error and the current capture or comparison stays in place.

```powershell
& $ctl --pid 12345 list-windows
& $ctl --pid 12345 open-diagnostic --window 1 --kind cpu-profile --file '.\before.folded' --compare-with '.\after.folded'
& $ctl --pid 12345 open-diagnostic --window 1 --kind packet-capture --file '.\before.pcap' --compare-with '.\after.pcapng'
& $ctl --pid 12345 open-diagnostic --window 1 --kind syscall-trace --file '.\before.strace' --working-report '.\before.json' --compare-with '.\after.strace' --failing-report '.\after.json'
```

**Activity** shows jobs started from the app in this window, with the original SSH endpoint, current state, and the latest result still available in each tool. Packet and syscall captures report their stop reason and saved path. Select an activity to return to the running job or its result even after switching panes. Linux performance triage shows the live count of checks that have finished, including checks that returned an error. **Stop and keep report** ends the collection early. The report retains collected output, labels unfinished checks as incomplete, and records that you stopped the collection.

## Save retained SSH Health history

Open **SSH Health** on a connected pane and wait for a sample. Run `w11term-cli ssh-health-history --pane ID [--connection-generation N] [--output-file PATH]` to read the two-minute history already retained by that window. The command uses no additional SSH probes and leaves focus and the sidebar alone. A requested generation must match the pane’s current authenticated connection.

To inspect the same readings in the GUI, click **Last sampled** in the SSH Health overview. **Recent SSH Health history** opens **Inspect interval** on the last sampled column. This uses the current pane and authenticated connection, starts no additional probe and writes no file. The view pauses the live overview until you choose **Return to SSH Health**. The terminal and any independent timed recording remain available. You can save the frozen JSON from the inspector or use **Compare with saved SSH Health history…**. The comparison labels this input **Frozen live history**. Returning to the inspector preserves the interval and baseline.

Each retained or timed bucket keeps its highest available swap-in, swap-out, and major fault rate under `peaks.memory.activity`. Compare histories to see each rate's peak, its sample time, and the number of intervals that measured it.

The reply includes `pane`, `connection_generation`, `sampled_at`, and `stale`. It includes the offline viewer’s versioned `history` object by default. With `--output-file`, it saves a new JSON file and returns `history_path`. A stale report contains the last good readings and their original Windows-local offsets. The command fails clearly when the pane has no retained sample or the destination already exists.

Each bucket keeps the largest measured read wait, write wait, and average queue depth for each block device in the optional `peaks.block_io.devices[].timing` object. The fields use the same units as snapshot timing. Missing readings remain gaps. Older history files open with the disk rates and busy time they captured.

In **Inspect interval**, CPU and RAM share a 0–100% scale. When rate samples are available, the network and disk plots line up below them. RX and TX share one scale, and reads and writes share another. Each pair scales to its highest reading in the window. A dot marks a missing measurement. A short bar on the bottom edge means zero. Each value is an interval peak, so two peaks in one column may have occurred at different times.

**Show pressure stalls** adds a plot on the same time axis when the history includes Linux pressure data. The resource picker lists only the recorded resources. The bars show the interval peaks of the 10-second averages in hundredths of a percent. **Some** measures time with at least one task stalled and **Full** measures time with all non-idle tasks stalled. Both rows use the same scale up to the displayed peak for the chosen resource across the recording. A row without any readings stays hidden. **Jump to peak** opens the corresponding pressure resource and preserves the baseline.

When the plot is open, **Full range** includes the chosen pressure series in the table, Markdown and reviewed analysis. The PSI rows use only measured values and keep an extra decimal place when a median falls between two hundredths of a percent. **Changes only** keeps spikes between equal endpoints. Closing the plot leaves the endpoint details and any staged excerpt intact.

Hover over any plot to see all the values for a column and the local time of its last sample. Click a column or use the interval picker to select it. The white underline marks the selection on each plot. **Use interval as baseline** adds a gold mark above that column.

To compare a spike with a nearby reading, open **Compare intervals** using the arrow beside the pin. Choose the previous or next sampled interval, or the earliest or latest if those differ. The menu shows the distance between intervals and skips gaps. The earlier interval becomes the baseline and the later one becomes the selection. The plotted devices and core stay the same. Choose **Clear interval baseline** to start another comparison.

Drag with the left mouse button to select a full range. The first and last sampled columns in the direction of the drag become the baseline and selection. Missing columns between them stay visible. A shorter selection leaves any existing baseline in place. On the CPU heatmap the starting row chooses the core. The report updates on release and keeps your **Changes only** setting.

Check **Full range** beside **Changes only** to include all columns between the pin and the selection, including both ends. The gold line spans the same range even when the selected interval is older. **Seen** counts measured values for that series out of all columns in the range. The table computes the median from recorded interval peaks, averages the two middle values for an even count, and gives the latest time for a tied maximum. Gaps stay out of the calculation. This describes the recorded peaks only. It cannot show how long a load lasted inside an interval.

The table follows the plotted CPU, RAM, selected logical CPU, pressure metrics, network interface and disk. **Changes only** keeps a row when its values differ or when the source is missing from some sampled intervals. A gap across the whole host affects coverage alone. The endpoint comparison below still shows differences between the two chosen columns. The Markdown export captures both views. Clearing the baseline resets both options.

Choose a **Peak** cell in the table to inspect that metric’s highest reading within the selected range. This opens a single interval, so logs and analysis apply to the peak alone. Explore other columns or change the plotted sources, then select **Back to range** beneath the charts to restore the previous endpoints, charts and filters. Pinning a new baseline, dragging a new range or restoring a view from the analysis heading replaces that return point.

**Show CPU cores** opens the group containing the busiest logical CPU in the selected interval. The heatmap shows up to eight recorded IDs at a time. Use the arrows to change groups and the CPU picker to select a row. Amber starts at 75% and orange at 90%. A dark blue cell represents a measured zero. A dot means that CPU has no reading. Hover for the exact core and host percentages or select a cell to keep that row and interval. **Jump to peak** on a logical CPU opens its group automatically. These controls use the saved readings and leave the baseline and device choices intact.

The viewer starts with the interface and disk that recorded the highest rate in either direction. If there are several, use the selector above each plot to switch sources. Interface indexes and disk sequences distinguish devices that reused a name. Switching keeps your selected interval and baseline. The measurements below the plots still cover every recorded source.

**Jump to peak** selects the interval and the device that produced the peak. For example, choosing a disk read wait switches the disk plot to that drive and keeps the current network interface. The menu includes the interface index or disk number and sequence when names repeat. A CPU, memory or pressure jump keeps both device choices. The baseline stays pinned.

**Processes at interval peaks** is available in recent live history. Health retains up to ten CPU and ten resident-memory rows for each interval from the existing process samples. Expand **CPU** or **Memory** in live Health to collect them. CPU requires two comparable samples. Each table shows its own sample time in the Windows time zone, including milliseconds. With several readings in one interval, the table follows the highest plotted host percentage. Ties use the newest matching process sample. A higher reading without a ranking leaves that table unavailable. CPU usage can exceed 100% across cores. RSS can count shared memory in several processes.

Pin a baseline to compare process rankings at the two endpoints. Match by PID and process start time within the history. A renamed process shows both names. Rows with two values appear first, ordered by absolute change. **Not listed** means the process was absent from a sampled ranking. **No sample** means the ranking was unavailable. Neither counts as zero. **Changes only** hides unchanged rows and keeps one-sided entries. CPU deltas use percentage points and RSS deltas use bytes.

Use **Search recent process rankings** to find a process across all recorded CPU and memory rankings, including earlier intervals. Enter an exact PID or words from a name in any order. Each process appears once, with the most recent name and local time that matched. A reused PID has a separate result. Choose a result to clear the search, open its matching interval and follow its charts. Clearing the field without choosing a result returns to your previous view. The search runs locally and only covers processes that appeared in the rankings.

Select a row in either table or its comparison to follow that process through the open history. The two charts show its CPU and RSS at the host peaks. Hover over a reading for the process name and local sample time. Dots indicate gaps or missing ranks. **Previous ranked interval** and **Next ranked interval** skip columns where neither ranking includes the process. Each peak button jumps to the latest occurrence of the highest recorded value for that metric. The pin and filters stay in place. **Close process history** hides the charts.

The charts use the original samples and never query a live PID. Process names, PIDs and start times from these rankings stay out of history JSON, Markdown and model previews. Timed recordings and reopened history files do not include the tables.

In **Inspect interval**, **Logs around sample…** opens a five-minute window around the selected measurement on the matching SSH pane. System and service journals use the history's `boot_id` when it was recorded, and their saved log snapshots include that boot ID. Older histories use the time window across available boots. Docker logs use the same time window.

With **Full range** enabled and two distinct sampled columns marked, **Logs between samples…** uses each column’s last recorded timestamp. It includes the whole second of each endpoint, even if you dragged backward. The displayed **Before** time is the first excluded second. Missing columns inside the selection stay in the query. These are observation times. A metric may have peaked earlier within its bucket. If the timestamps run backward in the recording or the query would exceed five minutes, the menu keeps the **Logs around sample…** label and behavior. Returning keeps the original selection, baseline and filters.

**Service journal** lists exact service instances found in up to 2,048 available journal entries in the window. The picker shows when it reached that limit. **Current services** switches to the live inventory and keeps the original time and boot filters when you open a unit's journal.

The direct request uses `verb: "ssh-health-history"` with `pane`, optional `connection_generation`, and optional absolute `output_file`.

Both retained and timed histories can include a bucket’s optional `oom_increase` object. Its `kills` count sums the increases observed in that bucket. The `from` and `observed_at` timestamps delimit the sampled window and keep their Windows offsets. A window can span missed probes. An absent object means the bucket has no recorded increase. Use **Inspect interval** to see the evidence offline or open its kernel journal from a matching SSH pane.

### Capture the kernel journal for a saved OOM increase

Run `w11term-cli ssh-health-oom-log --pane ID --history history.json --output-file kernel.txt` with an authenticated SSH pane for the recorded host, account, and port. The command selects the most recent recorded increase, queries the exact saved probe window on its Linux boot, and saves a normal SSH log snapshot. Open it in Diagnostics or share it alongside the Health history. The SSH shell and window focus stay available while the tool channel works.

Use `--seconds-before-latest N` to select a specific saved bucket. The interval age is one of 0, 5, …, 115 seconds. Use `--connection-generation N` to require a specific authenticated connection, or add `--original-timestamps` to keep the server's timestamps. The JSON reply includes the snapshot path, chosen bucket age, and original `oom_increase` evidence. A missing increase or endpoint mismatch fails before opening the journal channel.

The direct request uses `verb: "ssh-health-oom-log"` with `pane`, absolute `history_file` and `output_file` paths, and optional `seconds_before_latest_interval`, `connection_generation`, and `original_timestamps`.

### Share a recorded OOM incident

In the kernel journal opened from a recorded OOM increase, choose **Save OOM evidence bundle…**. The journal must show the incident's exact boot and time window with all severities. The export uses the displayed journal and the history already loaded in Health. A live incident can be saved while its evidence is still retained in the Health history.

```powershell
w11term-cli pack-ssh-oom-evidence health.json kernel.txt --output-file incident.w11oom
w11term-cli unpack-ssh-oom-evidence incident.w11oom --output-dir 'restored incident'
w11term-cli summarize-ssh-oom-evidence incident.w11oom
w11term-cli compare-ssh-oom-evidence before.w11oom after.w11oom
```

These commands work offline. Pack the snapshot from `ssh-health-oom-log` with the same Health history. When capturing an older bucket, pass the same `--seconds-before-latest N` while packing. The journal must match the endpoint, Linux boot, and exact probe window, with all severities and with no dropped or shortened lines in the snapshot header.

The bundle keeps the two original files and a SHA-256 checksum for each. In Diagnostics, choose **Open saved diagnostic…** and select the `.w11oom` file. Diagnostics verifies the bundle and opens its recorded OOM interval. Use **Open bundled kernel journal** to search the saved journal offline, then **Return to SSH OOM evidence** to return to the interval. Use `w11term --open-health-oom-evidence PATH` to open the same view at startup.

Unpacking restores `health.json` and `kernel.txt` to a new directory. The JSON receipt includes their paths and the selected OOM evidence. The pack and unpack commands require new destinations.

Expand **Kernel journal victims** in Diagnostics to see recognized kill records, including the task, PID, scope, UID and resident memory when reported. Adjacent kernel context for the same task and PID can identify the memory cgroup over its limit and the victim's own cgroup. Use the journal icon beside a victim to jump to its original line. Timestamps use the viewing machine's Windows time zone.

The summary command verifies the bundle before reading it and returns the sampled increase under `evidence` and the recognized records under `journal`. The journal count covers recognizable messages in the captured journal, while the sampled increase comes from the Linux counter. A journal with zero recognized records can still accompany an observed increase. The summary includes the first 64 records in journal order and reports additional recognized records and oversized lines skipped during scanning.

Use **Compare saved diagnostics…** to choose two OOM bundles. The view shows each endpoint, boot, sample window, counter increase and journal count. Groups match the exact task name, scope, and available cgroup paths across the two captures. A PID is specific to its own recorded kill. Each group shows the number of retained records and peak reported RSS on each side, and opens the first matching journal line. Swap Before and After to reverse the view.

The comparison CLI verifies both inputs and returns their separate summaries plus `groups`. It counts all recognized records for up to 256 distinct groups per side and reports ungrouped records separately. The `groups_complete` field is false when any records were left ungrouped or an oversized line was skipped. Groups with missing cgroup paths are distinct from groups with known paths. Use `w11term --open-health-oom-evidence before.w11oom --compare-with after.w11oom` to open the comparison directly.

When the kernel journal includes a named memory-controller dump for the same event and limiting cgroup, the victim also shows recorded memory, swap, combined memory and swap, or kernel-memory usage and limits as available. The kernel's `failcnt` is shown with each reading. Choose its journal icon to open the exact source line. The offline summary includes those readings under `cgroup_limits`, in bytes. Comparisons show the first matched dump per group on each side. [Linux memory-controller dump](https://github.com/torvalds/linux/blob/v6.12/mm/memcontrol.c#L1427)

## Record SSH Health for a fixed duration

The SSH Health sidebar offers **Record SSH Health history** beside the sample time. Choose a duration and keep working in the terminal while the original SSH pane records in the background. Return to the sidebar to save the completed history or cancel a recording in progress.

**Inspect SSH Health recording** opens the completed recording in the history viewer. You can compare its intervals, export an interval comparison, or save the recording as a history file from there.

Use **Compare with saved SSH Health history…** to compare a completed recording against a saved baseline before writing a history file. The comparison can save both inputs in a single archive.

Run `w11term-cli ssh-health-record --pane ID --seconds SECONDS [--connection-generation N] [--output-file PATH]` to collect a fresh history from an authenticated Linux SSH pane. Choose a multiple of five seconds from 5 through 115. The first sample starts immediately and a sample starts every five seconds through the requested duration. The command uses sibling SSH channels and works with the sidebar closed. You can keep typing in the pane, or use another tab. Each SSH transport supports one recording at a time.

The reply contains the same history and Windows-offset timestamps as the retained report, plus `successful_samples` and `missed_samples`. With `--output-file`, the CLI saves a new history file and returns `history_path`. Reopen it from Diagnostics or with `w11term --open-health-history PATH`. An unsuccessful first probe or a disconnected or replaced SSH connection ends the request with an error. Later probe failures leave gaps between successful samples, and a missed final sample marks the last retained reading stale. Closing the CLI during collection cancels the recording.

Each entry in `buckets[].peaks.network.interfaces[]` can include `packet_problem_peaks`. Its four counts (`receive_errors`, `receive_drops`, `transmit_errors`, `transmit_drops`) give the largest increases observed between consecutive samples for that interface during the interval. A zero means the counter was measured and stayed flat. A missing object means no comparable counters were available. The four peaks are independent and cannot be summed to recover an interval total.

Add `--oom-evidence-file incident.w11oom` to include OOM evidence in the same run. After saving or preparing the Health history, w11term uses the original SSH connection to capture the latest recorded increase’s kernel journal and write the bundle. If you also save the history to disk, the bundle contains those same bytes. The two destinations must be separate new files.

The reply’s `oom_evidence.status` is `saved`, `no-recorded-increase`, or `failed`. A saved result includes the bundle path and selected increase. A recording with no observed increase keeps its history and creates no bundle. If the journal or bundle write fails after recording, the response retains the history or its path, includes an error under `oom_evidence`, and the CLI exits 1.

The direct request uses `verb: "ssh-health-record"` with `pane`, `seconds`, optional `connection_generation`, and optional absolute `output_file` and `oom_evidence_file`.

## Compare saved SSH Health histories

Run `w11term-cli compare-ssh-health-history (BEFORE AFTER | ARCHIVE) [--format json|markdown] [--changes-only] [--output-file PATH]` to compare SSH Health histories from the sidebar or a timed recording. The command runs offline. It compares the maximum observed value for each metric over each file's full history. Use `--changes-only` to hide rows with equal peaks and equal measured interval counts. JSON is the default format. Markdown includes the source filenames, coverage, and Windows-local peak time in each resource group. Use `--output-file` to write a new report and return its path.

The versioned `w11term-ssh-health-history-comparison` JSON gives each input's endpoint, sample times, stale flag and measured intervals. `missing_intervals_within_span` counts gaps between the first and last recorded intervals. Each metric reports its peak, the most recent interval that reached it, and how many intervals measured it. Dates and offsets use the Windows time zone. Whole percentages use `percent`, pressure uses `basis_points` with 100 basis points per percentage point, and transfer rates use `bytes_per_second`. `delta` is After minus Before as a signed decimal string in the same scale, or `null` when either reading is missing.

The `network_receive_errors`, `network_receive_drops`, `network_transmit_errors` and `network_transmit_drops` metrics use `count`. Each compares the largest single counter increase for the interface. A change appears in `--changes-only` even when both byte rates stay flat.

Host-wide peaks can be compared across endpoints and boots. Per-core, interface, and device readings pair when the SSH endpoint and resource identity match. If the captures identify different Linux boots, the resource rows stay separate even when those identifiers match. Rows scoped to one endpoint or boot carry a `source` of `before` or `after` and a null delta. Interfaces use their raw name and index, and block devices use their raw name, number, and device sequence.

Expand **Compare OOM kills** to see the kernel OOM count over each history’s own retained sample window. Each count uses its own boot ID and cumulative counter readings. Missing or stale evidence leaves that side’s count unavailable, and a recorded increase can still be shown with its original probe window. With a matching active SSH pane, open that increase’s kernel journal on the capture’s recorded boot. Returning from the journal restores the comparison and its displayed order.

The JSON includes an `oom` summary under both `before` and `after`, with `observed_kills`, a reason when the count is unavailable, the sample span in milliseconds when a window exists, and `last_increase` when recorded. Markdown includes the count or reason and the last increase’s times. These summaries describe the captures and are included with **Changes only**.

The Windows comparison view offers **Journal around Before peak** and **Journal around After peak** for the selected measurement when the peak is available and the active SSH pane matches its recorded host, account, and port. Choose **System journal** or **Kernel journal** to open a five-minute window around the recorded peak on that SSH connection. Captures with a Linux boot ID limit the query to that boot. **Back to history comparison**, changing panes, or losing the connection restores the comparison, including the displayed order and disk timing budget inputs.

**Compare peak journals** matches each peak's recorded host, account, and port to a separate or shared connected pane in the current window. It uses the active pane for a matching endpoint, otherwise that endpoint needs exactly one matching background pane. Capture leaves the selected pane in place. The tool channels read each range in displayed order using each capture's boot ID when present. The resulting log comparison supports message filtering, original entry inspection, and saving a portable `.w11log` bundle. **Back to history comparison** cancels an in-progress collection or restores the original measurement from a completed result.

Set **Peak journal source** to **Kernel journal** for kernel records. For a systemd unit, choose **Service journal** and enter an exact service instance, such as `worker@demo.service`, to query that unit on both sides. The history comparison keeps this choice when you return from the logs.

The severity selector defaults to **All severities**. A narrower cutoff applies to both remote queries and is recorded in the resulting log comparison, including its saved archive. The history comparison keeps the selected cutoff when you return.

**Find services in peak windows** scans the newest 2,048 journal entries for each peak's range and boot. Each suggestion identifies the side or sides where it was seen. The picker indicates when a scan reaches its limit or a source is unavailable. An exact service name can still be entered manually.

`same_boot` is true or false when both boot IDs were captured, and null when either is unavailable. The report includes `before_boot_id` and `after_boot_id` when known. With an older capture that lacks a boot ID, comparisons still use the recorded resource identifiers and the viewer and Markdown report identify the missing boot evidence.

The JSON uses `disk_read_wait` and `disk_write_wait` in `microseconds`, and `disk_average_queue` in `thousandths_of_request`. The GUI and Markdown show waits in milliseconds and queue depth in requests.

Use `w11term-cli compare-ssh-health-history BEFORE AFTER --archive --output-file PATH` to save both validated recordings together. The versioned `w11term-ssh-health-history-comparison-archive` format carries each original filename and history under `before` and `after`. The Windows viewer saves the histories it loaded in the displayed order. Give `compare-ssh-health-history ARCHIVE` a single archive to generate the peak comparison again, or open it in Diagnostics.

## Check saved SSH Health history budgets

Run `w11term-cli check-ssh-health-history BEFORE AFTER` with one or more of `--max-cpu-peak-increase-pp N`, `--max-ram-peak-increase-pp N`, and `--max-io-full-peak-increase-pp N`. These limits apply to the increase in peak aggregate CPU utilization, RAM used as a percentage of capacity, and the ten-second full I/O stall average. Each limit accepts 0 through 100 percentage points with up to two decimal places. A lower After peak counts as zero increase.

`w11term-cli check-ssh-health-history ARCHIVE` accepts the same limits and checks the histories embedded in the archive.

Each checked metric needs at least two measured intervals in both histories. Use `--min-samples N` to choose a minimum from 1 to 24. A stale history, a missing peak, or insufficient measurements makes that check inconclusive. The first CPU sample of a timed recording establishes a baseline, so record for at least ten seconds to get two CPU measurements under normal conditions.

The command exits **0** when all checks pass, **2** when a qualified increase exceeds a limit, and **1** when the result is inconclusive or an error occurs. A qualified failure still returns **2** if another metric is inconclusive. The versioned JSON report includes the basis-point limits and increases, peak intervals and local timestamps, sample counts, and reasons for inconclusive measurements. Use `--output-file PATH` to save the report to a new file, including a report that records a failed or inconclusive budget.

### Check saved memory activity budgets

In an SSH Health history comparison, choose **Memory** and expand **Memory activity budgets**. Enter limits for peak swap in, swap out, or major page fault rates. The panel shows both peaks and their measured interval counts. Swapping Before and After recalculates the result with the same limits. **Save memory activity budget report…** exports the check as JSON.

Use `--max-swap-in-increase-pages-per-second N`, `--max-swap-out-increase-pages-per-second N`, or `--max-major-fault-increase-per-second N` with two histories or a comparison archive. These are inclusive limits on the rise in the observed peak. Limits accept nonnegative decimals with up to three fractional digits. A lower After peak counts as zero increase. A measured zero counts toward `--min-samples`, and a missing rate does not. Compare similar workloads and capture windows, especially when using histories from different machines.

The optional `memory_activity_checks` array reports each limit, observed increase, and peak in `millipages_per_second` for swap and `millifaults_per_second` for major faults. The same exit status rules apply when combining them with other limits.

### Check saved disk timing budgets

In an SSH Health history comparison, choose **Disk I/O**, select a device measurement, and expand **Disk timing budgets**. Enter one or more limits to see the measured peaks, sample counts, and result. Swapping Before and After recalculates the result using the same limits. Selecting another device starts a fresh draft. Choose **Save disk timing budget report…** to export the displayed check as JSON.

Use `--disk MAJOR:MINOR` with one or more of `--max-disk-read-wait-increase-ms N`, `--max-disk-write-wait-increase-ms N`, and `--max-disk-queue-increase N`. Take the device number from Disk I/O in the saved comparison. Wait limits are milliseconds and the queue limit counts average requests in flight. All three accept nonnegative decimals with up to three fractional digits. The limits can run alone or alongside the CPU, RAM, and stall checks. The same flags work with an archive.

A disk check needs the same SSH endpoint, the same Linux `boot_id`, and one identity for the requested device number in each history. The raw name and nonzero Linux device sequence must agree. A missing device, changed identity, unavailable sequence, or multiple identities for the number makes the disk checks inconclusive. Histories from different boots or without a boot ID are also inconclusive for disk timing. Stale histories and incomplete timing coverage follow the same rules as host checks. A measured zero counts toward `--min-samples`.

The optional `disk` object contains `device_number`, the Before and After boot IDs and identity lists, and `checks`. Each disk check identifies its metric and unit and reports the maximum and observed increases and peak evidence. Wait units are `microseconds` and queue units are `thousandths_of_request`. The top-level `checks` array and its `basis_points` unit remain the host metrics. The exit status reflects all requested checks.

## Check OOM kills in a saved SSH Health history

In Diagnostics, open an SSH Health history, or choose **Inspect SSH Health recording** after a timed capture. Expand **OOM kill budget** to see the first and last retained sample times and the count. **Maximum OOM kills** starts at zero for each newly opened history. The check updates as you edit it, and explains when the evidence is inconclusive. Choose **Save OOM budget report…** for the same versioned JSON used by the CLI.

Run `w11term-cli check-ssh-health-oom HISTORY --max-kills N` against a saved Health history or the JSON from `ssh-health-record`. The limit is inclusive. Use zero to require a capture with no OOM kills. The CLI reads the file locally and returns a versioned JSON report on stdout. Use `--output-file PATH` to save it to a new file.

The count is the difference between the first and last retained samples' cumulative Linux OOM counters. The report includes both times with their Windows local offsets. A gap between samples is covered when both endpoints are readable on the same known boot and the available counters are nondecreasing. The count covers the reported time span, beginning at the first retained sample.

Exit 0 indicates the limit passed, exit 2 indicates it was exceeded, and exit 1 indicates an inconclusive check or an error. An inconclusive report includes a reason and a null `observed_kills`. It covers stale histories, older histories without the required counters, histories without a boot ID, fewer than two samples, and inconsistent sample times or counters.

## Record process storage I/O for a fixed duration

In **SSH Health → Processes → Process I/O**, choose **Record process storage I/O** and select a duration. You can leave the inspector or close Health while it runs. Return to Health for the original endpoint, PID, progress, and cancellation. When the capture completes, **Inspect process storage recording** shows its charts and intervals before you save it. **Save process storage recording…** exports the same history format used by Diagnostics and the offline check.

From the recording inspector, choose **Compare with saved process storage history…** and select a baseline JSON file. The saved history is Before and the current recording is After. The charts share a scale and align buckets by age within each capture. **Back** returns to the same recording. **Save process storage recording…** is also available from the comparison.

Run `w11term-cli ssh-process-storage-record --pane ID --connection-generation N --process-pid PID --process-start-ticks TICKS --seconds 30 --output-file PATH`. Get the connection generation from `ssh-health-snapshot --pane ID --processes` and the PID and `start_ticks` from its process list. The command keeps sampling the original process and SSH connection while you use the terminal or switch tabs.

Choose a multiple of five seconds from 5 through 115. The first probe creates a baseline. Each later probe checks the original PID and start time again and measures the rates over the actual elapsed Linux time. A missed interval or decreasing counter leaves a gap. If the process disappears or its PID is reused after a measured rate, the recording keeps its earlier rates and adds `termination` to the report and reply. Other probe failures, connection changes, and recordings with no measured rates return an error. Closing the requesting CLI before sampling completes cancels collection. Each transport supports one timed Health, descriptor, or process storage recording at a time.

The command returns the pane and connection generation with `report_path` when saving to a new file or `report` when no output path is supplied. The JSON uses the same process storage history format as **Save storage history…** and records the requested duration in `recording_seconds`. Open it in Diagnostics or pass it to the budget checker. Use at least ten seconds for the default two-bucket check under normal sampling conditions.

The direct request uses `verb: "ssh-process-storage-record"` with `pane`, `connection_generation`, `process_pid`, `process_start_ticks`, `seconds`, and an optional absolute `output_file`.

## Read the journal around a process storage peak

In a process storage history, completed recording, or comparison, choose **Journal around storage peak…** and select a read or write peak with its system, kernel or service journal. A comparison labels the eligible peaks Before or After. A peak needs a measured rate and an active SSH pane whose host, account, and port match the capture. The journal uses that pane's existing SSH connection on a separate channel.

For any other reading, use the journal icon beside the interval age. Choose a system, kernel or service journal. In a comparison, choose **Before interval** or **After interval** for the side you want. Each side uses the recorded time of that observation, even when the two histories came from different days. The menu includes only sides with a matching SSH connection and at least one measured rate. A measured zero counts. Gaps have no action.

**Service journal** finds units in the newest 2,048 entries in the selected interval, including services that have since disappeared. Choose **Current services** to browse installed and loaded units while keeping the same time range.

The viewer starts with a five-minute range centered on the selected sample's recorded time. Equal peaks use the newest sample. The displayed range uses the Windows machine's local time and offset. **Back to storage history** restores the original view and its budget inputs. Switching panes or disconnecting also returns you to the capture.

## Check saved process storage history budgets

In a process storage comparison, expand **Peak budgets** and enter a read limit, a write limit, or both. The viewer updates the results as you edit and shows the exact increase in bytes per second and the measured bucket counts on each side. The minimum defaults to two buckets per direction in each capture. Limits belong to the open comparison. Set them again when reopening an archive.

Choose **Save budget report…** to write the current result, thresholds, and source details in the same versioned JSON format as the CLI. The report is available for passed, exceeded, and inconclusive checks.

Run `w11term-cli check-ssh-process-storage-history BEFORE AFTER` with one or both of `--max-read-peak-increase-bps N` and `--max-write-peak-increase-bps N`. Each limit is a whole number of bytes per second. A lower After peak counts as zero increase, and a peak exactly at the limit passes. Both captures can come from different process instances or hosts. Keep the workload and capture windows comparable.

Pass one saved comparison archive in place of the two paths to check the embedded Before and After histories offline.

Each checked direction needs two measured buckets in each history by default. Use `--min-samples N` to choose a minimum from 1 to 24. A measured zero counts and a missing rate leaves a gap. The check compares the highest observed rates over each full capture. The JSON includes both process identities, per-direction coverage, and each peak’s bucket age, actual sample interval, and timestamp in the viewing machine’s Windows time zone.

The command returns **0** if all limits pass, **2** if any adequately measured increase exceeds its limit, and **1** if no limit is exceeded and a result is inconclusive, or if an error occurs. Use `--output-file PATH` to write the versioned `w11term-ssh-process-storage-history-check` JSON to a new file. Stdout reports the file path and the budget result still determines the exit code.

## Check saved SSH descriptor peaks

Run `w11term-cli ssh-descriptor-record --pane ID --connection-generation N --process-pid PID --process-start-ticks TICKS --seconds 30 --output-file before.json` to record a fresh descriptor history with the sidebar closed. Get the connection generation from a successful `ssh-health-snapshot --pane ID --processes` reply and the PID and `start_ticks` from its process list.

Use a multiple of five seconds from 5 through 115. Sampling starts immediately on a sibling SSH channel. The final reading also captures the handle details. If the process disappears or its PID is reused after a count was collected, the report retains the recorded counts and uses the last observation as its snapshot. The detail rows are unavailable in that snapshot. The descriptor history and CLI reply include `termination`. A changed connection or Linux boot aborts the recording. Each transport supports one timed Health, descriptor, or process storage recording at a time. With `--output-file`, the destination must be new and the reply contains `report_path`. Without it, the reply contains the report under `report`. A successful recording opens as an SSH process handle report.

The direct request uses `verb: "ssh-descriptor-record"` with `pane`, `connection_generation`, `process_pid`, `process_start_ticks`, `seconds`, and an optional absolute `output_file`.

Run `w11term-cli check-ssh-descriptor-history BEFORE AFTER --max-peak-increase N` or give it one saved handle comparison in place of the two files. Use reports from the same SSH endpoint, account, PID, process start time, and Linux boot. The command compares the highest counts recorded in the descriptor watch windows. A lower After peak counts as zero increase.

Both histories need two complete samples by default. Set `--min-samples N` to require 1 through 24 complete samples per side. Empty buckets are reported as gaps. A partial Before sample makes the result inconclusive. A partial After sample can establish an exceedance if its lower bound, or another observed count, already puts the increase above the limit. An After history with partial samples cannot pass.

Exit **0** passes, **2** exceeds the limit, and **1** is inconclusive or an error. The JSON includes sample coverage, peak counts and times, and the minimum observed increase when the available samples establish one. Use `--output-file PATH` to save it to a new file for any of the three outcomes. The command works offline.
