[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
[IO.File]::WriteAllText($profiles, '{"startup_profile":"Startup shell","profiles":{"Startup shell":{"backend":"local","executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}}}')
$path = Join-Path $State 'private.w11diff'
$pair = @{
    format = 'w11term-pane-comparison'; version = 1
    before = @{ label = 'private-host-one'; text = "hidden`none`ntwo`nold value`nthree`nfour`nomitted" }
    after = @{ label = 'private-host-two'; text = "hidden`none`ntwo`nnew value`nthree`nfour`nomitted" }
    command_exit_codes = @(0, 1)
    command_durations_ms = @(100, 175)
}
[IO.File]::WriteAllText($path, ($pair | ConvertTo-Json))
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$analyze = 'Analyze' + [char]0x2026
$dot = [char]0xb7
$timing = "Elapsed $dot 100 ms $([char]0x2192) 175 ms $dot 75 ms slower"
$launch = @('--profiles', ('"' + $profiles + '"'), '--open-file-comparison', ('"' + $path + '"'))
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'saved comparison opens in a standalone window' {
        (Find-Element 'private-host-one') -and (Find-Element 'Exit code changed from 0 to 1.')
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'A startup shell opened' }
    Set-Field 'Filter changed lines' 'unmatched'
    $null = Wait-Until 'a filter miss offers no other evidence' {
        (Find-Element 'No matching changed lines') -and !(Find-Element $analyze $button)
    }
    Set-Field 'Filter changed lines' 'VALUE'
    Click 'Show context'
    Click 'Next change'
    $null = Wait-Until 'select the second side' { Find-Element "2 of 2 $dot Added line 4" }
    [IO.File]::WriteAllText($path, 'archive replaced on disk')
    Click $analyze
    $copy = Read-AnalysisField 'Diagnostic text preview'
    if (!$copy.Contains('Command output comparison') -or !$copy.Contains($timing) -or
        !$copy.Contains('Exit code changed from 0 to 1.') -or !$copy.Contains('Added line 4 with context') -or
        !$copy.Contains("$([char]0x25b6) 4 $dot new value [LF]") -or !$copy.Contains("2 $dot one") -or
        !$copy.Contains("6 $dot four") -or $copy -cmatch 'hidden|omitted|old value|private|archive replaced|VALUE') {
        throw "Unexpected comparison text '$copy'"
    }
    Set-Field 'Diagnostic text preview' 'edited comparison'
    Click 'Use as evidence'
    $draft = Read-AnalysisField 'OpenRouter request preview'
    if (!$draft.EndsWith('edited comparison') -or $draft.Contains('new value') -or $draft.Contains($timing) -or
        (Find-Element 'Send reviewed request' $button) -or (Control @('list')).sessions.Count -ne 0) {
        throw 'Expected only the edited evidence in a draft with no terminal'
    }
    Click 'Go back in active view'
    $null = Wait-Until 'Back restores the captured archive after it changed on disk' {
        (Find-Element "2 of 2 $dot Added line 4") -and (Read-AnalysisField 'Filter changed lines') -ceq 'VALUE'
    }
    Click 'Previous change'
    $null = Wait-Until 'the reopened comparison still navigates' { Find-Element "1 of 2 $dot Removed line 4" }
    Click $analyze
    Click ('Add to first question' + [char]0x2026)
    $before = Read-AnalysisField 'Diagnostic text preview'
    if (!$before.Contains('Removed line 4 with context') -or !$before.Contains('old value') -or !$before.Contains($timing) -or
        $before -cmatch 'new value|private-host|archive replaced|VALUE') {
        throw "Unexpected text from the previous change '$before'"
    }
    Click 'Go back in active view'
    $null = Wait-Until 'Back from the editable copy returns to the first side' {
        (Find-Element "1 of 2 $dot Removed line 4") -and (Find-Element $analyze $button)
    }
    Click 'Close comparison'
    $null = Wait-Until 'closing the comparison keeps the editable copy' {
        (Read-AnalysisField 'Diagnostic text preview') -ceq $before
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Back started a shell' }
} finally {
    Close-FixtureApp $app
}

# A slowdown alone is useful evidence. Neither the shared output nor the
# account labels should enter the preview, even with no rows to cite.
$pair.command_exit_codes = @(0, 0)
$pair.before.text = 'private shared output'
$pair.after.text = $pair.before.text
[IO.File]::WriteAllText($path, ($pair | ConvertTo-Json))
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'timing-only.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'timing-only analysis is available' {
        (Find-Element $timing) -and (Find-Element $analyze $button).Current.IsEnabled
    }
    Click $analyze
    $copy = Read-AnalysisField 'Diagnostic text preview'
    if (!$copy.Contains($timing) -or !$copy.Contains('No output changes.') -or
        $copy -match 'private|shared output|\.w11diff|line \d') {
        throw "Unexpected timing-only evidence '$copy'"
    }
    Click 'Use as evidence'
    $draft = Read-AnalysisField 'OpenRouter request preview'
    if (!$draft.Contains($timing) -or $draft -match 'private|shared output|\.w11diff' -or
        (Find-Element 'Send reviewed request' $button) -or (Control @('list')).sessions.Count -ne 0) {
        throw 'Expected only the timing change in an unsent draft'
    }
} finally {
    Close-FixtureApp $app
}
