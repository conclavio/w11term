param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$base = "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/lab/"
$preview = 'Open Terminal output preview'
$query = 'Search Open Terminal output'
$find = 'Find in Open Terminal output'
$mode = 'Open Terminal excerpt'
$lastLines = 'Show last matching lines'
$first = '641: Fault redacted'
$second = '645: FAULT recovered'

function Wait-FirstMatch {
    $null = Wait-Until 'first edited match and neighboring lines only' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('Match 1 of 2') -and $labels.Contains($first) -and
            $labels.Contains('first context') -and !$labels.Contains($second) -and
            !$labels.Contains('private-original') -and !(Find-Element $preview $edit)
    }
}

function Wait-FirstLines {
    $null = Wait-Until 'a long match list uses the selected allowance and marks missing lines' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels -match '1280 matches .* [0-9]+ lines shown .* More matching lines omitted' -and
            $labels.Contains('400: unrelated startup counters') -and $labels.Contains('[More matching lines omitted]') -and
            !$labels.Contains('unrelated cleanup counters') -and !$labels.Contains('[Earlier matching lines omitted]') -and
            !$labels.Contains('private-original')
    }
}

function Wait-KeptExcerpts([int]$Count) {
    $null = Wait-Until "kept only $Count reviewed excerpts" {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels -match "Kept excerpts .* $Count .* [0-9]+ of 16384 bytes" -and
            $labels.Contains('Already kept.') -and $labels.Contains($first) -and
            ($labels.Contains($second) -eq ($Count -eq 2)) -and
            !(Find-Element 'Keep excerpt' $button) -and !(Find-Element 'Use as evidence' $button) -and
            (Find-Element 'Undo last excerpt' $button) -and (Find-Element 'Use kept excerpts' $button).Current.IsEnabled
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    $command = 'Draft a Bash command with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey 'OpenRouter API key' 'router-only-key'
    Click 'Save OpenRouter key'
    $null = Wait-Until 'router key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/router'
    Click 'Open Terminal output'
    Set-Field 'Open Terminal URL' $base
    $null = Wait-Until 'terminal address accepted' { (Find-Element 'List commands' $button).Current.IsEnabled }
    Set-Field 'Open Terminal session ID' 'session-123'
    $null = Wait-Until 'session ID accepted' { Find-Element 'Session ID only' }
    $keyField = Wait-Until 'masked terminal credential' {
        $field = Find-Element 'Open Terminal API key' $edit
        if ($field -and $field.Current.IsPassword -and $field.Current.IsEnabled) { $field }
    }
    $keyField.SetFocus()
    $null = Wait-Until 'terminal key has focus' { $keyField.Current.HasKeyboardFocus }
    $keyField.GetCurrentPattern($value).SetValue('terminal-only-key')
    $null = Press-FocusedKey 0x09
    $null = Wait-Until 'terminal credentials ready' { Find-Element 'API key and session ID' }
    [IO.File]::WriteAllText((Join-Path $State 'list'), '')
    Click 'List commands'
    $null = Wait-Until 'the first terminal command' { Find-Element 'Read output for command 1' $button }
    [IO.File]::WriteAllText((Join-Path $State 'read'), '')
    Click 'Read output for command 1'
    $raw = Read-AnalysisField $preview
    $edited = $raw.Replace('private-original', 'redacted').Replace('recovery unknown', 'FAULT recovered')
    Set-Field $preview $edited
    $null = Select-NativeComboItem 'Input limit for this analysis' '16 KiB' -Close
    $null = Wait-Until 'edited log is too large for the draft' {
        $use = Find-Element 'Use as evidence' $button
        $use -and !$use.Current.IsEnabled -and (Find-Element 'Fit to limit' $button)
    }

    Click $find
    Set-Field $query 'fault'
    Wait-FirstMatch
    Click 'Previous output match'
    $null = Wait-Until 'backward wrap reaches the user-created second match' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('Match 2 of 2') -and $labels.Contains($second) -and
            $labels.Contains('second context') -and !$labels.Contains($first)
    }
    Click 'Next output match'
    Wait-FirstMatch
    $null = Select-NativeComboItem $mode 'Line only' -Close
    $null = Wait-Until 'line mode hides neighboring text' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains($first) -and !$labels.Contains('first context') -and !$labels.Contains($second)
    }
    Click 'Back'
    $null = Wait-Until 'Back restores every edit in the full preview' {
        !(Find-Element $query $edit) -and (Read-AnalysisField $preview) -ceq $edited
    }
    Click $find
    Set-Field $query 'fault'
    $null = Select-NativeComboItem $mode 'Matching lines' -Close
    Set-Field $query 'unrelated'
    Wait-FirstLines
    (Wait-CheckBox $lastLines Off).Toggle()
    $null = Wait-Until 'last matching lines keep the original order and mark the omitted beginning' {
        $labels = (Get-NativeTextLabels) -join ' '
        $marker = $labels.IndexOf('[Earlier matching lines omitted]')
        $middle = $labels.IndexOf('1000: unrelated cleanup counters')
        $last = $labels.IndexOf('1285: unrelated cleanup counters')
        $marker -ge 0 -and $middle -gt $marker -and $last -gt $middle -and
            !$labels.Contains('unrelated startup counters') -and !$labels.Contains('[More matching lines omitted]')
    }
    (Wait-CheckBox $lastLines On).Toggle()
    Wait-FirstLines
    Set-Field $query 'fault'
    $null = Wait-Until 'both reviewed lines are available together' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains($first) -and $labels.Contains($second) -and !$labels.Contains('More matching lines omitted') -and
            !$labels.Contains('first context') -and !$labels.Contains('second context') -and
            !(Find-Element $lastLines ([System.Windows.Automation.ControlType]::CheckBox)) -and
            (Find-Element 'Use as evidence' $button).Current.IsEnabled
    }
    Set-Field $query 'redacted'
    $null = Wait-Until 'the first edited line can be kept on its own' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains($first) -and !$labels.Contains($second) -and (Find-Element 'Keep excerpt' $button)
    }
    Click 'Keep excerpt'
    Wait-KeptExcerpts 1
    Set-Field $query 'fault'
    $null = Wait-Until 'an overlapping search adds only the second edited line' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('Previously kept lines skipped') -and $labels.Contains($second) -and
            (Find-Element 'Keep excerpt' $button)
    }
    Click 'Keep excerpt'
    Wait-KeptExcerpts 2
    Click 'Undo last excerpt'
    $null = Wait-Until 'undo makes just the second line available again' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('Previously kept lines skipped') -and $labels.Contains($second) -and
            (Find-Element 'Keep excerpt' $button)
    }
    Click 'Keep excerpt'
    Wait-KeptExcerpts 2
    Set-Field $query 'divider'
    $null = Wait-Until 'the pending third match is separate from both kept excerpts' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('643: divider') -and $labels.Contains($first) -and $labels.Contains($second) -and
            (Find-Element 'Keep excerpt' $button) -and (Find-Element 'Use kept excerpts' $button)
    }
    Click 'Keep and browse'
    $null = Wait-Until 'keeping reviewed excerpts returns to the list without a second read' {
        $one = Find-Element 'Read output for command 1' $button
        $two = Find-Element 'Read output for command 2' $button
        $one -and !$one.Current.IsEnabled -and $two -and $two.Current.IsEnabled -and
            (Find-Element 'Review kept outputs' $button) -and !(Find-Element $query $edit)
    }
    [IO.File]::WriteAllText((Join-Path $State 'reorder'), '')
    Click 'Refresh'
    $null = Wait-Until 'the kept run follows its identity when list order changes' {
        $one = Find-Element 'Read output for command 1' $button
        $two = Find-Element 'Read output for command 2' $button
        $one -and $one.Current.IsEnabled -and $two -and !$two.Current.IsEnabled
    }
    [IO.File]::WriteAllText((Join-Path $State 'second'), '')
    Click 'Read output for command 1'
    $null = Wait-CheckBox 'Include the command' Off
    Set-Field $preview 'removed draft'
    Click 'Keep and browse'
    Click 'Review kept outputs'
    $null = Wait-Until 'the collection has two reviewed parts and no pending match or original text' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains($first) -and $labels.Contains($second) -and $labels.Contains('removed draft') -and
            !$labels.Contains('divider') -and !$labels.Contains('private-original') -and
            !(Find-Element 'Read output for command 1' $button)
    }
    Click 'Move kept output 2 up'
    $null = Wait-Until 'the discarded reading moved above the original excerpts' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('removed draft') -and $labels.IndexOf('removed draft') -lt $labels.IndexOf($first)
    }
    Click 'Remove kept output 1'
    $null = Wait-Until 'only the first edited output remains' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains($first) -and $labels.Contains($second) -and !$labels.Contains('removed draft') -and
            !(Find-Element 'Remove kept output 2' $button)
    }
    Click 'Back'
    [IO.File]::WriteAllText((Join-Path $State 'reread'), '')
    Click 'Read output for command 1'
    $null = Wait-Until 'a removed command can be read again only by explicit request' {
        (Read-AnalysisField $preview) -ceq 'second private-original' -and !(Find-Element 'Use as evidence' $button)
    }
    Set-Field $preview 'approved second reading'
    (Wait-CheckBox 'Include the command' Off).Toggle()
    $null = Wait-CheckBox 'Include the command' On
    Click 'Keep and browse'
    Click 'Review kept outputs'
    $null = Wait-Until 'the two frozen outputs and the second command are ready to stage' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains($first) -and $labels.Contains($second) -and $labels.Contains('approved second reading') -and
            $labels.Contains('approved check') -and !$labels.Contains('private-original') -and
            !$labels.Contains('private-command') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Move kept output 1 down'
    $null = Wait-Until 'the check and its edited result precede the selected excerpts' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('approved second reading') -and $labels.IndexOf('approved second reading') -lt $labels.IndexOf($first)
    }
    Click 'Use kept outputs'
    $draft = Wait-Until 'the two reviewed runs reach one editable draft without sending' {
        $text = (Read-AnalysisField 'OpenRouter request preview') -replace '\r\n?', [char]10
        $review = Find-Element 'Review OpenRouter request' $button
        if ($text.StartsWith('Open Terminal') -and [regex]::Matches($text, 'Open Terminal').Count -eq 2 -and
            $text.Contains($first) -and $text.IndexOf($first) -eq $text.LastIndexOf($first) -and
            $text.Contains('approved second reading' + [char]10 + [char]10 + 'Open Terminal') -and
            $text.IndexOf($second) -eq $text.LastIndexOf($second) -and
            $text.Contains('Command' + [char]10 + 'approved check') -and $text.EndsWith($second) -and
            $review -and $review.Current.IsEnabled -and !(Find-Element 'Send reviewed request' $button)) { $text }
    }
    foreach ($omitted in 'private-original','recovery unknown','first context','second context','divider',
             'unrelated','private-command','process-1','process-2','removed draft','/private/log-file','router-only-key','terminal-only-key',
             'session-123','127.0.0.1','/lab/') {
        if ($draft.Contains($omitted)) { throw 'Unselected output or private metadata reached the draft' }
    }
} finally {
    Close-FixtureApp $app
}
