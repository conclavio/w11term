param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$peer = [IO.File]::ReadAllText((Join-Path $State 'peer'))
$wire = Join-Path $peer 'keyboard-input.bin'
$providerKey = 'sk-or-v1-w11term-fixture'
$keymap.shortcuts.find = 'F1'
$keymap.shortcuts.find_previous = 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$manuals = Join-Path $env:W11TERM_DATA_DIR 'command-reference/pages/linux'
$null = [IO.Directory]::CreateDirectory($manuals)
foreach ($name in 'uptime','git-log','hostname','rg','head') {
    [IO.File]::WriteAllText((Join-Path $manuals "$name.md"), "# Local $name reference`n`n> Check a suggested command.`n")
}
[IO.File]::AppendAllText((Join-Path $manuals 'git-log.md'), @'
- Show a summary
`git log --stat`
'@)
function Check-Manual([string]$Executable, [string]$Page, [string[]]$Stages = @()) {
    Click "Look up $Executable manual"
    $null = Wait-Until 'the offline Linux page opens with only the resolved name' {
        (Find-Element "Local $Page reference") -and
            (Find-Element 'Search command reference' $edit).GetCurrentPattern($value).Current.Value -ceq $Page
    }
    foreach ($stage in $Stages) {
        Select-NativeComboItem 'Manuals on this line' ($stage + ' ' + [char]0xb7 + ' Linux')
        $null = Wait-Until 'a different stage and its exact search query appear together' {
            (Find-Element "Local $stage reference") -and
                (Find-Element 'Search command reference' $edit).GetCurrentPattern($value).Current.Value -ceq $stage
        }
    }
    Click 'Close command reference'
    $null = Wait-Until 'reference closed' { !(Find-Element 'Search command reference' $edit) }
}

function Check-EmptyInput {
    if ((Read-PeerTrace $traceReader).Length -or (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE)) {
        throw 'A suggestion wrote to the clipboard or SSH before approval'
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $ssh = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Text $ssh 'check-one$'
    $traceReader = Open-PeerTraceReader $wire
    $neighbor = (Control @('open','--profile','Palette PowerShell')).pane
    Wait-Text $neighbor 'PS '
    Wait-Focus $ssh
    Press-Key 0x76
    $command = 'Explain last command output with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Click 'Review OpenRouter request'
    Click 'Send reviewed request'
    $null = Wait-Until 'only a single shell line gets a review action' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $name = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty,'Review command')
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,$name) |
            Where-Object { $_.Current.ControlType -eq $button } |
            Measure-Object | Where-Object Count -eq 1
    }
    Set-Field 'Ask a follow-up' 'lifetime of the task?'
    Click 'Review follow-up'
    $null = Wait-Until 'follow-up awaits review' { Find-Element 'Send reviewed request' $button }
    Check-Manual uptime uptime
    $null = Wait-Until 'manual lookup keeps the question and its review' {
        (Find-Element 'Send reviewed request' $button) -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'lifetime of the task?' -and
            !(Find-Element 'Look up one manual' $button) -and !(Find-Element 'Look up log manual' $button)
    }
    Check-EmptyInput
    Click 'Review command'
    $null = Wait-Until 'target identifies the SSH pane and port' {
        $labels = Get-NativeTextLabels
        ($labels -like "Pane $ssh *127.0.0.1:*") -and
            (Find-Element 'Suggested SSH command' $edit).GetCurrentPattern($value).Current.Value -ceq 'uptime'
    }
    $prepareResult = 'Prepare a follow-up with this result'
    (Wait-CheckBox $prepareResult Off).Toggle()
    $null = Wait-CheckBox $prepareResult On
    $edited = 'sudo -n git log -5 -- private/path | rg "error|warning" | head -n 3'
    Set-Field 'Suggested SSH command' $edited
    Check-Manual git git-log @('head','rg','git-log')
    $null = Wait-Until 'manual lookup leaves the edited line intact' {
        (Find-Element 'Suggested SSH command' $edit).GetCurrentPattern($value).Current.Value -ceq $edited
    }
    $null = Wait-CheckBox $prepareResult On
    Check-EmptyInput
    Click 'Look up git manual'
    Click 'Edit example 1'
    $null = Wait-Until 'the editable example belongs to the resolved subcommand' {
        (Find-Element 'Edit command example' $edit).GetCurrentPattern($value).Current.Value -ceq 'git log --stat'
    }
    Set-Field 'Edit command example' 'git log --oneline -3'
    Click 'Use in review'
    $null = Wait-Until 'the edited example replaces only the suggested line' {
        (Find-Element 'Suggested SSH command' $edit).GetCurrentPattern($value).Current.Value -ceq 'git log --oneline -3' -and
            !(Find-Element 'Search command reference' $edit) -and (Find-Element 'Undo example' $button)
    }
    $null = Wait-CheckBox $prepareResult On
    Check-EmptyInput
    Click 'Undo example'
    $null = Wait-Until 'undo restores the entire pipeline and retires the action' {
        (Find-Element 'Suggested SSH command' $edit).GetCurrentPattern($value).Current.Value -ceq $edited -and
            !(Find-Element 'Undo example' $button)
    }
    $null = Wait-CheckBox $prepareResult On
    Check-EmptyInput
    Click 'Look up git manual'
    Click 'Edit example 1'
    Set-Field 'Edit command example' 'git log --this-is-my-edit'
    Click 'Close command reference'
    Set-Field 'Suggested SSH command' 'hostname'
    Click 'Look up hostname manual'
    $switch = 'Discard edit and open hostname manual'
    $null = Wait-Until 'a book lookup brings back the hidden example before switching' {
        (Find-Element 'Edit command example' $edit).GetCurrentPattern($value).Current.Value -ceq 'git log --this-is-my-edit' -and
            (Find-Element $switch $button)
    }
    Click 'Close command reference'
    Set-Field 'Suggested SSH command' 'git log -1'
    Click 'Look up git manual'
    $null = Wait-Until 'the same manual restores the previous edit' {
        (Find-Element 'Edit command example' $edit).GetCurrentPattern($value).Current.Value -ceq 'git log --this-is-my-edit'
    }
    $null = Wait-Until 'returning to the same manual needs no discard' {
        (Find-Element 'Cancel edit' $button) -and !(Find-Element $switch $button)
    }
    Set-Field 'Suggested SSH command' 'hostname'
    Click 'Look up hostname manual'
    Click $switch
    $null = Wait-Until 'explicit discard completes the requested lookup' {
        (Find-Element 'Local hostname reference') -and !(Find-Element 'Edit command example' $edit) -and
            (Find-Element 'Suggested SSH command' $edit).GetCurrentPattern($value).Current.Value -ceq 'hostname'
    }
    Click 'Close command reference'
    $null = Wait-CheckBox $prepareResult On
    Check-EmptyInput
    Set-Field 'Suggested SSH command' 'discarded'
    Click 'Cancel'
    $null = Wait-Until 'cancellation keeps the original question without approval' {
        !(Find-Element 'Send reviewed request' $button) -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'lifetime of the task?'
    }
    Check-EmptyInput
    Click 'Review command'
    $null = Wait-Until 'first prompt reviewed again' { Find-Element 'Insert without Enter' $button }
    [IO.File]::Delete((Join-Path $peer 'hold-shell-output'))
    Wait-Text $ssh 'check-two$'
    $reason = 'The original SSH pane or prompt changed. Cancel and review again at a fresh shell prompt.'
    $insert = Find-Element 'Insert without Enter' $button
    if ($insert -and $insert.Current.IsEnabled) { Invoke-Button $insert }
    $null = Wait-Until 'the previous approval cannot follow a new prompt' { Find-Element $reason }
    if (Find-Element 'Cancel' $button) { Click 'Cancel' }
    Check-EmptyInput
    Click 'Review command'
    $null = Wait-CheckBox $prepareResult Off
    Set-Field 'Suggested SSH command' 'whoami'
    Click 'Insert without Enter'
    $null = Wait-Until 'only the edited command arrived at the source SSH pane' {
        [Text.Encoding]::UTF8.GetString((Read-PeerTrace $traceReader)) -ceq "$([char]27)[200~whoami$([char]27)[201~"
    }
    Wait-Focus $ssh
    if ((Control @('get-text','--pane',"$neighbor")).text.Contains('whoami') -or (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE)) {
        throw 'Input leaked to the neighboring pane or clipboard'
    }
    $analysisTab = Wait-Until 'return to the analysis while the inserted line waits at the prompt' {
        Find-Element 'OpenRouter assistance' ([System.Windows.Automation.ControlType]::TabItem)
    }
    $analysisTab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'the latest unrelated output is distinct from the pending insertion' {
        ((Get-NativeTextLabels) -like 'Inserted without Enter*Waiting for the shell*') -and
            (Find-Element 'Stop tracking this reviewed command' $button) -and
            (Find-Element 'Attach latest command output' $button) -and !(Find-Element 'Attach reviewed result' $button)
    }
    # Only the test operator supplies Enter. The echo fixture returns canned OSC output.
    $null = Control @('send-text','--pane',"$ssh",'--no-paste','--base64','DQ==')
    $null = Wait-Until 'the hidden SSH pane updates the analysis without switching tabs' {
        (Find-Element 'Attach reviewed result' $button) -and !(Find-Element 'Stop tracking this reviewed command' $button) -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'lifetime of the task?' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click "Go to source pane $ssh"
    Wait-Focus $ssh
    Wait-Text $ssh 'check-three$'
    Press-Key 0x76
    $attach = 'Attach last command output to OpenRouter follow-up'
    Set-Field 'Search commands' $attach
    Invoke-PaletteResult $attach
    $preview = 'OpenRouter request preview'
    $null = Wait-Until 'latest output still selects the later invocation of the same command' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('later-operator') -and $text -notmatch 'whoami|fixture-operator'
        }
    }
    Click 'Remove attached output'
    $null = Wait-Until 'the panel offers the reviewed result and the regular latest action' {
        (Find-Element 'Attach reviewed result' $button) -and (Find-Element 'Attach latest command output' $button)
    }
    Click 'Attach reviewed result'
    $null = Wait-Until 'the in-panel action targets only the reviewed result' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('fixture-operator') -and $text -notmatch 'whoami|later-operator' -and
                !(Find-Element 'Send reviewed request' $button)
        }
    }
    Click 'Include command line'
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'whoami'
    Click 'Replace all'
    $masked = Wait-Until 'the command in the attachment was masked' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            if ($text.Contains('[redacted]') -and $text -notmatch 'whoami') { $text }
        }
    }
    Click 'Done redacting'
    Click 'Remove command line'
    $null = Wait-Until 'the command is removed but the attached result remains' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('fixture-operator') -and $text -notmatch 'whoami|redacted|Command line'
        }
    }
    Click 'Include command line'
    $null = Wait-Until 're-including the edited command cannot unmask the original' {
        $field = Find-Element $preview $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $masked -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove attached output'
    Click "Go to source pane $ssh"
    Wait-Focus $ssh
    Press-Key 0x76
    $reviewed = 'Attach reviewed command result to OpenRouter follow-up'
    Set-Field 'Search commands' $reviewed
    Invoke-PaletteResult $reviewed
    $null = Wait-Until 'a separate editable result without the command or adjacent output' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('fixture-operator') -and $text -notmatch 'whoami|sample data|check-three|later-operator' -and
                (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'lifetime of the task?' -and
                !(Find-Element 'Send reviewed request' $button)
        }
    }
    Click 'Include command line'
    $null = Wait-Until 'operator includes the command' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value.Contains('whoami')
    }
    Click 'Review follow-up'
    $null = Wait-Until 'result needs a new review' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'result-approved'), 'approved')
    Click 'Send reviewed request'
    $null = Wait-Until 'the model received the existing conversation and the reviewed result' {
        (Find-Element 'Attached result received') -and !(Find-Element 'Attach reviewed result' $button) -and
            (Find-Element 'Attach latest command output' $button)
    }
    Click ('Save analysis' + [char]0x2026)
    Set-Field 'Analysis name' 'Unrelated investigation'
    Click 'Save protected copy'
    $null = Wait-Until 'two replies saved' { Find-Element 'Analysis saved for this Windows user' }
    Set-Field 'Ask a follow-up' 'Compare to this older result'
    Click 'Review follow-up'
    $null = Wait-Until 'question only review' { Find-Element 'Send reviewed request' $button }
    $choose = 'Choose output from command history'
    $attachEarlier = 'Attach output to OpenRouter follow-up' + [char]0x2026
    Click $choose
    Set-Field 'Search command history' 'marker-file'
    $silent = 'Selected, test -e marker-file ' + [char]0xb7 + ' exit 1'
    $null = Wait-Until 'silent check is selected' { Find-Element $silent $button }
    Click $attachEarlier
    $null = Wait-Until 'a silent exit is reviewable without the command or surrounding output' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('exit 1') -and $text.Contains('No visible output was captured.') -and
                $text -notmatch 'marker-file|original measurement|sample data|fixture-operator' -and
                (Find-Element 'Include command line' $button) -and !(Find-Element 'Send reviewed request' $button)
        }
    }
    $findAnalysis = 'Find in analysis'
    $dot = ' ' + [char]0xb7 + ' '
    Click $findAnalysis
    $null = Wait-Until 'the conversation search field takes keyboard focus' {
        (Find-Element $findAnalysis $edit).Current.HasKeyboardFocus
    }
    Set-Field $findAnalysis 'No visible output'
    $null = Wait-Until 'unsubmitted output is outside the search' { Find-Element 'No matches in this analysis' }
    Set-Field $findAnalysis 'older result'
    $null = Wait-Until 'unsubmitted question is outside the search' { Find-Element 'No matches in this analysis' }
    Set-Field $findAnalysis 'FIXTURE-OPERATOR'
    $null = Wait-Until 'search finds the reviewed attachment' {
        (Get-NativeTextLabels) -like ("Match 1 of 1" + $dot + "Attachment 2" + $dot + "Line *")
    }
    Set-Field $findAnalysis 'lifetime'
    $null = Wait-Until 'search finds a submitted question' {
        Find-Element ("Match 1 of 1" + $dot + "Question 2" + $dot + "Line 1")
    }
    Set-Field $findAnalysis 'sample data'
    $null = Wait-Until 'search finds original evidence' {
        (Get-NativeTextLabels) -like ("Match 1 of 1" + $dot + "Original input" + $dot + "Line *")
    }
    Set-Field $findAnalysis 'uptime'
    $null = Wait-Until 'older Markdown reply is read-only in search' {
        (Find-Element ("Match 1 of 1" + $dot + "Reply 1" + $dot + "Line 6")) -and
            (Find-Element 'uptime') -and !(Find-Element 'Review command' $button)
    }
    Click 'Close analysis search'
    $null = Wait-Until 'search leaves the existing attachment and draft intact' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value.Contains('No visible output was captured.') -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'Compare to this older result'
    }
    Click 'Remove attached output'
    Click $choose
    Set-Field 'Search command history' 'baseline'
    $baseline = 'Selected, baseline private-argument ' + [char]0xb7 + ' exit 7'
    $null = Wait-Until 'baseline output selected' { Find-Element $baseline $button }
    Click $attachEarlier
    $null = Wait-Until 'the selected earlier capture has its own review and excludes arguments' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('original measurement') -and $text.Contains('exit 7') -and
                $text -notmatch 'private-argument|fixture-operator|sample data' -and
                !(Find-Element 'Send reviewed request' $button) -and !(Find-Element $choose $button)
        }
    }
    Click 'Remove attached output'
    Click $choose
    $null = Wait-Until 'the original search is preserved' {
        (Find-Element $baseline $button) -and
            (Find-Element 'Search command history' $edit).GetCurrentPattern($value).Current.Value -ceq 'baseline'
    }
    Set-Field 'Search command history' 'out:original measurement'
    $null = Wait-Until 'search found the earlier measurement' {
        (Find-Element $baseline $button) -and (Find-Element 'Matching output options' $button)
    }
    Invoke-NativeMenuAction 'Matching output options' 'Show matching output lines'
    Click ('Attach this page of matches to OpenRouter follow-up' + [char]0x2026)
    $null = Wait-Until 'only the matching excerpt is attached and the question survives' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('2: original measurement') -and $text -notmatch 'private-argument|unrelated reference|out:' -and
                (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'Compare to this older result' -and
                !(Find-Element 'Send reviewed request' $button)
        }
    }
    Click 'Review follow-up'
    $null = Wait-Until 'the older output awaits approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'earlier-approved'), 'approved')
    Click 'Send reviewed request'
    $null = Wait-Until 'a cut-off reply offers continuation without an insertable command' {
        (Find-Element "printf 'unfin") -and (Find-Element 'Review continuation' $button) -and
            !(Find-Element 'Look up printf manual' $button) -and
            !(Find-Element 'Review command' $button) -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review continuation'
    $null = Wait-Until 'continuation is a reviewed question' {
        (Find-Element 'Send reviewed request' $button) -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value.StartsWith('Continue where')
    }
    Set-Field 'Ask a follow-up' 'another angle'
    $null = Wait-Until 'edits require a fresh review' {
        !(Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Review continuation' $button)
    }
    Set-Field 'Ask a follow-up' ''
    Click 'Review continuation'
    $null = Wait-Until 'fresh review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'continuation-approved'), 'approved')
    Click 'Send reviewed request'
    $null = Wait-Until 'the full reply restores normal follow-ups' {
        (Find-Element 'Cited evidence') -and (Find-Element 'Ask a follow-up' $edit) -and
            !(Find-Element 'Review continuation' $button)
    }
    Set-Field 'Ask a follow-up' 'What changed in the pane?'
    Press-Key 0x70
    $null = Wait-Until 'remapped Find opens search in this conversation' {
        (Find-Element $findAnalysis $edit).Current.HasKeyboardFocus
    }
    Set-Field $findAnalysis 'received'
    $null = Wait-Until 'search starts with the newest reply' { Find-Element ("Match 3 of 3" + $dot + "Reply 4" + $dot + "Line 1") }
    $null = Press-FocusedKey 0x0d
    $null = Wait-Until 'Enter wraps to the oldest reply' { Find-Element ("Match 1 of 3" + $dot + "Reply 2" + $dot + "Line 1") }
    $null = Press-FocusedKey 0x72
    $null = Wait-Until 'F3 follows the Find next binding' { Find-Element ("Match 2 of 3" + $dot + "Reply 3" + $dot + "Line 1") }
    $null = Press-FocusedKey 0x7c
    $null = Wait-Until 'remapped Previous returns to the first hit' { Find-Element ("Match 1 of 3" + $dot + "Reply 2" + $dot + "Line 1") }
    $null = Press-FocusedKey 0x7c
    $null = Wait-Until 'Previous wraps to the newest reply' { Find-Element ("Match 3 of 3" + $dot + "Reply 4" + $dot + "Line 1") }
    Click 'Next analysis match'
    $null = Wait-Until 'search wraps to the oldest hit' { Find-Element ("Match 1 of 3" + $dot + "Reply 2" + $dot + "Line 1") }
    Click 'Previous analysis match'
    $null = Wait-Until 'search wraps back to the last reply' { Find-Element ("Match 3 of 3" + $dot + "Reply 4" + $dot + "Line 1") }
    Set-Field $findAnalysis '[result:2:2]'
    $null = Wait-Until 'multiple literal references in one answer' { Find-Element ("Match 2 of 2" + $dot + "Reply 4" + $dot + "Line 3") }
    Press-Key 0x70
    $null = Wait-Until 'Find restores focus to the same query' {
        (Find-Element $findAnalysis $edit).Current.HasKeyboardFocus
    }
    $null = Press-FocusedKey 0x1b
    $null = Wait-Until 'Escape restores the untouched follow-up' {
        (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'What changed in the pane?'
    }
    Set-NativeExpansion 'Cited evidence' $true
    $sep = ' ' + [char]0xb7 + ' '
    $firstResult = 'Inspect result 1' + $sep + 'line 1'
    $secondResult = 'Inspect result 2' + $sep + 'line 2'
    $null = Wait-Until 'only the supplied original, reviewed command and filtered match are linked' {
        (Find-Element ('Cited evidence' + $sep + '3')) -and (Find-Element 'Inspect output line 1' $button) -and
            (Find-Element $firstResult $button) -and (Find-Element $secondResult $button) -and
            !(Find-Element ('Inspect result 2' + $sep + 'line 1') $button) -and
            !(Find-Element ('Inspect result 4' + $sep + 'line 1') $button)
    }
    Click $firstResult
    $null = Wait-Until 'the reviewed invocation opens instead of its later repetition' {
        (Read-NativeDocumentText (Find-Element 'Original command output')) -like '*1  fixture-operator*'
    }
    Click $secondResult
    $null = Wait-Until 'the original match has local context and leaves the next draft intact' {
        (Read-NativeDocumentText (Find-Element 'Original command output')) -like '*1  unrelated reference*2  original measurement*' -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'What changed in the pane?' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Hide original output'
    Set-NativeExpansion 'Cited evidence' $false
    Click 'Review follow-up'
    $null = Wait-Until 'review prior to fresh capture' { Find-Element 'Send reviewed request' $button }
    $snapshot = 'Attach visible text from the original pane'
    Click $snapshot
    $null = Wait-Until 'fresh visible rows from SSH clear approval and leave concealed cells out' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('check-three$') -and $text.Contains('baseline private-argument') -and
                $text -notmatch 'hidden-canary|PS ' -and !(Find-Element 'Send reviewed request' $button) -and
                !(Find-Element 'Include command line' $button) -and !(Find-Element $snapshot $button)
        }
    }
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'private-argument'
    Click 'Replace all'
    $null = Wait-Until 'only edited visible text is staged' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value.Contains('baseline [redacted]')
    }
    Click 'Done redacting'
    $null = Wait-Until 'the pane suggestion never overrides a custom question' {
        (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'What changed in the pane?' -and
            !(Find-Element 'Review pane update' $button)
    }
    Set-Field 'Ask a follow-up' ''
    Click 'Review pane update'
    $null = Wait-Until 'snapshot approval shows the actual suggested question' {
        (Find-Element 'Send reviewed request' $button) -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'What changed in this pane? Explain what the visible rows tell us and what might be missing.'
    }
    [IO.File]::WriteAllText((Join-Path $State 'viewport-approved'), 'approved')
    Click 'Send reviewed request'
    $null = Wait-Until 'the reply retains its snapshot label' {
        (Find-Element 'Snapshot received') -and (Find-Element 'Attached pane snapshot')
    }
    Click 'Attach latest command output'
    $null = Wait-Until 'command can be included but is private by default' { Find-Element 'Include command line' $button }
    Set-Field $preview 'current operator'
    Click 'Review command result'
    $null = Wait-Until 'the command question is editable before sending' {
        (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -like 'What does this command result confirm or rule out?*' -and
            (Find-Element 'Send reviewed request' $button)
    }
    Set-Field 'Ask a follow-up' 'Revisit these checks'
    $null = Wait-Until 'editing a suggestion cancels its approval' { !(Find-Element 'Send reviewed request' $button) }
    Click 'Review follow-up'
    $null = Wait-Until 'the full history was reviewed' { Find-Element 'Send reviewed request' $button }
    $chooseReplies = 'Choose replies' + [char]0x2026
    Click $chooseReplies
    (Wait-CheckBox 'Keep reply 3' On).Toggle()
    $null = Wait-CheckBox 'Keep reply 3' Off
    Click 'Cancel'
    $null = Wait-Until 'cancel drops approval and returns to the draft' {
        (Find-Element 'Snapshot received') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click $chooseReplies
    $null = Wait-CheckBox 'Keep reply 3' On
    foreach ($index in 2,4,5) {
        (Wait-CheckBox "Keep reply $index" On).Toggle()
        $null = Wait-CheckBox "Keep reply $index" Off
    }
    Click 'Keep selected replies'
    $null = Wait-Until 'the branch keeps edited output and question without the old approval' {
        (Find-Element "printf 'unfin") -and (Find-Element 'Include command line' $button) -and
            (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq 'current operator' -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'Revisit these checks' -and
            !(Find-Element 'Snapshot received') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'only selected exchanges await approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'selection-approved'), 'approved')
    Click 'Send reviewed request'
    $null = Wait-Until 'the shorter request reached the provider' { Find-Element 'Selected exchanges received' }
    Set-Field 'Ask a follow-up' 'Compare with this earlier answer'
    Click 'Review follow-up'
    $null = Wait-Until 'initial review before attaching the quote' { Find-Element 'Send reviewed request' $button }
    foreach ($part in 'input', 'evidence', 'reply') {
        Click 'Saved analyses'
        Click 'Preview saved analysis Unrelated investigation'
        $null = Wait-Until 'the saved second answer opens' { Find-Element 'Reply 2 of 2' }
        if ($part -eq 'input') { Click 'Previous saved reply' }
        Click "Attach saved $part to follow-up"
        $null = Wait-Until "only the chosen saved $part is staged" {
            $field = Find-Element $preview $edit
            if (!$field) { return $false }
            $text = $field.GetCurrentPattern($value).Current.Value
            if ($part -eq 'input' -and !($text.Contains('sample data') -and $text -notmatch 'whoami|fixture-operator')) { return $false }
            if ($part -eq 'evidence' -and !($text.Contains('fixture-operator') -and $text -notmatch 'sample data|Attached result received')) { return $false }
            if ($part -eq 'reply' -and $text -cne 'Attached result received') { return $false }
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'Compare with this earlier answer' -and
                (Find-Element 'Selected exchanges received') -and !(Find-Element 'Send reviewed request' $button)
        }
        if ($part -ne 'reply') { Click 'Remove saved excerpt' }
    }
    Click 'Review follow-up'
    $null = Wait-Until 'review before sending the saved quote' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'quote-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'the saved quote did not replace the live session' {
        (Find-Element 'Saved quote received') -and (Find-Element 'Attached saved reply') -and
            (Find-Element 'Attach latest command output' $button)
    }
    Click 'Attach latest command output'
    $null = Wait-Until 'last output can be edited' { Find-Element 'Include command line' $button }
    Set-Field $preview 'edited staged result'
    Set-Field 'Ask a follow-up' 'unsent follow-up'
    Click 'Review follow-up'
    $null = Wait-Until 'draft awaits approval before switching' { Find-Element 'Send reviewed request' $button }
    Click 'Recent analyses'
    $original = Wait-Until 'the original five exchanges can be restored' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $buttons = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
            Where-Object { $_.Current.Name -like '*5 replies' } | Select-Object -First 1
    }
    Invoke-Button $original
    $null = Wait-Until 'restored original retains its last snapshot' {
        (Find-Element 'Snapshot received') -and (Find-Element 'Attached pane snapshot') -and
            !(Find-Element 'Selected exchanges received') -and !(Find-Element 'Include command line' $button) -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq ''
    }
    Click 'Recent analyses'
    $draft = Wait-Until 'the shorter path is marked as a draft without revealing its contents' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $buttons = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
            Where-Object { $_.Current.Name -like '*Draft*4 replies' -and $_.Current.Name -notmatch 'unsent|edited staged' } | Select-Object -First 1
    }
    Invoke-Button $draft
    $null = Wait-Until 'draft restores the edited attachment and command option without approval' {
        (Find-Element 'Saved quote received') -and (Find-Element 'Include command line' $button) -and
            (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq 'edited staged result' -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'unsent follow-up' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Saved analyses'
    Click 'Open saved analysis Unrelated investigation'
    $null = Wait-Until 'the protected copy is detached even while the original pane exists' {
        (Find-Element 'Link SSH pane' $button) -and !(Find-Element 'Attach latest command output' $button)
    }
    Set-Field 'Ask a follow-up' 'Compare the new reading'
    Click 'Review follow-up'
    $null = Wait-Until 'review before linking' { Find-Element 'Send reviewed request' $button }
    Click 'Link SSH pane'
    Set-Field 'Find SSH pane' 'PowerShell'
    $null = Wait-Until 'local shells are absent from the SSH picker' {
        (Find-Element 'No matching connected SSH shells in this window.') -and
            !(Find-Element "Choose SSH pane $neighbor" $button)
    }
    Set-Field 'Find SSH pane' '127.0.0.1'
    Click "Choose SSH pane $ssh"
    $null = Wait-Until 'check account and port before linking' {
        ((Get-NativeTextLabels) -like '*@127.0.0.1:*') -and (Find-Element 'Link for follow-ups' $button)
    }
    Click 'Choose another pane'
    $null = Wait-Until 'the filter survives returning to the picker' {
        $field = Find-Element 'Find SSH pane' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '127.0.0.1'
    }
    Click "Choose SSH pane $ssh"
    Click 'Cancel'
    $null = Wait-Until 'cancel keeps the unsent question and clears approval' {
        (Find-Element 'Link SSH pane' $button) -and !(Find-Element 'Send reviewed request' $button) -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'Compare the new reading'
    }
    Click 'Link SSH pane'
    Set-Field 'Find SSH pane' 'pltt ssh'
    Click "Choose SSH pane $ssh"
    $allow = 'Allow reviewed command insertion'
    $null = Wait-CheckBox $allow Off
    Click 'Link for follow-ups'
    $null = Wait-Until 'link alone attaches no output and does not expose command insertion' {
        (Find-Element "Go to linked SSH pane $ssh" $button) -and (Find-Element 'Attach latest command output' $button) -and
            !(Find-Element $preview $edit) -and !(Find-Element 'Review command' $button)
    }
    Click 'Attach latest command output'
    $null = Wait-Until 'new command results do not reuse a saved result number' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.StartsWith('Result 2 ') -and $text.Contains('later-operator') -and
                $text -notmatch 'whoami|fixture-operator|sample data' -and
                !(Find-Element 'Unlink SSH pane' $button).Current.IsEnabled
        }
    }
    Click 'Review follow-up'
    $null = Wait-Until 'linked output still needs approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'link-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'only the new result has a live citation' { Find-Element 'Cited evidence' }
    if (Find-Element 'Review command' $button) { throw 'Output-only link offered a command' }
    Check-Manual hostname hostname
    if (Find-Element 'Review command' $button) { throw 'A manual enabled insertion on an output-only link' }
    Set-NativeExpansion 'Cited evidence' $true
    $dot = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'no saved result or historical input is resolved against this pane' {
        (Find-Element ("Inspect result 2" + $dot + 'line 1') $button) -and
            !(Find-Element ("Inspect result 1" + $dot + 'line 1') $button) -and !(Find-Element 'Inspect output line 1' $button)
    }
    Click 'Unlink SSH pane'
    $null = Wait-Until 'unlink keeps completed messages and releases live actions' {
        (Find-Element 'Link SSH pane' $button) -and !(Find-Element 'Cited evidence') -and
            !(Find-Element 'Attach latest command output' $button) -and (Find-Element 'Attached command output')
    }
    Click 'Link SSH pane'
    Click "Choose SSH pane $ssh"
    (Wait-CheckBox $allow Off).Toggle()
    $null = Wait-CheckBox $allow On
    Click 'Choose another pane'
    Click "Choose SSH pane $ssh"
    (Wait-CheckBox $allow Off).Toggle()
    $null = Wait-CheckBox $allow On
    Click 'Link for follow-ups'
    Set-Field 'Ask a follow-up' 'Is this the expected host?'
    Click 'Review command'
    $null = Wait-Until 'the linked account and latest suggestion are shown for review' {
        ((Get-NativeTextLabels) -like "Pane $ssh *127.0.0.1:*") -and
            (Find-Element 'Suggested SSH command' $edit).GetCurrentPattern($value).Current.Value -ceq 'hostname'
    }
    (Wait-CheckBox $prepareResult Off).Toggle()
    $null = Wait-CheckBox $prepareResult On
    $before = "$([char]27)[200~whoami$([char]27)[201~$([char]13)"
    if ([Text.Encoding]::UTF8.GetString((Read-PeerTrace $traceReader)) -cne $before) {
        throw 'Linking or reviewing wrote to SSH before insertion'
    }
    Click 'Insert without Enter'
    Wait-Focus $ssh
    $null = Wait-Until 'the linked SSH pane received just the approved line without Enter' {
        [Text.Encoding]::UTF8.GetString((Read-PeerTrace $traceReader)) -ceq "$before$([char]27)[200~hostname$([char]27)[201~"
    }
    if ((Control @('get-text','--pane',"$neighbor")).text.Contains('hostname') -or (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE)) {
        throw 'A linked command reached PowerShell or the clipboard'
    }
    $null = Control @('send-text','--pane',"$ssh",'--no-paste','--base64','DQ==')
    Wait-Text $ssh 'check-four$'
    Wait-Focus $ssh
    $analysisTab = Wait-Until 'return to analysis after the requested result is ready' {
        Find-Element 'OpenRouter assistance' ([System.Windows.Automation.ControlType]::TabItem)
    }
    $analysisTab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'opt-in prepares only the exact result without approving or sending' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.StartsWith('Result 3 ') -and $text.Contains('linked-fixture') -and
                $text -notmatch 'hostname|later-operator|fixture-operator' -and
                (Find-Element 'Include command line' $button) -and
                (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'Is this the expected host?' -and
                !(Find-Element 'Send reviewed request' $button)
        }
    }
    Click 'Remove attached output'
    $null = Wait-Until 'removing the one-time result leaves the manual action available' {
        (Find-Element 'Attach reviewed result' $button) -and !(Find-Element $preview $edit)
    }
    Click "Go to linked SSH pane $ssh"
    Wait-Focus $ssh
    Press-Key 0x76
    Set-Field 'Search commands' $reviewed
    Invoke-PaletteResult $reviewed
    $null = Wait-Until 'the new result returns to the linked conversation for approval' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.StartsWith('Result 3 ') -and $text.Contains('linked-fixture') -and
                $text -notmatch 'hostname|later-operator|fixture-operator' -and
                !(Find-Element 'Send reviewed request' $button)
        }
    }
    Click 'Remove attached output'
    Click 'Unlink SSH pane'
    $null = Wait-Until 'unlink also drops insertion permission' {
        (Find-Element 'Link SSH pane' $button) -and !(Find-Element 'Review command' $button)
    }
    Set-Field 'Ask a follow-up' 'unsent detail'
    Click $findAnalysis
    Set-Field $findAnalysis 'QUEUE PEAK'
    $null = Wait-Until 'a passage in the latest reply' { Find-Element ("Match 1 of 1" + $dot + "Reply 3" + $dot + "Line 5") }
    Click 'New analysis from match'
    $question = 'Question or context (optional)'
    $null = Wait-Until 'the excerpt starts its own draft with no conversation or live actions' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('counter A') -and $text.Contains('counter D') -and $text.Contains('queue peak in private zone') -and
                $text -notmatch 'excluded|hostname|sample data|unsent detail' -and
                (Find-Element $question $edit).GetCurrentPattern($value).Current.Value -ceq '' -and
                !(Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Attach latest command output' $button)
        }
    }
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'private zone'
    Click 'Replace all'
    $null = Wait-Until 'new analysis has its own editable copy' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value.Contains('queue peak in [redacted]')
    }
    Click 'Done redacting'
    Set-Field $question 'Which counter changed?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'only the excerpt is ready to send' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'passage-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'the new analysis received a separate reply' {
        (Find-Element 'Focused answer received') -and !(Find-Element 'Earlier replies')
    }
    Click 'Recent analyses'
    $prior = Wait-Until 'the original thread is still a draft' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $buttons = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
            Where-Object { $_.Current.Name -like '*Draft*3 replies' } | Select-Object -First 1
    }
    Invoke-Button $prior
    $null = Wait-Until 'restoring the original leaves its question and reply unchanged' {
        (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'unsent detail' -and
            ((Get-NativeTextLabels) -like '*queue peak in private zone*') -and !(Find-Element 'Send reviewed request' $button)
    }
} finally {
    if ($traceReader) { $traceReader.Dispose() }
    Close-FixtureApp $app
}
