# Compare pane text or saved files

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Compare pane text](#compare-pane-text)
  - [Wait for a pane to match](#wait-for-a-pane-to-match)
  - [Compare text files offline](#compare-text-files-offline)

## Compare pane text

Use `compare-pane-text` to check the latest committed screen against another
pane, a known-good UTF-8 file or a saved pane capture. The reference is
`before` and the pane selected with `--pane` is `after`. Two live panes must
be in the same w11term process. They can be in separate windows. The check
leaves focus alone and sends no input.

```powershell
& $ctl --pid 12345 save-text --pane 1 --screen .\expected.txt
& $ctl --pid 12345 compare-pane-text --pane 2 --against-file .\expected.txt --ignore-line-endings --require-match
& $ctl --pid 12345 compare-pane-text --pane 2 --against-pane 1 --connection-generation 4 --against-connection-generation 7 --save-comparison .\check.w11diff
& $ctl --pid 12345 compare-pane-text --pane 3 --against-comparison .\check.w11diff --side after --wait 15
```

With `--against-comparison`, choose `--side before` for the original reference
or `--side after` for the original target. The last example waits for pane 3
to match the saved text of pane 2. It works even if panes 1 and 2 have closed.
Only the stored text is used. Labels never cause a file or session to reopen.
An ordinary file comparison or a blank capture is rejected. The new report
identifies the chosen reference with `before.kind` set to `comparison` and
`before.side` set to the requested side.

The default `--screen` ignores the reader's scroll position. Use `--viewport`
to compare the rows in view. Both modes omit concealed characters and join soft
wraps. The two sessions supply independent frames, so check the reported frame
and login generations when correlating updates. The optional login guards
reject a changed connection on the corresponding side before saving.

Each input must contain visible text and fit in 256 KiB. Exact comparison
includes line endings. `--ignore-line-endings` treats CR, LF and CRLF alike
and ignores a missing final newline. Spaces, blank lines and a UTF-8 byte
order mark still count. Use `--ignore-timestamps` (pipe field `ignore_timestamps`)
to skip leading timestamps with explicit time zones, as in `compare-text-files`.
This option applies to each frame checked during `--wait` and the final result.
`exact_output_matches` reports whether the original bytes match.

The JSON result contains `matches`, `view`, `ignore_line_endings`, `before`,
`after` and `first_difference`. Each side reports its byte and line counts.
The first difference is null for a match or gives a one-based `line` and
`reason` of `content`, `line-ending`, `missing-line` or `extra-line`. The
reply omits the text. Add `--save-comparison PATH` to keep both exact captures
in a new file for **Open saved file comparison…**. Existing files are protected.

Open either a pane or file comparison in a standalone window, or send it to
an existing window by ID. Both use the archived snapshots without contacting
the original hosts. The standalone viewer skips the startup profile and
closes with the comparison.

```powershell
w11term --open-file-comparison .\check.w11diff
& $ctl --pid 12345 open-diagnostic --window 1 --kind file-comparison --file .\check.w11diff
```

The control request waits for the viewer to load the file. It returns
`comparison: true` on success and an error for invalid files or a busy viewer.
These opens add the path to **Recent files** in Diagnostics. List those paths
offline with `w11term-cli list-saved-diagnostics --kind file-comparison`.

By default a completed comparison exits 0. Add `--require-match` for exit 2
on a difference. A failed capture, read or save exits 1. The exit policy is
local to the CLI. Raw requests use absolute file paths.

```json
{"verb":"compare-pane-text","pane":2,"against":{"kind":"pane","pane":1,"connection_generation":7},"connection_generation":4,"view":"screen"}
{"verb":"compare-pane-text","pane":2,"against":{"kind":"file","path":"C:\\tests\\expected.txt"},"ignore_line_endings":true,"save_comparison":"C:\\tests\\check.w11diff"}
{"verb":"compare-pane-text","pane":3,"against":{"kind":"comparison","path":"C:\\tests\\check.w11diff","side":"after"},"wait_seconds":15}
```

### Wait for a pane to match

Add `--wait SECONDS` (1–3600) to capture the reference once, check the
target immediately and then wait for committed frame changes on the target.
The wait works while the pane is in the background. Changing the file or
the reference pane after capture leaves the expected text unchanged.

```powershell
& $ctl --pid 12345 compare-pane-text --pane 2 --against-file .\ready.txt --ignore-line-endings --wait 30
& $ctl --pid 12345 compare-pane-text --pane 2 --against-pane 1 --wait 15 --save-comparison .\observed.w11diff
```

The wait implies `--require-match`. A match exits 0. If the timeout expires
with different text, the CLI exits 2 and reports the last observed difference.
In either case `--save-comparison` saves the frozen reference and that target
frame. The result adds `wait.timed_out`, `wait.elapsed_ms` and
`wait.frames_checked`. Rapid updates may coalesce, so the count describes
the frames checked by this request.

A blank target may fill in while waiting. A target still blank at timeout,
a closed pane, a changed login or a credential prompt fails with exit 1
and no saved comparison. Use `wait-ssh-connected` first if a new login is
still in progress. Raw requests use `"wait_seconds":30`.

### Compare text files offline

Use `compare-text-files` to check two saved outputs without a running
w11term process. Supply the reference first and the observed file second.
Use `check-file-comparison` to repeat a check from a saved pane or file
comparison, even after the originals have changed or disappeared.
For saved command comparisons it checks both the text and the recorded
exit codes. Add `--output-only` to ignore status differences. Older archives
without structured exit codes still compare text alone.

```powershell
w11term-cli compare-text-files .\expected.txt .\actual.txt --save-comparison .\build.w11diff --require-match
w11term-cli check-file-comparison .\build.w11diff --ignore-line-endings --require-match
w11term --open-file-comparison .\build.w11diff
```

Each text file can contain up to 256 KiB of UTF-8 without NUL bytes.
Empty files are allowed. The optional archive keeps both filenames and
the exact original text, even with `--ignore-line-endings`. Choose a new
destination for each run. Both CLI commands report the input `kind` (`file`
or `pane`), byte and line counts for each side, `matches` and the same
`first_difference` as a live check. They omit source labels and contents
from the JSON result.

Both commands compare exactly by default. Use `--ignore-line-endings`
to ignore CR, LF, CRLF and a missing final newline. Blank rows and spaces
still count. When reviewing the archive in Windows, choose **Ignore line
endings** or **Ignore timestamps** to repeat a comparison. The viewer offers
both options if the lines match only when you enable both.

For timestamped logs, add `--ignore-timestamps` to either command. This skips a
valid leading timestamp with a time zone, optional surrounding brackets and one
following space or tab. For example, `[2026-11-01T01:30:00-07:00] ready` matches
`2026-11-01 01:30:00-0800 ready` or plain `ready`. Embedded times, invalid dates
and times without a zone remain significant. Line endings are independent.
`exact_output_matches` reports byte equality even when the selected options
allow a match. Saved comparisons retain the original text. Pass the flag again
when rechecking an archive.

A completed check exits 0 unless you add `--require-match`,
which returns 2 on a difference. Invalid input or an unsuccessful save
returns 1 and writes the JSON error to stderr.
