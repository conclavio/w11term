[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$peer = [IO.File]::ReadAllText((Join-Path $State 'peer-root'))
$drop = Join-Path $peer 'drop-shell-before-ready'
$initial = Join-Path $peer 'keep-first-connection'
$button = [System.Windows.Automation.ControlType]::Button

function Get-RemotePane { (Control @('list')).sessions | Where-Object id -eq $remote }
function Wait-Retry([int]$Number) {
    Wait-Until "SSH waits before retry $Number" {
        $pane = Get-RemotePane
        if ($pane.ssh_retry_token -and $pane.ssh_connection.phase -ceq 'reconnecting' -and $pane.ssh_connection.attempt -eq $Number) {
            $pane
        }
    }
}
function Wait-RetryAccepted([uint64]$Token) {
    $null = Wait-Until "retry token $Token is retired by request" {
        $records = (Control @('events','--pane',"$remote")).journal.events
        $records | Where-Object { $_.kind -ceq 'ssh-retry-wait' -and $_.data.retry_token -eq $Token -and $_.data.requested -and !$_.data.pending }
    }
}

function Assert-Search([string]$Expected) {
    Wait-Focus $local
    $null = Wait-Until 'the search box keeps focus in the original PowerShell window' {
        $editor.Current.HasKeyboardFocus -and $query.Current.Value -ceq $Expected
    }
}

function Wait-Reconnected([uint64]$Previous, [string]$Expected) {
    $pane = Wait-Until 'a fresh generation in the same remote tab' {
        $p = Get-RemotePane
        if ($p.ssh_connection.phase -ceq 'connected' -and $p.connection_generation -gt $Previous) { $p }
    }
    if ($pane.tab_id -ne $ssh.tab_id -or $pane.window_id -ne $ssh.window_id) {
        throw 'Recovery moved the remote shell'
    }
    $null = Wait-Until 'the status updates and recovery buttons disappear' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('SSH connected') -and
            !(Find-Element $retry $button) -and !(Find-Element $restart $button)
    }
    Assert-Search $Expected
    $pane.connection_generation
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $local = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','20','PS ')
    $remote = (Control @('open','--profile','palette-ssh','--new-window')).pane
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','20')
    $ssh = Get-RemotePane
    if (@((Control @('list-windows')).windows).Count -ne 2) { throw 'Missing sibling window' }
    $null = Control @('send-text','--pane',"$remote",'--no-paste','picker-marker/')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','picker-marker/')
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $retry = "Retry SSH pane $remote now"
    $restart = "Reconnect SSH pane $remote"
    $editor = Open-PanePicker 'ssh:all'
    $query = $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $query.SetValue('ssh:all palette-ssh')
    $null = Wait-Until 'one connected pane in the other window' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('SSH connected') -and $rows[0].Contains('Window')
    }
    Assert-Search 'ssh:all palette-ssh'
    [IO.File]::WriteAllText($drop,'')
    [IO.File]::Delete($initial)
    # Leave the search open through multiple token changes. The fourth
    # delay is long enough to inspect the exact token before invoking it.
    $pending = Wait-Retry 4
    $action = Wait-Until 'retry on the waiting sibling' { Find-Element $retry $button -Visible }
    [IO.File]::Delete($drop)
    Invoke-Button $action
    Wait-RetryAccepted $pending.ssh_retry_token
    $generation = Wait-Reconnected $ssh.connection_generation 'ssh:all palette-ssh'
    $query.SetValue('ssh:restored palette-ssh')
    $null = Wait-Until 'all failed retries count as a single resolved interruption' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Recovered in ') -and $rows[0].Contains('1 disconnect')
    }
    $query.SetValue('ssh:down palette-ssh')
    $null = Wait-Until 'a recovered pane no longer appears as down' { @(Get-PickerRows).Count -eq 0 }
    $historyQuery = 'ssh:interruptions palette-ssh'
    $query.SetValue($historyQuery)
    $null = Wait-Until 'recovered pane appears in history' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Recovered in ')
    }

    $null = Control @('disconnect-ssh-shell','--pane',"$remote",'--connection-generation',"$generation")
    Invoke-Button (Wait-Until 'history updates in place with a second disconnect and restart action' {
        $rows = @(Get-PickerRows)
        if ($rows.Count -eq 1 -and $rows[0].Contains('Down since ') -and $rows[0].Contains('2 disconnects')) {
            Find-Element $restart $button -Visible
        }
    })
    $null = Wait-Reconnected $generation $historyQuery
    $null = Wait-Until 'recovery replaces the open interruption in the same search' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Recovered in ') -and $rows[0].Contains('2 disconnects')
    }
    $history = Join-Path $State 'recovered.txt'
    $null = Control @('save-text','--pane',"$remote",$history)
    if (![IO.File]::ReadAllText($history).Contains('picker-marker/')) { throw 'Lost SSH scrollback' }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
