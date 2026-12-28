[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))

function Set-Reading([int]$Tick, [int]$Kills) {
    $data = @(
        'w11term-health-v1',
        "boot-id`t9bad41f7-3825-4cc5-b7e9-28eba53a1615",
        "uptime`t$Tick",
        "load`t0`t0`t0",
        "cpu`tcpu`t$Tick`t0`t0`t800",
        "memory`tMemTotal`t8192",
        "memory`tMemAvailable`t6144",
        "memory`tMemFree`t6144",
        "oom-kill`t$Kills",
        "pressure`tio`tfull avg10=0.50 avg60=3.00 avg300=2.00 total=550",
        'end'
    )
    [IO.File]::WriteAllText((Join-Path $fixture 'health-sample'), (($data -join [char]10) + [char]10))
}

function Expect-WaitFailure([string[]]$Arguments, [string]$Reason) {
    $reply = & $Cli --pid $app.Id @Arguments | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $reply.ok -or $reply.error -notmatch $Reason) {
        throw "Expected '$Reason', got $($reply | ConvertTo-Json -Compress)"
    }
}

Set-Reading 100 4
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = ((Control @('list')).sessions | Where-Object active).id
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')).connection_generation
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $base = @('wait-for-ssh-health','--pane',"$remote")
    $wait = $base + @('--connection-generation',"$generation")
    $report = Join-Path $State 'first pressure.json'
    $pressure = $wait + @('--metric','io-full','--at-least','0.50','--timeout','8','--output-file',$report)
    $hit = Control $pressure
    $snapshot = [IO.File]::ReadAllText($report) | ConvertFrom-Json
    if ($hit.connection_generation -ne $generation -or $hit.pane -ne $remote -or $hit.samples -ne 1 -or
        $hit.hit.metric -cne 'pressure' -or $hit.hit.series -cne 'io_full' -or $hit.hit.basis_points -ne 50 -or
        $hit.snapshot_path -ne $report -or $snapshot.kind -cne 'w11term-ssh-health' -or
        $snapshot.sampled_at -ne $hit.sampled_at -or $snapshot.pressure.io_full_percent[0] -ne 0.5) {
        throw 'Expected the matching PSI sample and a snapshot of that very reading'
    }
    Expect-WaitFailure $pressure 'already exists'
    Expect-WaitFailure ($base + @('--metric','oom','--connection-generation',"$($generation+1)")) 'connection|generation'
    $missing = Join-Path $State 'missing.json'
    Expect-WaitFailure ($wait + @('--metric','ram','--at-least','26','--timeout','1','--output-file',$missing)) 'timed out'
    if (Test-Path $missing) { throw 'A timeout left a report behind' }

    # The first probe has already read the old counter when the fixture signals ready.
    [IO.File]::WriteAllText((Join-Path $fixture 'health-mode'), 'hold')
    $log = Join-Path $State 'oom.json'
    $job = Start-Process -FilePath $Cli -ArgumentList (@('--pid',"$($app.Id)") + $wait + @('--metric','oom','--timeout','18')) -WindowStyle Hidden -RedirectStandardOutput $log -PassThru
    $null = Wait-Until 'baseline' { Test-Path (Join-Path $fixture 'health-ready') }
    Set-Reading 105 6
    [IO.File]::WriteAllText((Join-Path $fixture 'health-release'), '')
    if (!$job.WaitForExit(21000)) { throw 'The OOM wait never completed' }
    $job.WaitForExit()
    $oom = [IO.File]::ReadAllText($log) | ConvertFrom-Json
    if (!$oom.ok -or $oom.result.samples -ne 2 -or $oom.result.hit.metric -cne 'oom' -or $oom.result.hit.count -ne 2) {
        throw "Expected a delta of two, got $($oom | ConvertTo-Json -Compress)"
    }
    Wait-Focus $local
    $events = Control @('events','--pane',"$remote",'--kind','ssh-health-spike','--timeout','0')
    if (@($events.journal.events).Count -ne 0) { throw 'A CLI wait leaked into the attention inbox' }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
