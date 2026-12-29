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
    $report = Join-Path $State 'journal match.txt'
    # "Start" also matches the first line, "Starting", unless the wait honors whole words.
    $result = Control ($wait + @('--journal','--severity','warning','--original-timestamps','--regex','--whole-word','--timeout','5','--output-file',$report,'Start|deployed [0-9]+'))
    if ($result.pane -ne $remote -or $result.connection_generation -lt 1 -or $result.line_number -ne 2 -or
        $result.line -cne '2026-07-01T00:05:04+0000 app: deployed 42' -or
        $result.match_start_byte -ne $result.line.IndexOf('deployed')) {
        throw "Unexpected journal response $($result | ConvertTo-Json -Compress)"
    }
    Wait-LiveLogClose $trace (Wait-LiveLogChannel $trace 1)
    $text = [IO.File]::ReadAllText($report)
    if ($result.snapshot_path -ne $report -or $result.dropped_lines -ne 0 -or $result.some_lines_shortened -or
        !$text.Contains('Retained live output') -or !$text.Contains('Original log timestamps') -or
        !$text.Contains('Starting') -or !$text.Contains($result.line) -or $text.Contains('deployed 43')) {
        throw "Expected snapshot to end at the first matching entry. $text"
    }
    $saved = & $Cli search-ssh-log $report --regex --whole-word 'Start|deployed [0-9]+' | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$saved.ok -or $saved.result.match_count -ne 1 -or
        $saved.result.matches[0].line -ne $result.line_number) {
        throw "Search did not find the original matching row in the saved snapshot"
    }
    Expect-WaitFailure ($wait + @('--output-file',$report,'ready')) 'already exists'
    if ([IO.File]::ReadAllText($report) -cne $text) { throw 'A second wait overwrote a saved snapshot' }
    $generation = $result.connection_generation
    Expect-WaitFailure ($wait + @('--connection-generation',"$($generation + 1)",'ready')) 'no longer has that authenticated SSH connection'
    $wait += @('--connection-generation',"$generation")
    $dockerPath = Join-Path $State 'docker match.txt'
    $docker = Control ($wait + @('--container',('a' * 64),'--timeout','5','--output-file',$dockerPath,'ready'))
    $stamp = Local-LogTimestamp '2026-07-01T00:05:06Z' '.000000003'
    if ($docker.line -cne "$stamp Ready container" -or $docker.line_number -ne 1) {
        throw "Unexpected container response $($docker | ConvertTo-Json -Compress)"
    }
    Wait-LiveLogClose $trace (Wait-LiveLogChannel $trace 2)
    $text = [IO.File]::ReadAllText($dockerPath)
    if (!$text.Contains($docker.line) -or !$text.Contains('a' * 64) -or $text.Contains('CLI diagnostic')) {
        throw 'The Docker snapshot omitted the container or saved stderr diagnostics'
    }
    $missing = Join-Path $State 'missing.txt'
    Expect-WaitFailure ($wait + @('--timeout','1','--output-file',$missing,'never')) 'timed out'
    Wait-LiveLogClose $trace (Wait-LiveLogChannel $trace 3)
    if ([IO.File]::Exists($missing)) { throw 'A timed-out wait created a snapshot' }
    $activity = @('wait-for-docker-event','--pane',"$remote")
    Expect-WaitFailure ($activity + @('--connection-generation',"$($generation + 1)")) 'no longer has that authenticated SSH connection'
    $activity += @('--connection-generation',"$generation")
    $missingCli = Join-Path $fixture 'docker-cli-missing'
    [IO.File]::WriteAllText($missingCli, '')
    Expect-WaitFailure ($activity + @('--timeout','5')) 'Docker CLI unavailable.*PATH.*exit 127'
    [IO.File]::Delete($missingCli)
    $raw = & $Cli --pid $app.Id @activity --timeout 5 --filter 'project:demo service:api exit:137'
    if ($LASTEXITCODE -ne 0 -or ($raw -join '') -notmatch '"time"\s*:\s*"2026-07-01T00:05:10\.375Z"') {
        throw "Expected the first event with its precise UTC time. Received $raw"
    }
    $hit = ($raw | ConvertFrom-Json).result
    if ($hit.pane -ne $remote -or $hit.connection_generation -ne $generation -or
        $hit.event.name -cne 'first' -or $hit.event.action -cne 'die' -or $hit.event.exit_code -ne 137 -or
        $hit.event.container_id -cne ('a' * 64) -or $hit.event.compose_service -cne 'api') {
        throw "Unexpected Docker event $raw"
    }
    Wait-LiveLogClose $trace (Wait-LiveLogChannel $trace 4)
    $gone = Control ($activity + @('--filter','action:destroy','--timeout','5'))
    if ($gone.event.name -cne 'gone' -or $gone.event.id -cne ('a' * 64) -or $null -ne $gone.event.container_id) {
        throw 'A destroy event has a historical ID but cannot supply a container logs target'
    }
    Wait-LiveLogClose $trace (Wait-LiveLogChannel $trace 5)
    Expect-WaitFailure ($activity + @('--timeout','1','--filter','action:oom')) 'timed out'
    Wait-LiveLogClose $trace (Wait-LiveLogChannel $trace 6)
    $null = Control @('send-text','--pane',"$remote",'--no-paste','shell-still-running')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','shell-still-running')
    Wait-Focus $local
} finally {
    Close-FixtureApp $app
}
