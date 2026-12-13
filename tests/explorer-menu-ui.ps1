param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$name = 'File Explorer menu'

# This smoke test only reads the real menu. Write tests use volatile registry
# keys in the Rust suite and simulated button actions in the settings tests.
function Read-MenuStatus {
    $reply = & $Cli explorer-menu status | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$reply.ok -or $reply.result.changed) { throw 'Explorer status failed' }
    $reply.result
}
$before = Read-MenuStatus
$paths = @($before.folder, $before.background, $before.drive) | Where-Object { $_ }
$action = if ($before.installed) { 'Remove menu' }
    elseif (!$paths) { 'Add to File Explorer' }
    elseif (@($paths | Where-Object { $_ -ne $before.executable }).Count) { 'Use this copy' }
    else { 'Repair menu' }

$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    Invoke-NativeMenuAction 'Tab menu' 'Settings'
    $field = Wait-Until 'settings search' { Find-Element 'Search settings' $edit }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('open w11term here')
    $null = Wait-Until 'the Explorer setting starts collapsed' {
        (Get-NativeExpander $name).Current.ExpandCollapseState -eq 'Collapsed' -and
            !(Find-Element $action $button -Visible)
    }
    Set-NativeExpansion $name $true
    $null = Wait-Until 'the Explorer action and running executable match CLI status' {
        (Find-Element $action $button -Visible) -and
            (Find-Element ("This copy " + [char]0xb7 + " " + $before.executable) -Visible)
    }
    Set-NativeExpansion $name $false
    $null = Wait-Until 'collapsing the menu hides registration controls' { !(Find-Element $action $button -Visible) }
    $after = Read-MenuStatus
    if (($before | ConvertTo-Json -Compress) -cne ($after | ConvertTo-Json -Compress)) {
        throw 'Viewing the Explorer settings changed the registration'
    }
} finally {
    Close-FixtureApp $app
}
