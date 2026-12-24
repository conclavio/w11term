# Use OpenAI, Open Terminal and Open WebUI

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Use OpenAI directly](#use-openai-directly)
- [Read Open Terminal output](#read-open-terminal-output)
- [Ask an Open WebUI model](#ask-an-open-webui-model)
- [Read Open WebUI chats](#read-open-webui-chats)
- [Save a new chat on Open WebUI](#save-a-new-chat-on-open-webui)
- [Check for replies after an Open WebUI export](#check-for-replies-after-an-open-webui-export)

The default tab title follows the analysis destination. **OpenAI assistance** means the official API is selected. **OpenAI compatible** means a custom endpoint is selected. **Choose provider** appears when the connection is unavailable. The standalone **SSH scratchpad** keeps its own title until you include results for review. A custom tab name takes precedence. Always check the destination on the request review before sending.

## Use OpenAI directly

When the destination is the official OpenAI API, entering a known model ID shows its standard text rates from the [local pricing table](../analysis-pricing.md#check-a-model-before-sending). After **Refresh OpenAI models**, sort the list by **Lowest input rate** or **Lowest output rate**. Unknown rates sort last. Model selection and sending remain separate actions.

Choose **Model settings → Use OpenAI**. Leave the API base at `https://api.openai.com/v1` for OpenAI or enter a trusted compatible server's API base, including its version path. A full URL ending in `/chat/completions` also works. HTTPS is required except for `http://127.0.0.1`. Enter the API key for that endpoint and choose **Save and use OpenAI**. You can enter a model ID here or choose **Refresh OpenAI models** after saving. Choose a text model that supports [Chat Completions](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create). The [models endpoint](https://developers.openai.com/api/reference/resources/models/methods/list) can also list models that serve other purposes.

**Use OpenRouter** switches back for this analysis. **Use OpenAI** reloads your last direct connection. Each switch preserves the draft and clears its approval. Check the exact URL, model and messages before sending. Follow-ups can include replies from a different provider. Use **Choose replies…** to limit the history. The direct request uses `store: false` and a 4,096-token completion limit. The destination's retention rules apply. OpenRouter routing preferences stay with OpenRouter.

**Edit OpenAI connection** lets you change the endpoint or replace the key. An unchanged URL can keep its saved key. Changing the URL clears the key field and requires a new entry. Windows protects this connection in its own `openai.dpapi` file. **Forget OpenAI connection** removes only that connection. If you changed the connection in another window, choose **Reload OpenAI connection** in Model settings, then review your draft again.

## Read Open Terminal output

Under **Model settings → Open Terminal output**, enter the base URL of the [Open Terminal service](https://docs.openwebui.com/features/open-terminal/). Include any path prefix. Use HTTPS or local HTTP on `127.0.0.1`. The optional key belongs to this service alone and stays in memory while the panel is open. Enter the session ID if the commands are scoped to a session. Leave it empty for the default session. Changing the URL clears the key and session ID.

Check the label beside **List commands** before you connect. It shows whether the request will include an API key, a session ID, both or neither. The label reflects the fields you entered. The service checks them when you request the list.

Only runs in that session with an empty user ID are visible here. Open Terminal [filters runs by both user and session](https://github.com/open-webui/open-terminal/blob/main/open_terminal/main.py#L1618-L1631). w11term connects directly without an Open WebUI user ID, so a command run on behalf of a named WebUI user can be absent even when the session ID matches.

Choose **List commands**. The filter searches the complete command line, status and exit code locally. Try `journalctl running` or `build exit 1`. It accepts the command palette’s fuzzy matches and exclusions. Use the arrows to page through 12 results at a time. Filtering and paging make no requests. Choose a command to read its output. **Back** returns to the filtered list. **Refresh** updates the list and keeps the filter.

These are [read-only requests](https://github.com/open-webui/open-terminal/blob/main/open_terminal/main.py) to `GET /execute` and `GET /execute/{id}/status?wait=0&tail=100`. Closing the panel discards the connection. The model cannot start commands, send input or open an SSH connection through this panel.

For a running command, choose **Follow until finished** to refresh its output every three seconds while the tab is active. This is off by default. w11term skips checks while a read is pending and stops when the command finishes, an error occurs or a change conflicts with your edits. Choose **Stop following** to edit or attach the latest snapshot at any time. **Back** and **Close** also stop polling. The command keeps running on the server. Following never attaches output or sends it to a model.

While viewing a run, **Refresh command output** reads another snapshot of that same command. If only its exit status changes, your edits stay in place. If the output changed after you edited it, choose **Keep edits** to retain the earlier snapshot and its status, or **Use latest output** to discard those edits. The latter can reveal text you removed. Check the refreshed output before attaching it. A failed refresh leaves the existing preview intact.

The preview keeps the most recent output, identifies partial results and shows the status and exit code when available. Edit out sensitive text. The command is optional and initially excluded. **Use as evidence** attaches the edited text to an eligible first question or follow-up. Otherwise it starts a new draft and keeps your previous edits in **Recent analyses**. Review the evidence and model destination before sending. Connection details, log paths and process IDs are never added as metadata. They can still appear in the command or output itself.

**Input limit for this analysis** counts the output, source label and optional command together. When your draft exceeds the limit, edit it, raise the limit or choose **Fit to limit**. **End only** keeps the latest output by default. Choose **Start only** to keep setup messages, or **Start and end** to show the setup and final result together with a gap marked in the middle. You can switch between these previews before choosing **Use as evidence**.

Each preview uses your edited text. It cannot recover earlier output that the service omitted. The command is never shortened to make room. **Show full output** restores the complete edited draft. Changing the limit returns to the full draft and resets the excerpt choice to **End only**.

**Save Open Terminal output…** writes the full edited copy to a local text file, even above the analysis limit. **Include the command** controls whether the file includes it. While viewing a fitted excerpt, **Save Open Terminal excerpt…** writes just that preview with the omission markers. Stop following and resolve any waiting refresh before saving. The file is plain text. Remove sensitive values from the editor before saving.

For an error in the middle of a long run, choose **Find in Open Terminal output** or press **Ctrl+Shift+F** from the editable preview. Stop following first. Search uses the edited output only, ignores case and treats the phrase literally. In the search box, **Enter** and **Shift+Enter** step through occurrences in either direction. **Esc** or **Back** returns to the full edited text.

**With context** shows up to two neighboring lines on either side. **Line only** narrows the excerpt to the matching line. Very long lines show a window around the hit. **Matching lines** gathers whole matching lines once each, in order, and marks if more were omitted at the current input limit. Choose **Show last matching lines** to fit the end of a long list of matches. Numbers refer to the edited output.

**Use as evidence** stages the displayed excerpt, including the command only if you opted in before searching. Check the resulting draft before sending. No search or navigation action makes a network request.

To collect several passages from this run, choose **Keep excerpt**, search for another phrase, then choose **Keep excerpt** again. The combined preview follows the order you kept them in. It includes the optional command once and skips previously kept lines even when surrounding context overlaps. The preview and separators share the same input allowance.

**Undo last excerpt** makes its lines available again. **Use kept excerpts** stages only the combined preview. The current search match stays out until you keep it. **Back** or **Esc** clears the collection and returns to the edited snapshot.

In Find, **Save Open Terminal excerpt…** writes the current numbered preview. Once you keep an excerpt, the same icon becomes **Save kept Open Terminal excerpts…**. Only the passages in the combined preview go into the file. The search query, other runs and pending matches stay out.

To compare different runs in this session, choose **Keep and browse** to save the edited output and return to the command list. If you kept excerpts in Find, only those excerpts go into the collection. Choose whether to include the command separately for each run. Refreshing the list preserves your choices. To replace a run, remove its copy first.

Choose **Review kept outputs** to inspect or remove individual runs. Uncheck any output you want to leave out, then choose **Use selected outputs** to stage just the checked copies. With all outputs checked, **Use kept outputs** stages the whole collection. The header shows the selected count and byte size, including the blank lines between outputs.

Unchecked copies remain local and still take up room in the collection. While any copy is unchecked, newly kept copies start unchecked too. Use the up and down arrows to reorder outputs. Each checkbox moves with its text. With three or more outputs, choose **Clear output selection** to start over or **Select all kept outputs** to restore the full selection.

Check any two outputs and choose **Compare outputs**. For example, check outputs 1 and 3 to compare them while keeping output 2 for later. Minus lines come from the first checked output and plus lines from the second. The header uses their numbers in the full collection. Line numbers include headers and any commands you chose to keep. Large differences mark omissions and can include unchanged lines in sections that could not be aligned. **Back** restores the collection and your selection. **Use changes** stages only the displayed comparison for editing and review.

To focus on one metric or message, enter a phrase in **Filter Open Terminal comparison** and choose **Apply output filter**. Matching is literal and ignores case. The comparison uses matching lines from both edited copies and keeps the original line numbers. Changing the filter disables **Use changes** until you apply it again or choose **Clear output filter**. The filter itself stays local.

Choose **Swap sides** in the comparison to reverse the minus and plus sides while keeping your current filter. The header shows the output numbers in comparison order. **Back** leaves both kept copies in their original order.

For logs, select **Ignore timestamps** to compare messages without a leading time such as `2026-11-01T10:42:00Z`. Filters still search the complete edited lines. Changed lines keep their timestamps and the preview explains the setting. If the clocks were the only difference, **Use changes** stays disabled.

Use **Save selected Open Terminal outputs…** in the review to write the checked copies in their current order to a local UTF-8 text file. In a comparison, **Save Open Terminal differences…** writes the displayed result, even when both sides match. Apply or clear any pending filter first. Saving works even if you lowered the analysis limit after keeping the outputs. It leaves the draft alone and makes no network request.

The input limit covers all headers, selected commands and the blank line between runs. Closing the importer discards the collection. Staging leaves the draft ready to review before you send it.

The command list accepts up to 256 commands in 1 MiB. Each read or refresh accepts up to 100 chunks and 256 KiB of decoded output by default. For a larger run, choose **512 KiB** or **1024 KiB** under **Input limit for this analysis** on the command list or preview. Changing the limit makes no request. Read or refresh the output again when ready. Smaller limits still allow a 256 KiB local preview so you can use **Fit to limit**. The entire status response including JSON can be up to four times the decoded output allowance. An incompatible or oversized response stops the import.

## Ask an Open WebUI model

Choose **Model settings → Use Open WebUI** to select your saved server for this tab. On first use, give the connection a name and enter its base URL and a separate Open WebUI key. **Save and use Open WebUI** protects the connection for this Windows user and returns to the draft. **Back to analysis** cancels setup. If you already have **Open WebUI history…** open, choose **Use for analysis** beside the connection instead. None of these actions sends a request to the server.

Enter an **Open WebUI model ID** such as `llama3.2:latest`. The server must allow that key to call [POST /api/chat/completions](https://docs.openwebui.com/reference/api/completions/). A deployment under `/lab` uses `/lab/api/chat/completions`.

**Refresh Open WebUI models** asks the selected server for [GET /api/models](https://docs.openwebui.com/reference/api/models/). It sends the saved Open WebUI credential and no conversation content. The picker shows up to 512 distinct IDs and skips hidden entries. If the key lacks model listing permission, enter the ID manually.

Typing in **Filter models by name or ID** searches the downloaded list locally. For example, `^llama !vision` limits the results to names or IDs beginning with llama and excludes vision. Filtering preserves your review. Selecting a different model clears it. **Get a second opinion** starts with the same list and its own filter, leaving the main model unchanged. Switching back to OpenRouter restores its own catalog.

Choose **Review Open WebUI request**. Check the full URL, model, instructions and evidence. **Send to Open WebUI** sends that review to the displayed server. This also applies to follow-ups and second opinions. Following up can resend prior exchanges, even ones made through a different service. Use **Choose replies…** to limit the conversation. The server controls downstream providers, filters and retention. OpenRouter privacy settings apply only to requests sent to OpenRouter.

w11term requests text, displays streamed or ordinary replies, and omits tool requests, terminal access, saved chat IDs and OpenRouter routing fields. Saving a copy to the server is a separate action. Model requests use only the protected Open WebUI credential. A redirect or changed credential stops the request without retrying on another service. If the connection changed, reopen **Open WebUI history…**, select the connection again and make a new review.

The star beside **Open WebUI model ID** saves that model for the next time you select this connection. The filled star clears the preference and leaves the current model in place. Try a different model and use **Use preferred Open WebUI model** to restore your saved choice, or star the new ID to replace it. A second opinion leaves the preference alone. Saving and clearing happen locally in the Windows-protected connection file. Editing or forgetting the connection clears the preference.

**Model settings → Use OpenRouter** restores the original OpenRouter settings and clears any outstanding review. New analysis tabs still start with OpenRouter. Recent conversations keep their individual model selections in this tab until removed or closed. Reading a chat leaves the selected provider unchanged.

## Read Open WebUI chats

For a fenced code block in an assistant reply, **Copy code** copies the block as plain text. **Quote this block** opens a preview of that block alone. Start a draft or attach the excerpt to an eligible question. **Cancel** returns to the search and checked messages you were looking at. Quoting code never inserts it in a shell or sends it to a model.

In **Model settings** or **Saved analyses**, choose **Open WebUI history…**. Give the connection a name, enter the base server URL, then enter an Open WebUI API key that can read chats. Include any installation path before `/api/v1`. Use HTTPS, or an explicit loopback URL such as `http://127.0.0.1:3000` on this PC. A server redirect requires changing the URL and entering a fresh key.

**Save Open WebUI connection** protects one connection in `%LOCALAPPDATA%\w11term\open-webui.dpapi` for the current Windows user. It makes no network request. **Browse chats** fetches titles. **Search chats** sends your search text to that server only when you click it. Choose a title to fetch the chat. The reader opens the active branch and displays user and assistant text. It skips tools, files and embedded media.

The selected chat shows its address beside **Back to chat titles**. Use **Open active chat in browser** to continue there with your browser login. The link always goes to the server’s active branch, even when you are reading an alternate reply locally. Opening a chat in the browser never passes an API key in the URL.

Choose **Refresh chat** to read that chat again with the saved connection. If the active conversation grew, the reader shows the latest page, keeps checked messages and excerpts, and leaves new messages unchecked. An unchanged conversation keeps your search and page. If a reply is still generating or the refresh fails, the downloaded copy stays available. When an older message changed or you were reading another branch, choose **Keep reading** to keep your copy or **Load active branch** to clear the selection and search and show the new version. Refreshing never submits a question or writes to the chat.

If the chat has alternate replies or edited prompts, open **Branch 1 of …** beside its title. The server’s active path comes first. Other paths include a preview of the final message and a local timestamp when available. Use **Next branches** to browse more than eight paths. **Back to this branch** keeps your search and selections. Choosing another branch checks up to two recent messages that fit. Only messages on that path are available for quotation. Switching works from the downloaded chat and sends nothing to either service.

**Find across branches** looks for a literal phrase in the downloaded prompts and replies, ignoring case. Each matching path shows its newest match with the speaker and some surrounding text. A shared prompt can match several paths. Open a result to jump to that occurrence in **Find in this chat**. Opening the path you were already reading keeps the checked messages. Searching never checks a message just because it matched. Clear the phrase to return to the page containing your current branch. The 1 KiB phrase limit applies here too.

A path can contain at most 512 messages and 512 KiB of readable text. Malformed or oversized alternatives are skipped. An invalid active branch stops the chat from opening.

Use **Find in this chat** to search the downloaded conversation on this PC. It matches a literal phrase up to 1 KiB, ignores case and starts at the newest occurrence. The arrows step through individual matches across pages and wrap at either end. Clearing the search restores the page you were browsing. The search phrase stays on this PC and the counter tells you how many checked messages are outside the current view.

**Show in chat** brings the matching message into view with its neighbors. The marker gives the message and line number. Use **Back to match** on that message to restore the phrase and exact occurrence, including repeated matches in one reply. Changes to checked messages stay in place. Browsing to another page or starting a new search clears the marker.

For a long message, **Quote excerpt** selects the current match with up to two lines on each side, limited to 1,536 bytes of context in either direction. The excerpt keeps the original line numbers and marks omitted text. The button appears when it would shorten the message. It replaces the selection for that message only and opens the selection review. Other checked messages stay included. **Use whole chat message** restores the complete text. The combined quote uses **Input limit for this analysis**, which defaults to 256 KiB. Raise or lower it in the chat reader without losing checked messages or excerpts. The same limit applies when quoting a code block. The 512 KiB import cap per chat branch still applies. You can still edit and redact it before sending.

Select the count (for example, **3 of 15 selected**) to review every checked message in chronological order, including messages on other pages. The review shows plain text so you can see Markdown link destinations. Remove any message with its ×, or use **Clear selection** to start over. **Back to messages** returns to the same search match or page. These changes only affect your local quote.

Check which messages to quote. **Draft with selected messages** starts an editable draft for the current provider with the selected text in chronological order. Your edits stay in **Recent analyses**. Up to two recent messages are checked on opening a chat, starting with the newest and stopping at the selected input limit. A new draft keeps that limit. Selections persist across pages. Review the plain text carefully, including any Markdown destinations. Redact it as needed and add your question. The heading above the excerpt names the selected destination, including the connection name for Open WebUI. Switching providers in **Model settings** updates the heading and keeps the quote. Check the full destination address at review. Sending the new analysis requires **Send reviewed request** or **Send to Open WebUI**. It has no link to a terminal pane. Browsing or continuing here makes no changes to the server chat.

To check an earlier diagnosis against new terminal output, start with the visible pane, a selection or completed command output. Open **Open WebUI history…**, check the messages you need and choose **Attach to first question**. This keeps your original capture, command line choice and question. **Edit terminal text** and **Edit excerpt** switch between the two previews. The quote and terminal capture must each fit the selected analysis limit. Finish or cancel any pending redaction before switching. **Remove chat excerpt** keeps the terminal draft. Review both sources and the destination before sending.

After the first reply, open **Saved analyses → Open WebUI history…**, check the relevant messages and choose **Attach to follow-up**. You can attach one excerpt per question. It keeps your unsent question, conversation and any live terminal link. Edit or redact the excerpt, or choose **Remove chat excerpt**. The request labels the excerpt as untrusted text from a separate conversation, with the checked messages in order. It omits the chat title, connection settings and identifiers. Review the excerpt and your question together before sending. The chat on the server stays unchanged.

**Forget connection…** removes the local Open WebUI connection after confirmation. It leaves your OpenRouter key, saved local analyses and server chats intact.

## Save a new chat on Open WebUI

Under a completed reply choose **Save analysis…** and give the copy a name. If the update screen appears, choose **Save as…** first. **Save protected copy** still writes only to this PC. To create a chat on the configured server instead, choose **Review Open WebUI copy…**. Your Open WebUI key must have permission to create chats.

The review shows the server URL, name, completed questions, evidence, attachments, answers and reported model IDs. Submitted command lines and arguments can appear in this text. Check it carefully. Unsent drafts, alternate paths, undo buffers, provider keys and pane identifiers stay out of the transcript. The copy includes new message IDs and timestamps for the time of export. Message text is limited to 512 KiB.

If the review finds IP addresses, **Mask chat IPs** replaces recognized addresses in the title and completed messages with consistent aliases. It omits model IDs containing addresses. The destination stays visible. Check the updated preview for other sensitive details, including hostnames. This edit applies only to the export. **Back** restores the original name and leaves the conversation and draft unchanged.

**Back** discards the review. **Create new Open WebUI chat** submits that copy once to the displayed connection. It does not update a previous chat, ask a model to respond or save another copy on this PC. The server controls access and retention. If delivery is uncertain, check that server’s history before trying again.

After the server confirms creation, the **Open WebUI snapshot** shows the chat address. **Open in browser** opens that copy in your default browser. The link uses the reviewed server address (including its installation path) and the confirmed chat ID. It contains no API key. Sign in to the same account in your browser if prompted. **Dismiss chat link** hides the confirmation. Either choice keeps your local follow-up intact. A newer successful export replaces this shortcut.

The link stays with this conversation through local follow-ups and changes of model. Look for **Open WebUI copy** under **Recent analyses** to return to it. If you branch, shorten the conversation or accept a second opinion, the original conversation keeps the link. Restoring a conversation makes no request.

The chat is a snapshot. Later replies in the browser and in w11term stay independent. To bring a reply back while the snapshot link is available, use the refresh icon (**Check for replies**). You can also [open the chat from history](#read-open-webui-chats). If you enable [Open Terminal](https://docs.openwebui.com/features/open-terminal/) in the browser, it runs in the environment configured there. Opening the link gives it no access to this SSH session.

## Check for replies after an Open WebUI export

Choose **Check for replies** beside **Open in browser**. Each click reads that one chat using the same saved connection. You need permission to read the chat. No polling runs in the background. If the chat is unchanged or a reply is still generating, choose **Check again** when ready.

The reader shows user and assistant text added to the active branch since export. Check the messages you want and choose **Attach to follow-up** to keep your unsent question, or **Draft with selected messages** to start another analysis. Review and redact the text before sending. **Back to analysis** discards the selection. Checking or quoting messages leaves your place unchanged.

While you’re selecting messages, use the circular arrow **Refresh replies** to check the same chat again. Finish searching or reviewing a selection first. The reader adds completed messages at the end and leaves them unchecked. Your checked messages and edited excerpts stay intact, even if you marked them as read for the next time you open the reader.

If an earlier message changed, the current selection remains on screen. To load the updated conversation, return to the analysis and choose **Check for replies** again. That discards the reader’s selection.

Choose **Mark 2 messages as read** to skip those two messages on the next check. The count covers all messages in this batch, including other pages and unchecked rows. The mark stays in this tab with the snapshot link. It changes neither your quote nor the chat on the server.

Use **Clear read mark** to undo it, or **Show all since export** to reveal earlier messages and clear the mark. Revealed messages stay unchecked. Neither action makes a network request. If previously read messages were edited or replaced, the reader shows all replies since export again.

Only the open tab holds the chat ID and message fingerprints. The link stays out of saved analyses, model requests and other chat exports. Dismiss the link, remove the conversation from Recent analyses, or close the tab to forget it. Editing or forgetting this connection also clears its links in the tab. If the exported text or active branch changed, use **Open WebUI history…** to review the chat manually.
