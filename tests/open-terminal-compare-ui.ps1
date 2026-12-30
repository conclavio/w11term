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
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    . (Join-Path $PSScriptRoot 'support/open-terminal-list.ps1')
    Open-TestTerminalList
    foreach ($n in 1,2) {
        $step = if ($n -eq 1) { 'first' } else { 'second' }
        [IO.File]::WriteAllText((Join-Path $State $step), '')
        Click "Read output for command $n"
        $null = Wait-Until "original run $n" { (Read-AnalysisField $preview) -eq 'private-original' }
        $clock = if ($n -eq 1) { '2026-11-01T10:42:00Z' } else { '[2026-11-01T01:42:00-07:00]' }
        Set-Field $preview "common-row`r$step reading[0]`rdiscarded $step`r$clock same-last-row"
        Click 'Keep and browse'
        $null = Wait-Until "run $n kept" {
            $item = Find-Element "Read output for command $n" $button
            $item -and !$item.Current.IsEnabled
        }
    }
    Click 'Review kept outputs'
    if (Test-Path -LiteralPath (Join-Path $State 'stage-selection')) {
        (Wait-CheckBox 'Include kept output 1' On).Toggle()
        $null = Wait-CheckBox 'Include kept output 1' Off
        $null = Wait-Until 'only one selected output can be staged' {
            (Find-Element 'Use selected outputs' $button).Current.IsEnabled -and
                !(Find-Element 'Compare outputs' $button).Current.IsEnabled
        }
        $saved = Save-OpenTerminalText 'Save selected Open Terminal outputs' 'open-terminal-outputs.txt'
        Click 'Use selected outputs'
        $null = Wait-Until 'only the checked copy is present in the editable draft' {
            $draft = Read-AnalysisField 'OpenRouter request preview'
            $draft.Contains('second reading[0]') -and !$draft.Contains('first') -and !$draft.Contains('private-') -and
                (Find-Element 'Review OpenRouter request' $button) -and !(Find-Element 'Send reviewed request' $button)
        }
        Assert-OpenTerminalSave $saved (Read-AnalysisField 'OpenRouter request preview')
        return
    }
    Click 'Compare outputs'
    $null = Wait-Until 'changes are computed from the reviewed copies alone' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('- 4: first reading') -and $labels.Contains('+ 4: second reading') -and
            !$labels.Contains('common-row') -and !$labels.Contains('private-') -and
            (Find-Element 'Use changes' $button).Current.IsEnabled -and !(Find-Element 'Use kept outputs' $button)
    }
    $query = 'Filter Open Terminal comparison'
    Set-Field $query 'common-row'
    $null = Wait-Until 'unapplied filter hides stale changes and prevents staging' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('Apply the filter to compare these lines.') -and
            !$labels.Contains('first reading') -and !(Find-Element 'Use changes' $button).Current.IsEnabled -and
            !(Find-Element ('Save Open Terminal differences' + [char]0x2026) $button).Current.IsEnabled -and
            !(Find-Element ('Save selected Open Terminal outputs' + [char]0x2026) $button)
    }
    Click 'Apply output filter'
    $null = Wait-Until 'identical matching lines cannot be staged' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('No differences among matching lines.') -and
            !(Find-Element 'Use changes' $button).Current.IsEnabled -and
            (Find-Element ('Save Open Terminal differences' + [char]0x2026) $button).Current.IsEnabled
    }
    Set-Field $query 'same-last-row'
    Click 'Apply output filter'
    $null = Wait-Until 'a timestamp-only change is visible before ignoring clocks' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('10:42:00Z') -and $labels.Contains('01:42:00-07:00') -and
            (Find-Element 'Use changes' $button).Current.IsEnabled
    }
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $null = Wait-Until 'a change only in the clock no longer enables staging' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('Matching lines agree when timestamps are ignored.') -and
            !(Find-Element 'Use changes' $button).Current.IsEnabled
    }
    Click 'Clear output filter'
    $null = Wait-Until 'clearing restores all differences' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('discarded first') -and $labels.Contains('discarded second') -and
            !$labels.Contains('same-last-row') -and $labels.Contains('Leading timestamps ignored') -and
            (Find-Element 'Use changes' $button).Current.IsEnabled
    }
    Click 'Swap Open Terminal comparison sides'
    $null = Wait-Until 'reversing the comparison keeps clock matching enabled' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('- 4: second reading') -and $labels.Contains('+ 4: first reading') -and
            !$labels.Contains('same-last-row') -and $labels.Contains('Leading timestamps ignored')
    }
    Click 'Back'
    Click 'Move kept output 2 up'
    $null = Wait-Until 'both copies survive and the baseline changed' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('common-row') -and $labels.Contains('second reading') -and
            $labels.IndexOf('second reading') -lt $labels.IndexOf('first reading')
    }
    Click 'Back'
    [IO.File]::WriteAllText((Join-Path $State 'third'), '')
    Click 'Read output for command 3'
    $null = Wait-Until 'third run loaded' { (Read-AnalysisField $preview) -eq 'private-original' }
    Set-Field $preview 'excluded reading[0]'
    Click 'Keep and browse'
    Click 'Review kept outputs'
    $null = Wait-CheckBox 'Include kept output 3' On
    $null = Wait-Until 'a comparison requires exactly two outputs' {
        !(Find-Element 'Compare outputs' $button).Current.IsEnabled
    }
    Click 'Clear output selection'
    $null = Wait-Until 'empty selection cannot be staged' {
        (Find-Element 'Select all kept outputs' $button) -and !(Find-Element 'Use selected outputs' $button).Current.IsEnabled -and
            !(Find-Element ('Save selected Open Terminal outputs' + [char]0x2026) $button).Current.IsEnabled
    }
    Click 'Select all kept outputs'
    (Wait-CheckBox 'Include kept output 3' On).Toggle()
    $null = Wait-CheckBox 'Include kept output 3' Off
    Click 'Move kept output 3 up'
    $null = Wait-CheckBox 'Include kept output 2' Off
    $null = Wait-CheckBox 'Include kept output 3' On
    $null = Wait-Until 'the excluded copy is between both selected outputs' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('2 of 3 selected') -and $labels.Contains('excluded reading') -and
            $labels.IndexOf('second reading') -lt $labels.IndexOf('excluded reading') -and
            $labels.IndexOf('excluded reading') -lt $labels.IndexOf('first reading')
    }
    Click 'Compare outputs'
    $null = Wait-Until 'comparison uses only selected outputs in their new order' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('- 4: second reading') -and $labels.Contains('+ 4: first reading') -and
            $labels.Contains('output 1') -and $labels.Contains('output 3') -and !$labels.Contains('excluded')
    }
    Click 'Back'
    $null = Wait-CheckBox 'Include kept output 2' Off
    Click 'Compare outputs'
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $null = Wait-Until 'second comparison ignores the leading clocks' {
        ((Get-NativeTextLabels) -join ' ').Contains('Leading timestamps ignored')
    }
    Set-Field $query 'ReAdInG[0]'
    Click 'Apply output filter'
    $null = Wait-Until 'literal comparison ignores case, keeps original numbers and excludes unrelated changes' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('Matching lines only') -and $labels.Contains('1 before') -and $labels.Contains('1 after') -and
            $labels.Contains('- 4: second reading[0]') -and $labels.Contains('+ 4: first reading[0]') -and
            !$labels.Contains('discarded') -and (Find-Element 'Use changes' $button).Current.IsEnabled
    }
    Click 'Swap Open Terminal comparison sides'
    $null = Wait-Until 'filtered comparison reverses and keeps the original output labels' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('output 3') -and $labels.Contains('Matching lines only') -and
            $labels.Contains('- 4: first reading[0]') -and $labels.Contains('+ 4: second reading[0]') -and
            !$labels.Contains('discarded') -and $labels.Contains('Leading timestamps ignored')
    }
    $saved = Save-OpenTerminalText 'Save Open Terminal differences' 'open-terminal-differences.txt'
    Click 'Use changes'
    $draft = Wait-Until 'only reviewed changes reach the editable draft' {
        $text = Read-AnalysisField 'OpenRouter request preview'
        if ($text.StartsWith('Open Terminal comparison') -and $text.Contains('Matching lines only') -and
            $text.Contains('output 3') -and $text.Contains('+ output 1') -and
            $text.Contains('Leading timestamps ignored') -and $text.Contains('- 4: first reading') -and
            $text.Contains('+ 4: second reading') -and (Find-Element 'Review OpenRouter request' $button) -and
            !(Find-Element 'Send reviewed request' $button)) { $text }
    }
    Assert-OpenTerminalSave $saved $draft
    foreach ($omitted in 'private-', 'excluded', 'common-row', 'same-last-row', 'discarded', 'ReAdInG[0]', 'session-123', 'terminal-only-key', 'router-only-key') {
        if ($draft.Contains($omitted)) { throw "Unexpected evidence in comparison ($omitted)" }
    }
} finally {
    Close-FixtureApp $app
}
