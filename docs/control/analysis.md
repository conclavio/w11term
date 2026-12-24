# Review pane text and commands with OpenRouter

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Review terminal text with OpenRouter](#review-terminal-text-with-openrouter)
- [Read replies and review shell commands](#read-replies-and-review-shell-commands)

## Review terminal text with OpenRouter

OpenRouter is the initial default for a new analysis tab. You can also [use OpenAI directly](providers.md#use-openai-directly) or [choose an Open WebUI model](providers.md#ask-an-open-webui-model) without an OpenRouter key. Check the destination before sending any reviewed material.

Switching providers changes only the current tab. To remember your choice, select **Model settings → Make default for new analyses**. New tabs use the saved provider and its preferred model, if set. The setting in `analysis-provider.json` records the provider and a connection revision, with no URL or API key. If you replace or forget that connection, you must choose a provider again before reviewing or sending a request. Choose **Use OpenRouter** and make it the default to switch back permanently.

Open **Settings → OpenRouter assistance** to save an API key protected by Windows and enter a model ID. **Refresh model catalog** fetches the public model list and offers up to 512 distinct text models. Filter the downloaded list locally by name or ID using the command palette’s fuzzy search syntax. For example, `^provider/ !small` excludes small variants. Filtering leaves the chosen model and current review unchanged until you select a different model. The picker keeps the configured model when it appears in the catalog, and you can enter any valid model ID in **Model ID**. **Save OpenRouter settings** remembers the model and routing preference. Zero Data Retention routing is required by default, and each request asks OpenRouter to exclude providers that collect data. [OpenRouter routing and data collection](https://openrouter.ai/docs/guides/routing/provider-selection) · [Zero Data Retention](https://openrouter.ai/docs/guides/features/zdr)

Open **More → OpenRouter → Draft a Bash command with OpenRouter** to describe a task, or select terminal text and choose **Explain selected text with OpenRouter**. To capture a pane without selecting text first, focus it and choose **Explain visible pane with OpenRouter** from **More → OpenRouter** or the command palette. This snapshots the text rows then on screen, including a scrolled view, with no offscreen history or images. Selection and pane previews omit text concealed by the terminal (SGR 8), preserving gaps between visible characters. Check the preview for any sensitive text that was printed visibly.

Use the folder icon **Open diagnostic text…** beside **Saved analyses** to review a local UTF-8 file up to 4 MiB, including an exported [Open Terminal result](providers.md#read-open-terminal-output) or [scratchpad reading](scratchpad.md). Edit the copy to remove secrets. **Ctrl+Shift+F** finds numbered lines and lets you keep several excerpts. **Fit to limit** offers the start, end or both ends if the text is too long. Closing the preview leaves the draft and original file alone.

**Use as evidence** attaches the reviewed text to an eligible first question or a follow-up. The preview tells you when it will start a new analysis instead. Remove any existing attachment before choosing another file. The file name and path stay local. Check the contents for identifying details before reviewing and sending the request.

To compare two logs before attaching anything, open the first file and choose **Compare with another file…** from the full preview. Edit both copies, then choose **Compare edited files**. Each side can contain up to 3 MiB. A full comparison supports 200,000 line breaks per side. For longer logs, filter to at most 200,000 matching lines on each side.

Use **Ignore timestamps** to skip clock-only changes, **Swap sides** to reverse the comparison, or apply a literal filter to both files. The minus and plus lines use line numbers from the edited copies. Large comparisons can mark omissions or include unchanged lines when sections could not be aligned. **Save diagnostic text differences…** writes the displayed result locally. **Use changes** stages only the displayed comparison. **Back** returns to both editors and a second **Back** drops the second file.

In a Linux performance report, **Review report with OpenRouter…** prepares an editable draft of up to 256 KiB by default with collection outcomes, local findings and numbered output from every check that returned data. Short checks leave more space for longer samples. The selected check gets extra room, and a large standard output cannot crowd out a short error. The preview marks capture limits and omitted rows. Review and redact identifiers in kernel messages, network readings and process names before sending. The client leaves out connection metadata, but command output itself can identify a machine.

The preview shows when each command ran, in milliseconds from the start of collection. Missing or inconsistent times stay unknown. Two commands can overlap even if their peak readings occurred at different times. The analysis instructions ask for short, independent checks using available tools, with read-only alternatives when a utility was missing. Check each recommendation before running it.

Choose **Input limit for this analysis** to shorten or expand an untouched report preview. The app rebuilds it from the same local capture, keeps your question and requests a fresh review. A higher limit can recover rows omitted from the preview. It cannot recover data the remote check never captured. Once you edit or redact the report, changing the limit keeps your text. Submitted inputs and attached samples also stay unchanged.

**Explain last command output with OpenRouter** uses the focused pane’s most recent completed shell integration block (OSC 133), even after it has scrolled away. A silent command with a reported exit status shows **No visible output was captured.** The same rule applies to follow-up attachments. A missing or expired capture stays unavailable. w11term never substitutes an older command or the current screen. To review an older capture, scroll to it and choose **Explain command in view with OpenRouter** in the palette, or use **Command history → Explain output with OpenRouter…**. The palette follows the first visible output in scrollback and the latest visible completion at the live edge. If the target changes before the action runs, select it again. All three paths start with output and exit status. **Include command line** inserts the recorded command into the editable draft. Review its arguments for credentials before sending.

**Input limit for this analysis** fits an untouched command preview or attached result to the selected size, including any quoted command line. Long captures keep the start or the area around your search hit, mark omissions and show the final rows. Raise the limit to recover more of that same capture while it is still available. A newer command cannot replace it. Filtered match pages, edited or redacted text and submitted requests stay fixed. If the draft no longer fits, shorten it or raise the limit before reviewing again.

**Remove command line** takes the quoted command out of the draft, keeping your edited output and question. If you include it again, you get the version you removed, including any edits and redactions. This works for attached results too. Both actions clear approval. Close the redaction editor to use them. If manual edits make the boundary unclear, the shortcut disappears and you can edit the preview directly. Always check for arguments repeated in the output itself.

Before the first answer, use **Visible pane** and **Last command output** above the preview to change sources. If you scrolled back to a different completed command before opening the analysis, **Command in view** offers that capture too. This preview stays tied to the original command even if more output arrives. Refresh leaves it unchanged if the capture is gone. Switching back restores its frozen preview and edits, including any redactions and your choice to include the command. The question stays with all previews. Close the redaction editor before switching. Review the selected text again before sending. Only that preview and the shared question enter the request. Other previews are discarded when the answer arrives.

On a connected SSH or WSL shell with no command history, **Set up command history…** opens setup for that pane. Use **Back to analysis** to return to the same draft. The shortcut also appears when a follow-up has no command to attach. It leaves edited previews and questions on the client. A previously captured command preview stays available if the shell resets. Once the first command finishes, **Last command output** becomes available on the initial review.

Use the circular arrow **Refresh analysis preview** to capture the original pane again or get its latest completed command. Your question and the other preview stay intact. If you edited the preview, redacted it, changed command inclusion or used **Edit evidence and start over**, choose **Keep current preview** to cancel or **Replace edits and redactions** to start fresh. The new capture can contain sensitive text again. Command arguments start out omitted. Check the preview and review the request again before sending. An unavailable capture leaves your text alone.

If the original pane has closed, reconnected or is prompting for authentication, you can still switch between existing drafts. A new capture requires the same available connection. Opening a specific history entry or filtered match page keeps that choice fixed.

Use **Question or context** to explain what you were doing and what to investigate. For example, after running `dmesg`, ask “Which of these warnings could explain intermittent storage stalls?” The review identifies the source and purpose, separates your question from terminal evidence, and explains the `[redacted]` and `ip-1` placeholders to the model. Check custom replacements and your own questions for sensitive text.

## Read replies and review shell commands

While a reply streams, the text fills the available tab and follows the newest line. Scroll up to pause at an earlier line. You can also choose **Pause scrolling** before selecting text. The provider continues responding while you read. **Resume scrolling** reveals any buffered text and jumps to the latest line.

The status line shows the size of the displayed Markdown as UTF-8 text. When paused, it shows how much more you can reveal with **Read new text**. After ten seconds without new answer text it shows the wait in ten-second steps. This includes time spent waiting for the first words. The provider can still be working or sending keepalives, so this timer does not predict a connection timeout.

Switch to another tab while you wait. The analysis tab and its sidebar row show **Waiting for reply** or **Receiving reply**, then **Reply ready**, **Reply limit reached**, **Reply interrupted** or **Request failed**. Narrow tabs use a progress symbol, check mark or exclamation point. Select the tab to clear the result indicator. Reply text stays in the analysis view. No inbox entry is created.

To read headings, tables and code blocks as they arrive, choose **Pause and format preview** beside Find. If you already paused, choose **Format paused preview**. Only the lines visible at the pause point are formatted. **Show preview source** switches back to Markdown without resuming. Find searches the Markdown source in either view. The preview is read-only because a command may still be incomplete.

Choose **Read new text** to reveal the lines that arrived since you paused. Your position stays fixed and later lines wait for another click. This also works after completion if the final answer continues the text you were reading. While Find is open, use **Search new text** instead.

Choose **Find in streaming reply** or press **Ctrl+Shift+F** to pause and search the text received up to that point. **Enter** and **Shift+Enter** move between matches. **Esc** closes Find and leaves scrolling paused. While the reply is streaming, **Search new text** searches the lines received since you paused. It keeps your current match selected and leaves scrolling paused. Later text waits for another click. Choose **Resume scrolling** during the request to return to the live text. Searching is local and leaves the question and evidence alone.

When the answer finishes, choose **Find in full reply** to continue searching in formatted Markdown. Your phrase stays in Find. If you selected the first of several identical matches, the reader keeps that occurrence when more matches arrive. A phrase that was missing from the paused text can now match the rest of the answer. Close Find first to use **Show formatted reply** without carrying the search over.

If the reply finishes while scrolling is paused, the text stays in place. Choose **Show formatted reply** to see the complete Markdown response, including the portion that arrived while you were reading. The conversation and usage totals update as soon as the reply finishes. With scrolling enabled, Markdown appears automatically.

To keep a single answer, choose the **Save reply as Markdown** icon at the right of its heading. This also works in **Earlier replies** and on an interrupted reply. The suggested filename includes local time. A reply cut short by a disconnect or token limit gets an `incomplete` filename and a warning above the text.

The Markdown file is unencrypted. It contains only the answer, which may quote sensitive details. The app does not append the prompt, attachments or other messages. **Save analysis…** keeps a Windows-protected conversation you can resume.

If the connection drops mid-reply, **Incomplete reply** shows the reason and the received Markdown, including buffered text. Close Find to see the formatted answer. Switch to **Markdown source** for the exact displayed text, especially if a table or code block ends abruptly. **Copy partial reply** copies the whole received answer as Markdown. Incomplete code blocks have no run action.

**Back to draft** keeps one incomplete reply in this tab’s memory. You can edit the draft, **Reopen incomplete reply** to read it again, or **Discard incomplete reply**. A retry that receives no text leaves this copy intact. Review the draft again before sending. w11term never automatically repeats a billable request.

To switch tasks without losing the partial answer, check **Keep draft and reply in Recent analyses**. This keeps the draft, including its evidence, and this reply in the tab’s eight-entry [Recent analyses](history.md#recent-and-saved-conversations) list when you open another analysis. Use the preview icon on the **Interrupted reply** row for a quick read. Choose the row and then **Reopen incomplete reply** for Find, copy, Markdown source and save. The partial text stays out of search, saved history, usage totals and future requests. The checkbox starts off for each new interruption and is unavailable for second opinions.

Copy or save the partial Markdown before closing the tab, removing the draft, branching, starting a second opinion or receiving another answer.

**Idle timeout** beside Send gives this request 90 seconds to receive the first response and each subsequent chunk of data. Choose **3 minutes** or **5 minutes** for a model that can go longer without sending data. Each new review starts at 90 seconds. This setting stays on your PC. It applies to OpenRouter, direct APIs and Open WebUI.

A provider keepalive counts as data, even when the status line shows no new text. The overall streaming limit remains 30 minutes, independent of the answer token budget. Pausing or resuming scrolling only changes the view.

**Stop waiting** discards the preview immediately and leaves the draft available. A request already sent can still finish at the provider and incur a charge.

Choose **Show in reply** beside a Find result to open the matching paragraph, heading or code block with its normal controls. Earlier replies expand automatically. Your follow-up draft stays in place. The shortcut is available for matches in a model reply. Use **Back to search results** beside **Jump in analysis** to return to the same occurrence with your search text and filter intact.

After a reply, the **Jump in analysis** menu stays beside the title while you scroll. Choose **Top of analysis**, **Latest reply**, **Ask a follow-up**, or a numbered heading. Jumping to the question puts the cursor in the existing draft. These actions are local and never send a request.

For a conversation with several answers, open **Jump in analysis → Earlier replies**. Each entry shows its reply number and a short preview of your question when available. Choosing one expands the history and scrolls to that reply. Select **Ask a follow-up** to return to your draft.

The menu lists up to 100 top-level Markdown headings in the latest reply. Longer lists are grouped by tens. Numbering distinguishes repeated titles. Headings inside code or block quotes are excluded. Use **Find in analysis** to search earlier replies or text beyond the list.

Replies render Markdown locally, including code, tables and lists. Links are inert and images are never fetched. Use the copy icon on a code block to copy just that block, without Markdown fences or a trailing line break. Internal line breaks stay intact, so review multi-line snippets before pasting into a shell. Copying writes to the clipboard only. **Copy response** copies the latest reply as Markdown. Token usage appears when available.

Use the book icon beside a complete, single-line shell code block to [look up its manual offline](system.md#offline-command-reference). Bash, Zsh, Fish and related shell blocks use Linux pages. PowerShell and batch blocks use Windows pages. Each command uses its longest matching subcommand page. For a simple Bash or PowerShell pipeline, **Manuals on this line** lets you switch between matching pages. For example, try `Get-ChildItem | Sort-Object Length | Out-String`. Batch blocks use the first command only. You can check the current line again after editing it in **Review command**. Looking up a manual keeps the question, edits and follow-up choice intact. It works without a linked shell and sends no input to the terminal or model.

If you left an example unfinished, the book icon returns you to the editor. When you request a different manual, the editor shows the command name. **Discard & open** drops the edit and continues the lookup. Save the edit as a command first if you want to keep it. Closing the panel cancels the switch and keeps the edit.

To try an alternative in **Review command**, open the book icon and choose **Edit example** on a Linux or common page. **Use in review** moves your edited line into the review. It replaces the entire command, including any pipeline. Your follow-up choice stays in place. **Undo example** restores the previous line until you start typing. Both actions stay local. Only **Insert without Enter** sends the line, after checking the original SSH connection and shell prompt again.

For an analysis started from a direct SSH shell or [linked with command review](history.md#compare-a-previous-analysis-with-a-live-ssh-pane), **Review command** opens an editable line and shows the destination pane, user, host and port. This action appears on single-line code blocks marked `sh`, `bash`, `zsh`, `fish` or `shell`. Read the entire suggestion, including pipes and chained commands. **Cancel** keeps the question. **Insert without Enter** sends up to 4,096 bytes to that pane using its paste mode and leaves you to press Enter in the shell. It does not use the clipboard or send the result to the model.

Insertion requires a fresh OSC 133 input prompt on the same connection. A new prompt, typing into that prompt or reconnecting invalidates the review. Leave the alternate screen and turn off broadcast typing before reviewing. The SSH session checks the prompt again when it handles the request. If a shell lacks prompt markers, you can still inspect and copy a snippet.
