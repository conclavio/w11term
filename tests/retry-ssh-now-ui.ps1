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
$retryAction = 'Retry SSH now'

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
function Reject-Retry([uint64]$Token) {
    $reply = & $Cli --pid $app.Id retry-ssh-now --pane $remote --retry-token $Token | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $reply.ok -or $reply.error -notmatch 'no longer waiting') {
        throw "Unexpected acceptance of stale retry token $Token"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = Wait-Until 'original SSH pane' { (Control @('list')).sessions | Where-Object label -eq 'palette-ssh' }
    $remote = $ssh.id
    $tabId = $ssh.tab_id
    $initialConnection = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready')
    $initialPane = Get-RemotePane
    if ($initialPane.PSObject.Properties['ssh_interruption']) { throw 'Initial login reported a disconnect' }
    $generation = $initialPane.connection_generation
    if ($initialConnection.pane -ne $remote -or $initialConnection.connection_generation -ne $generation -or $generation -eq 0) {
        throw 'The initial wait did not report the established SSH generation'
    }
    $null = Control @('send-text','--pane',"$remote",'--no-paste','before-retry/')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','before-retry/')
    Run-Palette 'Split right with Palette PowerShell'
    $local = Wait-Until 'PowerShell split' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    Wait-Focus $local
    $wrongPane = & $Cli --pid $app.Id wait-ssh-connected --pane $local --timeout 15 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $wrongPane.ok -or $wrongPane.error -notmatch 'does not use SSH') {
        throw 'A PowerShell pane passed the SSH connection wait'
    }
    $wrongPane = & $Cli --pid $app.Id wait-ssh-disconnected --pane $local --connection-generation 1 --timeout 2 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $wrongPane.ok -or $wrongPane.error -notmatch 'does not use SSH') {
        throw 'A PowerShell pane passed the SSH disconnect wait'
    }
    $stillLive = & $Cli --pid $app.Id wait-ssh-disconnected --pane $remote --connection-generation $generation --timeout 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $stillLive.ok -or $stillLive.error -notmatch 'wait-ssh-disconnected timed out') {
        throw 'The active generation should remain connected through the timeout'
    }
    # Prepare the picker outside the short retry delay. Enter still selects
    # the reconnecting SSH pane after the background CLI request below.
    Picker-Query 'palette-ssh'
    $lossLog = Join-Path $State 'disconnect.json'
    $lossWaiter = Start-Process -FilePath $Cli -ArgumentList @('--pid',"$($app.Id)",'wait-ssh-disconnected','--pane',"$remote",'--connection-generation',"$generation",'--timeout','30') -WindowStyle Hidden -PassThru -RedirectStandardOutput $lossLog
    $null = $lossWaiter.Handle
    $marker = 'scoped-after-retry/'
    $oldWaitLog = Join-Path $State 'old-screen-wait.json'
    $oldScreenWaiter = Start-Process -FilePath $Cli -ArgumentList @('--pid',"$($app.Id)",'wait-for-text','--pane',"$remote",'--connection-generation',"$generation",'--timeout','30',$marker) -WindowStyle Hidden -PassThru -RedirectStandardOutput $oldWaitLog
    $null = $oldScreenWaiter.Handle
    [IO.File]::WriteAllText($drop,'')
    [IO.File]::Delete($initial)

    # Let the short initial waits run normally. The retry controls need time for cross-process UI automation.
    $background = Wait-Retry 3
    if (!$lossWaiter.WaitForExit(2000)) { throw 'The SSH disconnect wait is still running during retries' }
    $loss = Get-Content -LiteralPath $lossLog -Raw | ConvertFrom-Json
    if ($lossWaiter.ExitCode -ne 0 -or !$loss.ok -or $loss.result.pane -ne $remote -or
        $loss.result.connection_generation -ne $generation -or $null -ne $loss.result.current_connection_generation -or
        $loss.result.ssh_connection.phase -notin 'disconnected','reconnecting') {
        throw "Unexpected disconnect reply $($loss | ConvertTo-Json -Compress)"
    }
    if (!$oldScreenWaiter.WaitForExit(2000)) { throw 'The scoped text wait survived the loss of its SSH generation' }
    $oldScreen = Get-Content -LiteralPath $oldWaitLog -Raw | ConvertFrom-Json
    if ($oldScreenWaiter.ExitCode -ne 1 -or $oldScreen.ok -or $oldScreen.error -notmatch 'connection changed|no longer active') {
        throw "Unexpected result for the disconnected text wait: $($oldScreen | ConvertTo-Json -Compress)"
    }
    $inspection = Control @('inspect','--pane',"$remote")
    $outage = $inspection.ssh_interruption
    if ($outage.count -ne 1 -or !$outage.in_progress -or $outage.connection_generation -ne $generation -or
        $outage.started_unix_ms -le 0 -or $outage.elapsed_ms -lt 1000) { throw 'Retry waits lost the start of the interruption' }
    if ($inspection.ssh_connection.phase -cne 'reconnecting' -or
        $inspection.ssh_connection.attempt -ne 3 -or $inspection.ssh_progress -or $inspection.ssh) {
        throw 'The inspector retained SSH handshake or route details during the retry wait'
    }
    $events = Control @('events','--pane',"$remote")
    if ($events.ssh_retry_token -ne $background.ssh_retry_token) { throw 'list and events disagree about the retry token' }
    foreach ($gap in @($background.ssh_interruption, $outage, $events.ssh_interruption)) {
        if (!$gap.in_progress -or $gap.PSObject.Properties['restored_unix_ms'] -or
            $gap.started_unix_ms -ne $outage.started_unix_ms -or $gap.connection_generation -ne $generation) {
            throw 'list, inspect and events must report the same unfinished interruption'
        }
    }
    $reply = Control @('retry-ssh-now','--pane',"$remote",'--retry-token',"$($background.ssh_retry_token)")
    if (!$reply.accepted -or $reply.pane -ne $remote -or $reply.retry_token -ne $background.ssh_retry_token) {
        throw 'Unexpected CLI retry reply'
    }
    Wait-Focus $local

    Press-Key 13
    Wait-Focus $remote
    $menu = Wait-Retry 4
    if ($menu.ssh_attempt_token -ne $background.ssh_attempt_token -or $menu.ssh_retry_token -eq $background.ssh_retry_token) {
        throw 'The retry wait must have a different token from the preceding wait in the same attempt'
    }
    Reject-Retry $background.ssh_retry_token
    Invoke-Button (Get-NativeMenuAction 'Tab menu' $retryAction -Submenu 'Panes')
    Wait-RetryAccepted $menu.ssh_retry_token

    $palette = Wait-Retry 5
    $waitLog = Join-Path $State 'ssh-wait.json'
    $waiter = Start-Process -FilePath $Cli -ArgumentList @('--pid',"$($app.Id)",'wait-ssh-connected','--pane',"$remote",'--after-generation',"$generation",'--timeout','30') -WindowStyle Hidden -PassThru -RedirectStandardOutput $waitLog
    # Keep the process handle so Windows PowerShell can read the exit code later.
    $null = $waiter.Handle
    [IO.File]::Delete($drop)
    Run-Palette $retryAction
    Wait-RetryAccepted $palette.ssh_retry_token
    if (!$waiter.WaitForExit(15000)) { throw 'The SSH wait did not settle after reconnect' }
    $connected = Get-Content -LiteralPath $waitLog -Raw | ConvertFrom-Json
    if ($waiter.ExitCode -ne 0 -or !$connected.ok -or $connected.result.pane -ne $remote -or
        $connected.result.connection_generation -le $generation) {
        throw "The SSH wait failed. Exit=$($waiter.ExitCode), pane=$remote, previous=$generation, reply=$($connected | ConvertTo-Json -Compress)"
    }
    $ready = Get-RemotePane
    if ($ready.tab_id -ne $tabId -or $ready.ssh_retry_token -or $ready.ssh_attempt_token -or
        $ready.connection_generation -ne $connected.result.connection_generation) { throw 'Unexpected state of the restored pane' }
    $staleWrite = & $Cli --pid $app.Id send-text --pane $remote --no-paste --connection-generation $generation 'discarded-stale-ssh/' | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $staleWrite.ok -or $staleWrite.error -notmatch 'connection changed') {
        throw 'The previous SSH generation could still send input'
    }
    $current = $connected.result.connection_generation
    $recovered = (Control @('inspect','--pane',"$remote")).ssh_interruption
    if ($recovered.count -ne 1 -or $recovered.in_progress -or $recovered.connection_generation -ne $generation -or
        $recovered.started_unix_ms -ne $outage.started_unix_ms -or $recovered.elapsed_ms -lt $outage.elapsed_ms) {
        throw 'Recovery restarted the timer or lost the original generation'
    }
    $late = Control @('wait-ssh-disconnected','--pane',"$remote",'--connection-generation',"$generation",'--timeout','2')
    if ($late.connection_generation -ne $generation -or $late.current_connection_generation -ne $current -or
        $late.ssh_connection.phase -cne 'connected') { throw 'A late wait missed the replacement SSH connection' }
    $screenBaseline = Control @('get-text','--pane',"$remote")
    if ($screenBaseline.connection_generation -ne $current) { throw 'Screen baseline came from another SSH generation' }
    $written = Control @('send-text','--pane',"$remote",'--no-paste','--connection-generation',"$current",$marker)
    if ($written.pane -ne $remote -or $written.connection_generation -ne $current -or $written.bytes_written -ne $marker.Length) {
        throw 'Scoped SSH write did not acknowledge the replacement generation'
    }
    $matchedImage = Join-Path $State 'matched.png'
    $match = Control @('wait-for-text','--pane',"$remote",'--connection-generation',"$current",'--after-frame',"$($screenBaseline.generation)",'--timeout','15','--screenshot',$matchedImage,$marker)
    if ($match.pane -ne $remote -or $match.connection_generation -ne $current -or !$match.matched -or
        $match.generation -le $screenBaseline.generation) {
        throw 'The screen match did not report a newer frame from the replacement SSH generation'
    }
    if ($match.screenshot.path -ne $matchedImage -or $match.screenshot.width -le 0 -or
        $match.screenshot.height -le 0 -or !(Test-Path -LiteralPath $matchedImage -PathType Leaf)) {
        throw 'The screen match did not save its PNG'
    }
    Reject-Retry $palette.ssh_retry_token
    Wait-RetryAccepted $background.ssh_retry_token
    if ((Control @('inspect','--pane',"$remote")).ssh_interruption.elapsed_ms -ne $recovered.elapsed_ms) {
        throw 'The interruption clock kept running after recovery'
    }
    $output = Join-Path $State 'ssh-history.txt'
    $null = Control @('save-text','--pane',"$remote",$output)
    if (![IO.File]::ReadAllText($output).Contains('before-retry/')) { throw 'Retrying discarded terminal history' }
    $null = Control @('send-text','--pane',"$local",'--no-paste','Write-Output (''local-'' + ''still-live'')')
    $null = Control @('send-text','--pane',"$local",'--no-paste','--base64','DQ==')
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','local-still-live')
    Wait-Focus $remote
    $notices = @((Control @('events','--pane',"$remote")).journal.events | Where-Object {
        $_.kind -ceq 'ssh-connection' -and $_.data.alert
    })
    if (($notices.data.alert -join ',') -cne 'disconnected,restored') {
        throw 'The profile watch did not report a single disconnect and recovery'
    }
    $sessions = (Control @('list')).sessions
    if (($sessions | Where-Object id -eq $local).PSObject.Properties['ssh_interruption']) {
        throw 'A local shell inherited the interruption'
    }
    $filtered = Control @('events','--pane',"$remote",'--kind','bell','--timeout','0')
    $listed = ($sessions | Where-Object id -eq $remote).ssh_interruption
    foreach ($gap in @($listed, $recovered, $filtered.ssh_interruption)) {
        if ($gap.in_progress -or $gap.count -ne 1 -or $gap.connection_generation -ne $generation -or
            $gap.started_unix_ms -ne $notices[0].timestamp_ms -or $gap.restored_unix_ms -ne $notices[1].timestamp_ms -or
            $gap.elapsed_ms -ne $recovered.elapsed_ms) {
            throw 'Expected exact SSH event times and a frozen duration even in filtered replies'
        }
    }
    Run-Palette 'Notify on SSH disconnect: On'
    if (!(Get-Content $profiles -Raw | ConvertFrom-Json).profiles.'palette-ssh'.player.notify_on_disconnect) {
        throw 'Disarming a live watch changed the saved profile'
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    if ($lossWaiter) {
        if (!$lossWaiter.HasExited) { $lossWaiter.Kill(); $null = $lossWaiter.WaitForExit(5000) }
        $lossWaiter.Dispose()
    }
    if ($oldScreenWaiter) {
        if (!$oldScreenWaiter.HasExited) { $oldScreenWaiter.Kill(); $null = $oldScreenWaiter.WaitForExit(5000) }
        $oldScreenWaiter.Dispose()
    }
    if ($waiter) {
        if (!$waiter.HasExited) { $waiter.Kill(); $waiter.WaitForExit() }
        $waiter.Dispose()
    }
    Close-FixtureApp $app
}
