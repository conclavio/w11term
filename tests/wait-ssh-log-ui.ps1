[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'live-log-trace'

function Expect-WaitFailure([string[]]$Arguments, [string]$Reason) {
    $reply = & $Cli --pid $app.Id @Arguments | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $reply.ok -or $reply.error -notmatch $Reason) {
        throw "Expected '$Reason' from $Arguments, got $($reply | ConvertTo-Json -Compress)"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = ((Control @('list')).sessions | Where-Object active).id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready')
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $wait = @('wait-for-ssh-log','--pane',"$remote")
    $result = Control ($wait + @('--journal','--severity','warning','--original-timestamps','--regex','--timeout','5','deployed [0-9]+'))
    if ($result.pane -ne $remote -or $result.connection_generation -lt 1 -or $result.line_number -ne 2 -or
        $result.line -cne '2026-07-01T00:05:04+0000 app: deployed 42' -or
        $result.match_start_byte -ne $result.line.IndexOf('deployed')) {
        throw "Unexpected journal response $($result | ConvertTo-Json -Compress)"
    }
    Wait-LiveLogClose $trace (Wait-LiveLogChannel $trace 1)
    $generation = $result.connection_generation
    Expect-WaitFailure ($wait + @('--connection-generation',"$($generation + 1)",'ready')) 'no longer has that authenticated SSH connection'
    $wait += @('--connection-generation',"$generation")
    $docker = Control ($wait + @('--container',('a' * 64),'--timeout','5','ready'))
    $stamp = Local-LogTimestamp '2026-07-01T00:05:06Z' '.000000003'
    if ($docker.line -cne "$stamp Ready container" -or $docker.line_number -ne 1) {
        throw "Unexpected container response $($docker | ConvertTo-Json -Compress)"
    }
    Wait-LiveLogClose $trace (Wait-LiveLogChannel $trace 2)
    Expect-WaitFailure ($wait + @('--timeout','1','never')) 'timed out'
    Wait-LiveLogClose $trace (Wait-LiveLogChannel $trace 3)
    $null = Control @('send-text','--pane',"$remote",'--no-paste','shell-still-running')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','shell-still-running')
    Wait-Focus $local
} finally {
    Close-FixtureApp $app
}
