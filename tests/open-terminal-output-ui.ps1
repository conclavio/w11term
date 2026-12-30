param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/open-terminal-save.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$base = "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/lab/"
$preview = 'Open Terminal output preview'
$draft = 'OpenRouter request preview'
$limit = 'Input limit for this analysis'

function Test-InputLimit([string]$Expected) {
    try {
        $combo = Find-Element $limit ([System.Windows.Automation.ControlType]::ComboBox)
        if (!$combo) { return $false }
        $selection = $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
        $selection.Count -eq 1 -and $selection[0].Current.Name -ceq $Expected
    } catch {
        if (!(Test-RetiredNativeProvider $_)) { throw }
    }
}

function Invoke-OutputRefresh([string]$Phase) {
    $refresh = Wait-Until "an enabled refresh button for $Phase" {
        $element = Find-Element 'Refresh command output' $button
        if ($element -and $element.Current.IsEnabled) { $element }
    }
    # The server rejects a status request before its corresponding user action.
    [IO.File]::WriteAllText((Join-Path $State $Phase), '')
    Invoke-Button $refresh
}

function Wait-OutputChoice {
    $null = Wait-Until 'changed output blocks staging until the user chooses a version' {
        $keep = Find-Element 'Keep edits' $button
        $replace = Find-Element 'Use latest output' $button
        $use = Find-Element 'Use as evidence' $button
        $keep -and $keep.Current.IsEnabled -and $replace -and $replace.Current.IsEnabled -and
            !(Find-Element ('Save Open Terminal output' + [char]0x2026) $button).Current.IsEnabled -and
            (!$use -or !$use.Current.IsEnabled)
    }
}

function Wait-OversizedOutput {
    $null = Wait-Until 'the whole edited output remains editable but too large to stage' {
        $field = Find-Element $preview $edit
        $use = Find-Element 'Use as evidence' $button
        $fit = Find-Element 'Fit to limit' $button
        $field -and $field.Current.IsEnabled -and !$field.GetCurrentPattern($value).Current.IsReadOnly -and
            $field.GetCurrentPattern($value).Current.Value -ceq $edited -and $use -and !$use.Current.IsEnabled -and
            $fit -and $fit.Current.IsEnabled -and ((Get-NativeTextLabels) -like "*$bytes of 16384 bytes*")
    }
    $null = Wait-CheckBox 'Include the command' Off
}

