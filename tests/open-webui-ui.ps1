param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$providerKey = 'sk-or-v1-w11term-fixture'
$history = 'Open WebUI history' + [char]0x2026
$preview = 'OpenRouter request preview'
function Assert-Idle([int]$Next) {
    if (Test-Path -LiteralPath (Join-Path $State "received-$Next")) {
        throw "Request $Next arrived without explicit selection"
    }
}
function Assert-QuoteDestination([int]$Next) {
    $heading = 'Review quoted conversation text before sharing with '
    $router = $heading + 'OpenRouter'
    $web = $heading + "Open WebUI${dot}Lab"
    $original = (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value
    $null = Wait-Until 'the quote starts on the selected router' { Find-Element $router }
    Click 'Model settings'
    Click 'Use Open WebUI'
    $null = Wait-Until 'the same quote now names the selected server' {
        (Find-Element $web) -and !(Find-Element $router) -and
            (Find-Element 'Open WebUI request preview' $edit).GetCurrentPattern($value).Current.Value -ceq $original -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Use OpenRouter'
    $null = Wait-Until 'switching back restores the router label and preserves the quote' {
        (Find-Element $router) -and !(Find-Element $web) -and
            (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq $original -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Hide model settings'
    Assert-Idle $Next
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    $command = 'Draft a Bash command with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved provider key' { Find-Element 'OpenRouter API key saved' }
    Click 'Usage on this device'
    Click 'Set monthly reminder'
    Set-Field 'Monthly budget in USD' '0.13'
    Click 'Save reminder'
    $null = Wait-Until 'budget saved for second opinion review' { Find-Element 'Edit monthly reminder' $button }
    Click 'Hide usage'
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field $preview 'unrelated-evidence'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'first approval' { Find-Element 'Send reviewed request' $button }
    Click $history
    Set-Field 'Open WebUI connection name' 'Lab'
    Set-Field 'Open WebUI server URL' "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/local"
    Set-MaskedKey 'Open WebUI API key' 'webui-test-7'
    Click 'Save Open WebUI connection'
    try {
        $null = Wait-Until 'saved separate connection' { Find-Element 'Browse chats' $button }
    } catch {
        $labels = (Get-NativeTextLabels | Select-Object -First 12) -join ' / '
        throw "$_ $labels"
    }
    $path = Join-Path $env:W11TERM_DATA_DIR 'open-webui.dpapi'
    if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($path)).Contains('webui-test-7')) {
        throw 'Open WebUI key was written in plaintext'
    }
    Assert-Idle 0
    Click 'Back to analysis'
    $null = Wait-Until 'browsing revoked the original approval and preserved the draft' {
        !(Find-Element 'Send reviewed request' $button) -and (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq 'unrelated-evidence'
    }
    Click 'Saved analyses'
    Click $history
    Click 'Browse chats'
    $null = Wait-Until 'titles appear before any chat is downloaded' { Find-Element 'Open chat Unrelated history' $button }
    Set-Field 'Search Open WebUI chats' 'cpu & disk'
    Assert-Idle 1
    Click 'Search chats'
    $null = Wait-Until 'only filtered titles' { Find-Element 'Open chat Secret title' $button }
    Assert-Idle 2
    Click 'Open chat Secret title'
    $null = Wait-Until 'selected branch only' { (Find-Element 'private-question') -and !(Find-Element 'discarded-branch') }
    $dot = ' ' + [char]0xb7 + ' '
    $find = 'Find in this chat'
    $across = 'Find across branches'
    $address = "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/local/c/history-1"
    $null = Wait-Until 'browser action for the selected history on the configured server' {
        (Find-Element $address) -and (Find-Element 'Open active chat in browser' $button)
    }
    function Refresh-SelectedChat([int]$Step) {
        [IO.File]::WriteAllText((Join-Path $State "refresh-history-$Step"), '')
        Click 'Refresh chat'
    }
    (Wait-CheckBox 'Include chat message 14' On).Toggle()
    $null = Wait-CheckBox 'Include chat message 14' Off
    Set-Field $find 'private-question'
    Refresh-SelectedChat 0
    $null = Wait-Until 'unchanged refresh preserves the search' {
        (Find-Element 'No new messages on the active branch.') -and
            (Find-Element $find $edit).GetCurrentPattern($value).Current.Value -ceq 'private-question'
    }
    Refresh-SelectedChat 1
    $null = Wait-Until 'new messages preserve prior checks' {
        (Find-Element '1 new message. Your selection is unchanged.') -and (Find-Element 'Later question')
    }
    $null = Wait-CheckBox 'Include chat message 14' Off
    $null = Wait-CheckBox 'Include chat message 15' On
    $null = Wait-CheckBox 'Include chat message 16' Off
    Set-Field $find 'Later question'
    Refresh-SelectedChat 2
    Click 'Keep reading'
    $null = Wait-Until 'declining a changed branch retains the previous search' {
        (Find-Element $find $edit).GetCurrentPattern($value).Current.Value -ceq 'Later question' -and
            !(Find-Element 'Load active branch' $button)
    }
    Refresh-SelectedChat 3
    Click 'Load active branch'
    $null = Wait-Until 'replacing a branch clears the search' {
        (Find-Element $find $edit).GetCurrentPattern($value).Current.Value -ceq '' -and
            !(Find-Element 'Include chat message 16')
    }
    $null = Wait-CheckBox 'Include chat message 14' Off
    $null = Wait-CheckBox 'Include chat message 15' Off
    Assert-Idle 3
    Set-Field $find 'discarded-branch'
    $null = Wait-Until 'other generations stay out of search' { Find-Element 'No matches in this chat' }
    Click 'Browse chat branches'
    $null = Wait-Until 'branch browsing hides quote actions' {
        (Find-Element 'Open chat branch 2' $button) -and !(Find-Element 'Draft with selected messages' $button)
    }
    Click 'Next branches'
    $null = Wait-Until 'the second page contains the final local branch' {
        (Find-Element 'Open chat branch 10' $button) -and !(Find-Element 'Open chat branch 1' $button)
    }
    Set-Field $across 'only-local-branch-filter'
    $null = Wait-Until 'empty branch results hide the previous page and all choices' {
        (Find-Element 'No matches in any branch') -and !(Find-Element 'Open chat branch 10' $button) -and
            !(Find-Element 'Previous branches' $button)
    }
    Set-Field $across 'QuEuE[1]'
    $null = Wait-Until 'all paths share a matching prompt even though their replies differ' {
        (Find-Element 'Open chat branch 1' $button) -and (Find-Element 'Next branches' $button) -and
            (Find-Element ('You' + $dot + 'queue[1] changed, retry QUEUE[1]'))
    }
    Click 'Next branches'
    Click 'Previous branches'
    Click 'Back to this branch'
    $null = Wait-Until 'cancelling preserves the original search' {
        (Find-Element 'No matches in this chat') -and
            (Find-Element $find $edit).GetCurrentPattern($value).Current.Value -ceq 'discarded-branch'
    }
    Click 'Browse chat branches'
    Set-Field $across 'DISCARDED-BRANCH'
    $null = Wait-Until 'only the alternate path survives filtering' {
        (Find-Element 'Open chat branch 2' $button) -and !(Find-Element 'Open chat branch 1' $button) -and
            !(Find-Element 'Next branches' $button)
    }
    Click 'Open chat branch 2'
    $null = Wait-Until 'filtered branch opens directly at its matching reply' {
        (Find-Element ('Match 1 of 1' + $dot + 'Message 15 of 15')) -and
            (Find-Element $find $edit).GetCurrentPattern($value).Current.Value -ceq 'DISCARDED-BRANCH'
    }
    Click 'Show in chat'
    $null = Wait-Until 'an alternate reply has the original question and an independent search' {
        (Find-Element 'discarded-branch') -and (Find-Element 'private-question') -and
            (Find-Element $find $edit).GetCurrentPattern($value).Current.Value -ceq ''
    }
    $null = Wait-Until 'Show in chat scrolls the return action into view' {
        Find-Element 'Back to chat match' $button -Visible
    }
    $null = Wait-Until 'Show in chat reveals the matched reply below the return action' {
        Find-Element 'discarded-branch' -Visible
    }
    (Wait-CheckBox 'Include chat message 15' On).Toggle()
    $null = Wait-CheckBox 'Include chat message 15' Off
    Click 'Back to chat match'
    $null = Wait-Until 'return restores the branch query and focus' {
        $field = Find-Element $find $edit -Visible
        $field -and $field.Current.HasKeyboardFocus -and
            $field.GetCurrentPattern($value).Current.Value -ceq 'DISCARDED-BRANCH' -and
            (Find-Element ('Match 1 of 1' + $dot + 'Message 15 of 15') -Visible)
    }
    $null = Wait-CheckBox 'Include chat message 15' Off
    Click 'Browse chat branches'
    Set-Field $across 'QuEuE[1]'
    $null = Wait-Until 'current branch has a hit on a prior prompt' {
        (Find-Element ('You' + $dot + 'queue[1] changed, retry QUEUE[1]'))
    }
    Click 'Open chat branch 2'
    $null = Wait-Until 'current path jumps to newest hit and keeps the selection' {
        (Find-Element ('Match 3 of 3' + $dot + 'Message 10 of 15')) -and
            ((Get-NativeTextLabels) -like '*1 selected outside this view*')
    }
    Click 'Browse chat branches'
    Click 'Open chat branch 1'
    $null = Wait-CheckBox 'Include chat message 15' On
    $null = Wait-Until 'returning to the active path excludes the other answer' {
        (Find-Element 'private-question') -and !(Find-Element 'discarded-branch')
    }
    Assert-Idle 3
    Set-Field $find 'queue[1]'
    $null = Wait-Until 'newest literal occurrence and both hidden checkboxes accounted for' {
        (Find-Element ("Match 3 of 3" + $dot + 'Message 10 of 15')) -and
            ((Get-NativeTextLabels) -like '*2 selected outside this view*')
    }
    Click 'Previous chat match'
    $null = Wait-Until 'other occurrence in the same message' { Find-Element ('Match 2 of 3' + $dot + 'Message 10 of 15') }
    Click 'Show in chat'
    $null = Wait-Until 'the matched message is visible in its page' {
        (Find-Element 'Back to chat match' $button -Visible) -and
            (Find-Element ('Message 10' + $dot + 'Line 1') -Visible)
    }
    Click 'Back to chat match'
    $null = Wait-Until 'return keeps the earlier of two occurrences in the same message' {
        Find-Element ('Match 2 of 3' + $dot + 'Message 10 of 15') -Visible
    }
    Click 'Previous chat match'
    $null = Wait-Until 'a match on the earlier page' { Find-Element ('Match 1 of 3' + $dot + 'Message 1 of 15') }
    (Wait-CheckBox 'Include chat message 1' Off).Toggle()
    $null = Wait-CheckBox 'Include chat message 1' On
    Click 'Review checked messages'
    $null = Wait-Until 'review includes checked messages across pages in plain text' {
        (Find-Element 'First queue[1] observation') -and (Find-Element 'private-question') -and
            (Find-Element '**Check the queue**') -and !(Find-Element 'Older measurement 2')
    }
    Click 'Remove chat message 14 from selection'
    $null = Wait-Until 'remove only the hidden question' {
        !(Find-Element 'private-question') -and (Find-Element '2 selected')
    }
    Click 'Back to chat messages'
    $null = Wait-Until 'same occurrence after reviewing the entire selection' {
        (Find-Element ('Match 1 of 3' + $dot + 'Message 1 of 15')) -and
            (Find-Element $find $edit).GetCurrentPattern($value).Current.Value -ceq 'queue[1]'
    }
    Click 'Previous chat match'
    $null = Wait-Until 'wrap to latest' { Find-Element ('Match 3 of 3' + $dot + 'Message 10 of 15') }
    Click 'Next chat match'
    $null = Wait-CheckBox 'Include chat message 1' On
    Click 'Show in chat'
    $null = Wait-Until 'context for the matching message' {
        (Find-Element 'Older measurement 2') -and (Find-Element $find $edit).GetCurrentPattern($value).Current.Value -ceq ''
    }
    (Wait-CheckBox 'Include chat message 1' On).Toggle()
    $null = Wait-CheckBox 'Include chat message 1' Off
    Click 'Later messages'
    Assert-Idle 3
    $null = Wait-CheckBox 'Include chat message 14' 'Off'
    if (Find-Element 'Back to chat match' $button) { throw 'Return link followed a page change' }
    $null = Wait-CheckBox 'Include chat message 15' 'On'
    Click 'Review checked messages'
    Click 'Clear all checked messages'
    $null = Wait-CheckBox 'Include chat message 15' 'Off'
    $null = Wait-Until 'empty selection cannot create a draft' {
        $draftButton = Find-Element 'Draft with selected messages' $button
        $draftButton -and !$draftButton.Current.IsEnabled
    }
    (Wait-CheckBox 'Include chat message 15' Off).Toggle()
    $null = Wait-CheckBox 'Include chat message 15' On
    Click 'Draft with selected messages'
    $null = Wait-Until 'only checked text and no prior approval' {
        $field = Find-Element $preview $edit
        if ($field) {
            $draft = $field.GetCurrentPattern($value).Current.Value
            $draft.Contains('Check the queue') -and !$draft.Contains('private-question') -and
                !(Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Attach latest command output' $button)
        }
    }
    Assert-QuoteDestination 3
    Set-Field 'Question or context (optional)' 'Which metric first?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'destination review' { Find-Element 'Send reviewed request' $button }
    Assert-Idle 3
    [IO.File]::WriteAllText((Join-Path $State 'selection-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'reviewed excerpt submitted' { Find-Element 'Selected excerpt reviewed' }
    Set-Field 'Ask a follow-up' 'unsent-local-draft'
    Click ('Save analysis' + [char]0x2026)
    Set-Field 'Analysis name' 'old title'
    Click ('Review Open WebUI copy' + [char]0x2026)
    $null = Wait-Until 'the remote copy requires separate approval' { Find-Element 'Create new Open WebUI chat' $button }
    Assert-Idle 4
    Click 'Back'
    Set-Field 'Analysis name' 'Reviewed copy'
    Click ('Review Open WebUI copy' + [char]0x2026)
    $null = Wait-Until 'review includes the actual server, name and completed messages only' {
        $labels = Get-NativeTextLabels
        ($labels -like "Lab*127.0.0.1:*/local/") -and ($labels -like 'New chat*Reviewed copy') -and
            ($labels -like '*Which metric first?*Selected excerpt reviewed*') -and
            !($labels -like '*unsent-local-draft*')
    }
    Assert-Idle 4
    Click 'Create new Open WebUI chat'
    $destination = "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/local/c/fresh-chat"
    $null = Wait-Until 'a new chat offers the configured site and leaves the local draft untouched' {
        (Find-Element "Open WebUI snapshot${dot}Lab") -and
            (Find-Element $destination) -and (Find-Element 'Open chat in browser' $button) -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'unsent-local-draft'
    }
    if (Test-Path -LiteralPath (Join-Path $env:W11TERM_DATA_DIR 'openrouter-analyses.dpapi')) {
        throw 'Remote copy also created a local archive'
    }
    Assert-Idle 5
    [IO.File]::WriteAllText((Join-Path $State 'check-replies-0'), '')
    Click 'Check for replies'
    $null = Wait-Until 'exported messages alone leave nothing to import' {
        (Find-Element 'No new user or assistant messages since export.') -and
            !(Find-Element 'Attach to follow-up' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'check-replies-1'), '')
    Click 'Check again'
    $null = Wait-Until 'unfinished replies stay out of the reader' {
        (Find-Element 'Open WebUI is still generating a reply. Check again when it finishes.') -and
            !(Find-Element 'Attach to follow-up' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'check-replies-2'), '')
    Click 'Check again'
    $null = Wait-Until 'only new messages are visible' {
        (Find-Element 'Browser reply only') -and !(Find-Element 'Selected excerpt reviewed') -and
            !(Find-Element 'Include chat message 3')
    }
    (Wait-CheckBox 'Include chat message 1' On).Toggle()
    $null = Wait-CheckBox 'Include chat message 1' Off
    $null = Wait-CheckBox 'Include chat message 2' On
    Click 'Mark 2 messages as read'
    $null = Wait-Until 'a local read mark leaves the quote intact' { Find-Element 'Clear read mark' $button }
    $null = Wait-CheckBox 'Include chat message 1' Off
    $null = Wait-CheckBox 'Include chat message 2' On
    Click 'Attach to follow-up'
    $null = Wait-Until 'only the checked reply is staged beside the existing draft' {
        $field = Find-Element $preview $edit
        if (!$field) { return $false }
        $quote = $field.GetCurrentPattern($value).Current.Value
        $quote.Trim() -match '^Assistant[\r\n]+Browser reply only$' -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'unsent-local-draft' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove chat excerpt'
    Assert-Idle 5
    [IO.File]::WriteAllText((Join-Path $State 'check-replies-3'), '')
    Click 'Check for replies'
    $null = Wait-Until 'attached messages stay read even after removing the draft' {
        (Find-Element 'No new messages since your read mark.') -and
            !(Find-Element 'Browser reply only') -and !(Find-Element 'Attach to follow-up' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'check-replies-4'), '')
    Click 'Check again'
    $null = Wait-Until 'the reader starts after the marked messages' {
        (Find-Element 'New browser note') -and !(Find-Element 'Browser reply only') -and
            !(Find-Element 'Include chat message 2')
    }
    $null = Wait-CheckBox 'Include chat message 1' On
    Click 'Show all since export'
    $null = Wait-Until 'revealing earlier messages keeps only new text selected' {
        (Find-Element 'Browser reply only') -and (Find-Element 'New browser note')
    }
    $null = Wait-CheckBox 'Include chat message 1' Off
    $null = Wait-CheckBox 'Include chat message 2' Off
    $null = Wait-CheckBox 'Include chat message 3' On
    Click 'Mark 3 messages as read'
    $null = Wait-Until 'a second read mark replaces the first one' { Find-Element 'Clear read mark' $button }
    Click 'Back to analysis'
    [IO.File]::WriteAllText((Join-Path $State 'check-replies-5'), '')
    Click 'Check for replies'
    $null = Wait-Until 'the changed reply invalidates the old mark' {
        (Find-Element 'Earlier messages changed. Showing all replies since export.') -and
            (Find-Element 'Corrected browser reply') -and (Find-Element 'Mark 3 messages as read' $button)
    }
    (Wait-CheckBox 'Include chat message 3' On).Toggle()
    $null = Wait-CheckBox 'Include chat message 3' Off
    [IO.File]::WriteAllText((Join-Path $State 'check-replies-6'), '')
    Click 'Refresh replies'
    $null = Wait-Until 'unchanged replies keep the reader open' {
        Find-Element 'No additional replies. Your selection is unchanged.'
    }
    [IO.File]::WriteAllText((Join-Path $State 'check-replies-7'), '')
    Click 'Refresh replies'
    $null = Wait-Until 'a running answer leaves the selection alone' {
        Find-Element 'Open WebUI is still generating a reply. Check again when it finishes.'
    }
    $null = Wait-CheckBox 'Include chat message 2' On
    $null = Wait-CheckBox 'Include chat message 3' Off
    [IO.File]::WriteAllText((Join-Path $State 'check-replies-8'), '')
    Click 'Refresh replies'
    $null = Wait-Until 'a new reply is appended without adding to the quote' {
        (Find-Element '1 new message. Your selection is unchanged.') -and (Find-Element 'Later browser reply')
    }
    $null = Wait-CheckBox 'Include chat message 4' Off
    [IO.File]::WriteAllText((Join-Path $State 'check-replies-9'), '')
    Click 'Refresh replies'
    $null = Wait-Until 'a changed branch cannot silently replace a reviewed reply' {
        (Find-Element 'Earlier replies changed. Your selection is unchanged. Return to the analysis and check again to load the current branch.') -and
            (Find-Element 'Corrected browser reply') -and !(Find-Element 'An edited earlier response')
    }
    Click 'Attach to follow-up'
    $null = Wait-Until 'only the original checked message was attached' {
        $field = Find-Element $preview $edit
        $field -and $field.GetCurrentPattern($value).Current.Value.Trim() -match '^Assistant[\r\n]+Corrected browser reply$'
    }
    Click 'Remove chat excerpt'
    Assert-Idle 5
    Click 'Review follow-up'
    $null = Wait-Until 'existing question reviewed' { Find-Element 'Send reviewed request' $button }
    Click 'Saved analyses'
    Click $history
    Click 'Browse chats'
    Click 'Open chat Unrelated history'
    Set-Field $find 'Unquoted active reply'
    $position = 'Match 1 of 1' + $dot + 'Message 2 of 2'
    $null = Wait-Until 'the server-selected reply offers independent code actions' {
        (Find-Element $position) -and (Find-Element 'Copy code' $button) -and (Find-Element 'Quote this block' $button)
    }
    (Wait-CheckBox 'Include chat message 2' On).Toggle()
    $null = Wait-CheckBox 'Include chat message 2' Off
    Click 'Quote this block'
    $null = Wait-Until 'only the code is offered, independent of checked chat messages' {
        (Find-Element ('Quote block 1' + $dot + 'Message 2')) -and (Find-Element 'block-only-note') -and
            (Find-Element 'Draft with this block' $button) -and (Find-Element 'Attach to follow-up' $button) -and
            !(Find-Element 'private-other') -and !(Find-Element 'Unquoted active reply') -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Assert-Idle 7
    Click 'Cancel'
    $null = Wait-Until 'cancel restores the local match and code actions' {
        (Find-Element $position) -and (Read-AnalysisField $find) -ceq 'Unquoted active reply' -and
            (Find-Element 'Quote this block' $button) -and !(Find-Element 'Draft with this block' $button)
    }
    $null = Wait-CheckBox 'Include chat message 2' Off
    Click 'Show in chat'
    $null = Wait-CheckBox 'Include chat message 1' On
    Assert-Idle 7
    Click 'Browse chat branches'
    Click 'Open chat branch 2'
    Assert-Idle 7
    $null = Wait-CheckBox 'Include chat message 1' Off
    $null = Wait-CheckBox 'Include chat message 2' Off
    Set-Field $find 'earlier check'
    Click 'Quote excerpt'
    $null = Wait-Until 'the bounded quote fits and can be restored to the entire message' {
        $attach = Find-Element 'Attach to follow-up' $button
        $attach -and $attach.Current.IsEnabled -and (Find-Element 'Use whole chat message 2' $button)
    }
    Click 'Use whole chat message 2'
    $null = Wait-Until 'the whole reply exceeds the default quote limit' {
        $attach = Find-Element 'Attach to follow-up' $button
        $attach -and !$attach.Current.IsEnabled -and !(Find-Element 'Use whole chat message 2' $button)
    }
    $null = Select-NativeComboItem 'Input limit for this analysis' '512 KiB' -Close
    $null = Wait-Until 'raising the limit permits the selected whole reply' {
        $attach = Find-Element 'Attach to follow-up' $button
        $attach -and $attach.Current.IsEnabled -and
            ((Get-NativeTextLabels) -like '* of 524288 bytes*') -and
            !(Find-Element 'Use whole chat message 2' $button)
    }
    $null = Select-NativeComboItem 'Input limit for this analysis' '256 KiB' -Close
    $null = Wait-Until 'lowering the limit keeps the selection and blocks the whole reply' {
        $attach = Find-Element 'Attach to follow-up' $button
        $attach -and !$attach.Current.IsEnabled -and
            ((Get-NativeTextLabels) -like '* of 262144 bytes*') -and
            !(Find-Element 'Use whole chat message 2' $button)
    }
    Assert-Idle 7
    Click 'Back to chat messages'
    Click 'Quote excerpt'
    $null = Wait-Until 'restored editable excerpt' { Find-Element 'Use whole chat message 2' $button }
    Assert-Idle 7
    Click 'Attach to follow-up'
    $null = Wait-Until 'only checked text is staged in the original analysis' {
        $field = Find-Element $preview $edit
        if (!$field) { return $false }
        $text = $field.GetCurrentPattern($value).Current.Value
        $text.Contains('Earlier check private-host') -and $text.Contains('[Later text omitted]') -and
            $text -notmatch 'private-other|omitted-start|omitted-end' -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'unsent-local-draft' -and
            (Find-Element 'Selected excerpt reviewed') -and (Find-Element 'Remove chat excerpt' $button) -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'private-host'
    Click 'Replace all'
    $null = Wait-Until 'only edited chat text is staged' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value.Contains('Earlier check [redacted]')
    }
    Click 'Done redacting'
    Assert-QuoteDestination 7
    Click 'Review follow-up'
    $null = Wait-Until 'separate review of the edited quote' { Find-Element 'Send reviewed request' $button }
    Assert-Idle 7
    [IO.File]::WriteAllText((Join-Path $State 'excerpt-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'the two analyses remain in one conversation' {
        (Find-Element 'Compared conversations') -and (Find-Element 'Attached Open WebUI excerpt')
    }
    $null = Wait-Until 'the export survives a model switch, history browse and follow-up' {
        (Find-Element $destination) -and (Find-Element 'Check for replies' $button)
    }
    Set-Field 'Ask a follow-up' 'private-unsent'
    Click 'Edit evidence and start over'
    $null = Wait-Until 'the new draft has no link to the other conversation' {
        (Find-Element 'Question or context (optional)' $edit) -and
            !(Find-Element $destination) -and !(Find-Element 'Check for replies' $button)
    }
    Click 'Recent analyses'
    $linked = Wait-Until 'only the exported conversation has a snapshot marker' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $kind = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        $rows = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $kind) | Where-Object {
            $_.Current.Name -like '#*Open WebUI copy*'
        })
        if ($rows.Count -eq 1 -and $rows[0].Current.Name -like '*Which metric first*') { $rows[0] }
    }
    Invoke-Button $linked
    $null = Wait-Until 'recent analysis restores the original snapshot and draft' {
        (Find-Element $destination) -and (Find-Element 'Check for replies' $button) -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'private-unsent'
    }
    Assert-Idle 8
    Click 'Dismiss chat link'
    $null = Wait-Until 'dismissal removes the browser action without changing the draft' {
        !(Find-Element $destination) -and !(Find-Element 'Open chat in browser' $button) -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'private-unsent'
    }
    Assert-Idle 8
    Click 'Review follow-up'
    $null = Wait-Until 'draft approval prior to a second opinion' { Find-Element 'Send reviewed request' $button }
    Click 'Get a second opinion'
    $null = Wait-Until 'a second opinion starts without approval' {
        (Find-Element 'Second opinion model ID' $edit) -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review second opinion'
    $null = Wait-Until 'the first model is reviewed' { Find-Element 'Send reviewed request' $button }
    Assert-Idle 8
    Click 'Refresh model catalog'
    $null = Wait-Until 'catalog loaded on demand' { Find-Element 'Loaded 3 OpenRouter models' }
    $null = Select-NativeComboItem 'Sort OpenRouter models' 'Cost at last usage' -Close
    $null = Wait-Until 'local comparison uses actual counts without changing approval' {
        $labels = Get-NativeTextLabels
        ($labels -like 'At the original 50,000 input and 100 output tokens*') -and
            ($labels -like 'OpenRouter output at the reply limit * $0.012288 at catalog rates *') -and
            (Find-Element 'Send reviewed request' $button) -and
            (Find-Element 'Second opinion model ID' $edit).GetCurrentPattern($value).Current.Value -ceq 'fixture/model'
    }
    Assert-Idle 9
    Set-Field 'Filter OpenRouter models' '^fixture indr !other'
    $null = Wait-Until 'filter does not select a model or revoke approval' {
        (Find-Element '1 of 3 models') -and (Find-Element 'Send reviewed request' $button) -and
            (Find-Element 'Second opinion model ID' $edit).GetCurrentPattern($value).Current.Value -ceq 'fixture/model'
    }
    Select-NativeComboItem 'OpenRouter model catalog' ('$0.052 ' + [char]0xb7 + ' Independent Reviewer ' + [char]0xb7 + ' fixture/second') -Close
    $null = Wait-Until 'model change revokes approval' { !(Find-Element 'Send reviewed request' $button) }
    Click 'Review second opinion'
    $null = Wait-Until 'the same question without the previous answer or draft' {
        $names = Get-NativeTextLabels
        (Find-Element 'Send reviewed request' $button) -and (Find-Element 'Model fixture/second') -and
            ($names -like 'OpenRouter output at the reply limit * $0.04096 at catalog rates *') -and
            ($names -like '*Estimated $0.052 at previous usage (50,000 input, 100 output, uncached, includes one request fee)') -and
            ($names -like 'Monthly budget remaining *$0.05 of $0.13*At previous usage, this second opinion could use the remaining budget.*') -and
            ($names -like '*Earlier check *redacted*') -and
            !($names -like '*private-unsent*') -and !($names -like '*Compared conversations*')
    }
    Assert-Idle 9
    [IO.File]::WriteAllText((Join-Path $State 'opinion-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'both rendered answers available' {
        (Find-Element 'Compare answers') -and (Find-Element 'Compared conversations') -and
            (Find-Element 'Independent reply') -and !(Find-Element 'Ask a follow-up' $edit)
    }
    Click 'Use second answer'
    $null = Wait-Until 'the second answer keeps the unsent follow-up without approval' {
        (Find-Element 'Independent reply') -and !(Find-Element 'Compared conversations') -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'private-unsent' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Recent analyses'
    $entry = Wait-Until 'original answer keeps the reported charge after the local cost comparison' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $buttons = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        foreach ($row in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons)) {
            if ($row.Current.Name -match '^(#\d+) .*Which metric first.*fixture/model.*Charged \$0\.08.*2 replies$') {
                return $Matches[1]
            }
        }
    }
    $recent = 'Search recent analyses'
    Set-Field $recent 'unrelated-evidence'
    $null = Wait-Until 'the private initial Bash draft cannot be found or cleared through search' {
        (Find-Element 'No matching messages in recent analyses.') -and
            !(Find-Element 'Clear recent analyses' $button) -and
            !(Find-Element "Remove recent analysis $entry" $button)
    }
    Set-Field $recent 'SeLeCtEd Excerpt'
    Click "Preview matching reply $entry"
    $null = Wait-Until 'search opens at the matching exchange instead of the last one' {
        (Find-Element 'Selected excerpt reviewed') -and ((Get-NativeTextLabels) -like 'Reply 1 of 2*') -and
            ((Get-NativeTextLabels) -like 'Reply 1*Selected excerpt reviewed*') -and !(Find-Element 'Compared conversations')
    }
    Click 'Back to recent analyses'
    $null = Wait-Until 'returning from the preview preserves the query' {
        (Find-Element $recent $edit).GetCurrentPattern($value).Current.Value -ceq 'SeLeCtEd Excerpt' -and
            (Find-Element "Preview matching reply $entry" $button)
    }
    Set-Field $recent 'Earlier check [redacted]'
    Click "Preview matching reply $entry"
    $null = Wait-Until 'search also finds the submitted attachment' {
        (Find-Element 'Compared conversations') -and ((Get-NativeTextLabels) -like 'Attachment 2*Earlier check *redacted*')
    }
    Click 'Back to recent analyses'
    Set-Field $recent ''
    Assert-Idle 10
    Click "Preview latest answer $entry"
    $null = Wait-Until 'read-only preview excludes the draft and live answer' {
        (Find-Element 'Compared conversations') -and !(Find-Element 'Independent reply') -and
            !(Find-Element 'Ask a follow-up' $edit) -and !(Find-Element 'Review command' $button)
    }
    $null = Wait-Until 'preview starts on the newest answer' {
        ((Get-NativeTextLabels) -like 'Reply 2 of 2*fixture/model*') -and
            !(Find-Element 'Next recent reply' $button).Current.IsEnabled
    }
    Click 'Previous recent reply'
    $null = Wait-Until 'read the earlier question and rendered answer' {
        (Find-Element 'Selected excerpt reviewed') -and ((Get-NativeTextLabels) -like 'Reply 1 of 2*') -and
            !(Find-Element 'Compared conversations') -and !(Find-Element 'Previous recent reply' $button).Current.IsEnabled
    }
    Click 'Next recent reply'
    $null = Wait-Until 'preview moves forward without reopening' {
        (Find-Element 'Compared conversations') -and !(Find-Element 'Selected excerpt reviewed')
    }
    Click 'Previous recent reply'
    $null = Wait-Until 'the earlier answer is ready to quote' { Find-Element 'Selected excerpt reviewed' }
    Click 'Attach recent reply to follow-up'
    $null = Wait-Until 'only the chosen earlier answer reaches the current draft' {
        (Find-Element 'Independent reply') -and
            (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq 'Selected excerpt reviewed' -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'private-unsent' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Assert-Idle 10
    Click 'Remove recent reply'
    Click 'Recent analyses'
    Click "Preview latest answer $entry"
    $null = Wait-Until 'a new preview opens at the latest reply again' { Find-Element 'Compared conversations' }
    Click 'Attach recent reply to follow-up'
    $null = Wait-Until 'only the earlier answer was quoted and the question survived' {
        (Find-Element 'Independent reply') -and (Find-Element 'Remove recent reply' $button) -and
            (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq 'Compared conversations' -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'private-unsent' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Assert-Idle 10
    Set-Field $preview 'Different interpretation [redacted]'
    Click 'Recent analyses'
    Click "Preview latest answer $entry"
    $null = Wait-Until 'the source is unchanged and a second quote cannot replace the pending one' {
        (Find-Element 'Compared conversations') -and !(Find-Element 'Attach recent reply to follow-up' $button)
    }
    Click 'Previous recent reply'
    $null = Wait-Until 'the pending quote remains protected on every reply' {
        (Find-Element 'Selected excerpt reviewed') -and !(Find-Element 'Attach recent reply to follow-up' $button)
    }
    Click 'Back to recent analyses'
    Click "Remove recent analysis $entry"
    Click 'Cancel'
    Click "Remove recent analysis $entry"
    Click 'Remove analysis'
    $null = Wait-Until 'the edited initial Bash draft remains in the list' {
        (Find-Element 'Clear recent analyses' $button) -and !(Find-Element "Remove recent analysis $entry" $button) -and
            ((Get-NativeTextLabels) -like '*Bash task*')
    }
    Click 'Back to analysis'
    $null = Wait-Until 'preview and removal preserve the chosen reply and draft' {
        (Find-Element 'Independent reply') -and
            (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq 'Different interpretation [redacted]' -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'private-unsent'
    }
    Set-Field 'Ask a follow-up' 'Where do these answers disagree?'
    Click 'Review follow-up'
    $null = Wait-Until 'a separate review precedes the follow-up with the edited quote' {
        Find-Element 'Send reviewed request' $button
    }
    Assert-Idle 10
    [IO.File]::WriteAllText((Join-Path $State 'recent-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'provider received the edited excerpt as a quote' {
        (Find-Element 'Disagreement explained') -and (Find-Element 'Attached recent reply')
    }
    Click 'Model settings'
    $null = Wait-Until 'one-time model selection preserved the default' {
        (Find-Element 'OpenRouter model ID' $edit).GetCurrentPattern($value).Current.Value -ceq 'fixture/model' -and
            (Find-Element '3 of 3 models') -and !(Find-Element 'Filter OpenRouter models' $edit).GetCurrentPattern($value).Current.Value
    }
    Click $history
    Click ('Forget connection' + [char]0x2026)
    Click 'Remove connection'
    # A file marked for deletion can briefly report access denied. Wait for
    # the worker to finish and the empty connection form to return first.
    $null = Wait-Until 'empty connection form after removal' {
        $field = Find-Element 'Open WebUI connection name' $edit
        $field -and $field.Current.IsEnabled -and !$field.GetCurrentPattern($value).Current.Value
    }
    $null = Wait-Until 'only the Open WebUI connection was forgotten' {
        !(Test-Path -LiteralPath $path) -and (Test-Path -LiteralPath (Join-Path $env:W11TERM_DATA_DIR 'openrouter-key.dpapi'))
    }
} finally {
    Close-FixtureApp $app
}
