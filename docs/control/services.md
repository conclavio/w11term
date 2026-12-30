# Inspect systemd timers and service runs

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [List and inspect systemd timers](#list-and-inspect-systemd-timers)
- [List systemd service runs](#list-systemd-service-runs)
- [Compare live systemd service runs](#compare-live-systemd-service-runs)

## List and inspect systemd timers

Select a timer instance such as `backup.timer` on a single row of a Linux SSH terminal and choose **Find selected timer in SSH Health** in the command palette. The timer list opens with an editable `unit:backup.timer` filter. The name stays on the client. The lookup reads the inventory without inspecting or running the timer.

Use `unit:` for an exact, case-sensitive timer name. Other words match the name, activated units or file state without regard to case. Combine them to narrow the list, for example `unit:backup.timer disabled`. Clear the filter to see all available timers.

Use `w11term-cli ssh-health-timers --pane ID` to read the loaded schedule and installed timer files on a connected Linux pane. Add `--loaded-only` for just the schedule. The reply includes the pane, verified SSH `endpoint`, `connection_generation`, and `timers`. Each timer provides its `unit`, `listed_in_schedule`, `inspectable`, `unit_file_state`, `next`, `last`, and configured `activates` when reported by the manager. `installed_complete` is true for a complete installed listing, false if only the loaded list could be retrieved, and null when you requested just the loaded list.

Run `w11term-cli ssh-health-timer --pane ID --timer UNIT` for the exact unit's runtime state, rules, settings, and configuration paths. The reply includes `calendar_rules` in selection order. Add `--calendar-rule NUMBER` for up to five upcoming matches of one rule, numbered from 1. The timer host evaluates the rule and the reply reports its `expression` and `occurrences` in `calendar_preview`. All timestamps use RFC 3339 with the Windows client's offset at each instant. A missing schedule timestamp is null.

Both commands accept `--connection-generation N` to pin the authenticated connection. They use separate SSH channels and leave terminal focus and the sidebar alone.

```powershell
$reply = w11term-cli ssh-health-timers --pane 4 | ConvertFrom-Json
if ($reply.ok) {
    w11term-cli ssh-health-timer --pane 4 --connection-generation $reply.result.connection_generation `
        --timer apt-daily.timer --calendar-rule 1
}
```

Direct requests use `verb: "ssh-health-timers"`, `pane`, and optional `connection_generation` and `loaded_only`. The `ssh-health-timer` request takes `pane`, `unit`, and optional `connection_generation` and `calendar_rule`.

## List systemd service runs

Run `w11term-cli ssh-health-service-runs --pane ID --service UNIT` to discover invocation IDs on a connected Linux SSH pane. Use a literal `.service` name or a specific instance such as `worker@blue.service`. An optional `--connection-generation N` pins the query to the authenticated connection returned by `wait-ssh-connected`. The query uses a separate SSH channel and leaves the terminal and sidebar alone.

The reply gives `pane`, `unit`, `connection_generation`, and up to 20 `runs`, newest first. Each run has an `invocation_id` and `first_entry` and `last_entry` timestamps with microsecond precision and the Windows client's offset at each instant. These are journal entry times. `scanned_records` is null for systemd's invocation index or the number of journal records searched on hosts that use the bounded metadata scan. A `limited` value of true means earlier runs or entries may be available. An empty `runs` array means no invocation was found in the queried records.

```powershell
$reply = w11term-cli ssh-health-service-runs --pane 4 --service worker.service | ConvertFrom-Json
if ($reply.ok -and $reply.result.runs.Count -gt 0) {
    $runs = $reply.result
    w11term-cli ssh-health-log --pane 4 --connection-generation $runs.connection_generation --service $runs.unit --invocation $runs.runs[0].invocation_id --output-file latest-run.txt
}
```

The direct request uses `verb: "ssh-health-service-runs"`, `pane`, `unit`, and optional `connection_generation`.

## Compare live systemd service runs

Pass two invocation IDs to `compare-ssh-service-runs`. By default both reads use the pane and unit named by `--pane` and `--service`. Select another connected pane with `--after-pane ID` and, when the unit names differ, use `--after-service UNIT`. Both reads use the same severity threshold. Each side defaults to the latest 200 matching entries with a 256 KiB output limit.

```powershell
w11term-cli compare-ssh-service-runs --pane 4 --service worker.service `
  --before 89abcdef0123456789abcdef01234567 --after 0123456789abcdef0123456789abcdef `
  --connection-generation 7 --severity warning --output-file worker-runs.w11log
w11term-cli compare-ssh-logs worker-runs.w11log --category all
```

To compare a working host in pane 4 with a peer host in pane 9, supply the generation from each pane's own `ssh-health-service-runs` or `wait-ssh-connected` reply. Omit either generation to use that pane's current authenticated connection. When both sides use one pane, the command pins both reads to the same connection.

```powershell
w11term-cli compare-ssh-service-runs --pane 4 --service worker@blue.service `
  --before $baselineId --connection-generation $baselineGeneration `
  --after-pane 9 --after-service worker@green.service --after $peerId `
  --after-connection-generation $peerGeneration --severity warning --output-file hosts.w11log
```

Use `--before-from TIME --before-until TIME` and `--after-from TIME --after-until TIME` to set either side's window independently. Each window includes its start and excludes its end at whole-second resolution. Plain dates and times use the Windows client's time zone. Include an explicit offset for a repeated hour. Each ranged capture has a 30-second deadline and a 128 MiB output limit. You can compare the same invocation in two different windows. If the pane, service, and window all match, choose distinct invocation IDs.

```powershell
w11term-cli compare-ssh-service-runs --pane 4 --service worker.service `
  --before $baselineId --after $peerId --severity warning `
  --before-from '2026-11-01T01:30:00-07:00' --before-until '2026-11-01T01:35:00-07:00' `
  --after-from '2026-11-01T01:30:00-08:00' --after-until '2026-11-01T01:35:00-08:00' `
  --output-file repeated-hour.w11log
```

Use `--first 1m` to capture equal-length windows starting at each invocation's first listed journal second. Durations accept positive whole seconds, minutes, hours, or days, such as `30s`, `5m`, or `1h`. Both invocations must appear in the bounded listings returned by `ssh-health-service-runs`. Journal retention or the listing scan can make the first listed entry later than the service start. For older invocations outside the listing, use explicit windows. Use either `--first` or explicit bounds.

```powershell
w11term-cli compare-ssh-service-runs --pane 4 --service worker.service `
  --before 0123456789abcdef0123456789abcdef --after ffffffffffffffffffffffffffffffff `
  --first 1m --output-file worker-startup.w11log
w11term-cli check-ssh-logs worker-startup.w11log --filter 'dependencies ready' --max-delay-ms 250 --max-missing 0
```

The command saves a new `.w11log` bundle atomically once both captures succeed. Its JSON receipt includes `pane`, `connection_generation`, `unit`, `before`, `after`, `after_pane`, `after_connection_generation`, `after_unit`, `severity`, and the absolute `path`. For `--first`, it also includes `first_seconds` and the resolved `before_range` and `after_range`. The bundle records each SSH endpoint and can be opened in Diagnostics or checked offline with `compare-ssh-logs` and `check-ssh-logs`.
The receipt includes `before_range` or `after_range` for each side with an explicit window. The saved comparison displays that side's bounds in the Windows client's time zone.

The direct request uses `verb: "compare-ssh-service-runs"`, `pane`, `unit`, `before`, `after`, and an absolute `output_file`. It also accepts `connection_generation`, `after_pane`, `after_connection_generation`, `after_unit`, and `severity`, which defaults to `all`. Use optional `before_range` and `after_range` objects with `from` and `before` in absolute Unix seconds. For matched windows, send a positive `first_seconds` and omit both explicit ranges.
