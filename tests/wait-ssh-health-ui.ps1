[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))

function Set-Reading([int]$Tick, [int]$Kills, [string]$Pressure = '0.50', [int]$ReceiveDrops = 9,
        [long]$TxBytes = 4000, [int]$TotalKiB = 8192, [int]$AvailableKiB = 6144, [int]$FreeKiB = 6144,
        [int]$MajorFaults = 100) {
    $data = @(
        'w11term-health-v1',
        "boot-id`t9bad41f7-3825-4cc5-b7e9-28eba53a1615",
        "uptime`t$Tick",
        "load`t0`t0`t0",
        "cpu`tcpu`t$Tick`t0`t0`t800",
        "memory`tMemTotal`t$TotalKiB",
        "memory`tMemAvailable`t$AvailableKiB",
        "memory`tMemFree`t$FreeKiB",
        "memory-activity`tpswpin`t$Tick",
        "memory-activity`tpswpout`t$($Tick * 2)",
        "memory-activity`tpgmajfault`t$MajorFaults",
        "oom-kill`t$Kills",
        "mount`t1`t/`text4`t8:1",
        "mount`t21`t/data\040archive`text4`t8:2",
        "mount`t22`t/data\040archive`txfs`t259:0",
        "mount`t23`t/db\040files`text4`t8:3",
        "space-inodes`t1000`t1`t999`t2000`t100`t/",
        "space-inodes`t1000`t850`t150`t2000`t400`t/data archive",
        # Two MiB unused, but one MiB reserved.
        "space-inodes`t8388608`t6291456`t1048576`t4096`t512`t/db files",
        "pressure`tio`tfull avg10=$Pressure avg60=3.00 avg300=2.00 total=550",
        "network`tbr0`t2`t1000`t2000`t$Tick`t0`t0`t0",
        "network`teth0`t7`t3000`t$TxBytes`t4`t$ReceiveDrops`t6`t8",
        "network-end`t$Tick`tcomplete",
        'end'
    )
    [IO.File]::WriteAllText((Join-Path $fixture 'health-sample'), (($data -join [char]10) + [char]10))
    $bytes = 1000 + ($Tick - 100) * 1024
    $started = if ($Tick -eq 100) { 8 } else { 9 }
    $storage = @(
        "process-io-units`t$Tick.00`t100`t4096",
        "process-io-linked`t42`t1`t7`t$Tick`t2`t14`treader`t$bytes`t0",
        "process-io-linked`t60`t1`t$started`t4`t2`t14`treused`t$bytes`t0",
        "process-end`tcomplete"
    )
    [IO.File]::WriteAllText((Join-Path $fixture 'health-io-sample'), (($storage -join [char]10) + [char]10))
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
        $snapshot.sampled_at -ne $hit.sampled_at -or $snapshot.pressure.io_full_percent[0] -ne 0.5 -or
        $snapshot.processes.state -cne 'not_requested') {
        throw 'Expected the matching PSI sample and a snapshot of that very reading'
    }
    Expect-WaitFailure $pressure 'already exists'
    $inodePath = Join-Path $State 'root inode snapshot.json'
    $inodeHit = Control ($wait + @('--metric','root-inodes','--at-least','95','--timeout','8','--output-file',$inodePath))
    $inodeReport = [IO.File]::ReadAllText($inodePath) | ConvertFrom-Json
    $rootMount = $inodeReport.mounts[0]
    if ($inodeHit.hit.metric -cne 'root-inodes' -or $inodeHit.hit.percent -ne 95 -or
        $inodeHit.hit.limit -ne 95 -or $inodeHit.samples -ne 1 -or
        $inodeReport.sampled_at -ne $inodeHit.sampled_at -or $rootMount.path -cne '/' -or
        $rootMount.space.available_bytes -ne 999 -or $rootMount.inodes.total -ne 2000 -or
        $rootMount.inodes.free -ne 100) {
        throw 'Expected high inode usage on the first sample even while disk space is available'
    }
    # Only the visible mount at this exact path owns the capacity reading.
    $archive = $wait + @('--mount','/data archive','--at-least','80','--timeout','8')
    $spaceHit = Control ($archive + @('--metric','mount'))
    $archivePath = Join-Path $State 'archive inode snapshot.json'
    $archiveHit = Control ($archive + @('--metric','mount-inodes','--output-file',$archivePath))
    foreach ($result in @($spaceHit, $archiveHit)) {
        if ($result.samples -ne 1 -or $result.hit.mount_id -ne 22 -or $result.hit.limit -ne 80 -or
            ($result.hit.PSObject.Properties.Name | Sort-Object) -join ',' -cne 'limit,metric,mount_id,percent') {
            throw 'Expected only the visible mount ID, metric, percentage and limit in the hit'
        }
    }
    $archiveReport = [IO.File]::ReadAllText($archivePath) | ConvertFrom-Json
    $selected = $archiveReport.mounts | Where-Object id -eq 22
    if ($spaceHit.hit.metric -cne 'mount' -or $spaceHit.hit.percent -ne 85 -or
        $archiveHit.hit.metric -cne 'mount-inodes' -or $archiveHit.hit.percent -ne 80 -or
        $archiveReport.sampled_at -ne $archiveHit.sampled_at -or $selected.path -cne '/data archive' -or
        $selected.space.used_bytes -ne 850 -or $selected.inodes.free -ne 400) {
        throw 'Expected separate space and inode readings from the selected mount and its exact snapshot'
    }
    # Both / and /data archive exceed this limit, neither matches /data.
    Expect-WaitFailure ($wait + @('--metric','mount-inodes','--mount','/data','--at-least','75','--timeout','1')) 'timed out'
    $db = $wait + @('--metric','mount-free','--mount','/db files')
    $dbPath = Join-Path $State 'db free snapshot.json'
    $available = Control ($db + @('--at-most','1MiB','--timeout','8','--output-file',$dbPath))
    $dbReport = [IO.File]::ReadAllText($dbPath) | ConvertFrom-Json
    $dbSpace = ($dbReport.mounts | Where-Object id -eq 23).space
    if ($available.samples -ne 1 -or $available.hit.metric -cne 'mount-free' -or $available.hit.mount_id -ne 23 -or
        $available.hit.available_bytes -ne 1048576 -or $available.hit.limit_bytes -ne 1048576 -or
        (($available.hit.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'available_bytes,limit_bytes,metric,mount_id' -or
        $dbReport.sampled_at -ne $available.sampled_at -or $dbSpace.available_bytes -ne $available.hit.available_bytes -or
        ($dbSpace.total_bytes - $dbSpace.used_bytes) -ne 2097152) {
        throw 'The byte limit must match exactly the space available to users, excluding reserved blocks'
    }
    $free = $wait + @('--metric','mount-free-inodes','--mount','/data archive')
    $remaining = Control ($free + @('--at-most','400','--timeout','8'))
    if ($remaining.samples -ne 1 -or $remaining.hit.metric -cne 'mount-free-inodes' -or $remaining.hit.mount_id -ne 22 -or
        $remaining.hit.free_inodes -ne $selected.inodes.free -or $remaining.hit.limit_inodes -ne 400 -or
        (($remaining.hit.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'free_inodes,limit_inodes,metric,mount_id') {
        throw 'The inode limit must include equality on the visible mount'
    }
    # One unit below each reading must miss even though root has fewer bytes and inodes free.
    Expect-WaitFailure ($db + @('--at-most','1048575','--timeout','1')) 'timed out'
    Expect-WaitFailure ($free + @('--at-most','399','--timeout','1')) 'timed out'
    Expect-WaitFailure ($base + @('--metric','oom','--connection-generation',"$($generation+1)")) 'connection|generation'

    # MemFree is only half of MemAvailable. The watch must use the latter.
    Set-Reading 100 4 -TotalKiB 4194304 -AvailableKiB 1048576 -FreeKiB 524288
    $ram = $wait + @('--metric','ram-available','--at-most')
    $ramPath = Join-Path $State 'available RAM.json'
    $low = Control ($ram + @('1GiB','--timeout','8','--output-file',$ramPath))
    $ramReport = [IO.File]::ReadAllText($ramPath) | ConvertFrom-Json
    if ($low.samples -ne 1 -or $low.hit.metric -cne 'ram-available' -or
        $low.hit.available_bytes -ne 1GB -or $low.hit.limit_bytes -ne 1GB -or
        (($low.hit.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'available_bytes,limit_bytes,metric' -or
        $ramReport.sampled_at -ne $low.sampled_at -or $ramReport.memory.available_bytes -ne $low.hit.available_bytes -or
        $ramReport.memory.free_bytes -ne 512MB) {
        throw 'Expected an inclusive RAM limit and the exact available and free byte counts in the saved sample'
    }
    Expect-WaitFailure ($ram + @('1073741823','--timeout','1')) 'timed out'
    Set-Reading 100 4

    # A nonzero lifetime count alone is not a matching interval.
    Expect-WaitFailure ($wait + @('--metric','swap-out','--at-least','0.2','--timeout','1')) 'timed out'

    $missing = Join-Path $State 'missing.json'
    Expect-WaitFailure ($wait + @('--metric','ram','--at-least','26','--timeout','1','--output-file',$missing)) 'timed out'
    if (Test-Path $missing) { throw 'A timeout left a report behind' }

    $basic = @(
        "process-units`t100.00`t100`t4096",
        "process`t42`t7`t20`t10`t256`tworker",
        "process-end`tcomplete"
    )
    [IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), (($basic -join [char]10) + [char]10))
    $first = Join-Path $State 'memory snapshot.json'
    $match = Control ($wait + @('--metric','ram','--at-least','25','--timeout','8','--processes','--output-file',$first))
    $worker = ([IO.File]::ReadAllText($first) | ConvertFrom-Json).processes.entries[0]
    if ($match.samples -ne 1 -or $worker.name -cne 'worker' -or $worker.resident_bytes -ne 1048576 -or
        $null -ne $worker.cpu_tenths_percent -or $null -ne $worker.storage_io -or
        ($match | ConvertTo-Json -Depth 6) -match '"worker"') {
        throw 'A first-sample capture should keep process memory in the snapshot without guessing any rates'
    }

    # The first probe has already read the old counter when the fixture signals ready.
    [IO.File]::WriteAllText((Join-Path $fixture 'health-mode'), 'hold')
    $log = Join-Path $State 'oom.json'
    $oomPath = Join-Path $State 'oom snapshot.json'
    $argsList = @('--pid',"$($app.Id)") + $wait + @('--metric','oom','--timeout','18','--process-io','--output-file',('"' + $oomPath + '"'))
    $job = Start-Process -FilePath $Cli -ArgumentList $argsList -WindowStyle Hidden -RedirectStandardOutput $log -PassThru
    $null = Wait-Until 'baseline' { Test-Path (Join-Path $fixture 'health-ready') }
    Set-Reading 105 6
    [IO.File]::WriteAllText((Join-Path $fixture 'health-release'), '')
    if (!$job.WaitForExit(21000)) { throw 'The OOM wait never completed' }
    $job.WaitForExit()
    $oom = [IO.File]::ReadAllText($log) | ConvertFrom-Json
    if (!$oom.ok -or $oom.result.samples -ne 2 -or $oom.result.hit.metric -cne 'oom' -or $oom.result.hit.count -ne 2) {
        throw "Expected a delta of two, got $($oom | ConvertTo-Json -Compress)"
    }
    $report = [IO.File]::ReadAllText($oomPath) | ConvertFrom-Json
    $reader = $report.processes.entries | Where-Object pid -eq 42
    $reused = $report.processes.entries | Where-Object pid -eq 60
    if ($report.sampled_at -ne $oom.result.sampled_at -or $report.memory.oom_kills_since_previous_sample -ne 2 -or
        $reader.storage_io.read_bytes_per_second -ne 1024 -or $reader.cpu_tenths_percent -ne 10 -or
        !$reused -or $null -ne $reused.storage_io -or $null -ne $reused.cpu_tenths_percent) {
        throw 'Expected process rates for the interval ending at the hit, excluding a reused PID'
    }
    # Reuse the fixture gate. Both readings qualify, only the second can be saved.
    Remove-Item -LiteralPath (Join-Path $fixture 'health-ready'), (Join-Path $fixture 'health-release')
    $log = Join-Path $State 'consecutive.json'
    $path = Join-Path $State 'last pressure.json'
    $argsList = @('--pid',"$($app.Id)") + $wait + @('--metric','io-full','--at-least','0.50','--consecutive','2','--timeout','18','--output-file',('"' + $path + '"'))
    $job = Start-Process -FilePath $Cli -ArgumentList $argsList -WindowStyle Hidden -RedirectStandardOutput $log -PassThru
    $null = Wait-Until 'first matching PSI reading' { Test-Path (Join-Path $fixture 'health-ready') }
    Set-Reading 110 6 '0.75'
    [IO.File]::WriteAllText((Join-Path $fixture 'health-release'), '')
    if (!$job.WaitForExit(21000)) { throw 'Consecutive wait never completed' }
    $job.WaitForExit()
    $reply = [IO.File]::ReadAllText($log) | ConvertFrom-Json
    $report = [IO.File]::ReadAllText($path) | ConvertFrom-Json
    if (!$reply.ok -or $reply.result.samples -ne 2 -or $reply.result.consecutive -ne 2 -or
        $reply.result.hit.basis_points -ne 75 -or $report.pressure.io_full_percent[0] -ne 0.75 -or
        $report.sampled_at -ne $reply.result.sampled_at) {
        throw 'Expected the snapshot from the second consecutive matching observation'
    }

    # Both interfaces change. Only eth0's new drop belongs to this wait.
    Remove-Item -LiteralPath (Join-Path $fixture 'health-ready'), (Join-Path $fixture 'health-release')
    $log = Join-Path $State 'packet-wait.json'
    $path = Join-Path $State 'packet snapshot.json'
    $argsList = @('--pid',"$($app.Id)") + $wait + @('--metric','packet-problems','--interface','eth0','--timeout','18','--output-file',('"' + $path + '"'))
    $job = Start-Process -FilePath $Cli -ArgumentList $argsList -WindowStyle Hidden -RedirectStandardOutput $log -PassThru
    $null = Wait-Until 'baseline packet counters' { Test-Path (Join-Path $fixture 'health-ready') }
    Set-Reading 115 6 -ReceiveDrops 10
    [IO.File]::WriteAllText((Join-Path $fixture 'health-release'), '')
    if (!$job.WaitForExit(21000)) { throw 'The packet wait never completed' }
    $job.WaitForExit()
    $reply = [IO.File]::ReadAllText($log) | ConvertFrom-Json
    $hit = $reply.result.hit
    if (!$reply.ok -or $reply.result.samples -ne 2 -or $hit.metric -cne 'packet-problems' -or
        $hit.ifindex -ne 7 -or $hit.receive_drops -ne 1 -or $hit.receive_errors -ne 0 -or
        $hit.transmit_drops -ne 0 -or $hit.transmit_errors -ne 0 -or
        (($hit.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'ifindex,metric,receive_drops,receive_errors,transmit_drops,transmit_errors') {
        throw "Expected only the selected interface's counter increases and index. $($reply | ConvertTo-Json -Compress)"
    }
    $report = [IO.File]::ReadAllText($path) | ConvertFrom-Json
    $link = $report.network.interfaces | Where-Object name -eq 'eth0'
    if ($report.sampled_at -ne $reply.result.sampled_at -or $link.packet_problems.state -cne 'counted' -or
        $link.packet_problems.receive_drops -ne $hit.receive_drops) {
        throw 'The saved snapshot lost the matching packet interval'
    }

    # The server signals after reading each probe. Advance its cumulative TX
    # counter only then. Four samples yield exactly three intervals (10, 12, 11 MiB/s).
    Expect-WaitFailure ($wait + @('--metric','network-rx','--at-least','10MiB')) '--interface'
    $ready = Join-Path $fixture 'health-ready'
    $release = Join-Path $fixture 'health-release'
    Remove-Item -LiteralPath $ready, $release
    Set-Reading 120 6 -TxBytes 100MB
    $log = Join-Path $State 'tx-wait.json'
    $path = Join-Path $State 'tx snapshot.json'
    $argsList = @('--pid',"$($app.Id)") + $wait + @('--metric','network-tx','--interface','eth0',
        '--at-least','10MiB','--consecutive','3','--timeout','25','--output-file',('"' + $path + '"'))
    $job = Start-Process -FilePath $Cli -ArgumentList $argsList -WindowStyle Hidden -RedirectStandardOutput $log -PassThru
    $tick = 120
    foreach ($bytes in @(150MB, 210MB, 265MB)) {
        $null = Wait-Until "TX counter read at $tick" { Test-Path -LiteralPath $ready }
        Remove-Item -LiteralPath $ready
        $tick += 5
        Set-Reading $tick 6 -TxBytes $bytes
        if ($tick -eq 125) { [IO.File]::WriteAllText($release, '') }
    }
    if (!$job.WaitForExit(28000)) { throw 'The transmit wait never completed' }
    $job.WaitForExit()
    $reply = [IO.File]::ReadAllText($log) | ConvertFrom-Json
    $hit = $reply.result.hit
    if (!$reply.ok -or $reply.result.samples -ne 4 -or $reply.result.consecutive -ne 3 -or
        $hit.metric -cne 'network-tx' -or $hit.ifindex -ne 7 -or $hit.bytes_per_second -ne 11MB -or
        $hit.limit_bytes_per_second -ne 10MB -or
        (($hit.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'bytes_per_second,ifindex,limit_bytes_per_second,metric') {
        throw "Expected only the selected TX rate, threshold and index. $($reply | ConvertTo-Json -Compress)"
    }
    $report = [IO.File]::ReadAllText($path) | ConvertFrom-Json
    $link = $report.network.interfaces | Where-Object name -eq 'eth0'
    if ($report.sampled_at -ne $reply.result.sampled_at -or $link.transmit_bytes_per_second -ne $hit.bytes_per_second -or
        $link.receive_bytes_per_second -ne 0) {
        throw 'The saved snapshot lost the matching TX interval'
    }
    Wait-Focus $local

    # Two major faults over five seconds, with faster swap traffic in both directions.
    Remove-Item -LiteralPath $ready, $release
    Set-Reading 140 6 -MajorFaults 100
    $log = Join-Path $State 'major-wait.json'
    $path = Join-Path $State 'major snapshot.json'
    $argsList = @('--pid',"$($app.Id)") + $wait + @('--metric','major-page-faults','--at-least','0.2',
        '--timeout','18','--output-file',('"' + $path + '"'))
    $job = Start-Process -FilePath $Cli -ArgumentList $argsList -WindowStyle Hidden -RedirectStandardOutput $log -PassThru
    $null = Wait-Until 'major fault baseline' { Test-Path -LiteralPath $ready }
    Set-Reading 145 6 -MajorFaults 102
    [IO.File]::WriteAllText($release, '')
    if (!$job.WaitForExit(21000)) { throw 'The major fault wait never completed' }
    $job.WaitForExit()
    $reply = [IO.File]::ReadAllText($log) | ConvertFrom-Json
    $hit = $reply.result.hit
    if (!$reply.ok -or $reply.result.samples -ne 2 -or $hit.metric -cne 'major-page-faults' -or
        $hit.rate_thousandths -ne 400 -or $hit.limit_thousandths -ne 200 -or
        (($hit.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'limit_thousandths,metric,rate_thousandths') {
        throw "Expected the major fault rate and limit in thousandths. $($reply | ConvertTo-Json -Compress)"
    }
    $report = [IO.File]::ReadAllText($path) | ConvertFrom-Json
    $rates = $report.memory.activity
    if ($report.sampled_at -ne $reply.result.sampled_at -or $rates.major_millifaults_per_second -ne $hit.rate_thousandths -or
        $rates.swap_in_millipages_per_second -ne 1000 -or $rates.swap_out_millipages_per_second -ne 2000) {
        throw 'The saved snapshot lost the matching memory activity interval'
    }
    Wait-Focus $local
    $events = Control @('events','--pane',"$remote",'--kind','ssh-health-spike','--timeout','0')
    if (@($events.journal.events).Count -ne 0) { throw 'A CLI wait leaked into the attention inbox' }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
