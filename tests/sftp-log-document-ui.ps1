[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $b = Find-Element $Name $button
        if ($b -and $b.Current.IsEnabled) { $b }
    })
}

function Wait-Log([string]$Marker) {
    $null = Wait-Until "log lines include '$Marker'" {
        $field = Find-Element 'Log lines'
        if ($field -and $field.Current.AutomationId -eq 'sftp-log-lines') {
            $text = $field.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
            $text.Contains($Marker)
        }
    }
}

function Search([string]$Text) {
    $field = Wait-Until 'log query field' { Find-Element 'Find in log snapshot' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Text)
    Click 'Find'
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    Click 'server.log'
    Invoke-SftpEntryAction ('Open full log' + [char]0x2026)
    Wait-Log 'end-of-log'
    $null = Wait-Until 'last page has 10,000 lines' { Find-Element ("Lines 9985" + [char]0x2013 + "10000 of 10000") }
    Search '[redacted]'
    $null = Wait-Until 'whole-file match on first line' { Find-Element 'Match on line 1' }
    Wait-Log 'early marker'
    Click 'Next match'
    $null = Wait-Until 'next match on later page' { Find-Element 'Match on line 9999' }
    Wait-Log 'late marker'
    Click 'Previous match'
    Wait-Log 'early marker'
    Click 'Next page'
    Wait-Log 'heartbeat number 49'
    Click 'Last page'
    Wait-Log 'end-of-log'
    Click 'Close log'
    $null = Wait-Until 'return to file list' { Find-Element 'server.log' $button }
    $current = (Control @('list')).sessions | Where-Object id -eq $pane.id
    if (!$current.active -or $current.connection_generation -ne $pane.connection_generation) {
        throw 'The log viewer changed the selected SSH connection'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
