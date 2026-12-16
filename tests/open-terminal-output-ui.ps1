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
            (!$use -or !$use.Current.IsEnabled)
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
    Set-MaskedKey 'Open Terminal API key' 'terminal-only-key'
    # List also supports anonymous access. Wait for the input queue to process
    # the final fixture character before invoking it via another UIA channel.
    $null = Press-FocusedKey 0x09
    $null = Wait-Until 'keyboard focus moved beyond the Open Terminal key' {
        $field = Find-Element 'Open Terminal API key' $edit
        $field -and !$field.Current.HasKeyboardFocus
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
    $null = Wait-Until 'the running snapshot has stdout and stderr in wire order' {
        (Read-AnalysisField $preview) -ceq 'original sample' -and (Find-Element 'running') -and
            (Find-Element 'private-command')
    }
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
    $null = Wait-Until 'replacement uses the latest snapshot for the same command' {
        !(Find-Element 'Use latest output' $button) -and (Find-Element 'private-command') -and
            (Read-AnalysisField $preview) -ceq 'latest sample'
    }
    Set-Field $preview 'final revision'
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
    foreach ($omitted in 'original sample','edited evidence','changed sample','latest sample',
             'private-command','process-1','/private/log-file','fixture-check','PRVTCMD',
             'router-only-key','terminal-only-key','session-123','127.0.0.1','/lab/') {
        if ($capture.Contains($omitted)) { throw 'Unselected command, metadata or unedited output leaked into the draft' }
    }
} finally {
    Close-FixtureApp $app
}
