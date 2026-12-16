# Folder comparisons and deployment checks

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Check a saved SFTP folder comparison](#check-a-saved-sftp-folder-comparison)
- [Reuse a folder comparison policy](#reuse-a-folder-comparison-policy)
- [Capture a live SFTP folder comparison](#capture-a-live-sftp-folder-comparison)
- [Compare against a saved SFTP folder baseline](#compare-against-a-saved-sftp-folder-baseline)
- [Check a live SFTP deployment](#check-a-live-sftp-deployment)
- [Check several SFTP deployments](#check-several-sftp-deployments)
- [Reuse deployment check settings](#reuse-deployment-check-settings)
- [Move deployment check inputs](#move-deployment-check-inputs)
- [Share deployment batch evidence](#share-deployment-batch-evidence)
- [Compare a live roster check](#compare-a-live-roster-check)
- [Compare saved deployment runs](#compare-saved-deployment-runs)
- [Share a deployment comparison bundle](#share-a-deployment-comparison-bundle)
- [Reopen deployment evidence from Diagnostics](#reopen-deployment-evidence-from-diagnostics)

## Check a saved SFTP folder comparison

Export a folder comparison with **Save comparison as JSON…** in Files or capture one with [`compare-sftp-folders`](#capture-a-live-sftp-folder-comparison). Run a check against that file from Windows PowerShell or another shell. The command reads the captured report offline.

In the app, open **Open saved folder comparison…** from the command palette and choose **Check policy…** in the report. Select a [folder comparison policy](#reuse-a-folder-comparison-policy). The viewer shows whether the policy passed, exceeded its limits, or had inconclusive evidence. Use **Show policy findings** to inspect changed paths, missing evidence, source expectations, or SHA-256 results. The comparison and check use the saved files locally.

```powershell
w11term-cli check-sftp-folder-comparison .\comparison.json --path-prefix config --exclude-path-prefix config/generated --require-matching-sha256 config/service.toml
```

The default budget allows zero changed paths. Set `--max-changed-paths N` to allow up to N. A path counts once if it has a recorded metadata change, is present on only one side, has a different type, or has differing SHA-256 digests. A metadata change still counts when the captured bytes match.

Repeat `--path-prefix` to include several paths or subtrees and `--exclude-path-prefix` to omit paths or subtrees. Each prefix matches the full path or a descendant on a `/` boundary. Use case-sensitive paths relative to the compared roots, without a trailing slash. Each include needs at least one recorded difference, matching file, or SHA-256 check in the selected scope. Earlier schema 1 reports omit individual matching files, and equal directories have no separate rows.

Repeat `--require-matching-sha256` for exact file paths that need a recorded SHA-256 match. A digest mismatch or evidence that either side lacks a regular file fails the requirement independently of the path budget. A missing check with no such evidence is inconclusive, even when the metadata matches.

The version 1 `w11term-sftp-folder-comparison-check` JSON includes the sources, criteria, changed paths, paths needing inspection, unobserved include prefixes, and required SHA-256 outcomes. Exit code 0 means the check passed. Exit code 2 means at least one limit or requirement was exceeded. Exit code 1 means the evidence was inconclusive or the command failed. Add `--output-file PATH` to write the JSON to a new file and return its path on standard output.

Deployment evidence with a recorded policy uses that policy when you open the report in Files or run `check-sftp-folder-comparison REPORT` without criteria. Pass `--policy` or inline criteria to apply a different policy to the same capture.

## Reuse a folder comparison policy

Use **New policy…** in the saved folder comparison or live deployment review to set the changed path limit, included and excluded prefixes, and required SHA-256 checks. **Use displayed sources** adds exact expectations for the recorded roots and SSH destinations. To revise an existing policy, select it and choose **Edit policy…**. **Save policy as…** writes a new file and selects it for the live check or applies it to the saved report.

Use `save-sftp-folder-check-policy` to write the same criteria from the CLI. Pass `--policy` on later checks in place of inline criteria. The policy uses the version 1 `w11term-sftp-folder-check-policy` JSON format and holds only the criteria.

```powershell
w11term-cli save-sftp-folder-check-policy --path-prefix config --exclude-path-prefix config/generated --require-matching-sha256 config/service.toml --current-destination 'ops@deploy.example:22' --output-file .\deployment-policy.json
w11term-cli check-sftp-folder-comparison .\comparison.json --policy .\deployment-policy.json
```

Use `--reference-root` and `--current-root` to require exact captured folder paths. Use `--reference-destination` and `--current-destination` to require exact `ssh_destination` labels from a comparison result, including any host-key details present in the label. These options also work in inline checks. A mismatching source fails the check with exit code 2. A required destination absent from the report is inconclusive unless another requirement already fails. Any source issues appear in `source_issues` with their expected and recorded values.

## Capture a live SFTP folder comparison

Use two folders on open SSH panes in the same w11term process. The panes can be in the background or use the same connection. Use `sftp realpath` on each pane to find the canonical absolute remote paths.

```powershell
w11term-cli --pid 12345 compare-sftp-folders --reference-pane 7 --reference-root /opt/releases/before --current-pane 9 --current-root /opt/releases/current --verify-sha256 config/service.toml --output-file .\comparison.json
w11term-cli check-sftp-folder-comparison .\comparison.json --require-matching-sha256 config/service.toml
```

The capture reads each inventory on its original authenticated SFTP connection and leaves the terminal focus alone. Pass `--reference-connection-generation` or `--current-connection-generation` to require an exact generation from `inspect`. Otherwise the command captures both generations when it starts.

Repeat `--verify-sha256` for exact relative paths with `/` separators. Each must be a regular file on both sides and fit the 32 MiB per-file limit. The report records both digests even if they differ. Missing files, changed metadata during verification, incomplete scans, and connection failures abort the capture. Both remote scans and all hash reads share the `--timeout` budget of 1 to 3600 seconds, which defaults to 600.

Folder comparisons, reference saves, and deployment checks use the control pipe's wait capacity. Closing the client connection requests cancellation of any remote scans or hash reads still in progress.

The command saves a new version 1 folder comparison JSON file and returns `result.report_path`, the two captured sources and generations, and the number of digest checks. Open the file with **Open saved folder comparison…** or evaluate it with the offline checker. Direct pipe clients use `"verb":"compare-sftp-folders"` with `reference` and `current` objects containing `pane`, `path`, and optional `connection_generation`. Pass the absolute Windows path as `output_file`, the relative paths as `sha256_paths`, and the optional deadline as `timeout_seconds`.

## Compare against a saved SFTP folder baseline

Use `save-sftp-folder-reference` to keep a known-good folder in a new `.w11folder` file. The archive holds the inventory, source endpoint, capture time, and any SHA-256 digests selected with `--verify-sha256`. It records no file contents. The source pane can close after the capture.

In Files, capture a remote folder with **Set folder as comparison reference…**. Choose **Save folder reference with SHA-256…** under **Compare folders**, select the regular files to include, then calculate and save. The path filter keeps selections from other views. Each file is checked against the captured inventory before it is hashed. If a selected file has changed since the scan, capture a fresh reference before retrying.

In Files, choose **Open saved folder reference…** and **Compare folder with reference…**. Select **Verify SHA-256…** on a paired file with a saved digest, or **Verify files on this page…** to check the eligible rows in the current view. A report saved with **Save comparison as JSON…** includes the completed digest checks. Use the offline viewer filters or `check-sftp-folder-comparison` to inspect those results.

```powershell
w11term-cli --pid 12345 save-sftp-folder-reference --pane 7 --root /opt/releases/current --verify-sha256 config/service.toml --output-file .\known-good.w11folder
w11term-cli --pid 12345 compare-sftp-folders --reference-file .\known-good.w11folder --current-pane 9 --current-root /opt/releases/current --output-file .\comparison.json
w11term-cli check-sftp-folder-comparison .\comparison.json --require-matching-sha256 config/service.toml
```

With `--reference-file`, the comparison scans the current pane and checks every stored digest by default. Repeat `--verify-sha256` to select a subset of the stored paths. Earlier references and references saved without digests support metadata comparisons. When a previously hashed file is missing or has become a different entry type, the report records the metadata change. If a selected regular file cannot be hashed, the command fails without publishing a report.

For the save command, `--connection-generation` matches the generation from `inspect`. The comparison accepts `--current-connection-generation` as usual. Direct pipe clients use `"verb":"save-sftp-folder-reference"` with a `source` object and the same `output_file`, `sha256_paths`, and `timeout_seconds` fields. The reply includes `result.reference_path`, the captured source, and `result.sha256_files`. To compare through the pipe, use `"reference":{"file":"ABSOLUTE_WINDOWS_PATH"}` with `"verb":"compare-sftp-folders"`.

## Check a live SFTP deployment

Use `check-sftp-deployment` to compare a saved folder baseline with the current folder on an open SSH pane and evaluate a saved policy in one invocation.

In Files, load a baseline with **Open saved folder reference…**. Open **Compare folders → Check deployment policy…**, select a policy, and review the reference and current SSH folder before choosing **Run check**. The check uses the selected connection and leaves a captured report you can inspect or export with **Save deployment evidence…**. Closing the dialog stops an in-progress scan.

```powershell
w11term-cli --pid 12345 check-sftp-deployment --reference-file .\known-good.w11folder --policy .\deployment-policy.json --current-pane 9 --current-root /opt/releases/current --report-file .\deployment-evidence.json
```

The command binds the read to the current pane's authenticated connection. Pass `--current-connection-generation` from `inspect` to require that generation. The metadata scan follows the policy's path prefixes and skips excluded subtrees. With no path filters it scans the full inventory. It hashes only stored baseline paths within the policy scope. If a required digest was omitted from the baseline, the check reports missing evidence or a known missing or retyped file.

Deployment evidence uses schema version 3 and includes the policy filename and criteria in `deployment_policy`. Scoped scans also record the scanned include and exclude prefixes in `inventory_scope`. When checking saved evidence, `scope_covered` reports whether it covers the requested policy. A request that extends beyond the saved scope is inconclusive unless the observed evidence already proves a violation. The viewer and CLI still accept schema 1 full comparison reports and schema 2 scoped reports.

The reply includes the regular policy result in `result.check`. Exit code 0 means the policy passed, 2 means a violation, and 1 means inconclusive evidence or a capture error. With `--report-file`, a completed capture publishes a new comparison JSON file even when the policy fails. Reopen that file in Files or pass it to `check-sftp-folder-comparison` to replay the result from the evidence alone.

Direct pipe clients use `"verb":"check-sftp-deployment"` with absolute Windows paths in `reference_file`, `policy_file`, and optional `report_file`. The `current` selection accepts `pane`, canonical absolute remote `path`, and optional `connection_generation`. Use `timeout_seconds` for the shared SFTP timeout.

## Check several SFTP deployments

Use `check-sftp-deployments` to apply one baseline and policy to a shared folder path on up to 16 open SSH panes in the same w11term process. Repeat `--current-pane ID` for each target or use `ID:GENERATION` to require the generation from `inspect`. The command captures the selected generations up front, checks up to three folders at a time, and uses one `--timeout` for the batch.

```powershell
w11term-cli --pid 12345 check-sftp-deployments --reference-file .\known-good.w11folder --policy .\deployment-policy.json --current-root /opt/releases/current --current-pane 9:2 --current-pane 11 --report-directory .\rollout-evidence
```

To check an SSH group, use `list-ssh-groups` to find its window and tab IDs. Pass both `--window` and `--tab` in place of `--current-pane`. The batch snapshots the checked hosts shown by the roster's current scope and filter, in its current sort order. A selected host disconnected at the time of the snapshot produces an error row. Connected targets stay bound to the captured connection generations, even if the selection later changes. Reading the roster leaves the active tab and window focus in place.

```powershell
w11term-cli --pid 12345 check-sftp-deployments --reference-file .\known-good.w11folder --policy .\deployment-policy.json --current-root /opt/releases/current --window 1 --tab 9
```

The reply includes a compact check or an error for each target in the requested order. Exit code 2 takes precedence when any target exceeds the policy. Exit code 1 covers inconclusive evidence and check or export failures. Exit code 0 means every target passed and the requested evidence was saved. Pane errors leave the other checks running.

With `--report-directory`, use an existing directory. The command checks for name collisions before scanning and writes a new `pane-ID.json` for each completed capture. Open a report in Files or pass it to `check-sftp-folder-comparison` to inspect the individual findings and replay the recorded policy. Use a policy without a current SSH destination expectation to allow different destinations across the batch.

Direct pipe clients can use `"verb":"check-sftp-deployments"` with `reference_file`, `policy_file`, optional `report_directory`, and a `targets` array. Each target carries a `pane`, its canonical SFTP folder `path`, and an optional `connection_generation`. All local paths are absolute.

For an SSH group, use `"verb":"check-ssh-group-deployments"` with a `roster` object containing `window_id`, `tab_id`, and the shared SFTP folder `path` in place of `targets`. The batch reply includes `result.roster` with those window and tab IDs and the group's `label`.

## Reuse deployment check settings

Save the local baseline and policy paths, remote folder, and timeout together. Both `check-sftp-deployment` and `check-sftp-deployments` accept `--settings PATH` in place of `--reference-file`, `--policy`, `--current-root`, and `--timeout`. Choose the live panes or roster and any evidence output on each invocation.

```powershell
w11term-cli save-sftp-deployment-settings --reference-file .\known-good.w11folder --policy .\deployment-policy.json --current-root /opt/releases/current --timeout 90 --output-file .\rollout-settings.json
w11term-cli --pid 12345 check-sftp-deployments --settings .\rollout-settings.json --window 1 --tab 9 --report-directory .\rollout-evidence
```

The versioned JSON file resolves relative baseline, policy, and earlier evidence paths from its own directory. The writer uses relative paths for inputs under that directory and keeps other inputs absolute. Use the SSH group review's **Deployment settings** menu to load or save the same format. Loading fills the review for the currently selected hosts. Choose **Run deployment check** to start.

Files referenced by loaded settings must be regular files on a local Windows drive, with no symbolic links or junctions in their paths. Use the review's file pickers to replace individual inputs, or pass the baseline and policy explicitly at the command line. Offline verification, packaging, and live checks apply the same rule to settings references.

Select an earlier ZIP before **Save settings…**, or pass `--compare-with EARLIER_ZIP` to `save-sftp-deployment-settings`. Saving verifies the archive and records its SHA-256 in version 3 settings. The roster and CLI verify that SHA-256 against the same open ZIP they use for comparison before scanning any hosts. If the archive was replaced, restore the original bytes or explicitly choose the new archive and save new settings.

Version 1 covers plain checks. Existing version 2 settings still load by path and gain a SHA-256 when saved again. Use `check-sftp-deployments` with comparison settings, including for a single pane. `--compare-with` on the check selects an earlier ZIP for that invocation. Add `--require-no-regressions` when the comparison should determine the exit code. Keep referenced files with the settings file when moving a review that uses relative paths.

Run `w11term-cli verify-sftp-deployment-settings .\rollout-settings.json` to check the saved setup offline. The command resolves the paths, validates the baseline and policy, verifies any earlier ZIP and its SHA-256 pin when present, and reports policy source conflicts or required digests missing from the baseline. For a comparison, it checks the baseline archive and policy criteria against the earlier run and counts unambiguous reports with a conclusive outcome for the selected folder and any host specified by the policy.

The JSON reply includes the resolved options and `result.check`. Exit 0 means the local checks passed, exit 2 reports findings with `result.check.ready: false`, and exit 1 means a file could not be read or verified. The live check still verifies the selected SSH hosts, folder contents, and whether the earlier reports cover the whole roster.

In the Windows review, choose **Deployment settings → Verify local inputs** to check the current selections in the background. Expand the result to see baseline and policy matches, eligible earlier reports, and local findings. **Cancel input verification** stops the check. Editing the inputs clears its result. Verification leaves completed rollout results in place.

## Move deployment check inputs

Package deployment settings and the exact baseline, policy, and optional earlier evidence ZIP into a single `.w11rollout` file. Packaging and restore work offline and require new destinations. Restore verifies each input's SHA-256 and writes `deployment-settings.json` with relative paths. An earlier ZIP is pinned to its packaged digest.

In the Windows review, choose **Deployment settings → Save settings package…** to bundle the current inputs. Choose **Restore settings package…**, then select the package and a parent folder. For example, `fleet.w11rollout` creates a new `fleet-settings` folder. The review loads those inputs, shows the local verification result, and waits for you to start the deployment check. The selected roster and evidence output stay available.

Diagnostics remembers packages after a successful save, restore, or inspection. Open one from **Open saved diagnostic**, **Find saved diagnostic**, or the recent files list to verify its inputs and review the folder and timeout. Inspection uses temporary storage. Use `list-saved-diagnostics --kind deployment-settings-package` to list them or `open-diagnostic --window ID --kind deployment-settings-package --file BUNDLE` to open one from a script. The control reply includes `ready`.

In the deployment review, **Deployment settings → Restore package from Diagnostics…** searches recent and pinned settings packages. Choose a package and a parent folder to verify the current file and load its inputs into the open review. Escape in the search returns to the current draft.

```powershell
w11term-cli bundle-sftp-deployment-settings .\rollout-settings.json --output-file .\fleet.w11rollout
w11term-cli inspect-sftp-deployment-settings-package .\fleet.w11rollout
w11term-cli compare-sftp-deployment-settings-packages .\fleet.w11rollout .\candidate.w11rollout
w11term-cli unpack-sftp-deployment-settings .\fleet.w11rollout --output-directory .\restored-fleet
w11term-cli verify-sftp-deployment-settings .\restored-fleet\deployment-settings.json
```

The package keeps the remote folder and timeout. Its versioned ZIP uses fixed input names and a manifest with byte counts and SHA-256 digests. You can share settings with preflight findings, which appear in the review and in the CLI's `result.check`. Invalid input files, changed pins, and failed checksum checks stop publication. Reopen the restored JSON from **Deployment settings → Load settings…** or pass it to `check-sftp-deployments --settings`.
The inspection command exits with 0 for ready inputs, 2 for a verified package with preflight findings, and 1 if verification fails.

To run a live check straight from a package, use `--settings-package` with either deployment check command. The CLI verifies the package locally, keeps the inputs available through the check and evidence processing, and removes the temporary files afterward. Use `check-sftp-deployments` for a package with earlier evidence. The batch uses that ZIP for comparison, with `--compare-with` available to select a different one explicitly.

```powershell
w11term-cli check-sftp-deployment --settings-package .\single.w11rollout --current-pane 3
w11term-cli check-sftp-deployments --settings-package .\fleet.w11rollout --window 1 --tab 2 --require-no-regressions
```

Compare two packages before switching a deployment review to a new baseline or policy. The comparison verifies both files and reports changes to the remote folder, timeout, baseline archive, policy file, policy criteria, and earlier evidence. Each side includes its own preflight report. The comparison command exits with 0 when the settings and packaged inputs match, 2 when they differ, and 1 if verification fails. In Windows, use **Compare saved diagnostics…** to browse two packages or **Compare from Diagnostics history…** to choose remembered files. The control verb `open-diagnostic` accepts a second package with `--compare-with` and returns `identical`, `before_ready`, and `after_ready`.

With an editable SSH group deployment review open, choose **Restore reviewed candidate…** in the comparison, or **Restore reviewed package…** in a single package preview. Choose a parent folder for the extracted inputs. The restore verifies the reviewed folder, timeout, and payload digests before publishing the folder and filling the draft. The draft retains its SSH host selection. If the package changes or you cancel, the current draft is kept.

Expand **Policy rule changes** to see the before and after limit and the source constraints that changed. Added and removed include prefixes, exclude prefixes, and SHA-256 requirements are listed by page. The comparison command returns all rule changes in `result.policy_changes` when the criteria differ. A null source value means the corresponding policy allows any value.

The policy assessment flags an increased change limit, reduced path coverage, fewer required path observations, removed SHA-256 checks, and removed source constraints. Replacing a pinned source requires review. Diagnostics and Markdown reports show the assessment. CLI JSON includes `result.policy_assessment` and the control receipt includes `policy_preserved`.

```powershell
w11term-cli compare-sftp-deployment-settings-packages .\approved.w11rollout .\candidate.w11rollout --require-preserved-policy
```

With `--require-preserved-policy`, exit 0 means the candidate preserves the existing checks, exit 2 means the checks weakened or a pinned source changed, and exit 1 means verification or export failed. The gate uses the policy criteria. The before and after preflight reports and differences in evidence remain available in the comparison.

When the baseline archives differ, expand **Baseline inventory changes** to review recorded source and path changes, file metadata, and changes to SHA-256 coverage. Hash changes are checked for paths captured in both inventories, including files whose metadata still matches. The CLI includes the full path list in `result.baseline_changes`. Each changed path includes `before_sha256` and `after_sha256` for the sides that recorded a digest. Baselines can have different archive hashes after recapture while reporting the same inventory.

Use **Filter paths** for a case-insensitive literal search across all changed relative paths. Combine it with a change type, such as **SHA-256 changed** for differing recorded hashes or **SHA-256 coverage** for hashes added or removed from an existing path.
Select a path to see the recorded type, byte size, modification time in the Windows client's time zone, and SHA-256 for each package. **Back to baseline paths** returns to the same filter and page.

Choose **Save comparison as Markdown…** in Diagnostics to share the verified inputs, preflight findings, policy criteria changes, and all recorded path changes. The report uses package file names and payload digests to identify its inputs. File modification times use the Windows client's time zone.

On the CLI, add `--format markdown` to print the report. Add `--output-file` to write it to a new file and return a JSON receipt. The default comparison still returns JSON. Either format exits with 0 for matching package inputs, 2 for changed inputs, and 1 if verification or export fails.

```powershell
w11term-cli compare-sftp-deployment-settings-packages .\fleet.w11rollout .\candidate.w11rollout --format markdown --output-file .\review.md
```

## Share deployment batch evidence

Use `--evidence-bundle ZIP` on `check-sftp-deployments` to save the batch as one portable ZIP. The manifest records the ordered outcomes, including panes that could not be checked. The archive contains the original comparison report for each captured pane. The destination must be new. Choose either `--evidence-bundle` or `--report-directory` for a run.

```powershell
w11term-cli --pid 12345 check-sftp-deployments --settings .\rollout-settings.json --window 1 --tab 9 --evidence-bundle .\rollout.zip
w11term-cli summarize-sftp-deployment-evidence .\rollout.zip
w11term-cli extract-sftp-deployment-report .\rollout.zip --pane 9 --output-file .\pane-9.json
```

The summary verifies every bundled report's SHA-256 and replays its recorded policy and outcome. It exits 0 when verification succeeds and reports the original batch status in JSON. Extraction verifies the selected report before writing it to a new local file. The live batch retains its normal exit codes. A ZIP publication error appears as `result.evidence_bundle_error` and changes an otherwise successful exit to 1.

In the SSH group deployment review, select **Evidence output → Choose evidence ZIP…** before running the check. Once the archive is saved, choose **Open evidence ZIP** in the results. For an existing archive, choose **Open deployment evidence…** in the command palette. The viewer verifies the bundle before showing its target outcomes in the original order and the completion time in your Windows time zone. Open a pane's captured report to see its findings with the recorded policy, then return to the batch summary. The viewer works offline and reads reports directly from the ZIP.

## Compare a live roster check

In **Check deployments**, choose **Evidence output → Choose earlier deployment ZIP…**. The earlier run stays selected for reruns in that review. The check verifies it before scanning the selected SSH hosts. When the check finishes, the roster shows the regression gate alongside the current policy outcome. Use **Review deployment comparison** to see which hosts regressed, recovered, or could not be paired, and open captured reports from either side.

Choose **Evidence output → Choose earlier ZIP from Diagnostics…** to search pinned and recent evidence ZIPs by filename or path. Enter fills the earlier-run field in the current review. Escape keeps the current selection and any completed results. Run or save the updated review when ready.

You can keep exporting the current run to a ZIP or folder. Without a ZIP destination, w11term keeps the current comparison evidence in temporary storage for that result. Use **Clear earlier deployment ZIP** to run without comparison.

Run the same comparison from a script in one command.

```powershell
w11term-cli --pid PID check-sftp-deployments --settings .\fleet.json --window WINDOW --tab TAB --compare-with .\before.zip --require-no-regressions --evidence-bundle .\after.zip
```

Both the roster and explicit `--current-pane` selectors support `--compare-with EARLIER_ZIP` or an earlier ZIP loaded through `--settings`. The CLI verifies the earlier ZIP before requesting the live scan. The reply includes the current policy status in `result.status` and the full comparison in `result.comparison`. If current evidence could not be packaged or verified, the reply includes `result.comparison_error` and the command exits 1. ZIP and folder output remain optional.

`--require-no-regressions` bases the process exit on the regression gate. Exit 0 requires complete paired evidence and no newly exceeded policy, exit 2 indicates a verified regression, and exit 1 indicates inconclusive or failed verification. A violation present in both runs still appears in the current policy outcome. With `--compare-with` alone, a completed comparison uses the current policy's usual exit code.

## Compare saved deployment runs

In the command palette, choose **Compare deployment evidence…** and select the before ZIP followed by the after ZIP. The comparison shows each run's completion time in your Windows time zone. **Changes only** hides matching verified results by default. Open a target's report from either run to review its recorded policy and file details offline.

```powershell
w11term-cli compare-sftp-deployment-evidence .\before.zip .\after.zip --changes-only --format text
```

The comparison verifies the reports in both ZIPs and pairs targets by the exact recorded SSH destination and SFTP folder. It includes pane IDs from both runs. A passing check that now exceeds the policy is a regression when both runs recorded the same baseline archive SHA-256 and used the same policy criteria. The reverse is a recovery. Reports with different inputs, older ZIPs without a baseline digest, duplicate destinations for the same folder, and incomplete checks have separate outcomes. A pane whose destination was unavailable is listed with its original run.

JSON is the default format. Use `--format text` for a table, `--changes-only` to omit matching verified check results, and `--output-file PATH` to save the comparison to a new file. Both formats report the original run outcomes. The command exits 0 for a successfully verified comparison.

Add `--require-no-regressions` to use the comparison as a rollout gate. The app shows the same gate above the comparison rows. The gate uses all evidence, including rows hidden by **Changes only**. JSON adds a `regression_gate` object with `status`, `verified_pairs`, `regressions`, and `unresolved_entries`. An unresolved entry counts once per unverified, ambiguous, or unmatched destination and folder, plus once per pane with an unknown destination.

| Exit code | Gate result |
| --- | --- |
| 0 | `passed`. At least one verified pair, matching baseline and policy, complete target matching, and no transition from policy passed to policy exceeded. An existing violation present in both runs can still pass this regression gate. |
| 1 | `inconclusive` when a comparison has unresolved evidence and no confirmed regression. Invalid input or a report write failure also exits 1 and prints an error. |
| 2 | `regressed`. At least one verified target went from passed to exceeded, even if other targets are unresolved. |

The gate writes the requested text or JSON report for all three valid outcomes. Use the report for details about each target and the original policy outcomes.

## Share a deployment comparison bundle

Choose **Save comparison bundle…** in the comparison view to keep both original evidence ZIPs in one `.w11deployment` file. This works for an offline comparison or a live roster check. To reopen it with no SSH connection or source files, choose **Open deployment comparison bundle…** in the command palette. w11term checks both embedded ZIPs against their recorded digests and verifies their captured reports before showing the comparison.

```powershell
w11term-cli compare-sftp-deployment-evidence .\before.zip .\after.zip --format archive --output-file .\rollout.w11deployment
w11term-cli compare-sftp-deployment-evidence --archive .\rollout.w11deployment --changes-only --require-no-regressions
```

Archive output retains all captured evidence and uses a new destination. Use `--changes-only` with JSON or text output when reading the bundle.

In the comparison view, choose **Save ZIP…** under **Before** or **After** to recover a standalone run. The app saves the exact verified ZIP and adds it to Diagnostics history. This works from a live comparison or a reopened bundle, even after the original files have moved. Choose a new destination for each export.

```powershell
w11term-cli extract-sftp-deployment-run .\rollout.w11deployment --side after --output-file .\verified-after.zip
```

The CLI verifies the bundle before writing the selected run. Use the recovered ZIP with `--compare-with` for a future deployment check, or reopen it as standalone deployment evidence.

## Reopen deployment evidence from Diagnostics

**Recent files** in **Diagnostics overview** remembers reviewed deployment evidence ZIPs and `.w11deployment` bundles. Open or drop either file type in Diagnostics, pin a file from its actions menu, or find it by name with **Find saved diagnostic…**. **Recent comparisons** remembers the Before and After ZIP paths in order. Use **Compare saved diagnostics…** to select two deployment evidence ZIPs, or choose **Use as baseline** and **Compare with baseline** on remembered ZIPs.

To launch the app directly, use `w11term --open-deployment-evidence EVIDENCE_ZIP` or `w11term --open-deployment-comparison BUNDLE`. Use `--compare-with AFTER_ZIP` with the evidence option to open two saved runs. In a running app, use `w11term-cli open-diagnostic --window ID --kind deployment-evidence --file EVIDENCE_ZIP` or choose kind `deployment-comparison-bundle` with the bundle path. The control reply waits for verification and preserves desktop focus.

Find the original ZIPs for offline automation with [List saved diagnostics](diagnostics.md#list-saved-diagnostics).
