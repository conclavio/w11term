param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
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
        Set-Field $preview "common-row`r$step reading`rsame-last-row"
        Click 'Keep and browse'
        $null = Wait-Until "run $n kept" {
            $item = Find-Element "Read output for command $n" $button
            $item -and !$item.Current.IsEnabled
        }
    }
    Click 'Review kept outputs'
    Click 'Compare outputs'
    $null = Wait-Until 'changes are computed from the reviewed copies alone' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('- 4: first reading') -and $labels.Contains('+ 4: second reading') -and
            !$labels.Contains('common-row') -and !$labels.Contains('private-') -and
            (Find-Element 'Use changes' $button).Current.IsEnabled -and !(Find-Element 'Use kept outputs' $button)
    }
    Click 'Back'
    Click 'Move kept output 2 up'
    $null = Wait-Until 'both copies survive and the baseline changed' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('common-row') -and $labels.Contains('second reading') -and
            $labels.IndexOf('second reading') -lt $labels.IndexOf('first reading')
    }
    Click 'Compare outputs'
    $null = Wait-Until 'comparison follows the new order' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('- 4: second reading') -and $labels.Contains('+ 4: first reading')
    }
    Click 'Use changes'
    $draft = Wait-Until 'only reviewed changes reach the editable draft' {
        $text = Read-AnalysisField 'OpenRouter request preview'
        if ($text.StartsWith('Open Terminal comparison') -and $text.Contains('- 4: second reading') -and
            $text.Contains('+ 4: first reading') -and (Find-Element 'Review OpenRouter request' $button) -and
            !(Find-Element 'Send reviewed request' $button)) { $text }
    }
    foreach ($omitted in 'private-', 'common-row', 'same-last-row', 'session-123', 'terminal-only-key', 'router-only-key') {
        if ($draft.Contains($omitted)) { throw "Unexpected evidence in comparison ($omitted)" }
    }
} finally {
    Close-FixtureApp $app
}
