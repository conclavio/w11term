# Save, compare and replay terminal output

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Suggested filenames](#suggested-filenames)
- [Capture images and text](#capture-images-and-text)
- [Compare pane snapshots](#compare-pane-snapshots)
- [Replay recordings and benchmark the parser](#replay-recordings-and-benchmark-the-parser)

## Suggested filenames

When you save a capture, recording, report or other generated export, w11term suggests a filename with the Windows computer’s local date and time. For example, at 3:07 PM on December 16, 2026, the suggestions include `syscall-trace-261216_1507.strace`, `packet-capture-261216_1507.pcap` and `linux-triage-261216_1507.json`. If the name already exists in the selected local folder, the picker tries `-2`, `-3` and so on before the extension. You can still type any filename. Downloads keep their original names, and a capture’s companion report keeps the capture filename followed by `.json`.

## Capture images and text

Use **Copy pane as image** or **Save pane image…** under **Pane layout** or in the command palette. Both capture the current terminal grid, including graphics and any scrollback currently in view. Copy places a bitmap on the Windows clipboard and Save writes a PNG. The capture excludes selection highlights and surrounding window controls.

Choose **Copy visible pane text** to copy the same viewport as plain text without selecting it first. It joins soft-wrapped rows, trims trailing space on hard lines, and omits unused rows at the bottom. Both viewport and selection copies leave blanks where an application concealed characters with SGR 8. Full scrollback exports and raw recordings can still contain the original text.

For a bug report or chat, choose **Copy visible pane text as Markdown** in the command palette. It puts the same visible rows in a single fenced text block. The fence grows to fit backticks in the output. Both copy actions accept an optional binding under **Settings → Keyboard** (`copy_pane_text` and `copy_pane_text_markdown`). Neither moves the viewport or changes your selection.

Choose **Open pane text in reader** in the command palette to keep a searchable snapshot beside a busy shell. Select text first to capture just that range, or clear the selection to capture the visible rows. The snapshot keeps the displayed timestamps and stays available when the pane scrolls or closes. It omits concealed characters, accepts up to 256 KiB and leaves the clipboard and comparison reference alone.

In the command palette, **Save visible pane text…** writes just the rows in view. **Save selection as text…** writes only the selected range, including selected rows in scrollback. Both freeze the text before the Save dialog opens, omit concealed characters and accept up to 32 MiB. **Save pane text reference…** writes the pinned snapshot with its original line endings, even after the pane has closed. These commands write UTF-8 files and leave the clipboard alone.

For scripts, `w11term-cli save-text --pane ID --viewport shown.txt` saves the same view as the Windows dialog. Choose `--screen` to capture the live screen while someone reads scrollback. Omit both flags to save the full history. [Control reference](../../CONTROL.md)

## Compare pane snapshots

To compare terminal output without shell integration, bring the first block of text into view and run **Use visible pane text as reference** from the command palette. In another pane or later in the same pane, run **Compare visible pane text with reference**. Both captures use the text visible at the time you run each command, including any scrolled-back rows. Hidden text marked with SGR 8 is omitted. Each side can contain up to 256 KiB of UTF-8 text.

To leave unrelated lines out of a comparison, open [Find in scrollback](search.md) and choose **Compare matching lines** from the arrow beside Copy. Choose **With context (2 lines each side)** to include nearby output. Either choice works with an existing reference from a selection, pane or file.

The reference stays in this window until you replace it, run **Clear pane text reference**, or close the window. Viewing the diff leaves the clipboard and both shells untouched. You can search changed lines, save a text report, or save both complete snapshots in a `.w11diff` and reopen it with **Open saved file comparison…**. Treat saved comparisons as sensitive when your terminal displays private data.

To check against a known-good transcript, run **Use local file as pane text reference…** and choose a UTF-8 file up to 256 KiB. The reference keeps a snapshot with the filename and original line endings. Editing the file later, canceling the picker, or choosing an invalid file leaves that snapshot in place.

Choose **Refresh current** to compare the latest visible output from the same session against the original reference. You can pin either capture for your next comparison without changing the reference in this one. A comparison of a selected range or a reopened archive stays frozen.

Scripts can run `w11term-cli compare-pane-text --pane 2 --against-pane 1 --require-match` or use `--against-file expected.txt`. Add `--save-comparison check.w11diff` to inspect both original captures in the Windows viewer. [Pane comparison commands](../control/text.md#compare-pane-text)

To check a new session against the saved output of pane 2, run `w11term-cli compare-pane-text --pane 3 --against-comparison check.w11diff --side after --require-match`. Choose `--side before` to reuse the original reference from pane 1. The original sessions can be closed.

For CI without a running GUI, use `w11term-cli compare-text-files expected.txt actual.txt --require-match --save-comparison check.w11diff`. Recheck a file or pane archive with `w11term-cli check-file-comparison check.w11diff --require-match`. Both return exit code 2 for a difference when a match is required. [Offline comparison examples](../control/text.md#compare-text-files-offline)

Use `--wait 30` to give the target pane up to 30 seconds to match the original reference. The check wakes on committed frames and keeps the original login. A mismatch at timeout exits 2 and can still supply a comparison for the viewer. [Waiting for a match](../control/text.md#wait-for-a-pane-to-match)

Pane comparisons start with exact text. **Ignore timestamps** skips a leading date and time with an explicit zone, optional brackets and one following space or tab. For example, `[2026-11-01T01:30:00-07:00] ready` matches `ready`. **Ignore line endings** treats LF, CRLF and CR alike and ignores a missing final newline. Blank rows, additional spaces and byte order marks still count.

The viewer offers each option when it can change the result, including when you need both. Changed rows and text reports keep the original timestamps. Reports follow your comparison choices. Reopenable comparisons keep the original text and reopen in exact mode.

To reuse either side of a live or saved pane comparison, choose the pin beside its name. A check mark confirms the choice. Close the comparison and compare fresh output against that capture. Pinning leaves the open comparison and its saved file unchanged. You can reuse a saved capture after the original session has closed.

To compare only part of the output, select text with the mouse or a screen reader and choose **Use selection as pane text reference** in the command palette. Select the second range and choose **Compare selection with pane text reference**. You can mix a selection with a visible pane capture in either order. Comparing adds no clipboard writes. Mouse selection still follows **Copy on select**.

## Replay recordings and benchmark the parser

```powershell
cargo run -- --replay C:\path\to\capture.vt
cargo run -- --replay-timed C:\path\to\cockpit.vt
cargo run -- --benchmark
cargo run -- --demo --smoke-seconds 5
```

You can open a raw VT file containing inline images directly with `--replay`.
Raw replay accepts recordings up to 256 MiB and geometry sidecars up to 64 KiB.
Playback displays the recorded terminal output and titles without applying
recorded clipboard requests, sounds, or notifications.
The GUI uses the pane's measured cell grid for captures without recording metadata.
Use `--cols` and `--rows` to choose an initial grid for a particular capture.
For a restored background replay pane with unknown dimensions, showing the pane
or sizing it with `w11term-cli resize` starts playback.

To capture an animation or a resize bug, choose **Start timed recording…** in
the command palette or the tab menu’s **Recordings** submenu. Choose **Stop
recording** on that pane to finish. **Open recording…** opens the selected
`.vt` in a new tab and uses its timing index when available. You can keep
working in your original SSH or PowerShell session during playback. To inspect
a fast animation, choose **Open recording paused…**, then **Next recorded
update** to advance one timestamp at a time. **Pause replay** and **Resume
replay** are available on an active timed recording.
[Recording files and CLI commands](../control/recording.md#vt-recording)

The benchmark measures **only VT parsing and scrollback**. It excludes snapshot creation, rendering, SSH, and input-to-screen latency. Debug-build results are not performance claims. Build with `cargo build --release` for performance work. The release GUI executable does not attach a console.

For focus-independent automation, raw SSH input, screen text, PNG capture, and launch geometry, see [External control](../../CONTROL.md).

See also [Record and replay VT sessions](../control/recording.md).
