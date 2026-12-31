# Follow up, search and save analyses

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Ask a follow-up](#ask-a-follow-up)
- [Recent and saved conversations](#recent-and-saved-conversations)
- [Reuse a question](#reuse-a-question)
- [Pin a reusable question](#pin-a-reusable-question)
- [Find a passage in the open analysis](#find-a-passage-in-the-open-analysis)
- [Compare a previous analysis with a live terminal pane](#compare-a-previous-analysis-with-a-live-terminal-pane)
- [Quote earlier analysis in a follow-up](#quote-earlier-analysis-in-a-follow-up)

## Ask a follow-up

Use **Ask a follow-up** and **Review follow-up** to continue. The live context count includes the original input, up to 12 prior replies with their questions and attachments, and your current draft, including attachment labels. The editor explains what to shorten when you reach a limit. **Edit evidence and start over** creates a new draft from the same evidence.

With an attachment and an empty **Ask a follow-up** field, the editor suggests a question based on the type of evidence. **Review command result** asks what the output confirms or rules out and what read-only check might help next. **Review comparison** asks where two analyses disagree and what evidence could settle the question. Pane updates, selections, log entries, triage samples and saved evidence have their own questions.

Choose the review button to put the suggested text into the editor and inspect the request. Or type your own question. Edits require a new review. The suggestion comes from w11term, counts toward the context limit and makes no network request. Only **Send reviewed request** submits the conversation.

After two or more answers, **Choose replies…** lets you continue with just the exchanges you need. Uncheck a reply to leave out its question and any attached output. Check the projected size, then choose **Keep selected replies**. The checked exchanges stay in order with the original input, your unsent question and any staged capture. A later answer may still quote a detail from an omitted exchange. Review the complete request before sending. The full conversation stays in **Recent analyses** until evicted or closed. Opening the picker clears any prior approval. Cancelling leaves the draft and conversation intact.

If the full history exceeds either limit, the picker suggests the longest consecutive run of recent replies that fits with the original input and the current draft. If the newest reply alone cannot fit, or a draft field needs shortening, the picker leaves every reply checked. You can change any selection, cancel, or keep the checked exchanges and review a new request. The model instructions explain that you may have left out earlier exchanges.

When the provider reports that it reached the reply length limit, **Review continuation** prepares a follow-up asking for the rest of the answer and a complete copy of any interrupted code block or table. Edit the question and review it again if needed. It requires **Send reviewed request**. Typing your own question restores the regular follow-up controls. Attaching evidence offers a question about that evidence instead. A reply marked incomplete has no **Review command** action, including when you revisit it later.

Choose **Get a second opinion** beside the latest response to ask another model the same question. Enter a one-time model ID or choose one from the searchable catalog, then choose **Review second opinion**. A previously loaded catalog is available immediately. Use **Refresh model catalog** to fetch it. Filtering is local to the comparison and choosing a different model clears approval. The request includes the original input and the earlier exchanges still on this path, including the last question and its reviewed attachment. It excludes the answer you are checking, your unsent follow-up and staged evidence. The current privacy settings still apply. This is a separate, potentially billable request. Only **Send reviewed request** submits it.

On **Compare answers**, **Both requests** adds the two replies and their inputs, including any context sent twice. Earlier requests are excluded. Two OpenRouter charges or two direct OpenAI estimates also show how much more or less the second request cost. Charges and estimates stay separate. Missing prices appear as unpriced.

Choosing an answer keeps its usage on the active path. Both requests still count toward **Usage on this device**. Reopening a reply leaves the totals unchanged.

If the review finds IP addresses, choose **Make masked copy** to keep the selected model and mask the conversation. The first answer uses the same aliases for comparison and stays local during the request. Your original conversation and unsent draft remain together in **Recent analyses**. Choose **Review second opinion** again to check the new text before sending.

Compare both Markdown answers side by side. **Keep original answer** and **Use second answer** choose which one to continue with. The other answer goes into **Recent analyses** with its conversation. The draft, pane link and usual follow-up model stay in place. Neither side can insert a command while you compare.

To prepare a draft automatically, check **Prepare a follow-up with this result** when reviewing a command. This is off for every new insertion and appears only when there is room for an attachment. You still press Enter in SSH. Once the shell reports a matching result, return to the analysis to inspect the output and exit status. If you are already there, the draft updates in place. w11term leaves focus where it is. The recorded command line stays separate until you choose **Include command line**.

Preparation is for one insertion in the current conversation. It keeps your question and requires a separate review and send. A missing match never substitutes the latest output. Starting another analysis, reviewing another command or follow-up, changing the SSH link, or attaching other evidence cancels preparation. **Remove attached output** leaves the result out until you choose it again.

After **Insert without Enter**, the analysis waits for the shell to report a command start, then for its completion. You can go back to the analysis while it runs. The result becomes available there when the shell reports the same line and w11term has captured it. **Attach reviewed result** shows the exit status when available. Hover for the command number and timing. You can remove the staged result and choose again. After the provider answers a follow-up with the reviewed result, the regular attachment control returns.

If the line changed, was cancelled or has no usable capture, check command history. The download icon always means **Attach latest command output** and can pick a different command. The × beside a waiting or unavailable result stops tracking it in this conversation. This leaves the remote command, command history and your draft alone.

From the terminal itself, choose **Attach reviewed command result to OpenRouter follow-up** in the original SSH pane’s command palette or OpenRouter menu. It finds the result at the reviewed prompt, even if you ran the same command again. The shell must report the same line and a completed, unambiguous block. A cancellation, changed command, lost capture or reconnect can make the action unavailable. In that case, choose the output yourself from command history. A shell report is a navigation hint. Verify the result before sharing.

Each conversation tracks its most recent insertion in the open tab. The link stays out of saved copies. Attaching keeps the current question and leaves the command line out until you choose **Include command line**. Nothing gets sent to the model until you review and approve.

After running a check, choose **More → OpenRouter → Attach last command output to OpenRouter follow-up** or find it in the command palette. This returns you to the existing conversation and keeps your unsent question. The shortcut requires the same pane and connection, a completed reply and room for an attachment. If the command or conversation changes while you choose it, try again. You can also switch to the analysis tab and choose **Attach latest command output**.

For an earlier result, return to the source pane and scroll to its output. **Attach command in view to OpenRouter follow-up** appears in the palette when the first visible completed command differs from the latest and the conversation can accept a result. It includes the captured block and exit status, even when some lines are offscreen. The command line remains optional. Attaching the block clears any prior approval and keeps your question. Review the new request before sending.

For an earlier result, use **Choose output from command history** beside **Attach latest command output**. Search or select a capture and choose the paperclip, **Attach output to OpenRouter follow-up…**. Reopening history keeps your search and selection. For long output the excerpt includes the search match when available and the end of the capture. **Explain output with OpenRouter…** starts a new analysis.

To narrow a noisy command to matching rows, search for `out:timeout` or another literal phrase, open the arrow beside **Copy matching output line** and choose **Show matching output lines**. In this view, **Explain this page of matches with OpenRouter…** and **Attach this page of matches to OpenRouter follow-up…** use the displayed page of up to 32 numbered excerpts. Check the draft for sensitive matches. It includes the exit status, page range and original line numbers. Long entries may be shortened and whitespace is condensed. Other pages, unmatched lines and the search settings stay local. The command line is optional. Use **Back to output** to review the usual command excerpt.

When explaining a command or a page of matches, w11term asks the model to cite original rows as `[output:N]`. A completed command attached to any follow-up gets a separate result number. For example, `[result:2:7]` points to original line 7 of the second attached result, even when you shared only a page of matches. **Cited evidence** lists up to eight distinct command references from the latest answer. A link requires the original line number in both the generated excerpt and the text you approved. Click it to see the highlighted original with up to two surrounding lines on either side. This local view can reveal redacted text and unmatched rows. Long lines can be shortened. **Hide original output** closes it. Inspection sends nothing, leaves the draft alone and keeps command history at its current position. Links expire when the capture leaves history, the terminal reconnects or the pane closes. Saved analyses contain no live links.

Keep the **Result** label and the line numbers in your edited preview for local links. Removing an attachment before sending does not consume its number. Choosing a subset of replies keeps the labels of retained results and drops links for omitted results. **Recent analyses** can restore the original conversation and its links while the source is still available.

When comparing command outputs, look for `[reference:N]` and `[selected:N]` under **Cited evidence**. Each link belongs to one side, even if both runs changed line N or the captures came from different panes. Only the changed rows included in your review can become links. Each side expires independently when its original command is no longer available. Opening the local context does not transmit the surrounding lines.

When the analysis is linked to a terminal, use the pane number and profile beside **OpenRouter assistance** to return to that pane. The draft stays in its tab. The heading is local and does not add the profile or pane number to a request. If the pane closes, reconnects or is busy, the link becomes unavailable. Saved copies have no live link.

For live displays and shells without command history, use the camera icon, **Attach visible text from the original pane**. It freezes the rows shown in the original pane when you click, including a scrolled view. It excludes concealed cells. Visible commands, arguments and prompts can still contain secrets. Edit or redact the snapshot, add a question and review the full request. The snapshot stays separate from the original evidence and is labeled as visible rows in future turns and saved copies. A closed or reconnected pane cannot supply a new capture to the old conversation.

For a smaller excerpt, select text in that same terminal, then choose **More → OpenRouter → Attach selected text to OpenRouter follow-up** or find it in the command palette. This returns to the conversation with your question intact and only the selected text staged. Concealed cells become spaces. If the selected rows have changed, select the text again. Adding or removing an attachment clears any previous approval.

Each attachment opens as a separate editable draft with its exit status. Verify the result, especially if you ran several commands. The command line stays local unless you choose **Include command line**. Edit or redact the new capture separately. IP aliases are local to each capture. **Remove attached output** drops that draft and cancels its approval. The model has no shell access. A normal follow-up reads no new terminal text.

## Recent and saved conversations

**Recent analyses** keeps up to eight conversations and edited drafts in this tab. When you open another analysis, start over or import a chat, look for **Draft** to return to an unsent question, edited input or staged attachment. An untouched first capture drops out when you switch unless you explicitly choose **Keep draft and reply in Recent analyses** after an interruption. **Interrupted reply** identifies a draft with a local partial answer. Choose its preview icon to read the partial Markdown and interruption reason without leaving your current draft. **Open draft** restores the original draft and its recovery controls. The list omits the text of unsent questions and captures. An optional command stays separate until you include it. Unfinished redactions still block review when you return. Switching clears redaction undo and requires a fresh review before sending.

The list shows the local time you switched away, the model reported on the last reply when available and the reply count. **Reopens with** names the provider for the next question. It can differ from the model that supplied the previous answer. With the search field empty, the preview icon opens at the interrupted reply if you kept one, otherwise at the last answer. Use the arrows to read earlier questions and formatted replies without reopening the conversation. Each reply shows its position and model when available. **Incomplete** flags a reply that reached the model limit. Only completed exchanges count toward the reply total. Interrupted replies cannot be quoted or attached. Clear search to preview them.

To find a previous diagnosis, type a phrase such as `WQ_UNBOUND` in **Search recent analyses**. Matching ignores case and treats punctuation literally. Each result shows one line from the newest matching exchange. The preview icon opens at that reply, or at the first reply for a match in the original input. Returning to the list keeps the filter. Clear the field to see unsent drafts or clear the whole list.

Search runs on this PC over the original input, questions, attachments and replies in completed exchanges. It skips unsent text and makes no requests to a provider or to Open WebUI.

Each row in **Recent analyses** and **Saved analyses** shows the charges and estimates recorded for its completed replies. **Unpriced** means the cost is unknown. A reported zero appears as **Charged $0.00**. Branches can share earlier replies, so adding the rows can count a charge twice. Use **Usage on this device** for spending across conversations.

To ask about a disagreement, preview the other answer in **Recent analyses**. Choose the paperclip beside **Open conversation** to attach the displayed reply to your first question about a visible pane, selection or completed command, or to a follow-up. Finish or remove any pending attachment first. The editable excerpt contains up to the first 1 MiB of the displayed reply. The other conversation’s questions, attachments, model label and unsent edits stay behind. A reply can repeat private details, so check the quote before you send it. The provider sees it as untrusted commentary from a different analysis. Removing the source from the list leaves the staged text in place. Use **Remove recent reply** to discard the quote.

When you find a phrase in a long reply, open the matching preview and choose **Quote matching lines**. This keeps the match and up to two nearby lines on either side. The excerpt labels the original line numbers and marks omitted text. The option appears only when it shortens a reply. Matches in questions, original inputs and attachments help you find the exchange and stay out of this quote.

**Open conversation** restores the entire thread and its draft regardless of which reply you previewed. Use **Back to recent analyses** and **Back to analysis** to keep working on your active draft.

Reopening a recent item also restores the provider and primary model selected when you left it. It keeps **Require Zero Data Retention routing** on if either the restored OpenRouter conversation or the current settings require it. An Open WebUI conversation stays tied to its original saved connection. If you changed or removed that connection, explicitly choose a destination in **Model settings** and review again. No request runs when you resume. Quoting a reply leaves your current destination alone.

Use the trash icon to remove one item or **Clear recent analyses** to remove the whole list. Both ask for confirmation and leave the active conversation and saved copies alone. Closing the tab discards the current conversation and the list. Save any completed exchanges you want to keep before you close it.

To explore a different explanation, expand **Earlier replies** and choose **Branch from here** under an answer. The branch keeps the original input and every exchange through that answer, including attachments on those exchanges. It keeps your unsent question and requires a fresh review. Finish or remove any pending attachment first. The complete conversation moves to **Recent analyses**. Use **Save analysis…** on either path to keep a copy after closing the tab.

**Save analysis…** creates a named copy that survives closing the tab and restarting w11term. The copy contains the reviewed input, questions, approved attachments and replies, including any command lines you chose to send. It excludes unsent drafts, redaction undo data, connection identifiers, API credentials and send approvals. Treat visible text as sensitive even after masking. Saving is optional and never automatic.

Open **More → OpenRouter → Saved OpenRouter analyses**, or choose **Saved analyses** in the tab. Filter by title, question or model using command palette syntax. Opening a copy leaves your edited draft in **Recent analyses**. You can read it offline. Continuing uses your current model and privacy settings and requires a fresh review. Saved copies have no live terminal attached.

To keep new replies in the same copy, choose **Save analysis…** again. Check the title and number of new replies, then choose **Update saved copy**. The updated conversation moves to the top of the local list. Unsent edits stay in the tab. This works even at the 32-copy limit, subject to the 8 MiB library limit. Nothing is posted to Open WebUI.

**Save as…** keeps the original and lets you name another copy or review a new Open WebUI chat. If the original messages changed, another window updated the copy or someone deleted it, w11term leaves the stored data alone. Save under a new name or reopen the latest version.

Turn on **Search transcript text** to look for a literal phrase in the saved input, questions, attachments and replies. Matching ignores case. Each result shows a short excerpt from the latest matching exchange, or from the original input. Searches run locally while the library is open. Turn it off to return to the usual title, question and model search.

Choose the **Preview** icon beside a saved analysis to read one exchange at a time. Transcript searches open at the match. Otherwise the preview starts at the latest reply. Use the arrows to move through the conversation. The first exchange includes the original input. **Back to results** keeps your filter and **Back to analysis** returns to your unsent draft. **Open conversation** loads the entire saved conversation, regardless of which reply you previewed.

Select the pencil beside the title to **Rename saved analysis**. Enter a unique single-line name up to 96 characters. **Rename** keeps the current reply in view, preserves the original save time and refreshes your search. **Cancel** restores the same preview. The new title applies only to this PC. A conversation open in this tab can still add follow-ups to the renamed copy. If another window changed it first, reopen the library for the latest version.

## Reuse a question

Choose the history icon beside **Question or context** or **Ask a follow-up**. **Reuse a question** lists pinned questions first and searches submitted questions in the current conversation, **Recent analyses** in this tab and **Saved analyses** on this PC. It skips unpinned drafts, original inputs, attachments and replies. It never fetches Open WebUI history.

Filter by question, pin name or saved title using command palette syntax. For example, `^why !disk` finds questions starting with why and excludes disk. For questions over 256 KiB, use literal terms from anywhere in the text. The list shows each question once. Choose a result to review its full text and source. **Back to questions** keeps the filter and page.

**Use question** fills an empty question field. **Append to question** adds a blank line and the chosen question after existing text. A submitted question stays available up to 1 MiB, even if you have since lowered the limit. If the combined text is too long, the preview shows the smallest limit that will fit. You can change **Input limit for this analysis** there. Above 1 MiB, shorten your draft first. Neither action switches providers, attaches old evidence or sends anything. Check paths and names for the current system before you review and send.

## Pin a reusable question

Open **Reuse a question** and choose the star beside the search field. Start from a blank question or your current draft. To reuse wording from a conversation, preview a result first and choose its star. Give the question a short name, edit out host details and credentials, then choose **Save pinned question**. Your current draft stays unchanged. Nothing is sent.

Keep up to 32 pins with distinct single-line names (up to 96 characters) and distinct questions (up to 256 KiB each), within 1 MiB of serialized data. Only the name, question and a local ID go into `%LOCALAPPDATA%\w11term\analysis-questions.dpapi`, protected with Windows DPAPI for the current user. Pins survive restarts independently of saved analyses. Preview a pin and choose its filled star to edit it or confirm **Remove pin…**. Removing a pin leaves matching questions in past conversations searchable.

## Find a passage in the open analysis

Use the magnifying glass beside the reply heading or press **Ctrl+Shift+F**. **Find in analysis** searches the original input, submitted questions, attachments and replies on this PC. Type a literal phrase such as `[UFW BLOCK]`. Case does not matter. The reader opens at the newest occurrence. The arrows wrap through every occurrence, including repeated text in one answer.

Use **All content** beside the search box to narrow the results to **Replies**, **Latest reply**, **Original input**, **Questions** or **Attachments**. Only sources present in this analysis appear. **Latest reply** appears from the second answer onward and searches just the newest answer. Switching sources keeps your phrase and moves to the newest match in that source. For example, choose **Replies** to find a service name in a recommendation when it also appears hundreds of times in the original log. Reopening Find starts with **All content**.

Use **F3** for the next match and **Shift+F3** for the previous match. These shortcuts and **Ctrl+Shift+F** follow your **Find next**, **Find previous** and **Find in scrollback** bindings. Press Find again to focus the existing search. While typing in the search box, **Enter** advances, **Shift+Enter** goes back and **Esc** closes the reader.

Check the source and line number above the highlighted match. The full reader below follows the match to its Markdown block or group of plain text lines. For long code blocks and tables, the excerpt shows the exact match even when the block is taller than the window. You can scroll away to read nearby text. Moving to another match brings its context into view again.

Line numbers refer to the text in the conversation, including Markdown formatting. The reader has no command actions. Close it to return to your unsent question and staged attachment. Review again before sending.

The search excludes unsent edits and settings. It does not read the live pane, fetch other conversations or send a request.

Choose **New analysis from match** to ask about just that passage. A separate draft quotes the matching line with up to two neighboring lines on each side. It identifies the source and line number and marks omitted text. Long lines are shortened around the match. The original conversation, unsent question and staged attachment stay in **Recent analyses**. The new draft starts without a terminal link or command permission.

Check the excerpt for sensitive details, redact it as needed and add a question. **Review OpenRouter request** lets you check exactly what will go to the model. Only **Send reviewed request** submits it. The model receives the excerpt as quoted material and your question separately.

<a id="compare-a-previous-analysis-with-a-live-ssh-pane"></a>

## Compare a previous analysis with a live terminal pane

Open a protected copy, or start an analysis from Open WebUI messages and get a reply. In a conversation without a terminal source, choose **Link terminal pane…**. Filter connected SSH shells in this window by profile, user@host or pane number. Check the account, host and port, then choose **Link for follow-ups**. Cancelling keeps your question. Opening the picker clears a pending request approval.

To compare with local output, check **Local shells** and filter by profile, executable, WSL distribution or pane number. Confirm the local pane. For example, run a check in PowerShell with shell integration and use **Attach latest command output** to review just the result. Without command markers you can still attach visible or selected text. Local links always use **Output only**. They cannot insert suggestions or run scratchpad commands. If the shell exits and its pane stays open, **Shell ended · Final output** identifies the retained screen and history.

The default **Output only** link sends nothing to the model or the shell. Use the linked pane name to return to the terminal. Attach the latest command, choose one from history, or capture visible or selected text. Check the preview, redact it and approve the follow-up. Command arguments stay out until you include them.

To try a suggested check, select **Allow reviewed command insertion** when confirming a writable SSH pane. The heading changes to **Command review**. You can now choose **Review command** on a supported shell line in an earlier or new reply. An older suggestion may be for a different machine. Verify the destination and edit the line before choosing **Insert without Enter**. You decide whether to press Enter at the prompt. **Attach reviewed result** brings that run back for review before sharing it.

Choosing another pane, unlinking, switching analyses or branching clears the permission. To enable it again, unlink and confirm the pane again with the box checked.

Finish or remove a pending attachment before choosing **Unlink SSH pane** or **Unlink local pane**. Unlinking releases the live controls and local citation links. Text already included in the conversation remains there. Links stay in the tab’s **Recent analyses** and apply to the chosen shell session only. After a reconnect or shell restart, unlink and choose again. Saving a copy or creating a chat never saves the link.

## Quote earlier analysis in a follow-up

To compare with earlier work, open **Saved analyses** from a terminal draft or a conversation with a completed reply. Finish or remove any pending attachment first. Preview the saved analysis. Use the paperclip beside the reply counter, original input on the first exchange, or attached evidence to quote only that item. Your current question, completed exchanges and live pane link stay in place. The preview uses the first 1 MiB if the item is longer. Check the editable text for secrets and quoted details, or use **Remove saved excerpt**. For the first question, use **Edit terminal text** and **Edit excerpt** to check each source. Review the request before sending. The model sees the kind of saved material you chose. The saved title, unselected fields and file metadata stay local.

For a long saved input, attachment or answer, enable **Search transcript text** and open the result with **Preview**. Choose **Quote matching lines** beside the matching passage. This attaches the match and up to two surrounding lines on each side. Each side is limited to 1,536 bytes. The editable excerpt identifies its original lines and marks earlier or later omissions. The option appears only when it would shorten the item. A match in a question is for navigation only. Review and redact the excerpt before sending.

w11term encrypts the names and transcripts together using Windows user protection (DPAPI). The file defaults to `%LOCALAPPDATA%\w11term\openrouter-analyses.dpapi`. Keep up to 32 copies within 8 MiB of serialized data. The trash button asks before deleting a saved copy. Deletion leaves open conversations and recent analyses in memory.
