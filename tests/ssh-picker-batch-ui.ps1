[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$peer = [IO.File]::ReadAllText((Join-Path $State 'peer-root'))
# The login permit ends when the session channel opens, before the shell request.
$gate = Join-Path $peer 'hold-session-open'
$trace = Join-Path $peer 'session-channel-trace'
$button = [System.Windows.Automation.ControlType]::Button

function Wait-Action([string]$Name) {
    Wait-Until "enabled '$Name' in the picker" {
        $item = Find-Element $Name $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"','--cols','105','--rows','36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $local = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','20','PS ')
    $before = @{}
    foreach ($i in 1..6) {
        $arguments = @('open','--profile','palette-ssh')
        if ($i -eq 6) { $arguments += '--new-window' }
        $remote = (Control $arguments).pane
        if ($i -eq 1) { $skip = $remote }
        $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','20')
        $ssh = (Control @('list')).sessions | Where-Object id -eq $remote
        $before["$remote"] = $ssh
        $null = Control @('disconnect-ssh-shell','--pane',"$remote",'--connection-generation',"$($ssh.connection_generation)")
    }
    if (@((Control @('list-windows')).windows).Count -ne 2) { throw 'Missing sibling window' }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $editor = Open-PanePicker 'ssh:offline'
    $query = $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $query.SetValue('ssh:offline')
    $mark = "Select SSH pane $skip for reconnect"
    (Wait-CheckBox $mark Off).Toggle()
    $null = Wait-Action 'Reconnect checked (1)'
    $query.SetValue('ssh:offline palette-ssh')
    $null = Wait-CheckBox $mark Off
    Invoke-Button (Wait-Action 'Check all (6)')
    $null = Wait-Action 'Reconnect checked (6)'
    Invoke-Button (Wait-Action 'Clear checks')
    $null = Wait-CheckBox $mark Off
    Invoke-Button (Wait-Action 'Check all (6)')
    (Wait-CheckBox $mark On).Toggle()
    $connect = Wait-Action 'Reconnect checked (5)'
    [IO.File]::WriteAllText($trace,'')
    $reader = Open-PeerTraceReader $trace
    [IO.File]::WriteAllText($gate,'')
    Invoke-Button $connect
    $null = Wait-Until 'four login slots shared between both windows and one queued' {
        $shells = @((Control @('list')).sessions | Where-Object { $_.id -ne $skip -and $_.id -ne $local })
        $requests = [Text.Encoding]::ASCII.GetString((Read-PeerTrace $reader))
        [regex]::Matches($requests, '(?m)^open ').Count -eq 4 -and
            @($shells | Where-Object { $_.ssh_connection.phase -eq 'reconnecting' }).Count -eq 4 -and
            @($shells | Where-Object { $_.ssh_connection.phase -eq 'queued' }).Count -eq 1
    }
    $null = Wait-Until 'pending counts remain visible in the offline search' {
        $item = Find-Element 'Show last SSH reconnect' $button -Visible
        $item -and $item.Current.HelpText.Contains('1 queued') -and $item.Current.HelpText.Contains('4 connecting')
    }
    [IO.File]::Delete($gate)
    $null = Wait-Until 'only the five selected shells reconnected in their original tabs' {
        $shells = @((Control @('list')).sessions | Where-Object id -ne $local)
        if ($shells.Count -ne 6) { return $false }
        foreach ($shell in $shells) {
            $previous = $before["$($shell.id)"]
            if (!$previous -or $previous.tab_id -ne $shell.tab_id -or $previous.window_id -ne $shell.window_id) { return $false }
            if ($shell.id -eq $skip) {
                if ($shell.connection_generation -ne $previous.connection_generation -or !$shell.restart_token) { return $false }
            } elseif ($shell.ssh_connection.phase -ne 'connected' -or $shell.connection_generation -le $previous.connection_generation) {
                return $false
            }
        }
        $true
    } 25
    $null = Wait-Until 'the remaining single result just has its own reconnect action' {
        $query.Current.Value -ceq 'ssh:offline palette-ssh' -and $editor.Current.HasKeyboardFocus -and
            @(Get-PickerRows).Count -eq 1 -and (Find-Element "Reconnect SSH pane $skip" $button -Visible) -and
            !(Find-Element $mark ([System.Windows.Automation.ControlType]::CheckBox))
    }
    $review = Wait-Until 'current reconnect result in the original filter' {
        $item = Find-Element 'Show last SSH reconnect' $button -Visible
        if ($item -and $item.Current.HelpText.Contains('5 connected')) { $item }
    }
    Invoke-Button $review
    $null = Wait-Until 'the last checked set opens without the unchecked shell' {
        $rows = @(Get-PickerRows)
        $query.Current.Value -ceq 'ssh:batch' -and $rows.Count -eq 5 -and
            @($rows | Where-Object { $_.Contains('SSH connected') }).Count -eq 5 -and
            !(Find-Element "Reconnect SSH pane $skip" $button)
    }
    Invoke-Button (Wait-Action 'Back to previous pane filter')
    $null = Wait-Until 'return to unchanged offline search' {
        $query.Current.Value -ceq 'ssh:offline palette-ssh' -and $editor.Current.HasKeyboardFocus -and
            @(Get-PickerRows).Count -eq 1 -and (Find-Element "Reconnect SSH pane $skip" $button)
    }
    Invoke-Button (Wait-Action 'Close pane picker')
    $null = Wait-Until 'picker closed' { !(Find-Element 'Close pane picker' $button) }
    $editor = Open-PanePicker 'ssh:batch'
    $query = $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $query.SetValue('ssh:batch ssh:offline')
    $null = Wait-Until 'the initially unchecked offline shell is outside the last set' {
        $query.Current.Value -ceq 'ssh:batch ssh:offline' -and @(Get-PickerRows).Count -eq 0
    }
    # A later loss in the other window stays associated with that pane.
    $sibling = (Control @('list')).sessions | Where-Object id -eq $remote
    $null = Control @('disconnect-ssh-shell','--pane',"$remote",'--connection-generation',"$($sibling.connection_generation)")
    $null = Wait-Until 'live status filter in a fresh picker includes only the new loss' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Window') -and
            (Find-Element "Reconnect SSH pane $remote" $button -Visible) -and
            !(Find-Element "Reconnect SSH pane $skip" $button)
    }
    Wait-Focus $local
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    [IO.File]::Delete($gate)
    if ($reader) { $reader.Dispose() }
    Close-FixtureApp $app
}
