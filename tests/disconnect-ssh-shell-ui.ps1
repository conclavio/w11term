[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$settings = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
$settings.shortcuts | Add-Member -NotePropertyName find_ssh_connections -NotePropertyValue 'F13'
$settings.shortcuts | Add-Member -NotePropertyName find_offline_ssh -NotePropertyValue 'F14'
$settings | Add-Member -NotePropertyName interaction -NotePropertyValue @{tabSidebar=$true; restoreWindowOnTabSwitch=$false} -Force
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($settings | ConvertTo-Json -Depth 8))
$action = 'Disconnect SSH shell' + [char]0x2026
$buttonType = [System.Windows.Automation.ControlType]::Button

function Get-RemotePane { (Control @('list')).sessions | Where-Object id -eq $remote }
function Wait-SidebarStatus([string]$Row, [string]$Expected) {
    $null = Wait-Until "$Row reports '$Expected'" {
        $item = Find-Element $Row $buttonType -Visible
        $item -and $item.Current.ItemStatus -ceq $Expected
    }
}
function Pick([string]$Query, [int]$Pane) {
    Picker-Query $Query
    Press-Key 13
    Wait-Focus $Pane
}
function Wait-Ready([uint64]$Previous = 0) {
    $pane = Wait-Until 'a ready SSH shell in the original pane' {
        $p = Get-RemotePane
        if ($p.ssh_connection.phase -ceq 'connected' -and $p.connection_generation -gt $Previous) { $p }
    }
    if ($pane.tab_id -ne $tabId) { throw 'Restart changed the original tab' }
    $pane.connection_generation
}
function Wait-Disconnected([uint64]$Generation) {
    $ended = Control @('wait-ssh-disconnected','--pane',"$remote",'--connection-generation',"$Generation",'--timeout','10')
    if ($ended.pane -ne $remote -or $ended.ssh_connection.phase -cne 'disconnected' -or
        $null -ne $ended.current_connection_generation) { throw 'The SSH shell did not leave its previous generation' }
    $pane = Wait-Until 'the original SSH pane became restartable' {
        $p = Get-RemotePane
        if ($p.ssh_connection.phase -ceq 'disconnected' -and $p.restart_token) { $p }
    }
    if ($pane.tab_id -ne $tabId -or $pane.connection_generation -ne $Generation -or $pane.ssh_attempt_token) {
        throw 'Disconnect changed the original pane or started another attempt'
    }
    $records = (Control @('events','--pane',"$remote")).journal.events
    $matching = @($records | Where-Object { $_.kind -ceq 'ssh-disconnect-requested' -and $_.data.connection_generation -eq $Generation })
    if ($matching.Count -ne 1) { throw "Expected one accepted disconnect on generation $Generation" }
}
function Review-Button([string]$Name) {
    Wait-Until "enabled '$Name' in the disconnect dialog" {
        $element = Find-Element $Name $buttonType -Visible
        if ($element -and $element.Current.IsEnabled) { $element }
    }
}
function Close-Review([string]$Button) {
    Invoke-Button (Review-Button $Button)
    $null = Wait-Until 'disconnect dialog to close' { -not (Find-Element 'Disconnect shell' $buttonType -Visible) }
    # WinUI hides the buttons before the Closed event returns keyboard routing.
    $null = Wait-Until 'keyboard routing to return to the SSH pane' {
        $label = 'Terminal ' + [char]0xb7 + ' palette-ssh'
        $doc = Find-Element $label ([System.Windows.Automation.ControlType]::Document)
        $doc -and $doc.Current.AutomationId -ceq "w11term-pane-$remote"
    }
}
function Send-Remote([string]$Marker) {
    $null = Control @('send-text','--pane',"$remote",'--no-paste',$Marker)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15',$Marker)
}
function Request-Disconnect([uint64]$Generation) {
    $reply = Control @('disconnect-ssh-shell','--pane',"$remote",'--connection-generation',"$Generation")
    if (!$reply.accepted -or $reply.pane -ne $remote -or $reply.connection_generation -ne $Generation) {
        throw 'Unexpected disconnect reply'
    }
}
function Reject-Disconnect([int]$Pane, [uint64]$Generation, [string]$ErrorText) {
    $reply = & $Cli --pid $app.Id disconnect-ssh-shell --pane $Pane --connection-generation $Generation | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $reply.ok -or $reply.error -notmatch $ErrorText) {
        throw "Unexpected disconnect result for pane $Pane on generation ${Generation}: $($reply | ConvertTo-Json -Compress)"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = Wait-Until 'original SSH pane' { (Control @('list')).sessions | Where-Object label -eq 'palette-ssh' }
    $remote = $ssh.id
    $tabId = $ssh.tab_id
    $original = Wait-Ready
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern).Resize(1130 * $scale, 520 * $scale)
    $tabRow = "Sidebar tab 1 $([char]0xb7) palette-ssh"
    $sshRow = "Sidebar pane $remote $([char]0xb7) palette-ssh"
    Wait-SidebarStatus $tabRow 'Selected'
    Run-Palette 'Split right with Palette PowerShell'
    $local = Wait-Until 'PowerShell split' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    Pick 'palette-ssh' $remote
    Send-Remote 'saved-history/'

    Invoke-Button (Get-NativeMenuAction 'Tab menu' $action -Submenu 'Panes')
    $null = Review-Button 'Disconnect shell'
    Close-Review 'Cancel'
    Send-Remote 'after-cancel/'
    if ((Get-RemotePane).connection_generation -ne $original) { throw 'Cancelling the review replaced the shell' }

    Run-Palette $action
    Close-Review 'Disconnect shell'
    Wait-Disconnected $original
    Wait-SidebarStatus $tabRow 'Selected, 1 SSH offline'
    Invoke-Button (Wait-Until 'expand the disconnected split' { Find-Element 'Show 2 panes in tab 1' $buttonType -Visible })
    Wait-SidebarStatus $sshRow 'Selected, SSH disconnected'
    Wait-SidebarStatus $tabRow 'Selected'
    $ended = & $Cli --pid $app.Id wait-ssh-connected --pane $remote --timeout 3 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $ended.ok -or $ended.error -notmatch 'SSH pane is disconnected') {
        throw 'The SSH wait did not report the settled disconnect'
    }
    Run-Palette 'Restart exited pane'
    $second = Wait-Ready $original
    Wait-SidebarStatus $sshRow 'Selected'

    Run-Palette $action
    $null = Review-Button 'Disconnect shell'
    Request-Disconnect $second
    Wait-Disconnected $second
    $null = Wait-Until 'the stale review to disable Disconnect' {
        $element = Find-Element 'Disconnect shell' $buttonType -Visible
        $element -and !$element.Current.IsEnabled
    }
    Close-Review 'Cancel'
    Run-Palette 'Restart exited pane'
    $third = Wait-Ready $second

    Pick 'Palette PowerShell' $local
    Reject-Disconnect $remote $original 'changed before disconnect'
    Reject-Disconnect $local 1 'requires a direct SSH shell'
    if ((Get-RemotePane).ssh_connection.phase -cne 'connected') { throw 'A stale request disconnected the replacement shell' }
    Run-Palette 'Show SSH connections    F13' -Enter
    $editor = Wait-PickerEditor 'Find pane' 'show SSH connections'
    $query = $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $null = Wait-Until 'only the active SSH connection appears, excluding PowerShell' {
        $rows = @(Get-PickerRows)
        $query.Current.Value.Trim() -ceq 'ssh:all' -and $rows.Count -eq 1 -and
            $rows[0].Contains('SSH connected') -and $rows[0].Contains('palette-ssh')
    }
    Press-Key 27
    $null = Wait-Until 'dismiss the full connection list' { !(Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)) }
    Wait-Focus $local
    Press-Key 0x7d # F14
    $editor = Wait-PickerEditor 'Find pane' 'show offline SSH panes'
    $query = $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $null = Wait-Until 'a connected pane is absent from the offline search' {
        $query.Current.Value.Trim() -ceq 'ssh:offline' -and @(Get-PickerRows).Count -eq 0
    }
    Request-Disconnect $third
    Wait-Disconnected $third
    $null = Wait-Until 'the dropped pane appears in the open search without retyping' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('SSH disconnected') -and $rows[0].Contains('palette-ssh')
    }
    $query.SetValue('ssh:offline palette-ssh')
    $null = Wait-Until 'narrow the offline search by profile' {
        $query.Current.Value -ceq 'ssh:offline palette-ssh' -and @(Get-PickerRows).Count -eq 1
    }
    $recover = "Reconnect SSH pane $remote"
    Invoke-Button (Wait-Until 'the disconnected split offers a fresh login' {
        Find-Element $recover $buttonType -Visible
    })
    $fourth = Wait-Ready $third
    $null = Wait-Until 'the search stays focused and the recovered pane leaves the offline results' {
        $editor.Current.HasKeyboardFocus -and $query.Current.Value -ceq 'ssh:offline palette-ssh' -and
            @(Get-PickerRows).Count -eq 0 -and !(Find-Element $recover $buttonType)
    }
    Wait-Focus $local
    Request-Disconnect $fourth
    Wait-Disconnected $fourth
    $null = Wait-Until 'a later disconnect offers a new login on the same pane' {
        Find-Element $recover $buttonType -Visible
    }
    Press-Key 27
    $null = Wait-Until 'escape closes SSH search' { !(Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)) }
    Wait-Focus $local
    Wait-SidebarStatus $sshRow 'SSH disconnected'
    Invoke-Button (Wait-Until 'collapse the split from PowerShell' { Find-Element 'Hide 2 panes in tab 1' $buttonType -Visible })
    Wait-SidebarStatus "Sidebar tab 1 $([char]0xb7) Palette PowerShell" 'Selected, 1 SSH offline'
    Wait-Focus $local
    $null = Control @('send-text','--pane',"$local",'--no-paste','Write-Output (''local-'' + ''still-live'')')
    $null = Control @('send-text','--pane',"$local",'--no-paste','--base64','DQ==')
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','local-still-live')
    $output = Join-Path $State 'ssh-history.txt'
    $null = Control @('save-text','--pane',"$remote",$output)
    if (![IO.File]::ReadAllText($output).Contains('saved-history/')) { throw 'Disconnecting and restarting discarded SSH history' }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