function Fit-OutputTail {
    Click 'Fit to limit'
    $null = Wait-Until 'fitted preview shows only a marked, read-only tail and can be staged' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $id = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'open-terminal-fitted-output')
        $first = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
        $use = Find-Element 'Use as evidence' $button
        $first -and $first.Current.Name.Contains('earlier output omitted to fit') -and
            $use -and $use.Current.IsEnabled -and (Find-Element 'Show full output' $button) -and
            !(Find-Element $preview $edit) -and !(Find-Element 'Include the command') -and
            ((Get-NativeTextLabels) -like '*final revision*')
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    $command = 'Draft a Bash command with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    # Keep a working model and a separate credential available so missing
    # settings cannot mask an accidental submission or credential fallback.
    Set-MaskedKey 'OpenRouter API key' 'router-only-key'
    Click 'Save OpenRouter key'
    $null = Wait-Until 'router key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/router'
    if ((Read-AnalysisField $draft) -cne '') { throw 'Expected a blank analysis draft' }

    Click 'Open Terminal output'
    Set-Field 'Open Terminal URL' $base
    $null = Wait-Until 'the address change has reset the previous credential scope' {
        $list = Find-Element 'List commands' $button
        $list -and $list.Current.IsEnabled
    }
    Set-Field 'Open Terminal session ID' 'session-123'
    $null = Wait-Until 'the request state has accepted the session ID' { Find-Element 'Session ID only' }
    # Listing also allows anonymous access. Write the entire fixture key in
    # one UIA operation so a partial sequence of WM_CHAR messages cannot
    # enable the request with an incomplete credential. Never read it back.
    $keyField = Wait-Until 'editable, masked Open Terminal key' {
        $field = Find-Element 'Open Terminal API key' $edit
        if ($field -and $field.Current.IsPassword -and $field.Current.IsEnabled) { $field }
    }
    $keyField.SetFocus()
    $null = Wait-Until 'Open Terminal key has focus' { $keyField.Current.HasKeyboardFocus }
    $keyField.GetCurrentPattern($value).SetValue('terminal-only-key')
    $null = Press-FocusedKey 0x09
    $null = Wait-Until 'both credentials reached the request state after leaving the key field' {
        $field = Find-Element 'Open Terminal API key' $edit
        $field -and !$field.Current.HasKeyboardFocus -and (Find-Element 'API key and session ID')
    }
    [IO.File]::WriteAllText((Join-Path $State 'list'), '')
    Click 'List commands'
    $row = 'Read output for command 30'
    $filter = 'Filter Open Terminal commands'
    $null = Wait-Until 'only commands 1 through 12 are on the first page' {
        (Find-Element 'Read output for command 1' $button) -and
        (Find-Element 'Read output for command 12' $button) -and
        !(Find-Element 'Read output for command 13' $button) -and !(Find-Element $row $button)
    }
    Click 'Next commands'
    $null = Wait-Until 'commands 13 through 24 replace the first page' {
        (Find-Element 'Read output for command 13' $button) -and
        (Find-Element 'Read output for command 24' $button) -and
        !(Find-Element 'Read output for command 12' $button) -and
        !(Find-Element 'Read output for command 25' $button)
    }
    Click 'Next commands'
    $null = Wait-Until 'the final page includes the target command' {
        (Find-Element 'Read output for command 25' $button) -and (Find-Element $row $button) -and
        !(Find-Element 'Read output for command 24' $button)
    }
    Click 'Previous commands'
    $null = Wait-Until 'the second page hides the target again' {
        (Find-Element 'Read output for command 13' $button) -and !(Find-Element $row $button)
    }

    # Filtering is local. Even an exact process ID must not match hidden metadata.
    Set-Field $filter 'process-1'
    $null = Wait-Until 'no commands match the hidden process ID' {
        (Find-Element 'No matching commands') -and !(Find-Element $row $button)
    }
    Set-Field $filter 'PRVTCMD'
    $null = Wait-Until 'a fuzzy command filter resets paging and retains original row numbers' {
        (Find-Element 'Read output for command 28' $button) -and
        (Find-Element 'Read output for command 29' $button) -and
        (Find-Element $row $button) -and !(Find-Element 'Read output for command 1' $button)
    }
    Set-Field $filter 'PRVTCMD RUNNING'
    $null = Wait-Until 'the running filter isolates command 28' {
        (Find-Element 'Read output for command 28' $button) -and
            !(Find-Element 'Read output for command 29' $button) -and !(Find-Element $row $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'read-live'), '')
    Click 'Read output for command 28'
    $follow = Wait-Until 'a running snapshot offers follow without starting it' {
        $start = Find-Element 'Follow until finished' $button
        if ($start -and $start.Current.IsEnabled -and (Read-AnalysisField $preview) -ceq 'live initial' -and
            !(Find-Element 'Stop following' $button)) { $start }
    }
    [IO.File]::WriteAllText((Join-Path $State 'follow'), '')
    Invoke-Button $follow
    $null = Wait-Until 'following replaces the running snapshot and blocks staging' {
        $stop = Find-Element 'Stop following' $button
        $use = Find-Element 'Use as evidence' $button
        $stop -and $stop.Current.IsEnabled -and (!$use -or !$use.Current.IsEnabled) -and
            !(Find-Element ('Save Open Terminal output' + [char]0x2026) $button).Current.IsEnabled -and
            (Read-AnalysisField $preview) -ceq 'live intermediate'
    }
    [IO.File]::WriteAllText((Join-Path $State 'follow-observed'), '')
    $null = Wait-Until 'the last poll restores an editable final snapshot without staging it' {
        if (!(Find-Element ('failed ' + [char]0xb7 + ' exit 1'))) { return }
        $field = Find-Element $preview $edit
        $use = Find-Element 'Use as evidence' $button
        $field -and $field.Current.IsEnabled -and !$field.GetCurrentPattern($value).Current.IsReadOnly -and
            $field.GetCurrentPattern($value).Current.Value -ceq 'live final' -and $use -and $use.Current.IsEnabled -and
            !(Find-Element 'Stop following' $button) -and !(Find-Element 'Follow until finished' $button)
    }
    Click 'Back'
    $null = Wait-Until 'the finished command no longer matches the original running filter' {
        (Find-Element 'No matching commands') -and (Read-AnalysisField $filter) -ceq 'PRVTCMD RUNNING'
    }
    Set-Field $filter 'PRVTCMD COMPLETED'
    $null = Wait-Until 'status excludes the failed command' {
        (Find-Element 'Read output for command 29' $button) -and (Find-Element $row $button) -and
        !(Find-Element 'Read output for command 28' $button)
    }
    Set-Field $filter 'PRVTCMD COMPLETED EXIT 0'
    $null = Wait-Until 'only the successful private command awaits explicit selection' {
        (Test-InputLimit '256 KiB') -and (Find-Element $row $button) -and !(Find-Element 'Read output for command 29' $button) -and
        !(Find-Element 'Read output for command 28' $button) -and
        !(Find-Element 'Read output for command 1' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'read'), '')
    Click $row
    $null = Wait-Until 'the 300 KiB read suggests a larger limit and preserves the filtered command list' {
        $retry = Find-Element $row $button
        $retry -and $retry.Current.IsEnabled -and !(Find-Element $preview $edit) -and
            (Read-AnalysisField $filter) -ceq 'PRVTCMD COMPLETED EXIT 0' -and
            ((Get-NativeTextLabels) -like '*Choose 512 KiB or more*')
    }
    $null = Select-NativeComboItem $limit '512 KiB' -Close
    $retry = Wait-Until 'the same command is still waiting for an explicit read after changing limits' {
        $item = Find-Element $row $button
        if ($item -and $item.Current.IsEnabled -and (Test-InputLimit '512 KiB') -and !(Find-Element $preview $edit) -and
            (Read-AnalysisField $filter) -ceq 'PRVTCMD COMPLETED EXIT 0') { $item }
    }
    [IO.File]::WriteAllText((Join-Path $State 'retry-read'), '')
    Invoke-Button $retry
    $null = Wait-Until 'the larger running snapshot retains both streams in wire order and is editable' {
        $field = Find-Element $preview $edit
        if (!$field -or !$field.Current.IsEnabled) { return $false }
        $current = $field.GetCurrentPattern($value).Current
        $text = $current.Value -replace '\r\n?', "`n"
        !$current.IsReadOnly -and $text.StartsWith("large-result-start`n") -and $text.EndsWith("`noriginal sample") -and
            $text.Length -eq (300KB + "large-result-start`noriginal sample".Length) -and
            (Find-Element 'running') -and (Find-Element 'private-command') -and
            ((Get-NativeTextLabels) -like '* of 524288 bytes*')
    }
    $null = Wait-CheckBox 'Include the command' Off
    Set-Field $preview 'edited evidence'
    Invoke-OutputRefresh 'refresh-same'
    $null = Wait-Until 'completion updates the exit status without replacing edits' {
        (Find-Element 'Output unchanged. Your edits are intact.') -and
            (Find-Element ('completed ' + [char]0xb7 + ' exit 0')) -and
            (Read-AnalysisField $preview) -ceq 'edited evidence' -and
            !(Find-Element 'Keep edits' $button)
    }
    Invoke-OutputRefresh 'refresh-keep'
    Wait-OutputChoice
    Click 'Keep edits'
    $null = Wait-Until 'keeping edits restores the edited snapshot and allows staging' {
        $use = Find-Element 'Use as evidence' $button
        $use -and $use.Current.IsEnabled -and !(Find-Element 'Keep edits' $button) -and
            (Read-AnalysisField $preview) -ceq 'edited evidence'
    }
    Invoke-OutputRefresh 'refresh-replace'
    Wait-OutputChoice
    Click 'Use latest output'
    $latest = Wait-Until 'replacement uses the latest snapshot for the same command' {
        $text = Read-AnalysisField $preview
        if (!(Find-Element 'Use latest output' $button) -and (Find-Element 'private-command') -and
            $text.StartsWith('full-only-prefix') -and $text.EndsWith('latest sample')) { $text }
    }
    $edited = $latest.Replace('full-only-prefix', 'reviewed beginning').Replace('latest sample', 'final revision')
    Set-Field $preview $edited
    $dot = ' ' + [char]0xb7 + ' '
    $header = 'Open Terminal' + $dot + 'completed' + $dot + 'exit 0' + $dot + 'untrusted output'
    $normalized = $edited -replace "`r`n?", "`n"
    $bytes = [Text.Encoding]::UTF8.GetByteCount("$header`nOutput`n$normalized")
    $null = Select-NativeComboItem $limit '16 KiB' -Close
    Wait-OversizedOutput
    (Wait-CheckBox 'Include the command' Off).Toggle()
    $withCommand = $bytes + [Text.Encoding]::UTF8.GetByteCount("`nCommand`nprivate-command")
    $null = Wait-Until 'opting into the command accounts for the full command section' {
        (Get-NativeTextLabels) -like "*$withCommand of 16384 bytes*"
    }
    $full = Save-OpenTerminalText 'Save Open Terminal output' 'open-terminal-output.txt'
    Assert-OpenTerminalSave $full "$header`nCommand`nprivate-command`nOutput`n$normalized"
    (Wait-CheckBox 'Include the command' On).Toggle()
    Wait-OversizedOutput
    Fit-OutputTail
    $portion = 'Open Terminal output to keep'
    $null = Select-NativeComboItem $portion 'Start only' -Close
    $null = Wait-Until 'the start uses the edited prefix and omits the edited end' {
        $labels = Get-NativeTextLabels
        ($labels -like '*later output omitted to fit*') -and ($labels -like '*reviewed beginning*') -and
            !($labels -like '*final revision*') -and !($labels -like '*full-only-prefix*')
    }
    $null = Select-NativeComboItem $portion 'Start and end' -Close
    $null = Wait-Until 'the excerpt marks a gap between both edited ends' {
        $labels = (Get-NativeTextLabels) -join " "
        $labels.Contains('reviewed beginning') -and $labels.Contains('[middle output omitted to fit]') -and
            $labels.Contains('final revision') -and !$labels.Contains('interval=200') -and
            !$labels.Contains('full-only-prefix') -and !$labels.Contains('latest sample') -and
            (Find-Element 'Use as evidence' $button).Current.IsEnabled
    }
    Click 'Show full output'
    Wait-OversizedOutput
    $null = Select-NativeComboItem $portion 'End only' -Close
    Fit-OutputTail
    $null = Select-NativeComboItem $limit '64 KiB' -Close
    $null = Wait-Until 'changing the limit restores the full edited copy' {
        $use = Find-Element 'Use as evidence' $button
        $use -and $use.Current.IsEnabled -and (Find-Element $preview $edit) -and
            (Read-AnalysisField $preview) -ceq $edited -and ((Get-NativeTextLabels) -like "*$bytes of 65536 bytes*")
    }
    $null = Select-NativeComboItem $limit '16 KiB' -Close
    Wait-OversizedOutput
    Fit-OutputTail
    $saved = Save-OpenTerminalText 'Save Open Terminal excerpt' 'open-terminal-excerpt.txt'
    Click 'Use as evidence'
    $capture = Wait-Until 'a labeled, editable draft awaits review' {
        $text = Read-AnalysisField $draft
        $review = Find-Element 'Review OpenRouter request' $button
        if ($text -clike 'Open Terminal*exit 0*' -and $text.Contains('final revision') -and
            $review -and $review.Current.IsEnabled -and !(Find-Element $preview $edit) -and
            !(Find-Element 'Reviewed input') -and !(Find-Element 'Send reviewed request' $button)) {
            $text
        }
    }
    $null = Wait-Until 'the new analysis retains the chosen input limit' { Test-InputLimit '16 KiB' }
    Assert-OpenTerminalSave $saved $capture
    $staged = $capture -replace "`r`n?", "`n"
    $prefix = "$header${dot}earlier output omitted to fit`nOutput`n"
    if (!$staged.StartsWith($prefix) -or [Text.Encoding]::UTF8.GetByteCount($staged) -gt 16384 -or
        $staged.Length -lt 15000 -or !$normalized.EndsWith($staged.Substring($prefix.Length))) {
        throw 'The draft must contain the labeled tail of the edited output within the selected limit'
    }
    foreach ($omitted in 'large-result-start','original sample','edited evidence','changed sample','latest sample','full-only-prefix','reviewed beginning',
             'private-command','process-1','/private/log-file','fixture-check','PRVTCMD',
             'live initial','live intermediate','live final',
             'router-only-key','terminal-only-key','session-123','127.0.0.1','/lab/') {
        if ($capture.Contains($omitted)) { throw 'Unselected command, metadata or unedited output leaked into the draft' }
    }
} finally {
    Close-FixtureApp $app
}
