param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$ask = 'Question or context (optional)'
$preview = 'OpenRouter request preview'
$command = 'Explain visible pane with OpenRouter'
$store = Join-Path $env:W11TERM_DATA_DIR 'analysis-questions.dpapi'
$name = 'CPU triage'
$body = 'Which process is consuming CPU?'
$arguments = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32')
function Open-Analysis {
    Press-Key 0x76
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
}
function Field-Equals([string]$Label, [string]$Text) {
    $field = Find-Element $Label $edit
    $field -and $field.GetCurrentPattern($value).Current.Value -ceq $Text
}
$app = Start-Process -FilePath $Gui -ArgumentList $arguments -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Open-Analysis
    Set-Field $ask 'private-draft-seed'
    Set-Field $preview 'private-evidence'
    Click 'Reuse a question'
    Click 'Pin current question'
    $null = Wait-Until 'pin seeded with the draft and an explanation for disabled save' {
        (Field-Equals 'Pinned question text' 'private-draft-seed') -and
            (Find-Element 'Enter a single-line name of up to 96 characters.') -and
            !(Find-Element 'Save pinned question' $button).Current.IsEnabled
    }
    Click 'Cancel'
    Click 'Pin current question'
    if (Test-Path $store) { throw 'Cancelling a pin saved it' }
    Set-Field 'Pinned question name' $name
    Set-Field 'Pinned question text' $body
    Click 'Save pinned question'
    $null = Wait-Until 'pin was saved' { Find-Element 'Pinned question saved on this PC' }
    Click 'Back to analysis'
    $null = Wait-Until 'pinning kept both original fields' {
        (Field-Equals $ask 'private-draft-seed') -and (Field-Equals $preview 'private-evidence')
    }
    $disk = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($store))
    if ($disk.Contains($name) -or $disk.Contains($body)) { throw 'Pin stored as plain text' }
} finally { Close-FixtureApp $app }

$app = Start-Process -FilePath $Gui -ArgumentList $arguments -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'reopen.log')
try {
    $window = Wait-AnalysisWindow
    Open-Analysis
    Click 'Reuse a question'
    Set-Field 'Search questions' 'triage'
    Click "Preview question $body"
    Click 'Edit pinned question'
    $null = Wait-Until 'edited pin survived restart' {
        (Field-Equals 'Pinned question name' $name) -and (Field-Equals 'Pinned question text' $body)
    }
    $updated = 'Why is the CPU idle?'
    Set-Field 'Pinned question name' 'Idle time'
    Set-Field 'Pinned question text' $updated
    Click 'Save pinned question'
    Click "Preview question $updated"
    Click 'Use question'
    $null = Wait-Until 'question was inserted without sending it' {
        (Field-Equals $ask $updated) -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Reuse a question'
    Click 'Edit pinned question'
    $remove = 'Remove pin' + [char]0x2026
    Click $remove
    Click 'Keep pin'
    Click $remove
    Click 'Remove pin'
    $null = Wait-Until 'unpin left the picker empty' {
        (Find-Element 'Question unpinned') -and (Find-Element 'No pinned or submitted questions yet')
    }
    Click 'Back to analysis'
    $null = Wait-Until 'unpin preserved the unsent draft' { Field-Equals $ask $updated }
    if (Test-Path (Join-Path $env:W11TERM_DATA_DIR 'openrouter-analyses.dpapi')) {
        throw 'Pinning or reusing a question created a saved conversation'
    }
} finally { Close-FixtureApp $app }
