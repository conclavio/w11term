[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/service-details.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'health-trace'
$mode = Join-Path $fixture 'health-mode'
$release = Join-Path $fixture 'health-release'
$diskMode = Join-Path $fixture 'disk-mode'
$diskTrace = Join-Path $fixture 'disk-trace'
$diskRelease = Join-Path $fixture 'disk-release'
$tick = [char]9

function Test-ChartEdges([string[]]$Labels) {
    $first = $null
    foreach ($label in $Labels) {
        $chart = Find-Element $label
        if (!$chart) { return $false }
        $box = $chart.Current.BoundingRectangle
        if ($box.Width -le 0) { return $false }
        if (!$first) { $first = $box }
        if ([Math]::Abs($box.Left - $first.Left) -gt 2 -or [Math]::Abs($box.Right - $first.Right) -gt 2) { throw "Misaligned $label, $box vs $first" }
    }
    return $true
}
function Test-RankedRow([string]$ProcessId, [string]$Name, [string]$Metric, [string]$Value) {
    $cells = foreach ($label in 'PID','Name',$Metric,$ProcessId,$Name,$Value) {
        $item = Find-Element $label
        if (!$item -or $item.Current.BoundingRectangle.IsEmpty) { return $false }
        $item.Current.BoundingRectangle
    }
    if (!($cells[3].Left -lt $cells[4].Left -and $cells[4].Left -lt $cells[5].Left -and
        [Math]::Abs($cells[0].Left - $cells[3].Left) -lt 2 -and
        [Math]::Abs($cells[1].Left - $cells[4].Left) -lt 2 -and
        [Math]::Abs($cells[2].Right - $cells[5].Right) -lt 2)) { throw "Misaligned $cells" }
    return $true
}

function Write-Snapshot([switch]$Second, [switch]$Cooled, [switch]$Replaced, [switch]$PartialDisk, [switch]$QuietNetwork) {
    $sampleTime = if ($Cooled) { '86471.60' } elseif ($Second) { '86466.35' } else { '86461.10' }
    $totalUser = if ($Second -or $Cooled) { 1200 } else { 1000 }
    $totalIdle = if ($Cooled) { 3800 } elseif ($Second) { 3000 } else { 2400 }
    $boot = '9bad41f7-3825-4cc5-b7e9-28eba53a1615'
    $lines = @('w11term-health-v1', "boot-id${tick}$boot", "uptime${tick}$sampleTime", "load${tick}0.24${tick}0.40${tick}0.32",
        "cpu${tick}cpu${tick}${totalUser}${tick}0${tick}0${tick}$totalIdle")
    foreach ($core in 0..7) {
        $busy = if (($Second -or $Cooled) -and $core -lt 2) { 150 } else { 50 }
        $idle = if (($Second -or $Cooled) -and $core -ge 2) { 250 } else { 150 }
        if ($Cooled) { $idle += 100 }
        $lines += "cpu${tick}cpu${core}${tick}${busy}${tick}0${tick}0${tick}$idle"
    }
    $availableMemory = if ($Second) { 2097152 } else { 5242880 }
    $swapFreeMemory = if ($Second) { 262144 } else { 786432 }
    $lines += @(
        "memory${tick}MemTotal${tick}8388608", "memory${tick}MemAvailable${tick}$availableMemory",
        "memory${tick}MemFree${tick}2097152", "memory${tick}Buffers${tick}131072",
        "memory${tick}Cached${tick}2097152", "memory${tick}SwapTotal${tick}1048576",
        "memory${tick}SwapFree${tick}$swapFreeMemory",
        "mount${tick}21${tick}/${tick}ext4${tick}8:0", "mount${tick}22${tick}/data\040archive${tick}xfs${tick}259:0",
        "mount${tick}23${tick}/archive-bind${tick}xfs${tick}259:0", "mount${tick}42${tick}/net${tick}nfs4${tick}0:50",
        "space-inodes${tick}10000000000${tick}2100000000${tick}7900000000${tick}12000${tick}3000${tick}/",
        "space-inodes${tick}4096${tick}1024${tick}3072${tick}1000${tick}0${tick}/data archive"
    )
    if ($PartialDisk) {
        $lines = @($lines | Where-Object { !($_.StartsWith("mount${tick}22${tick}")) })
        $lines += @("mount-end${tick}partial", "space-end${tick}timed-out")
    }
    if (($Second -or $Cooled) -and !$Replaced) {
        # Seed a distinct peak near the missing-pressure check. The first
        # burst can legitimately age out of the two-minute chart while we
        # inspect processes, browse folders and exercise disk scans.
        $cpuPressure = if ($PartialDisk) { '18.75' } elseif ($Cooled) { '1.25' } else { '15.25' }
        $lines += @(
            "pressure${tick}cpu${tick}some avg10=$cpuPressure avg60=5.00 avg300=3.00 total=550000",
            "pressure${tick}cpu${tick}full avg10=99.99 avg60=90.00 avg300=80.00 total=900000",
            "pressure${tick}memory${tick}some avg10=2.50 avg60=1.20 avg300=0.60 total=51000",
            "pressure${tick}memory${tick}full avg10=0.00 avg60=0.05 avg300=0.02 total=2500",
            "pressure${tick}io${tick}some avg10=7.25 avg60=2.00 avg300=0.75 total=123450"
        )
    }
    $swapIn = if ($Second -or $Cooled) { 101 } else { 100 }
    $swapOut = if ($Second -or $Cooled) { 221 } else { 200 }
    $major = if ($Second -or $Cooled) { 405 } else { 300 }
    $lines += @(
        "memory-activity${tick}pswpin${tick}$swapIn",
        "memory-activity${tick}pswpout${tick}$swapOut",
        "memory-activity${tick}pgmajfault${tick}$major"
    )
    if (!$Cooled) {
        $ethRx = if ($Second) { 11776 } else { 1024 }
        $loRx = if ($Second) { 0 } else { 100 }
        $vethIndex = if ($Second) { 11 } else { 10 }
        $vethRx = if ($Second) { 200 } else { 100 }
        $ethErrors = if ($Second) { 82 } else { 80 }
        $ethDrops = if ($Second) { 14 } else { 7 }
        $ethTxDrops = if ($Second) { 33 } else { 30 }
        $lines += @(
            "network${tick}eth0${tick}2${tick}${ethRx}${tick}2048${tick}${ethErrors}${tick}${ethDrops}${tick}20${tick}${ethTxDrops}",
            "network${tick}lo${tick}1${tick}${loRx}${tick}100${tick}3${tick}6${tick}0${tick}0",
            "network${tick}veth0${tick}${vethIndex}${tick}${vethRx}${tick}100${tick}0${tick}0${tick}0${tick}0",
            "network${tick}quiet0${tick}4${tick}100${tick}200${tick}10${tick}20${tick}30${tick}40",
            "network-end${tick}${sampleTime}${tick}complete"
        )
    } elseif ($QuietNetwork) {
        # Keep eth0's counters unchanged at a later uptime for a real zero delta.
        $lines += @(
            "network${tick}eth0${tick}2${tick}11776${tick}2048${tick}82${tick}14${tick}20${tick}33",
            "network-end${tick}${sampleTime}${tick}complete"
        )
    }
    $readSectors = if ($Second -or $Cooled) { 121 } else { 100 }
    $writtenSectors = if ($Second -or $Cooled) { 242 } else { 200 }
    $busyMs = if ($Second -or $Cooled) { 11150 } else { 8000 }
    $inFlight = if ($Second -or $Cooled) { 2 } else { 7 }
    $seq = if ($Second -or $Cooled) { 22 } else { 20 }
    $nvmeSequence = if ($Replaced) { 16 } else { 15 }
    $timing = if ($Second -or $Cooled) { @(13,125,27,284,23125) } else { @(10,100,20,200,10000) }
    $timingFields = $timing -join $tick
    $lines += @(
        "block-io${tick}259${tick}0${tick}nvme0n1${tick}${nvmeSequence}${tick}${readSectors}${tick}${writtenSectors}${tick}${busyMs}${tick}${inFlight}${tick}${timingFields}",
        "block-io${tick}8${tick}0${tick}sda${tick}18${tick}0${tick}0${tick}0${tick}0",
        "block-io${tick}8${tick}16${tick}sdb${tick}${seq}${tick}${readSectors}${tick}${writtenSectors}${tick}${busyMs}${tick}3",
        "block-io-end${tick}${sampleTime}${tick}complete"
    )
    $lines += 'end'
    [IO.File]::WriteAllText((Join-Path $fixture 'health-sample'), ($lines -join "`n") + "`n")
}

function Show-HealthRow($Element, [hashtable]$Search) {
    # Search from the top in fractions of a viewport. SmallIncrement can
    # spend the entire timeout reaching the process table at high DPI.
    if (!$Search.scroll -or !$Search.scroll.Current.VerticallyScrollable) {
        Move-NativeControlIntoView $Element $Search
        return
    }
    $view = $Search.scroll.Current
    $next = $view.VerticalScrollPercent + [Math]::Max(1.0, $view.VerticalViewSize / 4.0)
    $Search.scroll.SetScrollPercent(-1, [Math]::Min(100.0, $next))
}

function Click-Health([string]$Name) {
    $scroll = @{ scroll = $null }
    $null = Wait-Until "invoke enabled Health button '$Name'" {
        $element = Find-Element $Name $button
        if (!$element -or !$element.Current.IsEnabled) { return }
        if ($element.Current.IsOffscreen) {
            Show-HealthRow $element $scroll
            return
        }
        # A background sample can disable Refresh between IsEnabled and Invoke.
        # Retry only an explicit rejection. Never repeat a successful click.
        try {
            Invoke-Button $element
            return $true
        } catch {
            if ($_.Exception.GetBaseException() -isnot [System.Windows.Automation.ElementNotEnabledException]) {
                throw
            }
        }
    }
}

function Get-HealthChannels([string]$EventName) {
    # Rust can append the event name, channel digits and newline in separate writes.
    # Never select a channel from a prefix such as "process-probe 1" for channel 12.
    $events = [string](Get-Content -LiteralPath $trace -Raw)
    $pattern = '(?m)^' + [regex]::Escape($EventName) + ' ([0-9]+)\r?\n'
    foreach ($record in [regex]::Matches($events, $pattern)) {
        $record.Groups[1].Value
    }
}

function Get-Probes {
    Get-HealthChannels 'probe'
}

function Get-ProcessProbes {
    Get-HealthChannels 'process-probe'
}

function Assert-LiveShell([int]$Pane, [string]$Marker) {
    $inputBytes = [Text.Encoding]::ASCII.GetBytes("`r`n$Marker`r`n")
    $encoded = [Convert]::ToBase64String($inputBytes)
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$encoded)
    try {
        $null = Control @('wait-for-text','--pane',"$Pane",'--timeout','3',$Marker)
    } catch {
        $screen = Control @('get-text','--pane',"$Pane") | ConvertTo-Json -Depth 5 -Compress
        throw "$_ Pane screen: $screen"
    }
}

