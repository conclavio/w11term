[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"keyboard_hints":"F8"}}')
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$textPattern = [System.Windows.Automation.TextPattern]::Pattern

function Select-Diagnostic {
    Press-Key 0x77 # F8
    $null = Wait-Until 'keyboard hints' { (Get-NativeTextLabels) -like 'Type a hint label*' }
    Press-Key 0x41 # label a
    $null = Wait-Until 'preview and log actions on the reported path' {
        (Get-NativeTextLabels) -like 'Enter copy*R reveal in SFTP*P preview text*L open log at line 11*src/trace.rs'
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','src/trace.rs')
    $null = Wait-Until 'measured viewport with the diagnostic' {
        $grid = Control @('get-text','--pane',"$($pane.id)")
        ($grid.cols -ne 80 -or $grid.rows -ne 24) -and $grid.text.Contains('src/trace.rs')
    }
    $pane = (Control @('list')).sessions[0]
    Select-Diagnostic
    Press-Key 0x50 # P
    $null = Wait-Until 'highlight line eleven with surrounding source' {
        (Find-Element 'Source line 11') -and
            (Find-Element 'fn at_diagnostic() {}').Current.AutomationId -eq 'sftp-preview-match-line' -and
            (Find-Element 'fn later() {}') -and (Find-Element 'Show full file' $button)
    }
    Invoke-Button (Find-Element 'Show full file' $button)
    $null = Wait-Until 'preview the source and offer editing' {
        $field = Find-Element 'File contents'
        if (!$field -or $field.Current.AutomationId -ne 'sftp-preview-text') { return }
        $text = $field.GetCurrentPattern($textPattern).DocumentRange.GetText(-1)
        $text.Contains('fn at_diagnostic() {}') -and $text.Contains('fn later() {}') -and (Find-Element 'Edit' $button).Current.IsEnabled
    }
    Invoke-Button (Find-Element 'Back to source line' $button)
    $null = Wait-Until 'return to the same source line' { Find-Element 'Source line 11' }
    Invoke-Button (Find-Element 'Close preview' $button)
    $null = Wait-Until 'leave the source visible in its SFTP folder' { Find-Element 'trace.rs' $button }
    $current = (Control @('list')).sessions | Where-Object id -eq $pane.id
    if (!$current.active -or $current.connection_generation -ne $pane.connection_generation) {
        throw 'Preview replaced the selected SSH connection'
    }
} finally {
    Close-FixtureApp $app
}
