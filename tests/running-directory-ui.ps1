[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$folder = 'Open running command directory in Files'
$search = 'Search running commands'
$fuzzy = 'Fuzzy running command search'
$query = 'duration:>=0ms bld ^test@'
$back = 'Go back in active view'

function Click-RunningTool([string]$Label) {
    Invoke-Button (Wait-Until "enabled button '$Label'" {
        $item = Find-Element $Label $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Assert-RunningSearch {
    $field = Wait-PickerEditor $search 'restore the search that opened Files'
    if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $query) {
        throw 'Back lost the running command query'
    }
    $null = Wait-CheckBox $fuzzy On
    Wait-Focus $local
}
function Open-RunningFolder {
    Click-RunningTool $folder
    Wait-Focus $remote
    $null = Wait-Until 'the SSH folder at command start, even after OSC 7 changed it' {
        (Find-Element '/srv/Project One') -and (Find-Element 'build.txt' $button) -and !(Find-Element $search)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $manifest = Get-ControlManifestPath $app.Id
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath $manifest }
    $remote = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','build-started')
    $dot = [char]0xb7
    Run-Palette "New tab with Palette PowerShell $dot Local"
    $local = Wait-Until 'new PowerShell pane' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    Run-Palette ('Find running commands' + [char]0x2026)
    $field = Wait-PickerEditor $search 'open the running command picker'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($query)
    Press-Key 0x75 # F6
    $null = Wait-CheckBox $fuzzy On
    Click-RunningTool 'Show recent command output'
    $null = Wait-Until 'preview of the original build' { Find-Element 'Hide recent command output' }
    Open-RunningFolder
    Click-RunningTool 'reports/'
    Click-RunningTool 'Open folder'
    $null = Wait-Until 'the nested report' { Find-Element 'done.txt' $button }
    Click-RunningTool $back
    $null = Wait-Until 'Back first returns to the command directory' { Find-Element 'build.txt' $button }
    Click-RunningTool $back
    Assert-RunningSearch
    $null = Wait-Until 'Back restores the original preview' {
        (Find-Element 'Hide recent command output' $button) -and (Find-Element $folder $button)
    }

    Open-RunningFolder
    $wire = [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $State 'replacement.vt')))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$wire)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','replacement-started')
    Click-RunningTool $back
    Assert-RunningSearch
    $null = Wait-Until 'the replacement has no inherited preview or trusted working directory' {
        (Find-Element 'Show recent command output' $button) -and !(Find-Element $folder $button) -and
            !(Find-Element 'Open shell in running command directory' $button) -and
            !(Find-Element 'Hide recent command output' $button)
    }
    Press-Key 0x1b
    $null = Wait-Until 'Escape closes the restored picker' { !(Find-Element $search) }
    Wait-Focus $local
} finally {
    Close-FixtureApp $app
}
