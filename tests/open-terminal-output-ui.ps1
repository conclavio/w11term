param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$base = "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/lab/"
$preview = 'Open Terminal output preview'
$draft = 'OpenRouter request preview'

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
    Set-Field 'Open Terminal session ID' 'session-123'
    Set-MaskedKey 'Open Terminal API key' 'terminal-only-key'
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
    Set-Field $filter 'PRVTCMD COMPLETED'
    $null = Wait-Until 'status excludes the running command' {
        (Find-Element 'Read output for command 29' $button) -and (Find-Element $row $button) -and
        !(Find-Element 'Read output for command 28' $button)
    }
    Set-Field $filter 'PRVTCMD COMPLETED EXIT 0'
    $null = Wait-Until 'only the successful private command awaits explicit selection' {
        (Find-Element $row $button) -and !(Find-Element 'Read output for command 29' $button) -and
        !(Find-Element 'Read output for command 28' $button) -and
        !(Find-Element 'Read output for command 1' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'read'), '')
    Click $row
    $null = Wait-Until 'only stdout and stderr appear in wire order' {
        (Read-AnalysisField $preview) -ceq 'original sample'
    }
    Set-Field $preview 'edited evidence'
    Click 'Use as evidence'
    $capture = Wait-Until 'a labeled, editable draft awaits review' {
        $text = Read-AnalysisField $draft
        $review = Find-Element 'Review OpenRouter request' $button
        if ($text -clike 'Open Terminal*exit 0*' -and $text.Contains('edited evidence') -and
            $review -and $review.Current.IsEnabled -and !(Find-Element $preview $edit) -and
            !(Find-Element 'Reviewed input') -and !(Find-Element 'Send reviewed request' $button)) {
            $text
        }
    }
    foreach ($omitted in 'original sample','private-command','process-1','/private/log-file','fixture-check','PRVTCMD',
             'router-only-key','terminal-only-key','session-123','127.0.0.1','/lab/') {
        if ($capture.Contains($omitted)) { throw 'Unselected command, metadata or unedited output leaked into the draft' }
    }
} finally {
    Close-FixtureApp $app
}