function Write-ProcessSnapshot([switch]$Second) {
    $uptime = if ($Second) { '101.50' } else { '100.50' }
    $user = if ($Second) { 170 } else { 20 }
    $system = if ($Second) { 20 } else { 10 }
    $coverage = if ($Second) { 'partial' } else { 'complete' }
    $lines = @(
        "process-units${tick}${uptime}${tick}100${tick}4096",
        "process${tick}42${tick}7${tick}${user}${tick}${system}${tick}64000${tick}checker busy",
        "process${tick}33${tick}8${tick}12${tick}1${tick}128000${tick}database",
        "process-end${tick}$coverage"
    )
    [IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), ($lines -join "`n") + "`n")
}

Write-Snapshot
Write-ProcessSnapshot
[IO.File]::WriteAllText((Join-Path $fixture 'process-details-mode'), 'same-directory')
[IO.File]::WriteAllText($mode, 'hold')
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $local = ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    # A folder from an earlier Files visit must not take precedence over
    # the process that opened the new visit.
    Run-Palette 'SFTP files'
    $null = Wait-Until 'prior Files visit to the fixture root' {
        (Find-Element 'data archive/' $button) -and (Find-Element 'work area/' $button)
    }
    Click-Health 'Close files'
    $null = Wait-Until 'prior Files visit closed' { !(Find-Element 'Close files' $button) }
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'SSH Health')
    $first = Wait-Until 'the Health exec request reaches the fixture before its reply' {
        Get-Probes | Select-Object -First 1
    }
    $shell = @(Get-Content -LiteralPath (Join-Path $fixture 'pty-trace'))[0]
    if ($first -eq $shell) { throw 'Health reused the shell channel' }
    $null = Wait-Until 'Refresh is disabled while the first sample is held' {
        $refresh = Find-Element 'Refresh SSH Health' $button
        $refresh -and !$refresh.Current.IsEnabled
    }
    Assert-LiveShell $remote 'shell-live-before-health/'
    if (Find-Element 'CPU') { throw 'The fixture has not replied to the Health probe' }

    [IO.File]::WriteAllText($mode, 'sample')
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'the first reading appears without inventing CPU utilization' {
        (Find-Element 'CPU') -and (Find-Element ('Measuring' + [char]0x2026)) -and
            (Find-Element '5.0 GiB available of 8.0 GiB') -and
            (Find-Element 'Pressure data unavailable')
    }
    $dot = ' ' + [char]0xb7 + ' '
    $measuring = 'Measuring traffic' + [char]0x2026
    $measuringProblems = 'Measuring errors and drops' + [char]0x2026
    $measuringIo = 'Measuring I/O' + [char]0x2026
    Set-NativeExpansion 'Disk I/O' $true
    $null = Wait-Until 'Disk I/O shows the current queue while rates are still measuring' {
        (Find-Element '3 devices') -and (Find-Element "nvme0n1${dot}$measuringIo${dot}7 in flight")
    }
    Set-NativeExpansion 'Disk I/O' $false
    Set-NativeExpansion 'Network' $true
    $null = Wait-Until 'first network sample discovers interfaces without inventing rates' {
        (Find-Element '4 interfaces') -and (Find-Element "eth0${dot}$measuring") -and
            (Find-Element "eth0${dot}$measuringProblems")
    }
    $waitingForTraffic = 'Waiting for comparable traffic samples' + [char]0x2026
    Click-Health 'Show history for eth0'
    $null = Wait-Until 'network history waits for comparable rates' { Find-Element $waitingForTraffic }
    # Let the five-second sampler consume each new interval once. Racing it
    # with manual Refresh can immediately replace the rates with zero deltas.
    Write-Snapshot -Second
    $null = Wait-Until 'the combined CPU usage uses two snapshots' { Find-Element '25%' }
    # Keep the measured interval on screen while UI Automation walks the
    # network, disk and pressure rows. A periodic sample of the exact same
    # fixture uptime would clear all the rates before the checks finish.
    Remove-Item -LiteralPath $release -ErrorAction Stop
    [IO.File]::WriteAllText($mode, 'hold')
    $null = Wait-Until 'per-interface traffic distinguishes zero from reset and replacement' {
        (Find-Element "eth0${dot}RX 2.0 KiB/s${dot}TX 0 B/s") -and
            (Find-Element "lo${dot}$measuring") -and (Find-Element "veth0${dot}$measuring")
    }
    $null = Wait-Until 'packet counts show interval increases, a quiet link, and a reset link' {
        (Find-Element "4 interfaces${dot}1 with errors or drops") -and
            (Find-Element "eth0${dot}RX errors 2, drops 7${dot}TX errors 0, drops 3") -and
            (Find-Element "quiet0${dot}No errors or drops") -and (Find-Element "lo${dot}$measuringProblems") -and
            (Find-Element "veth0${dot}$measuringProblems")
    }
    $rxHistory = "eth0 RX history${dot}Peak 2.0 KiB/s"
    $packetPeak = "eth0${dot}Peak packet increases${dot}RX errors 2, drops 7${dot}TX errors 0, drops 3"
    $null = Wait-Until 'the open network histories distinguish traffic from known zero' {
        (Find-Element $rxHistory) -and (Find-Element "eth0 TX history${dot}Peak 0 B/s") -and
            (Find-Element $packetPeak)
    }
    Click-Health 'Show history for veth0'
    $null = Wait-Until 'the replacement interface opens without inheriting history' {
        (Find-Element $waitingForTraffic) -and (Find-Element 'Hide history for veth0' $button) -and
            !(Find-Element $rxHistory) -and !(Find-Element $packetPeak)
    }
    Set-NativeExpansion 'Network' $false
    Set-NativeExpansion 'Disk I/O' $true
    $null = Wait-Until 'Disk I/O shows the busy device, the quiet device, and the replaced device' {
        (Find-Element "3 devices${dot}Busiest 60%") -and
            (Find-Element "nvme0n1${dot}60% busy${dot}2 in flight") -and
            (Find-Element "nvme0n1${dot}Read 2.0 KiB/s${dot}Write 4.0 KiB/s") -and
            (Find-Element "nvme0n1${dot}Read wait 8.333 ms${dot}Write wait 12.000 ms${dot}Avg queue 2.500") -and
            (Find-Element "sda${dot}0% busy${dot}0 in flight") -and
            (Find-Element "sdb${dot}$measuringIo${dot}3 in flight")
    }
    Click-Health 'Show history for nvme0n1'
    $diskPeak = "nvme0n1 busy history${dot}Peak 60%"
    $null = Wait-Until 'Disk I/O history plots busy time, reads, and writes' {
        (Find-Element $diskPeak) -and
            (Find-Element "nvme0n1 Read history${dot}Peak 2.0 KiB/s") -and
            (Find-Element "nvme0n1 Write history${dot}Peak 4.0 KiB/s") -and
            (Find-Element "nvme0n1 Read wait history${dot}Peak 8.333 ms") -and
            (Find-Element "nvme0n1 Write wait history${dot}Peak 12.000 ms") -and
            (Find-Element "nvme0n1 Avg queue history${dot}Peak 2.500")
    }
    Set-NativeExpansion 'Disk I/O' $false
    $null = Wait-Until 'the pressure summary names all three resources' {
        Find-Element "10 s${dot}CPU 15.25%${dot}Memory 2.50%${dot}I/O 7.25%"
    }
    Set-NativeExpansion 'Pressure stalls' $true
    $null = Wait-Until 'pressure details preserve windows, zero, and unavailable readings' {
        (Find-Element "CPU some${dot}10 s${dot}15.25%") -and
            (Find-Element "CPU some${dot}5 min${dot}3.00%") -and
            (Find-Element "Memory full${dot}10 s${dot}0.00%") -and
            (Find-Element "Memory full${dot}1 min${dot}0.05%") -and
            (Find-Element "I/O full${dot}10 s${dot}unavailable") -and
            !(Find-Element 'CPU full') -and !(Find-Element '99.99%')
    }
    $pressurePeak = "CPU some history${dot}Peak 15.25%"
    $null = Wait-Until 'pressure history plots measured zero and skips unavailable metrics' {
        (Find-Element "Last 2 minutes${dot}10 s averages${dot}Scale 0$([char]0x2013)15.25%") -and
            (Find-Element $pressurePeak) -and (Find-Element "Memory full history${dot}Peak 0.00%") -and
            (Find-Element "I/O some history${dot}Peak 7.25%") -and
            !(Find-Element "I/O full history${dot}Peak 0.00%") -and
            !(Find-Element "CPU full history${dot}Peak 99.99%")
    }
    Set-NativeExpansion 'Pressure stalls' $false
    if (Get-ProcessProbes) { throw 'Health requested process data while CPU and Memory were collapsed' }

    Set-NativeExpansion 'CPU' $true
    $null = Wait-Until 'expanding CPU requests process data' { Get-ProcessProbes | Select-Object -First 1 }
    Assert-LiveShell $remote 'shell-live-during-process-scan/'
    $null = Wait-Until 'the quiet aggregate shows its hot and idle logical CPUs' {
        (Find-Element 'CPU 0') -and (Find-Element 'CPU 7') -and
            (Find-Element '100%') -and (Find-Element '0%') -and
            (Find-Element "Total CPU history${dot}Peak 25%" -Visible) -and
            (Find-Element "CPU 0 history${dot}Peak 100%") -and
            (Find-Element "CPU 7 history${dot}Peak 0%")
    }
    [IO.File]::WriteAllText($mode, 'sample')
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'initial process data needs a second CPU counter' {
        Find-Element ('Waiting for a second process sample' + [char]0x2026)
    }
    Write-ProcessSnapshot -Second
    Write-Snapshot -Cooled -QuietNetwork
    $null = Wait-Until 'the current CPU cools off while history retains the spike' {
        (Find-Element '0%') -and !(Find-Element '25%') -and
            (Find-Element "Total CPU history${dot}Peak 25%" -Visible) -and
            (Find-Element "CPU 0 history${dot}Peak 100%")
    }
    $null = Wait-Until 'ranked CPU can exceed one busy logical CPU and reports partial data' {
        (Test-RankedRow '42' 'checker busy' 'CPU %' '160.0%') -and
            (Test-ChartEdges @("Total CPU history$($dot)Peak 25%","CPU 0 history$($dot)Peak 100%","CPU 7 history$($dot)Peak 0%")) -and
            (Find-Element 'Partial process sample')
    }
    # A second read of the same fixture uptime would be incomparable.
    Remove-Item -LiteralPath $release -ErrorAction Stop
    [IO.File]::WriteAllText($mode, 'hold')
    # Check the earlier peaks immediately after the quiet sample. The process,
    # Files and journal round trips can outlast the two-minute chart window.
    Set-NativeExpansion 'Pressure stalls' $true
    $null = Wait-Until 'pressure history retains the burst as the current reading falls' {
        (Find-Element "CPU some${dot}10 s${dot}1.25%") -and (Find-Element $pressurePeak)
    }
    Set-NativeExpansion 'Pressure stalls' $false
    Set-NativeExpansion 'Disk I/O' $true
    $null = Wait-Until 'Disk I/O history retains the previous peak after cooling' {
        (Find-Element $diskPeak) -and
            (Find-Element "nvme0n1 Read wait history${dot}Peak 8.333 ms") -and
            (Find-Element "nvme0n1${dot}0% busy${dot}2 in flight")
    }
    Set-NativeExpansion 'Disk I/O' $false
    Set-NativeExpansion 'Network' $true
    Click-Health 'Show history for eth0'
    $null = Wait-Until 'a quiet eth0 interval keeps the earlier packet and throughput peaks' {
        (Find-Element "eth0${dot}No errors or drops") -and
            (Find-Element $packetPeak) -and (Find-Element $rxHistory)
    }
    Click-Health "Inspect network peak${dot}eth0${dot}RX drops 7"
    $null = Wait-Until 'live network peak selects the older spike after a quiet refresh' {
        (Find-Element 'Recent SSH Health history') -and
            (Find-Element "Packet drops interval history${dot}RX 7${dot}TX 3") -and
            (Find-Element "Network interval history${dot}eth0${dot}Interface index 2${dot}RX 2.0 KiB/s${dot}TX 0 B/s")
    }
    Click-Health 'Return to SSH Health'
    $null = Wait-Until 'return keeps the live interface history open' {
        (Find-Element 'Hide history for eth0' $button) -and (Find-Element $packetPeak)
    }
    Set-NativeExpansion 'Network' $false
    # Returning requests a fresh sample. Hold it until the ranked row is
    # selected so the repeated fixture timestamp cannot clear its CPU rate.
    Click-Health "Inspect CPU process checker busy${dot}PID 42"
    [IO.File]::WriteAllText($mode, 'sample')
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'CPU ranking opens the selected live process' {
        (Find-Element "checker busy${dot}PID 42") -and (Find-Element '/usr/bin/worker') -and
            !(Find-Element 'Filter processes') -and !(Find-Element 'Back to processes')
    }
    Assert-LiveShell $remote 'shell-live-in-ranked-process/'
    Click-Health 'Open working directory in Files'
    $null = Wait-Until 'Files lists the ranked process working directory' {
        (Find-Element '/work area') -and (Find-Element 'working-note.txt' $button) -and
            !(Find-Element 'Back to Health' $button)
    }
    Click-Health 'Go back in active view'
    $null = Wait-Until 'immediate toolbar Back restores the same ranked process without closing Health' {
        (Find-Element "checker busy${dot}PID 42") -and (Find-Element '/usr/bin/worker') -and
            (Find-Element 'Open working directory in Files' $button -Visible) -and
            (Find-Element 'Back to Health' $button) -and !(Find-Element 'Close files' $button)
    }
    # Reopening the same folder must start a new visit even if its path
    # matches the last directory in Files history.
    Click-Health 'Open working directory in Files'
    $null = Wait-Until 'reopen the working directory from the restored process' {
        (Find-Element '/work area') -and (Find-Element 'working-note.txt' $button) -and
            !(Find-Element 'Back to Health' $button)
    }
    Click-Health 'reports/'
    Click-Health 'Open folder'
    $null = Wait-Until 'browse a child within this Files visit' { Find-Element 'run.txt' $button }
    Click-Health 'Go back in active view'
    $null = Wait-Until 'Back first restores the process working directory' {
        (Find-Element '/work area') -and (Find-Element 'working-note.txt' $button)
    }
    # The two arrows inside Files can cross the Health visit boundary.
    # Going back and forward there must leave the window return point intact.
    Click-Health 'Back'
    $null = Wait-Until 'Files Back can still reach an older visit' {
        (Find-Element 'data archive/' $button) -and (Find-Element 'work area/' $button)
    }
    Click-Health 'Forward'
    $null = Wait-Until 'Files Forward revisits the process folder' {
        (Find-Element '/work area') -and (Find-Element 'working-note.txt' $button)
    }
    Click-Health 'Go back in active view'
    $null = Wait-Until 'Back returns to the selected CPU process instead of older Files history' {
        (Find-Element "checker busy${dot}PID 42") -and (Find-Element '/usr/bin/worker') -and
            (Find-Element 'Open working directory in Files' $button) -and
            (Find-Element 'Back to Health' $button) -and !(Find-Element 'Close files' $button)
    }
    Click-Health 'Go back in active view'
    $null = Wait-Until 'Back reveals the CPU ranking even if a new sample removed the CPU rate' {
        (Find-Element "Total CPU history${dot}Peak 25%") -and
            ((Find-Element "Inspect CPU process checker busy${dot}PID 42" $button -Visible) -or
             (Find-Element 'Top CPU processes' -Visible))
    }
    Set-NativeExpansion 'CPU' $false
    Set-NativeExpansion 'Memory' $true
    $null = Wait-Until 'memory and swap charts retain earlier peaks alongside current readings' {
        (Find-Element 'Free') -and (Find-Element 'Cache and reclaimable memory') -and
            (Find-Element '5.0 GiB available of 8.0 GiB') -and
            (Find-Element '256.0 MiB of 1.0 GiB') -and
            (Find-Element "RAM used history${dot}Peak 75%") -and
            (Find-Element "Swap used history${dot}Peak 75%") -and
            (Find-Element "Swap in history${dot}Peak 0.190 pages/s") -and
            (Find-Element "Swap out history${dot}Peak 4.000 pages/s") -and
            (Find-Element "Major page faults history${dot}Peak 20.000 faults/s")
    }
    $paging = (Control @('ssh-health-history','--pane',"$remote")).history.buckets |
        Where-Object { $_.peaks.memory.activity.swap_out_millipages_per_second -eq 4000 }
    if (!$paging) { throw 'The retained history lost the measured swap-out peak' }
    $null = Wait-Until 'memory chart edges align' {
        Test-ChartEdges @("RAM used history$($dot)Peak 75%","Swap used history$($dot)Peak 75%","Major page faults history$($dot)Peak 20.000 faults/s")
    }
    $memoryScroll = @{ scroll = $null }
    $inspectMemory = "Inspect memory process checker busy${dot}PID 42"
    try {
        $null = Wait-Until 'memory ranks by reported RSS while CPU is collapsed' {
            # Reveal the second row button before measuring the first row.
            # Its text can still be clipped when the first row enters view.
            $row = Find-Element $inspectMemory $button
            if (!$row) { return }
            if ($row.Current.IsOffscreen) {
                Show-HealthRow $row $memoryScroll
                return
            }
            (Test-RankedRow '33' 'database' 'RSS' '500.0 MiB') -and
                (Find-Element 'Resident memory includes shared pages')
        }
    } catch {
        $cells = foreach ($label in 'PID','Name','RSS','33','database','500.0 MiB',$inspectMemory,'Resident memory includes shared pages') {
            $item = Find-Element $label
            if (!$item) { "$label missing" } else { "$label $($item.Current.BoundingRectangle) offscreen=$($item.Current.IsOffscreen)" }
        }
        throw "$_ Memory table at $($memoryScroll.scroll.Current.VerticalScrollPercent)%: $($cells -join ', ')"
    }
    Click-Health $inspectMemory
    [IO.File]::WriteAllText((Join-Path $fixture 'process-service-current-start'), '7')
    [IO.File]::WriteAllText((Join-Path $fixture 'services-mode'), 'sample')
    $serviceTrace = Join-Path $fixture 'services-trace'
    [IO.File]::WriteAllText($serviceTrace, '')
    [IO.File]::WriteAllText((Join-Path $fixture 'journal-output'), "Journal for the ranked process`n")
    [IO.File]::WriteAllText((Join-Path $fixture 'service-details-mode'), 'ok')
    [IO.File]::WriteAllText((Join-Path $fixture 'service-details-output'),
        "Id=worker@canonical.service`nNames=worker@canonical.service worker@demo.service`nLoadState=loaded`nActiveState=active`nMainPID=65`n")
    [IO.File]::WriteAllText((Join-Path $fixture 'service-dependencies-output'),
        "Id=worker@canonical.service`nLoadState=loaded`nRequires=cache.service`n")
    [IO.File]::WriteAllText((Join-Path $fixture 'related-service-details-output'),
        "Id=cache.service`nLoadState=loaded`nDescription=Worker cache`n")
    $ownerName = "Canonical unit${dot}worker@canonical.service"
    Click-Health 'Inspect owning service'
    $null = Wait-Until 'the worker opens its service even when another PID is main' {
        $runtime = Get-ServiceDetails 'runtime'
        $runtime -and $runtime.Contains("Main PID${dot}65") -and
            (Find-Element $ownerName) -and (Find-Element 'From PID 42') -and
            (Find-Element 'Back to process details' $button) -and !(Find-Element 'Service journal')
    }
    $events = @(Get-Content -LiteralPath $serviceTrace)
    if ($events.Count -ne 2 -or $events[0] -notmatch '^process-service [0-9]+ 42 7$' -or
        $events[1] -notmatch '^details [0-9]+$' -or $events[1] -eq "details $shell") {
        throw "Expected one PID check and service inspection without reading the journal. Got $events"
    }
    Click-Health 'Dependencies'
    Click-Health 'Inspect related service cache.service'
    $null = Wait-Until 'a dependency has its own return path' {
        (Find-Element 'Worker cache') -and (Find-Element 'Back to dependencies' $button) -and
            !(Find-Element 'From PID 42')
    }
    Click-Health 'Go back in active view'
    $null = Wait-Until 'Back restores dependencies' { Find-Element 'Inspect related service cache.service' $button }
    Click-Health 'Go back in active view'
    $null = Wait-Until 'Back restores the owning unit' {
        (Find-Element $ownerName) -and (Find-Element 'From PID 42')
    }
    Click-Health 'Go back in active view'
    $null = Wait-Until 'the owning unit returns to the same ranked process' {
        (Find-Element "checker busy${dot}PID 42") -and (Find-Element 'Open process service journal' $button)
    }
    Click-Health 'Open process service journal'
    $null = Wait-Until 'exact service log from the inspected PID' {
        $log = Find-Element 'Service journal'
        if ($log) {
            $text = $log.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
            $text.Contains('Journal for the ranked process') -and (Find-Element 'worker@demo.service') -and
                (Find-Element 'From PID 42')
        }
    }
    Assert-LiveShell $remote 'journal-live/'
    Click-Health 'Back to process details'
    $null = Wait-Until 'the same inspector returns without looking up another PID' {
        (Find-Element '/usr/bin/worker') -and (Find-Element 'Profile this process' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'process-service-current-start'), '8')
    Click-Health 'Inspect owning service'
    $null = Wait-Until 'a reused PID cannot open a different service' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('This PID now belongs to a different process.') }) -and
            !(Find-Element $ownerName)
    }
    Click-Health 'Back to process details'
    $null = Wait-Until 'the journal shortcut is still available' { Find-Element 'Open process service journal' $button }
    Click-Health 'Open process service journal'
    $null = Wait-Until 'a changed process cannot read another service journal' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('This PID now belongs to a different process.') }) -and
            !(Find-Element 'Service journal')
    }
    $events = Get-Content -LiteralPath $serviceTrace
    if (@($events -match '^process-service [0-9]+ 42 7$').Count -ne 4 -or
        @($events -match '^details ').Count -ne 1 -or
        @($events -match '^journal ').Count -ne 1 -or ($events -contains "journal $shell")) {
        throw "Expected four identity checks, one unit inspection and one service journal. Got $events"
    }
    Click-Health 'Back to process details'
    $null = Wait-Until 'the second memory row opens its own process' {
        (Find-Element '/usr/bin/worker') -and (Find-Element "checker busy${dot}PID 42")
    }
    $details = @(Get-HealthChannels 'process-details')
    if ($details.Count -ne 2 -or $details -contains $shell) { throw 'Unexpected process detail channels' }
    Click-Health 'Back to Health'
    $null = Wait-Until 'Memory is still expanded and CPU is still collapsed' {
        (Find-Element 'Cache and reclaimable memory') -and (Find-Element 'Top memory processes') -and
            (Find-Element $inspectMemory $button -Visible) -and !(Find-Element 'Top CPU processes')
    }
    Set-NativeExpansion 'Memory' $false
    $processCount = @(Get-ProcessProbes).Count
    $probeCount = @(Get-Probes).Count
    Click-Health 'Refresh SSH Health'
    $null = Wait-Until 'ordinary sampling continues after closing the process sections' {
        @(Get-Probes).Count -gt $probeCount
    }
    if (@(Get-ProcessProbes).Count -ne $processCount) { throw 'Health continued collecting process details' }
    Set-NativeExpansion 'Disk' $true
    $null = Wait-Until 'disk includes local and remote mountpoints' {
        (Find-Element '/data archive') -and (Find-Element '/net') -and (Find-Element "nfs4${dot}0:50")
    }
    $null = Wait-Until 'inode exhaustion is visible despite free bytes' {
        $labels = Get-NativeTextLabels
        ($labels -like '*Inodes 75% used*3000 of 12000 free*') -and
            ($labels -like '*Inodes exhausted*0 of 1000 free*')
    }
    Set-NativeExpansion 'Disk' $false
    Set-NativeExpansion 'Disk I/O' $true
    $null = Wait-Until 'the previously selected disk still shows history after inspecting processes' {
        Find-Element 'Hide history for nvme0n1' $button
    }
    Click-Health 'Browse mountpoints for nvme0n1'
    $null = Wait-Until 'the device browser shows its bind mounts and excludes other filesystems' {
        (Find-Element 'Device 259:0') -and (Find-Element 'Scan disk /data archive' $button) -and
            (Find-Element 'Scan disk /archive-bind' $button) -and !(Find-Element 'Scan disk /net' $button) -and
            !(Find-Element 'Scan disk /' $button)
    }
    if (Get-Content -LiteralPath $diskTrace) { throw 'Disk scanned before selecting a mount' }
    [IO.File]::WriteAllText($diskMode, 'hold')
    Click-Health 'Scan disk /data archive'
    $rootScan = '^scan [0-9]+ 22 /data archive device=259:0$'
    $null = Wait-Until 'mount ID, device number and path reach the tool-only disk channel' {
        Get-Content -LiteralPath $diskTrace | Where-Object { $_ -match $rootScan }
    }
    $browseScan = 'Open scanned directory in Files'
    if (Find-Element $browseScan $button) { throw 'A pending disk scan offered an SFTP handoff' }
    Assert-LiveShell $remote 'shell-live-during-disk-scan/'
    [IO.File]::WriteAllText($diskMode, 'sample')
    [IO.File]::WriteAllText($diskRelease, '')
    $null = Wait-Until 'largest directories are sorted by allocated bytes' {
        $logs = Find-Element 'Scan directory logs' $button -Visible
        $media = Find-Element 'Scan directory media' $button -Visible
        $logs -and $media -and $logs.Current.BoundingRectangle.Top -lt $media.Current.BoundingRectangle.Top
    }
    Write-Snapshot -Cooled -PartialDisk
    Click-Health 'Refresh SSH Health'
    $null = Wait-Until 'the incomplete disk sample keeps the current directory scan' {
        (Find-Element 'Mount inventory is partial.') -and
            (Find-Element 'Filesystem capacity sampling timed out.') -and
            (Find-Element 'Scan directory logs' $button)
    }
    $partial = (Control @('ssh-health-snapshot','--pane',"$remote")).snapshot
    $diskRoot = $partial.mounts | Where-Object path -eq '/'
    if ($partial.mount_coverage -ne 'partial' -or $partial.capacity_coverage -ne 'timed_out' -or
        $diskRoot.inodes.total -ne 12000 -or $diskRoot.inodes.free -ne 3000 -or
        $diskRoot.space.available_bytes -ne 7900000000 -or $partial.memory.available_bytes -ne 5368709120 -or
        @($partial.cpu.logical_cpus).Count -ne 8) {
        throw 'The snapshot reply lost disk coverage or valid disk, CPU, or memory readings'
    }
    Write-Snapshot -Cooled
    Click-Health 'Refresh SSH Health'
    $null = Wait-Until 'complete disk coverage returns without leaving the scan' {
        (Find-Element 'Scan directory logs' $button) -and !(Find-Element 'Mount inventory is partial.')
    }
    Click-Health 'Scan directory logs'
    $null = Wait-Until 'a partial child scan still shows finished directories' {
        (Find-Element 'Partial disk scan') -and (Find-Element 'Scan directory old' $button)
    }
    $beforeFiles = @(Get-Content -LiteralPath $diskTrace | Where-Object { $_ -match '^scan ' }).Count
    Click-Health $browseScan
    $null = Wait-Until 'Files lists the scanned directory under the mount with a space' {
        (Find-Element 'disk-scan-note.txt') -and (Find-Element 'Close files' $button) -and
            !(Find-Element 'Scan directory old' $button)
    }
    Assert-LiveShell $remote 'shell-live-during-scan-files/'
    Click-Health 'Close files'
    $null = Wait-Until 'closing Files restores the same partial scan and its parent navigation' {
        (Find-Element 'Partial disk scan') -and (Find-Element 'Scan directory old' $button) -and
            (Find-Element $browseScan $button) -and !(Find-Element 'Close files' $button)
    }
    if (@(Get-Content -LiteralPath $diskTrace | Where-Object { $_ -match '^scan ' }).Count -ne $beforeFiles) {
        throw 'Browsing the scanned directory unnecessarily repeated the disk scan'
    }
    Click-Health 'Up'
    $null = Wait-Until 'Up rescans the parent on the same mount' {
        (Find-Element 'Scan directory logs' $button) -and
            @(Get-Content -LiteralPath $diskTrace | Where-Object { $_ -match $rootScan }).Count -eq 2
    }
    Remove-Item -LiteralPath $diskRelease -ErrorAction Stop
    [IO.File]::WriteAllText($diskMode, 'hold')
    Click-Health 'Rescan'
    $scan = Wait-Until 'the rescan is held before cancellation' {
        $requests = @(Get-Content -LiteralPath $diskTrace | Where-Object { $_ -match $rootScan })
        if ($requests.Count -eq 3) { $requests[-1] }
    }
    $scanChannel = $scan.Split(' ')[1]
    Click-Health 'Stop disk scan'
    $null = Wait-Until 'Stop closes only the disk scan channel' {
        (Find-Element 'Disk scan stopped') -and ((Get-HealthChannels 'close') -contains $scanChannel)
    }
    Click-Health 'Mounts'
    $null = Wait-Until 'the scoped mount list returns without starting a scan' {
        (Find-Element 'Scan disk /data archive' $button) -and !(Find-Element 'Scan disk /net' $button)
    }
    Write-Snapshot -Cooled -Replaced
    Click-Health 'Refresh SSH Health'
    $null = Wait-Until 'a replacement device retires the original mount list' {
        (Find-Element 'The selected block device changed or is unavailable.') -and
            !(Find-Element 'Scan disk /data archive' $button)
    }
    Click-Health 'Back to Disk I/O'
    Click-Health 'Show history for nvme0n1'
    $waitingForDisk = 'Waiting for comparable disk samples' + [char]0x2026
    $null = Wait-Until 'a replacement disk starts new history' {
        (Find-Element $waitingForDisk) -and !(Find-Element $diskPeak)
    }
    Set-NativeExpansion 'Disk I/O' $false
    Set-NativeExpansion 'Pressure stalls' $true
    $null = Wait-Until 'recent pressure history stays available when the current sample omits it' {
        (Find-Element 'This Linux host did not report pressure stall data.') -and
            (Find-Element "CPU some history${dot}Peak 18.75%")
    }
    Set-NativeExpansion 'Pressure stalls' $false

    [IO.File]::WriteAllText($mode, 'reject')
    Click-Health 'Refresh SSH Health'
    $null = Wait-Until 'a refused probe preserves the last good reading' {
        (Find-Element 'The server rejected the SSH exec request for SSH Health') -and
            (Find-Element '5.0 GiB available of 8.0 GiB')
    }
    [IO.File]::WriteAllText($mode, 'oversize')
    Click-Health 'Refresh SSH Health'
    $null = Wait-Until 'a large reply hits the output cap' {
        Find-Element 'Remote SSH Health output exceeds its byte limit'
    }

    Remove-Item -LiteralPath $release -ErrorAction Stop
    [IO.File]::WriteAllText($mode, 'hold')
    $beforeClose = @(Get-ProcessProbes).Count
    Set-NativeExpansion 'Memory' $true
    $channel = Wait-Until 'a later Health process scan is held' {
        $probes = @(Get-ProcessProbes)
        if ($probes.Count -gt $beforeClose) { $probes[-1] }
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until "leaving the SSH pane closes Health channel $channel" {
        (Get-HealthChannels 'close') -contains $channel
    }
    $null = Wait-Until 'leaving the SSH pane retires its readings' {
        (Find-Element 'Select a connected Linux SSH pane') -and
            !(Find-Element 'Disk I/O') -and
            !(Find-Element '5.0 GiB available of 8.0 GiB') -and
            !(Find-Element "Total CPU history${dot}Peak 25%" -Visible) -and
            !(Find-Element "RAM used history${dot}Peak 75%")
    }
    Click-Health 'Close SSH Health'
    Run-Palette 'SSH Health'
    $null = Wait-Until 'Health is also reachable from the palette on a local pane' {
        Find-Element 'Select a connected Linux SSH pane'
    }
    Click-Health 'Close SSH Health'
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $count = @(Get-Probes).Count
    Assert-LiveShell $remote 'shell-live-after-health/'
    Start-Sleep -Milliseconds 5500
    if (@(Get-Probes).Count -ne $count) { throw 'Health kept sampling after closing the sidebar' }
    [IO.File]::WriteAllText($mode, 'sample')
    [IO.File]::WriteAllText((Join-Path $fixture 'profile-start-ticks'), '7')
    Run-Palette 'SSH Health'
    $null = Wait-Until 'a fresh Health overview' { Find-Element 'Memory' }
    Set-NativeExpansion 'Memory' $true
    Click-Health "Inspect memory process checker busy${dot}PID 42"
    Click-Health 'Profile this process'
    $null = Wait-Until 'the selected identity is locked into a draft' {
        (Find-Element 'Linux process ID: 42') -and !(Find-Element 'Record CPU profile' $button)
    }
    Click-Health 'Go back in active view'
    $null = Wait-Until 'Back restores the inspected worker in SSH Health' {
        (Find-Element '/usr/bin/worker') -and (Find-Element 'Profile this process' $button) -and
            !(Find-Element 'Review CPU profile' $button)
    }
    Click-Health 'Profile this process'
    $null = Wait-Until 'the same worker can be profiled again' { Find-Element 'Linux process ID: 42' }
    $duration = Find-Element 'Duration in seconds' ([System.Windows.Automation.ControlType]::Edit)
    $duration.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('2')
    Click-Health 'Review CPU profile'
    $null = Wait-Until 'the verified process can be recorded' {
        (Find-Element "PID 42${dot}worker") -and (Find-Element 'Record CPU profile' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'profile-start-ticks'), '8')
    Click-Health 'Review CPU profile'
    $null = Wait-Until 'a recycled PID invalidates the draft approval' {
        (Find-Element 'This PID now belongs to a different process. Select a current process in SSH Health.') -and
            !(Find-Element 'Record CPU profile' $button)
    }
    # Opening the capture drawer can leave just 21 columns for the shell.
    Assert-LiveShell $remote 'profile-live/'
    Click-Health 'Close CPU flame graph'
    [IO.File]::WriteAllText((Join-Path $fixture 'profile-start-ticks'), '7')
    Run-Palette 'SSH Health'
    $null = Wait-Until 'fresh overview for tracing' { Find-Element 'Memory' }
    Set-NativeExpansion 'Memory' $true
    Click-Health "Inspect memory process checker busy${dot}PID 42"
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $bounds = $root.Current.BoundingRectangle
    $tabItem = [System.Windows.Automation.ControlType]::TabItem
    Click-Health 'Trace this process'
    $saveTrace = 'Trace and save' + [char]0x2026
    $null = Wait-Until 'trace draft is bound to the inspected process' {
        (Find-Element 'Linux process ID: 42') -and !(Find-Element 'Syscall capture SSH pane') -and
            !(Find-Element 'Syscall capture target') -and !(Find-Element $saveTrace $button)
    }
    Wait-Focus $remote
    if ((Find-Element 'Syscall trace viewer' $tabItem) -or !$bounds.Equals($root.Current.BoundingRectangle)) {
        throw 'The Health draft changed tabs or moved the outer window'
    }
    Assert-LiveShell $remote 'trace-draft/'
    Click-Health 'Review syscall capture'
    $null = Wait-Until 'reviewed trace can be captured' {
        (Find-Element "PID 42${dot}/bin/sh") -and (Find-Element $saveTrace $button).Current.IsEnabled
    }
    Click-Health $saveTrace
    $dialog = Wait-OwnedDialog 'Save syscall trace'
    $null = Wait-Until 'cancel the trace destination' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancel returns to the reviewed Health draft' {
        (Find-Element $saveTrace $button).Current.IsEnabled -and !(Find-Element 'Syscall trace viewer' $tabItem)
    }
    if (Test-Path -LiteralPath (Join-Path $fixture 'syscall-started')) { throw 'Cancel started tracing' }
    [IO.File]::WriteAllText((Join-Path $fixture 'profile-start-ticks'), '8')
    Click-Health 'Review syscall capture'
    $null = Wait-Until 'a recycled PID blocks tracing an unrelated process' {
        (Find-Element 'This PID now belongs to a different process. Select a current process in SSH Health.') -and
            !(Find-Element $saveTrace $button)
    }
    Click-Health 'Go back in active view'
    Wait-Focus $remote
    $null = Wait-Until 'Back dismisses the draft without opening a viewer' {
        (Find-Element '/usr/bin/worker') -and (Find-Element 'Trace this process' $button) -and
            !(Find-Element 'Syscall trace viewer' $tabItem)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'profile-start-ticks'), '7')
    Click-Health 'Trace this process'
    Click-Health 'Review syscall capture'
    Click-Health $saveTrace
    $dialog = Wait-OwnedDialog 'Save syscall trace'
    $destination = Join-Path $State 'Health worker.strace'
    $null = Wait-Until 'enter the trace output path' { [FixtureDialog]::SetTimestampedFilename($dialog, $destination, 'syscall-trace.strace') }
    $null = Wait-Until 'confirm the trace output path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the viewer takes ownership of the approved job' {
        (Test-Path -LiteralPath (Join-Path $fixture 'syscall-started')) -and
            (Find-Element 'Stop syscall capture' $button -Visible)
    }
    Click-Health 'Stop syscall capture'
    $null = Wait-Until 'the saved trace is open' {
        (Test-Path -LiteralPath $destination) -and
            (Get-NativeTextLabels | Where-Object { $_.StartsWith('Saved syscall trace') -and $_.Contains('Health worker.strace') })
    }
    Click-Health 'Go back in active view'
    Wait-Focus $remote
    $null = Wait-Until 'Back from results restores the Health inspection and keeps the viewer tab' {
        (Find-Element '/usr/bin/worker') -and (Find-Element 'Trace this process' $button) -and
            (Find-Element 'Syscall trace viewer' $tabItem)
    }
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'The capture round trip changed the window' }
    Assert-LiveShell $remote 'trace-return/'
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
