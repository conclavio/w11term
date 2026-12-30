[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$preview = 'Preview text' + [char]0x2026
$full = 'Review full text in analysis' + [char]0x2026
$excerpt = 'Review displayed lines in analysis' + [char]0x2026
$copy = 'Diagnostic text preview'
$snow = [char]0x96ea

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh')
    $remote = $ssh.id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','src/trace.rs')
    $generation = ((Control @('list')).sessions | Where-Object id -eq $remote).connection_generation
    Run-Palette 'Open files here'
    Click 'private-log.txt'
    Invoke-SftpEntryAction $preview
    $null = Wait-Until 'whole file available for review' {
        (Find-Element $full $button -Visible) -and (Find-Element 'File contents')
    }
    Set-Field 'Find in preview' 'no matches'
    $null = Wait-Until 'failed Find does not offer the entire file' {
        (Find-Element 'No matching lines') -and !(Find-Element $full $button) -and !(Find-Element $excerpt $button)
    }
    Set-Field 'Find in preview' ':4'
    $null = Wait-Until 'line four without the whole file action' {
        (Find-Element 'Source line 4') -and (Find-Element $excerpt $button -Visible) -and !(Find-Element $full $button)
    }
    Click $excerpt
    $expected = "first`rsecond`rwarning $snow`rthird`rfourth"
    $captured = Read-AnalysisField $copy
    if ($captured -cne $expected -or (Find-Element 'Include the command') -or
        (Find-Element 'Refresh command output' $button) -or (Find-Element 'Send reviewed request' $button)) {
        throw "Unexpected SFTP capture or remote controls '$captured'"
    }
    Set-Field $copy "warning $snow"
    Click 'Use as evidence'
    $draft = Read-AnalysisField 'OpenRouter request preview'
    if (!$draft.StartsWith('Local diagnostic text') -or !$draft.EndsWith("warning $snow") -or
        $draft -match 'hidden|first|second|third|fourth|private-log|shell directory|palette-ssh|127\.0\.0\.1' -or
        (Find-Element 'Send reviewed request' $button)) {
        throw "Only the edited copy may reach the draft, got '$draft'"
    }
    Click 'Go back in active view'
    Wait-Focus $remote
    $null = Wait-Until 'Back restores the exact line and search in the first file' {
        (Find-Element 'Source line 4') -and (Read-AnalysisField 'Find in preview') -ceq ':4'
    }
    Click 'Close preview'
    $null = Wait-Until 'first preview closed' { !(Find-Element 'Close preview' $button) -and (Find-Element 'Close files' $button) }
    Click 'second-reading.txt'
    Invoke-SftpEntryAction $preview
    Click $full
    $attach = 'Add to first question' + [char]0x2026
    $new = 'New analysis' + [char]0x2026
    $null = Wait-Until 'choose a new analysis or keep the first question' {
        (Find-Element $new $button -Visible) -and (Find-Element $attach $button -Visible)
    }
    Click 'Cancel'
    Click $full
    $null = Wait-Until 'choose again' { Find-Element $attach $button }
    Set-Field 'Find in preview' ':2'
    $null = Wait-Until 'a new Find retires the previous destination' {
        (Find-Element $excerpt $button) -and !(Find-Element $attach $button)
    }
    Click $excerpt
    Click $attach
    if ((Read-AnalysisField $copy) -cne "before`rsecond sample`rafter`rend") {
        throw 'The wrong excerpt was opened for the first question'
    }
    Set-Field $copy 'edited reading'
    Click 'Use as evidence'
    $null = Wait-Until 'only the edited reading is staged for the first question' {
        $attached = Read-AnalysisField 'OpenRouter request preview'
        (Find-Element 'Remove diagnostic text' $button) -and $attached.EndsWith('edited reading') -and
            $attached -notmatch 'sample|private|before|after|second-reading' -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove diagnostic text'
    $null = Wait-Until 'the original evidence survives adding and removing the second file' {
        (Read-AnalysisField 'OpenRouter request preview') -ceq $draft
    }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $null = Wait-Until 'reselecting the SSH pane restores the second file' {
        (Find-Element 'Source line 2') -and (Read-AnalysisField 'Find in preview') -ceq ':2' -and !(Find-Element $attach $button)
    }
    Set-Field 'Find in preview' ':3'
    $null = Wait-Until 'the restored preview responds to a new search' { Find-Element 'Source line 3' }
    $stillConnected = (Control @('list')).sessions | Where-Object id -eq $remote
    if ($stillConnected.connection_generation -ne $generation) { throw 'Analysis changed the SSH connection' }
} finally {
    Close-FixtureApp $app
}
