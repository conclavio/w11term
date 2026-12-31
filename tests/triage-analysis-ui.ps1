param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$preview = 'OpenRouter request preview'
$attach = 'Attach triage sample to follow-up'
$selector = 'Triage samples'
function Get-Draft {
    $field = Find-Element $preview $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}
function Open-Report {
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',(Join-Path $State 'sample.json'))
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    Open-Report
    $worker = "worker-142${dot}PID 4142${dot}98.0% peak CPU"
    $null = Wait-Until 'saved CPU ranking offers local inspection only' {
        (Find-Element "Inspect $worker" $button) -and !(Find-Element "Profile $worker" $button) -and
            !(Find-Element 'Trace syscalls for PID 4142' $button) -and
            !(Find-Element 'Inspect PID 4142 in SSH Health' $button)
    }
    Click "Inspect $worker"
    $null = Wait-Until 'the saved process opens at its exact original peak' {
        (Find-Element "pidstat${dot}stdout line 144") -and
            ((Get-NativeTextLabels) -like '*144: 09:00:01 1000 4142*worker-142*')
    }
    Click 'Back to triage report'
    $null = Wait-Until 'returning reveals the recorded interval on the original page' {
        (Find-Element 'stdout page 1 of 2') -and (Find-Element "Inspect $worker" $button) -and
            ((Get-NativeTextLabels) -like '*UID PID %usr*worker-142*')
    }
    $null = Select-NativeComboItem $selector ('uptime' + $dot + 'OK') -Close
    $search = 'Search triage output'
    Click 'Find in triage report'
    Set-Field $search '%USR'
    $firstHit = "1 of 2${dot}mpstat${dot}stdout line 1"
    $lastHit = "2 of 2${dot}pidstat${dot}stdout line 1"
    $null = Wait-Until 'case-insensitive search finds both CPU headings' { Find-Element $firstHit }
    Click 'Previous triage match'
    $null = Wait-Until 'previous wraps to the last matching check' { Find-Element $lastHit }
    Click 'Next triage match'
    $null = Wait-Until 'next wraps to the first matching check' { Find-Element $firstHit }
    $field = Find-Element $search $edit
    $field.SetFocus()
    $null = Wait-Until 'triage search owns keyboard focus' { $field.Current.HasKeyboardFocus }
    $null = Press-FocusedKey 13
    $null = Wait-Until 'Enter selects the next match' { Find-Element $lastHit }
    $null = Press-FocusedKey 0x72
    $null = Wait-Until 'F3 continues searching in the report' { Find-Element $firstHit }
    $null = Press-FocusedKey 27
    $null = Wait-Until 'Escape closes only the report search' {
        (Find-Element 'Find in triage report' $button) -and !(Find-Element $search $edit) -and
            (Find-Element $selector)
    }
    Click 'Find in triage report'
    Set-Field $search 'worker-159'
    $null = Wait-Until 'a match opens the original page with the surrounding process rows' {
        (Find-Element "1 of 1${dot}pidstat${dot}stdout line 161") -and
            (Find-Element 'stdout page 2 of 2') -and
            ((Get-NativeTextLabels) -like '*worker-158*worker-159*')
    }
    Set-Field $search 'absent-fixture-text'
    $null = Wait-Until 'a query with no hits clears the previous match' {
        (Find-Element 'No matching lines') -and !(Find-Element "1 of 1${dot}pidstat${dot}stdout line 161")
    }
    Set-Field $search 'missing counter'
    $null = Wait-Until 'search includes the error stream of another check' {
        (Find-Element "1 of 1${dot}vmstat${dot}stderr line 1") -and
            ((Get-NativeTextLabels) -like '*first row*private-row*third row*')
    }
    Click 'Close triage search'
    $null = Wait-Until 'closing search keeps the matching sample and leaves analysis closed' {
        !(Find-Element $search $edit) -and (Find-Element 'Find in triage report' $button) -and
            (Find-Element 'missing counter') -and !(Find-Element $preview $edit)
    }
    $null = Select-NativeComboItem $selector ('mpstat' + $dot + 'OK') -Close
    $null = Wait-Until 'the first page starts with the CPU header' {
        (Find-Element 'stdout page 1 of 2') -and
            !(Find-Element 'Previous stdout page' $button).Current.IsEnabled -and
            ((Get-NativeTextLabels) -like '*CPU %usr %nice %sys*')
    }
    Click 'Next stdout page'
    $null = Wait-Until 'the last page shows the final CPU and no next action' {
        (Find-Element 'stdout page 2 of 2') -and
            !(Find-Element 'Next stdout page' $button).Current.IsEnabled -and
            ((Get-NativeTextLabels) -like '*09:00:01 159 1.00*')
    }
    $null = Select-NativeComboItem $selector ('pidstat' + $dot + 'OK') -Close
    $null = Wait-Until 'process output starts on its own first page' {
        (Find-Element 'stdout page 1 of 2') -and ((Get-NativeTextLabels) -like '*UID PID %usr*')
    }
    $null = Select-NativeComboItem $selector ('uptime' + $dot + 'OK') -Close
    $null = Wait-Until 'short output has no page controls' {
        (Find-Element 'sample ready') -and !(Find-Element 'Next stdout page' $button)
    }
    Click ('Review report with OpenRouter' + [char]0x2026)
    $lateRow = '152: 09:00:01 150 1.00 0.00 2.00'
    $limit = 'Input limit for this analysis'
    $promptLabel = 'Question or context (optional)'
    $promptText = 'What else should I check?'
    $null = Wait-Until 'initial review includes readings and errors beyond the selected check' {
        $text = Get-Draft
        $text -and $text.Contains('1: sample ready') -and $text.Contains('2: private-row') -and
            $text.Contains('1: missing counter') -and $text.Contains('2: sda 21 85.0') -and
            $text.Contains($lateRow) -and
            $text -notmatch 'private-host|private-user|SHA256:fixture' -and !(Find-Element $attach $button)
    }
    $original = Read-AnalysisField $preview
    Set-Field $promptLabel $promptText
    $null = Select-NativeComboItem $limit '16 KiB' -Close
    $null = Wait-Until 'a smaller analysis budget shortens the untouched report and keeps the question' {
        $text = Read-AnalysisField $preview
        $text.Length -lt $original.Length -and $text.Contains('[Some rows omitted]') -and
            (Find-Element 'Draft shortened to fit 16 KiB. Choose 64 KiB to include every captured nonblank row.') -and
            !$text.Contains('Choose 64 KiB') -and
            $text.Contains("mpstat line 144: Peak busy time${dot}100.0% on CPU 142") -and
            $text.Contains('144: 09:00:01 142 98.00') -and
            !$text.Contains($lateRow) -and $text.Contains('1: missing counter') -and
            (Read-AnalysisField $promptLabel) -ceq $promptText
    }
    $null = Select-NativeComboItem $limit '64 KiB' -Close
    $null = Wait-Until 'raising the budget restores every numbered row without replacing the question' {
        (Read-AnalysisField $preview) -ceq $original -and (Read-AnalysisField $promptLabel) -ceq $promptText -and
            !((Get-NativeTextLabels) -like '*Draft shortened*')
    }
    $null = Select-NativeComboItem $limit '512 KiB' -Close
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'private-row'
    Click 'Replace all'
    $null = Wait-Until 'redaction applies to the initial report' { (Get-Draft).Contains('2: [redacted]') }
    Click 'Done redacting'
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    $redacted = Read-AnalysisField $preview
    Click 'Review OpenRouter request'
    $null = Wait-Until 'redacted report ready at the larger limit' { Find-Element 'Send reviewed request' $button }
    $null = Select-NativeComboItem $limit '256 KiB' -Close
    $null = Wait-Until 'changing the budget revokes approval without undoing a redaction' {
        !(Find-Element 'Send reviewed request' $button) -and (Read-AnalysisField $preview) -ceq $redacted -and
            (Read-AnalysisField $promptLabel) -ceq $promptText
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'first review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'same report can provide another sample' {
        (Find-Element 'Check the counters') -and (Find-Element $attach $button)
    }
    if (Find-Element 'Recheck in scratchpad' $button) { throw 'Imported report offered a live SSH command' }
    Set-Field 'Ask a follow-up' 'What changed?'
    Click 'Close performance triage'
    $null = Wait-Until 'closing the drawer leaves the source reachable' {
        (Find-Element 'Show source report' $button) -and !(Find-Element $selector)
    }
    Click 'Show source report'
    $null = Wait-Until 'same conversation and unsent draft after restoring the original report' {
        $field = Find-Element 'Ask a follow-up' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'What changed?' -and (Find-Element $attach $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'follow-up ready before adding the match' { Find-Element 'Send reviewed request' $button }
    Click 'Find in triage report'
    Set-Field $search 'WORKER-159'
    $quote = 'Attach search excerpt to follow-up'
    Click $quote
    $null = Wait-Until 'only the selected excerpt is staged and prior approval is cleared' {
        $text = Get-Draft
        $question = Find-Element 'Ask a follow-up' $edit
        $text -and $text.Contains('pidstat stdout excerpt') -and $text.Contains('161: 09:00:01') -and
            $text.Contains('worker-159') -and !$text.Contains('worker-158') -and !$text.Contains('WORKER-159') -and
            !$text.Contains('missing counter') -and !(Find-Element 'Send reviewed request' $button) -and
            !(Find-Element $quote $button) -and $question -and
            $question.GetCurrentPattern($value).Current.Value -ceq 'What changed?'
    }
    Set-Field $search 'missing counter'
    $null = Wait-Until 'a later search cannot change the staged evidence' {
        (Find-Element "1 of 1${dot}vmstat${dot}stderr line 1") -and (Get-Draft).Contains('worker-159')
    }
    Click 'Remove triage sample'
    $null = Wait-Until 'removing the excerpt restores both attachment actions' {
        (Find-Element $quote $button) -and (Find-Element $attach $button)
    }
    Click 'Pin triage match'
    $null = Wait-Until 'first error pinned' { Find-Element 'Unpin triage match' $button }
    Set-Field $search 'WORKER-159'
    $null = Wait-Until 'process from a different check' {
        Find-Element "1 of 1${dot}pidstat${dot}stdout line 161"
    }
    Click 'Pin triage match'
    $null = Wait-Until 'process pinned' { Find-Element 'Unpin triage match' $button }
    Click 'Review follow-up'
    $null = Wait-Until 'follow-up ready before adding pins' { Find-Element 'Send reviewed request' $button }
    $addPins = 'Attach pinned matches to follow-up'
    Click $addPins
    $null = Wait-Until 'attaching pins retires prior approval and preserves the question' {
        $text = Get-Draft
        $text -and $text.Contains('1: missing counter') -and $text.Contains('161: 09:00:01') -and
            $text.Contains('worker-159') -and !$text.Contains('worker-158') -and
            !(Find-Element 'Send reviewed request' $button) -and !(Find-Element $addPins $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'What changed?'
    }
    $pinnedDraft = Get-Draft
    Click 'Unpin triage match'
    $null = Wait-Until 'unpinning leaves the staged attachment alone' {
        (Find-Element 'Pin triage match' $button) -and (Get-Draft) -ceq $pinnedDraft
    }
    Click 'Remove triage sample'
    $null = Wait-Until 'pinned attachment can be added again' { Find-Element $addPins $button }
    Click 'Review follow-up'
    $null = Wait-Until 'follow-up ready before adding source lines' { Find-Element 'Send reviewed request' $button }
    Set-Field $search 'WORKER-155'
    $hit = "1 of 1${dot}pidstat${dot}stdout line 157"
    $null = Wait-Until 'middle of the process list selected' { Find-Element $hit }
    Click 'Inspect triage match'
    $visible = 'Attach visible triage lines to follow-up'
    $null = Wait-Until 'source view offers the visible lines instead of the entire sample' {
        (Find-Element "pidstat${dot}stdout line 157") -and (Find-Element $visible $button) -and
            !(Find-Element $attach $button)
    }
    Click $visible
    $expected = 153..157 | ForEach-Object {
        "$($_ + 2): 09:00:01 1000 $(4000 + $_) 0.00 0.00 0.00 0.00 0.00 $_ worker-$_"
    }
    $null = Wait-Until 'only the five original numbered lines are staged and approval is cleared' {
        $text = Get-Draft
        $lines = $text -split '[\r\n]+' | Where-Object { $_ -match '^\d+: ' }
        $text -and $text.Contains('pidstat stdout excerpt') -and ($lines -join '|') -ceq ($expected -join '|') -and
            !$text.Contains('WORKER-155') -and $text -notmatch 'worker-152|worker-158|stderr excerpt|missing counter|vmstat|mpstat' -and
            !(Find-Element 'Send reviewed request' $button) -and !(Find-Element $visible $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'What changed?'
    }
    $staged = Get-Draft
    Click 'Next source line'
    $null = Wait-Until 'stepping to the next source line leaves the staged lines frozen' {
        (Find-Element "pidstat${dot}stdout line 158") -and (Get-Draft) -ceq $staged
    }
    Click 'Back to triage search'
    $null = Wait-Until 'returning restores the original match and preserves the staged lines' {
        (Find-Element $hit) -and (Get-Draft) -ceq $staged
    }
    if ((Read-AnalysisField $search) -cne 'WORKER-155') { throw 'Lost the original process query' }
    Click 'Remove triage sample'
    $null = Wait-Until 'removing the visible lines restores both attachment actions' {
        (Find-Element $quote $button) -and (Find-Element $attach $button)
    }
    Click 'Close triage search'
    Click 'Review follow-up'
    $null = Wait-Until 'follow-up without an attachment ready' { Find-Element 'Send reviewed request' $button }
    Select-NativeComboItem $selector ('vmstat' + $dot + 'OK') -Close
    Click $attach
    $null = Wait-Until 'one attachment preserves the question and clears prior review' {
        $text = Get-Draft
        $question = Find-Element 'Ask a follow-up' $edit
        $text -and $text.Contains('2: private-row') -and $text.Contains('1: missing counter') -and
            $question -and $question.GetCurrentPattern($value).Current.Value -ceq 'What changed?' -and
            !(Find-Element $attach $button) -and !(Find-Element 'Send reviewed request' $button)
    }
    Select-NativeComboItem $selector ('dmesg' + $dot + 'OK') -Close
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'private-row'
    Click 'Replace all'
    $null = Wait-Until 'redaction applies to the frozen sample' { (Get-Draft).Contains('2: [redacted]') }
    Click 'Done redacting'
    Click 'Review follow-up'
    $null = Wait-Until 'edited sample ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'reviewed follow-up attached to the conversation' {
        (Find-Element ('Cited evidence' + $dot + '3')) -and (Find-Element 'Attached triage sample') -and (Find-Element $attach $button)
    }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'only unique supplied rows from this report are actionable' {
        (Find-Element ('Inspect uptime' + $dot + 'stdout line 1') $button) -and
            !(Find-Element ('Inspect vmstat' + $dot + 'stderr line 3') $button) -and
            !(Find-Element ('Inspect top' + $dot + 'stdout line 1') $button)
    }
    Click 'Close performance triage'
    $null = Wait-Until 'references stay available with the source hidden' {
        (Find-Element 'Show source report' $button) -and (Find-Element ('Inspect vmstat' + $dot + 'stdout line 2') $button)
    }
    Click ('Inspect vmstat' + $dot + 'stdout line 2')
    $null = Wait-Until 'local source shows the original row with context, without attaching' {
        (Find-Element '1: first row') -and (Find-Element '2: private-row') -and
            (Find-Element '3: third row') -and (Find-Element $visible $button) -and
            !(Find-Element $attach $button) -and !(Find-Element $preview $edit)
    }
    Click ('Inspect vmstat' + $dot + 'stderr line 1')
    $null = Wait-Until 'stderr has its own line numbers and context' {
        (Find-Element '1: missing counter') -and !(Find-Element '2: private-row')
    }
    Click $visible
    $null = Wait-Until 'a cited error stages just the displayed stderr without original stdout' {
        $text = Get-Draft
        $text -and $text.Contains('vmstat stderr excerpt') -and $text.Contains('1: missing counter') -and
            $text -notmatch 'stdout|first row|private-row|third row' -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove triage sample'
    Click 'Back to triage report'
    $null = Wait-Until 'the cited check stays selected in the report' {
        (Find-Element $selector) -and (Find-Element 'missing counter') -and (Find-Element $attach $button)
    }
    Open-Report
    $null = Wait-Until 'even a reload of the same file breaks the link' {
        (Find-Element $selector) -and !(Find-Element $attach $button) -and
            !(Find-Element 'Cited evidence') -and (Find-Element 'Attached triage sample') -and
            (Find-Element 'Source report unavailable') -and !(Find-Element 'Show source report' $button) -and
            !(Find-Element 'Link terminal pane' $button)
    }
} finally { Close-FixtureApp $app }
