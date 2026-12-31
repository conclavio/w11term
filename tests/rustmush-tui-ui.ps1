[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))

function Get-SnapshotCount {
    $events = [Text.Encoding]::ASCII.GetString((Read-PeerTrace $trace))
    return [regex]::Matches($events, '(?m)^snapshot ').Count
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
$trace = $null
$wait = $null
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $trace = Open-PeerTraceReader (Join-Path $fixture 'session-channel-trace')
    $pane = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')).connection_generation
    $stale = & $Cli --pid $app.Id wait-for-rustmush-tui --pane $pane --connection-generation ($generation + 1) --pointer /panels/connection/panelFeedCount --equals-json 0 --timeout 2 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $stale.ok -or $stale.error -notmatch 'connection|generation' -or (Get-SnapshotCount) -ne 0) {
        throw 'A stale generation must be rejected before the first snapshot'
    }
    $initial = Control @('rustmush-tui-snapshot','--pane',"$pane",'--connection-generation',"$generation")
    if ($initial.pane -ne $pane -or $initial.connection_generation -ne $generation -or
        $initial.snapshot.mode -cne 'line' -or (Get-SnapshotCount) -ne 1) {
        throw 'Unexpected initial TUI snapshot'
    }

    $path = Join-Path $State 'wait.json'
    $arguments = @('--pid',"$($app.Id)",'wait-for-rustmush-tui','--pane',"$pane",'--connection-generation',"$generation",
        '--pointer','/panels/connection/panelFeedCount','--equals-json','2','--timeout','15')
    $wait = Start-Process -FilePath $Cli -ArgumentList $arguments -WindowStyle Hidden -PassThru -RedirectStandardOutput $path -RedirectStandardError (Join-Path $State 'wait.log')
    $null = $wait.Handle
    $null = Wait-Until 'the first nonmatching TUI sample' {
        if ($wait.HasExited) { throw "TUI wait returned early. $([IO.File]::ReadAllText($path))" }
        (Get-SnapshotCount) -ge 2
    }
    $null = Control @('send-text','--pane',"$pane",'--no-paste','shell-during-tui-wait')
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','5','shell-during-tui-wait')
    if ($wait.HasExited) { throw 'The wait completed before the matching snapshot' }
    [IO.File]::WriteAllText((Join-Path $fixture 'tui-release'), '')
    if (!$wait.WaitForExit(16000)) { throw 'The TUI wait did not return' }
    $wait.WaitForExit()
    $reply = [IO.File]::ReadAllText($path) | ConvertFrom-Json
    $result = $reply.result
    if ($wait.ExitCode -ne 0 -or !$reply.ok -or $result.pane -ne $pane -or $result.connection_generation -ne $generation -or
        $result.samples -lt 2 -or ($result.samples + 1) -ne (Get-SnapshotCount) -or
        $result.snapshot.panels.connection.panelFeedCount -ne 2 -or $result.snapshot.hud.locationText -cne 'Port Watch Arrivals') {
        throw "Expected the matching snapshot and probe count on the original connection. $($reply.error)"
    }

    $hit = Control @('wait-for-rustmush-tui','--pane',"$pane",'--pointer','/mode','--equals','tui','--timeout','5')
    if ($hit.samples -ne 1 -or $hit.connection_generation -ne $generation) { throw 'Expected a first-sample hit' }
    # A literal string must not match the JSON number 2.
    $miss = & $Cli --pid $app.Id wait-for-rustmush-tui --pane $pane --pointer /panels/connection/panelFeedCount --equals 2 --timeout 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $miss.ok -or $miss.error -notmatch 'Timed out waiting for') {
        throw 'Expected a timeout for the wrong JSON type'
    }
    if ((Control @('get-text','--pane',"$pane")).text -match 'Port Watch Arrivals|panelFeedCount|tui snapshot') {
        throw 'The snapshot or exec request leaked into the terminal'
    }
} finally {
    if ($wait) {
        if (!$wait.HasExited) { $wait.Kill() }
        $wait.Dispose()
    }
    if ($trace) { $trace.Dispose() }
    Close-FixtureApp $app
}
