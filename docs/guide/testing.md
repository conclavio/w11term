# Build verification and live tests

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Verify](#verify)
- [Test the profile editor](#test-the-profile-editor)
- [Test SSH Health on real Linux](#test-ssh-health-on-real-linux)
- [Test login sync on real Linux](#test-login-sync-on-real-linux)

## Verify

For visible typing-latency comparisons against WezTerm and Windows Terminal, see [the loopback SSH / Typometer setup](https://github.com/conclavio/w11term/blob/main/bench/README.md).

```powershell
cargo fmt --all --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features
```

The integration tests start ephemeral **loopback-only** SSH servers with generated test keys. They verify both public-key and keyless authentication, PTY/shell setup, terminal query replies, keyboard roundtrip, and resizing without accessing a user server or credential. Unit tests cover profiles, fragmented UTF-8/VT traffic, alternate-screen restoration, reflow, bracketed paste, and kitty image/key state.

Pull requests run the Rust suite and native Windows tests, including GUI automation, record/replay, ConPTY beside SSH, and a relocated release-package launch. The Rust job reports line coverage for `src/` and uploads LCOV and per-file JSON reports. Native GUI scenarios run in a separate job. Linux jobs check durable PTY recovery and compare graphics against upstream kitty. The Actions run includes the tested Windows x64 ZIP and checksum for download. [CI workflow](https://github.com/conclavio/w11term/blob/main/.github/workflows/windows-ci.yml)

A merge into `main` reruns these checks at the merged commit. After they pass, GitHub publishes that run's verified ZIP and checksum under a `build-<commit>` release tag. **Latest** follows the newest verified commit on `main` even when older builds finish later. Re-running the workflow preserves an existing published release. [GitHub Releases](https://github.com/conclavio/w11term/releases)

The optional `ui-smoke` feature exercises the real native control lifecycle using only local terminal labs: independent tab buffers, switching, reordering, closing a background tab, Settings, and profile-form validation. It does not save a profile or connect to a server:

```powershell
cargo build --features ui-smoke
$env:W11TERM_UI_SMOKE = '1'
.\target\debug\w11term.exe --demo
Remove-Item Env:W11TERM_UI_SMOKE
```

Reactor 0.100 currently fails native startup when a menu owner is wrapped in a tooltip. The title-bar buttons therefore use accessible names without an outer tooltip wrapper.

Set both `W11TERM_UI_SMOKE=1` and `W11TERM_SEARCH_SMOKE=1` with an isolated `W11TERM_SETTINGS_PATH` to exercise native find-box focus, the wheel callback, history matching/highlights, next-result navigation, independent tab state, focus restoration, and closing find. Like the other UI smoke, it uses only local labs and closes its own window.

Set `W11TERM_UI_SMOKE=1` and `W11TERM_PLAYER_SMOKE=1`, with isolated
`W11TERM_SETTINGS_PATH` and `W11TERM_DATA_DIR`, to exercise the real trust and
masked/echoing authentication dialogs, fullscreen roundtrip, normal-grid retention,
and Rustmush wizard defaults without contacting a server or changing the clipboard.
Loopback integration tests cover actual password/MFA/host-key handshakes,
reconnection without offline-input replay, asset hashing/cache reuse, enrollment
and revocation, event-driven waits, audio events under mute, and VT recording.

An optional live probe opens a remote PTY through the production session and VT engine, waits for terminal output, and disconnects. It sends no shell commands and follows the same host-verification rules:

```powershell
cargo run --example ssh_probe -- --profile root
cargo run --example ssh_probe -- --profile play-6789
cargo run --example ssh_probe -- --profile play-6792
```

To verify parallel SSH checks against an authorized Linux test account, set `W11TERM_TEST_SSH_DESTINATION` to `user@host:port`, `W11TERM_TEST_SSH_IDENTITY` to a private key path and `W11TERM_TEST_SSH_HOST_KEY` to the independently verified `SHA256:` fingerprint. Run the opt-in test with

```powershell
cargo test --locked --test reviewed_ssh_group -- --ignored --exact reviewed_checks_overlap_on_linux --nocapture
```

This test opens a shell and three exec channels on one connection. It runs short `vmstat`, `mpstat` and `pidstat` samples and discards their readings on the server. If a utility is absent, its channel reads a corresponding `/proc` file twice instead. The test uses server uptime to verify that all three intervals overlap, reports which utilities were present and makes no model requests.

With the same test settings, verify the source of **Collect SSH Health** on a live Linux system.

```powershell
cargo test --locked --test reviewed_ssh_group -- --ignored --exact scratchpad_health_readings_on_linux --nocapture
```

This opens one verified shell and takes two Health samples about a second apart. It checks the connection, uptime and any reported boot ID, verifies that CPU counters advanced and confirms both samples excluded process collection. It sends nothing to a model and prints no readings.

On a Linux host running systemd with at least one inspectable timer and a visible parent and child process, you can also check the data behind the SSH Health lookups.

```powershell
cargo test --locked --test reviewed_ssh_group -- --ignored --exact health_inventory_links_on_systemd_linux --nocapture
```

This reads one process sample and the loaded and installed timer lists on the verified connection. It checks for a parent and child in the same sample and validates exact names of inspectable timers. It changes no units and prints no process or timer names.

To exercise a larger original capture, use the same SSH settings on a host where you can run the Linux performance checklist.

```powershell
cargo test --locked --test reviewed_ssh_group -- --ignored --exact larger_triage_capture_on_linux --nocapture
```

This allows 256 KiB each for stdout and stderr on each of the ten checks. It saves and reloads a temporary local report, compares the samples and verifies that the next capture starts at 16 KiB. The report can contain process names and kernel messages. The test prints no readings and sends nothing to a model.

The terminal core is vendored from commit `e2a98e1b8af156988ad0ac778658ac27b60a55fb` with embedding fixes and extensions; see `vendor/wezterm-term/PATCHES.md`. The escape parser is also vendored at that revision for animation controls and extended placement parameters. The other shared crates remain pinned to that revision. `Cargo.lock` pins the resolved dependency graph. Treat upgrades as compatibility changes and rerun protocol and visual checks.

## Test the profile editor

Native profile-editor regression (isolated configuration and loopback SSH only):

```powershell
cargo build --features ui-smoke --bin w11term --example echo_server
.\tests\profile-ui-smoke.ps1
```

## Test SSH Health on real Linux

Run this optional check from unelevated Windows PowerShell on an unlocked desktop. Use a test account on a directly reachable Linux host with OpenSSH, Python 3, `timeout` and readable `/proc`. Verify its host key in your Windows OpenSSH `known_hosts` beforehand. Both Windows OpenSSH and w11term must accept the identity file without a prompt. The server argument is a DNS name or IPv4 address. Use `-Port` for a nonstandard SSH port.

```powershell
.\scripts\test-ssh-health-live.ps1 -BinaryDirectory target\release -Server linux.example.com -User tester -Identity "$HOME\.ssh\id_ed25519"
```

Add `-InspectOnly` to test command arguments and **Back** with a temporary Python worker. The test opens `/etc/services:11:2`, pins it in a temporary profile and checks that Resume and Enter restore distinct positions. It checks argument boundaries, filters across pages, previews `/etc/services` as a file and a log, and returns to the same filter.

The test opens a split at the folder containing the `/etc/services` argument and a tab at the worker’s working directory. It prints `$PWD` in each new shell to verify the directory, then checks that the argument filter follows the shared SSH connection. It opens the working directory in Files and returns to the filtered process list. The SSH server must allow exec and multiple session channels. Use a host where the working directory and a services file with at least eleven lines are visible over SFTP.

Use `-ServiceUnit worker.service -ServiceJournal Recent` on a unit without an invocation ID. Use `-ServiceJournal Invocation` on one with an ID. The check opens the expected journal, verifies its scope and returns to the inspected service without printing the log.

Use `-SharedJournal` on a host with readable system journal entries from the last five minutes. The live test checks the same historical page on both shells of a shared connection, then opens a separate login to the same host and verifies that the page is absent. It does not print the journal contents.

Choose `-ServiceJournal Start` or `-ServiceJournal Exit` for a unit with the corresponding timestamp. The live check verifies the five-minute service journal, narrows it to seven seconds around the same event and steps one time window earlier and forward again. It opens the system journal for a start or the kernel journal for an exit over those same seconds and uses **Back** twice to check both return points. It compares a temporary `ssh-health-log --around` capture with the original five-minute window.

Add `-ServiceStatus` to a service check when the unit supplies a nonempty `StatusText`. This verifies the message in **Runtime** without printing its contents.

Use `-ServiceUnit worker.service -ServiceDirectory /opt/worker` with a service whose configured working directory is accessible to your SSH login. Add `-ServiceUser worker` to check an explicit service account. This checks the service filter, the directory listing, `$PWD` in a new split and both Back steps. It skips the Python worker and leaves the service unchanged.

On an active service, add `-ServiceResources` to verify peak memory and usage against effective memory and task limits. Use a host that reports `MemoryPeak`, `EffectiveMemoryMax` and `EffectiveTasksMax` as finite values.

Add `-ServiceProcessId 1234` with a PID that belongs to the chosen unit. The test opens the process, goes directly to its owning unit and verifies that **Back** returns through the process to the original PID filter. The SSH user needs access to the process and the system manager through `busctl`.

Use `-RankingOnly` separately to follow a process from **Top CPU processes** into its working directory, then go back twice and check that the original row is visible. The temporary worker uses about 20% of one core for up to 45 seconds. Choose a host where that puts it among the ten busiest processes.

Add `-KeepSampling` to `-RankingOnly` to leave sampling on while you browse Files. Once the worker becomes idle, **Back** should reveal its row or the top of the ranking if the worker dropped out. The test waits for a new reading after returning to Health.

Add `-FilesOnly` to run just the read-only Files navigation test. It uses one login, needs SFTP access to `/usr` and `/usr/bin/true`, and checks the directory selected by Up and the filters and selections restored by mouse Back and Forward. It starts no remote worker.

Both modes skip clipboard checks by default. To include them, build with `--features ui-smoke` and set `W11TERM_TEST_COPY_FILE` to a fresh disposable file path for that run. Only that feature redirects clipboard writes. The Files check also requires `/usr/bin/bash` and `/usr/bin/gzip` to be regular files that can be marked together.

Add `-LogPath /etc/services` to `-FilesOnly` to exercise the log preview on a host with that file. Any readable, non-sensitive text file with at least 70 lines works. The check jumps to lines 2 and 70, retraces both with the mouse buttons and returns to Files.

The test opens a w11term window with isolated settings and a temporary profile. A second login runs a disposable Python process with a three-minute timeout. The test finds that PID in **Processes**, checks its age and pauses sampling. It pins memory and arms **Pause on next process match** for `rss-change:>=6MiB`. The worker allocates 8 MiB and the test checks that the list stops on the increase. It pins the new reading, releases the mapping and checks the decrease with `rss-change:<=-6MiB` on one manual refresh.

The worker starts a temporary Python child after a process baseline is pinned. The test checks that `change:new` finds the new child and `change:same` still matches its parent. It opens the child through the parent’s inspector and uses Back to check the expanded parent. From a second child visit it jumps directly to the original filtered list. It pins again while the child is running, arms an earlier process watch and lets the child exit. It checks that sampling pauses and the earlier list shows the old PID and name without offering live actions.

Sampling resumes with a watch on the worker PID for `threads:>=2`. The test starts a second thread and checks that sampling stops on that process with both threads visible.

With the worker waiting for input, the test applies `io:0` under name order. It waits for a pair of comparable samples and checks that both measured storage rates are zero. The account needs read access to its worker’s `/proc/<pid>/io`. The test checks the control journal for exactly four match events from this SSH login, one for each armed watch.

The review check opens the preview for the paused worker and checks that both measured zero rates reached the draft without the host, process name or PID filter. The toolbar Back arrow must restore the held worker with both rates intact. **Return to process review** must show the same draft again. The test sends no draft and requires no model credentials.

The test opens the worker from **Local process key**, then chooses **Show executable in Files** and **Open working directory in Files** in turn. The server must allow SFTP access to the Python installation prefix and binary directory, typically `/usr` and `/usr/bin`. The test checks the selected Python binary and the working directory listing. Toolbar Back must return to the same PID after each visit, then back again to the paused list. It lets the worker exit and checks that inspecting the same row reports the missing process.

The worker runs in memory. The test closes both connections and removes its temporary settings. Hosted CI uses the local SSH fixture and requires no live host credentials.

## Test login sync on real Linux

Use a dedicated, unprivileged Linux test account with OpenSSH, SFTP, Bash 5.1 or newer, `flock` and the usual Linux core utilities. This check **writes the approved bundles and startup hooks into the test home** and leaves them in place. Keep the SSH key and test profile outside the repository. The script uses temporary Windows settings and a separate window for each login.

1. Create a separate catalog containing just one direct SSH profile. Use an identity file, a verified SHA-256 host key and a home of `/home/<user>`.
2. Approve the pinned built-in Bash starter, download the Linux essentials or admin builds, and approve the tools with Bash PATH management for `.local/bin`. Save the profile.
3. From a regular Windows PowerShell 7.3+ session, point the script at the directory containing both Windows binaries and the private catalog.

```powershell
.\scripts\test-ssh-setup-live.ps1 -BinaryDirectory target\release -Profiles C:\fixtures\ssh\profiles.json -Profile smoke
```

For a clean account, add `-ExpectFreshInstall` to require all three changes on login one. Login two must report all three current. Both logins check the resolved ripgrep launcher, run it, and verify the command, output and exit code through OSC 133. The script uses the existing Windows download cache and does not require any live SSH credentials in CI.

Add `-CheckWorkspace` to test four more SSH logins. The first two open a single tab through the Windows UI and CLI with its startup command skipped. The third skips all workspace commands on direct launch. The fourth restores the same workspace normally. The script checks that a fixed `printf` marker appears only on the normal restore and verifies that all four shells start in `/tmp`.
