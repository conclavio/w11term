[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/forward-http.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$remote = [int][IO.File]::ReadAllText((Join-Path $State 'target-port'))
$gate = [IO.File]::ReadAllText((Join-Path $State 'disconnect-gate'))
$token = [IO.File]::ReadAllText((Join-Path $State 'token'))
$ports = Join-Path $State 'client-ports'
$loopback = [Net.IPAddress]::Loopback

function Expect-ControlFailure([string[]]$Command, [string]$ErrorPattern) {
    $reply = & $Cli --pid $app.Id @Command | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $reply.ok -or $reply.error -notlike $ErrorPattern) {
        throw "Expected '$ErrorPattern' for $Command. Got $($reply | ConvertTo-Json -Compress)"
    }
}

$launch = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '110', '--rows', '32')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru `
    -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $demo = (Control @('list')).sessions[0].id
    $pane = (Control @('open','--profile','palette-ssh')).pane
    $generation = (Control @('wait-ssh-connected','--pane',"$pane")).connection_generation
    Wait-Focus $demo
    $foreground = [FixtureMessages]::GetForegroundWindow()

    $scope = @('--pane',"$pane",'--connection-generation',"$generation")
    $list = @('list-local-forwards') + $scope
    $start = @('start-local-forward') + $scope + @('--remote-port',"$remote")
    Expect-ControlFailure @('list-local-forwards','--pane',"$demo") '*connected SSH shell*'
    Expect-ControlFailure @('start-local-forward','--pane',"$pane",'--connection-generation',"$($generation + 1)",'--remote-port',"$remote") '*generation changed*'
    if (@((Control $list).forwards).Count -ne 0) { throw 'The rejected request installed a listener' }

    $started = Control $start
    $forward = $started.forward
    $local = $forward.local_port
    if ($started.pane -ne $pane -or $started.connection_generation -ne $generation -or
        !$forward.id -or $local -le 0 -or $forward.local_address -cne "127.0.0.1:$local" -or
        $forward.remote_address -cne "127.0.0.1:$remote" -or $forward.remote_port -ne $remote -or
        $forward.stopping -or $forward.active_clients -ne 0) {
        throw "Invalid starting receipt: $($started | ConvertTo-Json -Compress)"
    }
    $first = Open-Client $local
    Confirm-HttpEcho $first
    $null = Wait-Until 'the CLI lists the listener and its active client' {
        $current = (Control $list).forwards
        $current.Count -eq 1 -and $current[0].id -eq $forward.id -and $current[0].active_clients -eq 1
    }
    Expect-ControlFailure ($start + @('--local-port',"$local")) "*Could not listen on 127.0.0.1:$local*"

    $stopped = Control (@('stop-local-forward') + $scope + @('--forward',"$($forward.id)"))
    if (!$stopped.stopped -or $stopped.pane -ne $pane -or $stopped.forward_id -ne $forward.id -or
        $stopped.connection_generation -ne $generation -or @((Control $list).forwards).Count) {
        throw 'The stop reply did not confirm removal of this listener'
    }
    Expect-Closed $first
    Expect-Refused $local
    Expect-ControlFailure (@('wait-local-forward') + $scope + @('--local-port',"$local",'--timeout','1')) '*Timed out waiting for local forward*'

    [IO.File]::Delete($gate)
    $next = (Control @('wait-ssh-connected','--pane',"$pane",'--after-generation',"$generation",'--timeout','15')).connection_generation
    $replacementScope = @('--pane',"$pane",'--connection-generation',"$next")
    $replacement = (Control (@('start-local-forward') + $replacementScope + @('--local-port',"$local",'--remote-port',"$remote"))).forward
    if ($replacement.id -eq $forward.id -or $replacement.local_port -ne $local) {
        throw 'The replacement session did not start a distinct listener on the requested port'
    }
    Expect-ControlFailure (@('stop-local-forward') + $scope + @('--forward',"$($replacement.id)")) '*generation changed*'
    Expect-ControlFailure (@('stop-local-forward') + $replacementScope + @('--forward',"$($forward.id)")) '*No active local forward*'
    $second = Open-Client $local
    Confirm-HttpEcho $second
    $null = Control (@('stop-local-forward') + $replacementScope + @('--forward',"$($replacement.id)"))
    Expect-Closed $second
    Expect-Refused $local
    Wait-Focus $demo
    if ([FixtureMessages]::GetForegroundWindow() -ne $foreground) { throw 'Local forward commands changed the foreground window' }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
