[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$dot = ' ' + [char]0xb7 + ' '
$atLeast = [char]0x2265
$watch = 'Pause on health spike' + [char]0x2026
$diskTrace = Join-Path $fixture 'disk-trace'
[IO.File]::WriteAllText($diskTrace, '')
[IO.File]::WriteAllText((Join-Path $fixture 'disk-mode'), 'normal')

function Write-SpikeReading([int]$Tick, [int]$Free, [int]$Kills, [string]$Pressure, [int]$FreeInodes = -1, [int]$Used = 1,
        [int]$ArchiveFreeInodes = -1, [int]$ReceiveDrops = -1, [int]$OtherDrops = 11, [int]$RxMiB = -1) {
    $records = @(
        'w11term-health-v1',
        'boot-id 9bad41f7-3825-4cc5-b7e9-28eba53a1615',
        "uptime $Tick",
        'load 0 0 0',
        "cpu cpu $Tick 0 0 800",
        'memory MemTotal 8192',
        "memory MemAvailable $Free",
        "memory MemFree $Free",
        "oom-kill $Kills",
        'end'
    ) | ForEach-Object { $_.Replace(' ', [string][char]9) }
    if ($Pressure) {
        $records = $records[0..($records.Count - 2)] + @(
            "pressure`tio`tsome avg10=32.50 avg60=20.00 avg300=12.00 total=800",
            "pressure`tio`tfull avg10=$Pressure avg60=3.00 avg300=2.00 total=550", 'end'
        )
    }
    if ($FreeInodes -ge 0) {
        $records = $records[0..($records.Count - 2)] + @(
            "mount`t1`t/`text4`t8:1",
            "space-inodes`t1000`t$Used`t$(1000-$Used)`t1000`t$FreeInodes`t/", 'end'
        )
    }
    if ($ArchiveFreeInodes -ge 0) {
        $records = $records[0..($records.Count - 2)] + @(
            "mount`t21`t/data\040archive`text4`t8:2",
            "mount`t22`t/data\040archive`txfs`t259:0",
            "space-inodes`t1000`t1`t999`t1000`t$ArchiveFreeInodes`t/data archive", 'end'
        )
    }
    if ($ReceiveDrops -ge 0) {
        $records = $records[0..($records.Count - 2)] + @(
            "network`teth0`t7`t1024`t2048`t3`t$ReceiveDrops`t5`t9",
            "network`teth1`t8`t4096`t8192`t2`t$OtherDrops`t4`t8",
            "network-end`t$Tick`tcomplete", 'end'
        )
    } elseif ($RxMiB -ge 0) {
        # Older probes supply bytes only. TX and the other interface are deliberately faster.
        $records = $records[0..($records.Count - 2)] + @(
            "network`teth0`t7`t$($RxMiB * 1MB)`t$($RxMiB * 2MB)",
            "network`teth1`t8`t$($RxMiB * 3MB)`t8192",
            "network-end`t$Tick`tcomplete", 'end'
        )
    }
    $sample = Join-Path $fixture ('health-samples/{0:D8}.ready' -f $Tick)
    [IO.File]::WriteAllText("$sample.tmp", (($records -join [char]10) + [char]10))
    [IO.File]::Move("$sample.tmp", $sample)
}

. (Join-Path $PSScriptRoot 'support/health-watch.ps1')

function Get-SpikeSelection([string]$Name) {
    try {
        $combo = Find-Element $Name ([System.Windows.Automation.ControlType]::ComboBox)
        if (!$combo) { return }
        $items = @($combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
        if ($items.Count -eq 1) { $items[0].Current.Name }
    } catch {
        if (!(Test-RetiredNativeProvider $_)) { throw }
    }
}

function Get-SpikeTriggerTime {
    $snapshot = Control @('ssh-health-history','--pane',"$remote")
    $last = $snapshot.history.buckets[-1]
    if (!$snapshot.sampled_at -or $snapshot.sampled_at -ne $last.last_sampled_at -or
        $last.peaks.memory.ram_used_percent -ne 75 -or $snapshot.connection_generation -ne $login.connection_generation -or
        $snapshot.history.boot_id -cne '9bad41f7-3825-4cc5-b7e9-28eba53a1615') {
        throw 'Expected the triggering 75% RAM reading from the original login and boot'
    }
    $snapshot.sampled_at
}

Write-SpikeReading 100 6144 8
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = ((Control @('list')).sessions | Select-Object -First 1).id
    $login = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'SSH Health'
    $null = Wait-Until 'first reading' { Find-Element 'Pause SSH Health sampling' $button }
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Select-NativeComboItem 'Health watch metric' 'RAM used' -Close
    Select-NativeComboItem 'Health watch threshold' "$atLeast 75%" -Close
    $duration = 'Keep sampling after spike'
    $finish = 'Finish spike capture'
    $compare = 'Compare spike intervals'
    $null = Wait-Until 'new watches freeze immediately by default' {
        (Get-SpikeSelection $duration) -ceq 'Freeze immediately'
    }
    $countPicker = 'Health watch consecutive readings'
    Select-NativeComboItem $countPicker '2 in a row' -Close
    $processData = @(
        "process-io-units`t100.00`t100`t4096",
        "process-io-linked`t42`t1`t7`t4`t2`t256`tbusy-worker`t1000`t0",
        "process-end`tcomplete"
    ) -join [char]10
    $processFile = Join-Path $fixture 'health-io-sample'
    [IO.File]::WriteAllText($processFile, $processData + [char]10)
    $include = 'Include process CPU, memory and I/O'
    (Wait-CheckBox $include ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox $include ([System.Windows.Automation.ToggleState]::On)
    (Wait-CheckBox 'Keep watching across tabs' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox 'Keep watching across tabs' ([System.Windows.Automation.ToggleState]::On)
    Click-Spike 'Start health watch'
    $watching = "Watching${dot}RAM used $atLeast 75%${dot}0/2 in a row${dot}Across tabs"
    $null = Wait-Until 'watching the selected threshold' { Find-Element $watching }
    Write-SpikeReading 105 4096 8
    Click-Spike 'Refresh SSH Health'
    $null = Wait-Until 'a lower sample leaves the watch armed' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $recent.buckets[-1].peaks.memory.ram_used_percent -eq 50 -and (Find-Element $watching)
    }
    $peer = (Control @('ssh-health-history','--pane',"$remote")).history.endpoint
    $target = "$($peer.user)@$($peer.host):$($peer.port)"
    $go = "Go to $target${dot}Pane $remote${dot}Watching${dot}RAM used $atLeast 75%${dot}"
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $cancel = "Cancel health watch for pane $remote"
    $null = Wait-Until 'PowerShell shows the active watch and its cancel button' {
        (Find-Element "${go}0/2 in a row" $button) -and (Find-Element $cancel $button)
    }
    Write-SpikeReading 106 2048 8
    $null = Wait-Until 'one match keeps watching in the background' {
        (Find-Element "${go}1/2 in a row" $button) -and !(Find-Element 'Attention inbox, 1 unread' $button)
    } 20
    Write-SpikeReading 107 4096 8
    $null = Wait-Until 'a lower sample breaks the run' { Find-Element "${go}0/2 in a row" $button } 20
    Write-SpikeReading 108 2048 8
    $null = Wait-Until 'the next hot reading starts a new run' { Find-Element "${go}1/2 in a row" $button } 20
    Click-Spike "${go}1/2 in a row"
    Wait-Focus $remote
    $null = Wait-Until 'the row opens the same armed watch on SSH' {
        (Find-Element ($watching.Replace('0/2','1/2'))) -and !(Find-Element $cancel $button)
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'monitoring continues when focus leaves again' {
        Find-Element "${go}1/2 in a row" $button
    }
    Write-SpikeReading 110 2048 9
    $held = "Paused${dot}RAM used 75%${dot}Limit 75%"
    $null = Wait-Until 'a background poll holds the second consecutive match, including equality' {
        (Find-Element 'Attention inbox, 1 unread' $button) -and !(Find-Element $cancel $button)
    } 20
    Wait-Focus $local
    $null = Control @('send-text','--pane',"$remote",'--no-paste','shell-during-spike')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','5','shell-during-spike')
    Write-SpikeReading 115 1024 9
    [IO.File]::WriteAllText($processFile, $processData.Replace('busy-worker','later-worker') + [char]10)
    $null = Wait-Until 'the spike is not visible on PowerShell' {
        (Find-Element 'Select a connected Linux SSH pane') -and !(Find-Element $held)
    }
    Click-Spike 'Attention inbox, 1 unread'
    $notice = @('Unread','palette-ssh',"Pane $remote",'SSH Health paused','RAM used 75%','Limit 75%') -join $dot
    Click-Spike $notice
    Wait-Focus $remote
    $null = Wait-Until 'Attention restores the held sample without refreshing' {
        (Find-Element $held) -and (Find-Element 'Resume SSH Health sampling' $button) -and
            (Find-Element 'Attention inbox, 0 unread' $button) -and
            !(Find-Element $finish $button) -and !(Find-Element $compare $button)
    }
    # Only the boot and exact five-minute window from the held sample are accepted.
    $sampleTime = (Control @('ssh-health-history','--pane',"$remote")).sampled_at
    $trace = Join-Path $fixture 'health-trace'
    $probes = [IO.File]::ReadAllText($trace)
    Click-Spike 'Processes at health spike'
    $null = Wait-Until 'the process list is taken from the original spike' {
        (Find-Element 'busy-worker') -and !(Find-Element 'later-worker') -and
            (Find-Element "Resident memory for PID 42${dot}1.0 MiB")
    }
    $pattern = [System.Windows.Automation.ValuePattern]::Pattern
    $null = Wait-Until 'focus on the worker before switching tabs' {
        $entry = (Find-Element 'Filter processes').GetCurrentPattern($pattern)
        if ($entry.Current.Value -ceq 'pid:42') { return $true }
        $entry.SetValue('pid:42')
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'PowerShell cannot see the SSH process table' {
        !(Find-Element 'busy-worker') -and (Find-Element 'Select a connected Linux SSH pane')
    }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $null = Wait-Until 'returning restores the filtered table from the spike' {
        $field = Find-Element 'Filter processes'
        $field -and $field.GetCurrentPattern($pattern).Current.Value -ceq 'pid:42' -and
            (Find-Element 'busy-worker') -and !(Find-Element 'later-worker')
    }
    Click-Spike 'Go back in active view'
    $null = Wait-Until 'back to the frozen spike' { Find-Element 'Processes at health spike' $button }
    if ([IO.File]::ReadAllText($trace) -cne $probes -or
        (Control @('ssh-health-history','--pane',"$remote")).sampled_at -ne $sampleTime) {
        throw 'Opening the frozen process list sampled the live host again'
    }
    $at = ([DateTimeOffset]$sampleTime).ToUniversalTime()
    $second = $at.ToUnixTimeSeconds()
    $query = "--since=@$($second - 150) --until=@$($second + 149).999999 --system --boot=9bad41f738254cc5b7e928eba53a1615"
    $iso = 'yyyy-MM-ddTHH:mm:ss'
    $early = $at.AddSeconds(-10).ToString($iso, [Globalization.CultureInfo]::InvariantCulture)
    $match = $at.ToString($iso, [Globalization.CultureInfo]::InvariantCulture)
    $rows = @("$early+0000 app: older entry", "$match+0000 app: during the spike")
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-windows'), $query)
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-0'), (($rows -join [char]10) + [char]10))
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-mode'), 'journal-windows')
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-trace'), '')
    Invoke-NativeMenuAction 'Logs around health spike' 'System journal'
    $null = Wait-Until 'nearest entry in the original boot and spike window' {
        $log = Find-Element 'System journal'
        $log -and (Find-Element 'Showing line 2') -and (Find-Element 'Back to SSH Health' $button) -and
            $log.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains('during the spike')
    }
    Click-Spike 'Go back in active view'
    $null = Wait-Until 'Back returns to the same spike' {
        (Find-Element $held) -and (Find-Element 'Resume SSH Health sampling' $button)
    }
    if ((Control @('ssh-health-history','--pane',"$remote")).sampled_at -ne $sampleTime) {
        throw 'The log viewer replaced the frozen spike'
    }
    $again = 'Watch for next health spike'
    Click-Spike $again
    $null = Wait-Until 'the original incident stays above the limit without re-triggering' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $recent.buckets[-1].peaks.memory.ram_used_percent -eq 88 -and
            (Find-Element "Waiting for recovery${dot}RAM used < 75%${dot}Across tabs")
    } 20
    Write-SpikeReading 116 4096 9
    $null = Wait-Until 'a below-limit observation restores the same two-reading rule' {
        Find-Element $watching
    } 20
    Write-SpikeReading 117 2048 9
    $null = Wait-Until 'a second incident needs a fresh run' {
        Find-Element ($watching.Replace('0/2','1/2'))
    } 20
    Write-SpikeReading 118 2048 9
    $null = Wait-Until 'the next full run freezes a new sample with the same process settings' {
        (Find-Element $held) -and (Find-Element 'Processes at health spike' $button) -and
            (Control @('ssh-health-history','--pane',"$remote")).sampled_at -ne $sampleTime
    } 20
    Write-SpikeReading 119 1024 9
    Click-Spike 'Resume SSH Health sampling'
    $null = Wait-Until 'a higher reading after resume does not rearm the watch' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $recent.buckets[-1].peaks.memory.ram_used_percent -eq 88 -and
            (Find-Element 'Pause SSH Health sampling' $button) -and !(Find-Element $held) -and
            !(Find-Element 'Logs around health spike' $button)
    }
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Select-NativeComboItem 'Health watch metric' 'New OOM kill' -Close
    $null = Wait-Until 'OOM incidents always fire on the next increase' { !(Find-Element $countPicker) }
    $null = Wait-Until 'incident watches have no percent threshold' { !(Find-Element 'Health watch threshold') }
    $null = Wait-CheckBox $include ([System.Windows.Automation.ToggleState]::Off)
    Click-Spike 'Start health watch'
    Write-SpikeReading 120 512 9
    Click-Spike 'Refresh SSH Health'
    $null = Wait-Until 'old increases in history are ignored' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $recent.buckets[-1].peaks.memory.ram_used_percent -eq 94 -and
            (Find-Element "Watching${dot}New OOM kill")
    }
    Write-SpikeReading 125 512 11
    $null = Wait-Until 'a fresh incident pauses the overview' {
        (Find-Element "Paused${dot}2 new OOM kills") -and (Find-Element 'Resume SSH Health sampling' $button)
    } 20
    if (Find-Element 'Processes at health spike' $button) { throw 'Offered a process list without a sample' }
    Write-SpikeReading 126 512 14
    Click-Spike $again
    $null = Wait-Until 'OOM rearm ignores kills during the pause' {
        Find-Element "Watching${dot}New OOM kill"
    } 20
    Write-SpikeReading 127 512 15
    $null = Wait-Until 'only the next new OOM kill counts' { Find-Element "Paused${dot}1 new OOM kill" } 20
    Click-Spike 'Resume SSH Health sampling'
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Select-NativeComboItem 'Health watch metric' "PSI${dot}I/O full" -Close
    Select-NativeComboItem 'Health watch threshold' "$atLeast 0.5%" -Close
    Click-Spike 'Start health watch'
    $psi = "Watching${dot}I/O full${dot}10 s $atLeast 0.5%"
    $null = Wait-Until 'PSI is explicitly missing' { Find-Element "$psi${dot}No reading" }
    Write-SpikeReading 130 512 15 '0.49'
    Click-Spike 'Refresh SSH Health'
    $null = Wait-Until '0.49% full is below the limit despite 32.50% some' { Find-Element $psi }
    Write-SpikeReading 135 512 15 '0.50'
    $null = Wait-Until '0.50% pauses on the exact pressure limit' {
        (Find-Element "Paused${dot}I/O full${dot}10 s 0.50%${dot}Limit 0.50%") -and
        (Find-Element 'Resume SSH Health sampling' $button)
    } 20
    Click-Spike 'Resume SSH Health sampling'
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Select-NativeComboItem 'Health watch metric' 'Root inodes used' -Close
    Select-NativeComboItem 'Health watch threshold' "$atLeast 100%" -Close
    Click-Spike 'Start health watch'
    $inodes = "Watching${dot}Root inodes used $atLeast 100%"
    $null = Wait-Until 'an older sample cannot supply an inode count' { Find-Element "$inodes${dot}No reading" }
    Write-SpikeReading 140 512 15 -FreeInodes 1
    Click-Spike 'Refresh SSH Health'
    $null = Wait-Until 'one free inode keeps the exhaustion watch armed' { Find-Element $inodes }
    Write-SpikeReading 145 512 15 -FreeInodes 0
    $null = Wait-Until 'inode exhaustion pauses Health while bytes remain free' {
        (Find-Element "Paused${dot}Root inodes used 100%${dot}Limit 100%") -and
        (Find-Element 'Resume SSH Health sampling' $button)
    } 20
    $frozenTime = (Control @('ssh-health-history','--pane',"$remote")).sampled_at
    $frozenProbes = [IO.File]::ReadAllText($trace)
    Click-Spike 'Scan current inode use on /'
    $null = Wait-Until 'empty timed-out scan offers a longer retry' {
        (Find-Element 'Partial inode scan') -and (Find-Element 'Retry for up to 20 seconds' $button)
    }
    if ([IO.File]::ReadAllText($diskTrace).Trim() -notmatch '^inodes \S+ 1 / device=8:1$') {
        throw 'Expected only the quick inode scan, pinned to the captured mount and device'
    }
    Click-Spike 'Retry for up to 20 seconds'
    $null = Wait-Until 'extended inode scan on the captured root device' {
        (Find-Element "Inode scan complete${dot}1024 inodes") -and
            (Find-Element 'Scan directory var' $button) -and
            (Find-Element "Live directory scan${dot}The spike reading stays paused")
    }
    $scans = [IO.File]::ReadAllLines($diskTrace)
    if ($scans.Count -ne 2 -or $scans[1] -notmatch '^inodes extended \S+ 1 / device=8:1$' -or
            (Find-Element 'Retry for up to 20 seconds' $button)) {
        throw 'Expected a single longer retry that preserves the unit, mount and device'
    }
    Click-Spike 'Go back in active view'
    $null = Wait-Until 'Back leaves the inode alert paused' {
        (Find-Element 'Scan current inode use on /' $button) -and
            (Find-Element "Paused${dot}Root inodes used 100%${dot}Limit 100%")
    }
    if ((Control @('ssh-health-history','--pane',"$remote")).sampled_at -ne $frozenTime -or
        [IO.File]::ReadAllText($trace) -cne $frozenProbes) {throw 'Disk scan changed the frozen sample'}
    Click-Spike 'Resume SSH Health sampling'
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Select-NativeComboItem 'Health watch metric' 'Root disk used' -Close
    Select-NativeComboItem 'Health watch threshold' "$atLeast 100%" -Close
    Click-Spike 'Start health watch'
    Write-SpikeReading 150 512 15 -FreeInodes 750 -Used 1000 -ArchiveFreeInodes 100
    $null = Wait-Until 'disk space exhaustion with spare inodes' {
        Find-Element "Paused${dot}Root disk used 100%${dot}Limit 100%"
    } 20
    Click-Spike 'Scan current disk use on /'
    $null = Wait-Until 'space alert scans by size' {
        (Find-Element "Disk scan complete${dot}2.0 GiB allocated") -and (Find-Element 'Scan directory opt' $button)
    }
    $scans = [IO.File]::ReadAllLines($diskTrace)
    if ($scans.Count -ne 3 -or $scans[2] -notmatch '^scan \S+ 1 / device=8:1$') {
        throw 'Expected one additional space scan on the captured root device'
    }
    Click-Spike 'Go back in active view'
    $null = Wait-Until 'Back returns to the held disk alert' { Find-Element 'Scan current disk use on /' $button }
    Click-Spike 'Resume SSH Health sampling'
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Select-NativeComboItem 'Health watch metric' 'Mount inodes used' -Close
    $null = Wait-Until 'a mount watch requires an explicit selection' {
        $start = Find-Element 'Start health watch' $button
        $start -and !$start.Current.IsEnabled -and (Find-Element 'Health watch mount')
    }
    Select-NativeComboItem 'Health watch mount' "/data archive${dot}ID 22" -Close
    Select-NativeComboItem 'Health watch threshold' "$atLeast 95%" -Close
    Click-Spike 'Start health watch'
    $archiveWatch = "Watching${dot}Mount inodes used $atLeast 95%${dot}/data archive"
    $archiveHeld = "Paused${dot}Mount 22 inodes used 100%${dot}Limit 95%${dot}/data archive"
    $null = Wait-Until 'watching the selected filesystem' { Find-Element $archiveWatch }
    Write-SpikeReading 155 512 15 -FreeInodes 750 -ArchiveFreeInodes 0
    $null = Wait-Until 'the archive is exhausted while root has spare inodes' {
        (Find-Element $archiveHeld) -and (Find-Element 'Resume SSH Health sampling' $button)
    } 20
    $archiveTime = (Control @('ssh-health-history','--pane',"$remote")).sampled_at
    $archiveProbes = [IO.File]::ReadAllText($trace)
    Click-Spike 'Scan current inode use on /data archive'
    $null = Wait-Until 'direct inode scan of the selected mount' {
        (Find-Element "Inode scan complete${dot}1024 inodes") -and (Find-Element 'Scan directory media' $button)
    }
    $scans = [IO.File]::ReadAllLines($diskTrace)
    if ($scans.Count -ne 4 -or $scans[3] -notmatch '^inodes \S+ 22 /data archive device=259:0$') {
        throw 'Expected only the visible mount at the selected path, in inode mode'
    }
    Click-Spike 'Go back in active view'
    $null = Wait-Until 'Back restores the held archive watch' { Find-Element $archiveHeld }
    if ((Control @('ssh-health-history','--pane',"$remote")).sampled_at -ne $archiveTime -or
        [IO.File]::ReadAllText($trace) -cne $archiveProbes) {throw 'The archive watch lost its frozen sample'}
    Write-SpikeReading 156 512 15 -FreeInodes 750 -ArchiveFreeInodes 0
    Click-Spike $again
    $null = Wait-Until 'a healthy root cannot clear an incident on the archive' {
        (Control @('ssh-health-history','--pane',"$remote")).sampled_at -ne $archiveTime -and
            (Find-Element "Waiting for recovery${dot}Mount inodes used < 95%${dot}/data archive")
    } 20
    Write-SpikeReading 160 512 15 -FreeInodes 0 -ArchiveFreeInodes 51
    $null = Wait-Until 'the archive recovers even when root is exhausted' { Find-Element $archiveWatch } 20
    Click-Spike 'Cancel health watch'
    $null = Wait-Until 'archive watch canceled' { !(Find-Element 'Cancel health watch' $button) }
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Select-NativeComboItem 'Health watch metric' 'Mount space available' -Close
    Wait-WatchLimit '5 GiB' $false
    Select-NativeComboItem 'Health watch mount' "/data archive${dot}ID 22" -Close
    Wait-WatchLimit '5 GiB' $true
    Wait-WatchLimit '1 MiB' $true -Set
    Wait-WatchLimit '1.5 GiB' $false -Set
    Wait-WatchLimit '' $false -Set
    # Switching units keeps the selected mount but discards the invalid byte draft.
    Select-NativeComboItem 'Health watch metric' 'Mount inodes free' -Close
    Wait-WatchLimit '1000' $true
    Wait-WatchLimit '1 MiB' $false -Set
    Wait-WatchLimit '' $false -Set
    # Post to the fixture's focused HWND only. A value-pattern edit alone bypasses key routing.
    $beforeTyping = (Control @('get-text','--pane',"$remote")).text
    $null = Press-FocusedKey 0x30
    Wait-WatchLimit '0' $true
    if ((Control @('get-text','--pane',"$remote")).text -cne $beforeTyping) {
        throw 'Typing the free inode threshold reached the shell'
    }
    Click-Spike 'Start health watch'
    $atMost = [char]0x2264
    $freeWatch = "Watching${dot}Mount inodes free $atMost 0${dot}/data archive"
    $null = Wait-Until 'watching the same mount with an exact zero limit' { Find-Element $freeWatch }
    Write-SpikeReading 165 512 15 -FreeInodes 750 -ArchiveFreeInodes 0
    $null = Wait-Until 'the last free inode triggered the inclusive limit' {
        (Find-Element "Paused${dot}Mount 22${dot}0 free inodes${dot}Limit 0${dot}/data archive") -and
            (Find-Element 'Scan current inode use on /data archive' $button)
    } 20
    $zeroTime = (Control @('ssh-health-history','--pane',"$remote")).sampled_at
    Write-SpikeReading 170 512 15 -FreeInodes 750 -ArchiveFreeInodes 0 -ReceiveDrops 21
    Click-Spike $again
    $null = Wait-Until 'zero free inodes cannot clear a zero limit' {
        (Control @('ssh-health-history','--pane',"$remote")).sampled_at -ne $zeroTime -and
            (Find-Element "Waiting for recovery${dot}Mount inodes free > 0${dot}/data archive")
    } 20
    Write-SpikeReading 175 512 15 -FreeInodes 0 -ArchiveFreeInodes 1 -ReceiveDrops 37
    $null = Wait-Until 'one free inode clears the zero limit' { Find-Element $freeWatch } 20
    Click-Spike 'Cancel health watch'
    $null = Wait-Until 'free inode watch canceled' { !(Find-Element 'Cancel health watch' $button) }
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Click-Spike 'Start health watch'
    Click-Spike 'Cancel health watch'
    $null = Wait-Until 'cancel keeps sampling' {
        !(Find-Element 'Cancel health watch') -and (Find-Element 'Pause SSH Health sampling' $button)
    }
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Select-NativeComboItem 'Health watch metric' 'New OOM kill' -Close
    (Wait-CheckBox 'Keep watching across tabs' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox 'Keep watching across tabs' ([System.Windows.Automation.ToggleState]::On)
    Click-Spike 'Start health watch'
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Click-Spike $cancel
    $null = Wait-Until 'the background watch is gone' { !(Find-Element $cancel $button) }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $null = Wait-Until 'the watch stays canceled after returning to SSH' {
        (Find-Element 'Pause SSH Health sampling' $button) -and !(Find-Element 'Cancel health watch' $button)
    }
    Invoke-NativeMenuAction 'SSH Health options' $watch
    $packetMetric = 'New packet errors or drops'
    Select-NativeComboItem 'Health watch metric' $packetMetric -Close
    $null = Wait-Until 'packet incidents require an interface and no threshold or streak' {
        $start = Find-Element 'Start health watch' $button
        $start -and !$start.Current.IsEnabled -and (Find-Element 'Health watch interface') -and
            !(Find-Element 'Health watch threshold') -and !(Find-Element $countPicker)
    }
    Select-NativeComboItem 'Health watch interface' "eth0${dot}Index 7" -Close
    (Wait-CheckBox 'Keep watching across tabs' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox 'Keep watching across tabs' ([System.Windows.Automation.ToggleState]::On)
    Click-Spike 'Start health watch'
    $packetWatch = "Watching${dot}$packetMetric${dot}eth0${dot}Across tabs"
    Write-SpikeReading 180 384 15 -ReceiveDrops 37
    Click-Spike 'Refresh SSH Health'
    $null = Wait-Until 'the packet baseline ignores earlier drops and nonzero lifetime counters' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $recent.buckets[-1].peaks.memory.ram_used_percent -eq 95 -and (Find-Element $packetWatch)
    }
    Write-SpikeReading 185 256 15 -ReceiveDrops 37 -OtherDrops 20
    Click-Spike 'Refresh SSH Health'
    $null = Wait-Until 'nine new drops on eth1 leave the eth0 watch armed' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $other = $recent.buckets[-1].peaks.network.interfaces | Where-Object { $_.ifindex -eq 8 }
        $other -and $other.packet_problem_peaks.receive_drops -eq 9 -and (Find-Element $packetWatch)
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'PowerShell shows the background packet watch' { Find-Element $cancel $button }
    Write-SpikeReading 190 256 15 -ReceiveDrops 43 -OtherDrops 20
    $null = Wait-Until 'six new RX drops on eth0 stop the background watch' {
        !(Find-Element $cancel $button)
    } 20
    Wait-Focus $local
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $capture = 'Capture packets on eth0' + [char]0x2026
    $null = Wait-Until 'the held packet spike offers capture on the selected interface' {
        $action = Find-Element $capture $button
        $action -and $action.Current.IsEnabled -and (Find-Element 'Resume SSH Health sampling' $button)
    }
    Write-SpikeReading 195 128 15 -ReceiveDrops 50 -OtherDrops 20
    Click-Spike $again
    $null = Wait-Until 'drops during the pause establish a new baseline without a second alert' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $recent.buckets[-1].peaks.memory.ram_used_percent -eq 98 -and (Find-Element $packetWatch)
    } 20
    Click-Spike 'Cancel health watch'

    $null = Wait-Until 'packet watch canceled' { !(Find-Element 'Cancel health watch' $button) }
    Write-SpikeReading 200 64 15 -RxMiB 10
    Click-Spike 'Refresh SSH Health'
    $null = Wait-Until 'byte-only interface inventory' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $recent.buckets[-1].peaks.memory.ram_used_percent -eq 99
    }
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Select-NativeComboItem 'Health watch metric' 'Network receive rate' -Close
    $null = Wait-Until 'a rate requires an interface and supports consecutive readings' {
        $start = Find-Element 'Start health watch' $button
        $start -and !$start.Current.IsEnabled -and (Find-Element $countPicker) -and
            (Find-Element 'Health watch rate limit') -and !(Find-Element 'Health watch threshold')
    }
    Select-NativeComboItem 'Health watch interface' "eth0${dot}Index 7" -Close
    Wait-WatchLimit '0' $false -Rate -Set
    Wait-WatchLimit '10MiB' $true -Rate -Set
    Select-NativeComboItem $countPicker '2 in a row' -Close
    Click-Spike 'Start health watch'
    $rate = "Watching${dot}Network receive rate $atLeast 10 MiB/s${dot}0/2 in a row${dot}eth0"
    Write-SpikeReading 205 0 15 -RxMiB 20
    Click-Spike 'Refresh SSH Health'
    $null = Wait-Until 'a fresh rate baseline starts at zero matches' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $recent.buckets[-1].peaks.memory.ram_used_percent -eq 100 -and ((Get-NativeTextLabels) -like "$rate*")
    }
    # Let the timer drive the sequence. A manual refresh racing the next poll
    # can serve the same uptime twice, which correctly breaks a rate streak.
    Write-SpikeReading 210 2048 15 -RxMiB 60
    $null = Wait-Until 'TX and eth1 rates above the limit do not count toward eth0 RX' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $link = $recent.buckets[-1].peaks.network.interfaces | Where-Object ifindex -eq 7
        $link -and $link.receive_bytes_per_second -eq 8MB -and $link.transmit_bytes_per_second -eq 16MB -and
            ((Get-NativeTextLabels) -like "$rate*")
    }
    Write-SpikeReading 215 2048 15 -RxMiB 110
    $null = Wait-Until 'an exact 10 MiB/s interval counts once' {
        (Get-NativeTextLabels) -like ($rate.Replace('0/2','1/2') + '*')
    } 20
    Write-SpikeReading 220 2048 15 -RxMiB 170
    $null = Wait-Until 'the second matching interval pauses and offers capture on eth0' {
        $action = Find-Element $capture $button
        $action -and $action.Current.IsEnabled -and
            (Find-Element "Paused${dot}eth0${dot}Interface 7${dot}RX 12 MiB/s${dot}Limit 10 MiB/s")
    } 20

    $alerts = Control @('events','--pane',"$remote",'--kind','ssh-health-spike','--timeout','0')
    $hits = @($alerts.journal.events)
    if ($hits.Count -ne 11 -or $hits[0].data.connection -ne $login.connection_generation -or
        $hits[0].data.metric -cne 'ram' -or $hits[0].data.percent -ne 75 -or $hits[0].data.limit -ne 75 -or
        $hits[1].data.metric -cne 'ram' -or $hits[1].data.percent -ne 75 -or $hits[1].data.limit -ne 75 -or
        $hits[2].data.metric -cne 'oom' -or $hits[2].data.count -ne 2 -or
        $hits[3].data.metric -cne 'oom' -or $hits[3].data.count -ne 1 -or
        $hits[4].data.metric -cne 'pressure' -or $hits[4].data.series -cne 'io_full' -or
        $hits[4].data.basis_points -ne 50 -or $hits[4].data.limit_basis_points -ne 50 -or
        $hits[5].data.metric -cne 'root-inodes' -or $hits[5].data.percent -ne 100 -or $hits[5].data.limit -ne 100 -or
        $hits[6].data.metric -cne 'root' -or $hits[6].data.percent -ne 100 -or $hits[6].data.limit -ne 100 -or
        $hits[7].data.metric -cne 'mount-inodes' -or $hits[7].data.mount_id -ne 22 -or
        $hits[7].data.percent -ne 100 -or $hits[7].data.limit -ne 95 -or $hits[7].data.connection -ne $login.connection_generation -or
        (($hits[7].data.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'connection,limit,metric,mount_id,percent' -or
        $hits[8].data.metric -cne 'mount-free-inodes' -or $hits[8].data.mount_id -ne 22 -or
        $hits[8].data.free_inodes -ne 0 -or $hits[8].data.limit_inodes -ne 0 -or
        $hits[8].data.connection -ne $login.connection_generation -or
        (($hits[8].data.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'connection,free_inodes,limit_inodes,metric,mount_id' -or
        $hits[9].data.metric -cne 'packet-problems' -or $hits[9].data.ifindex -ne 7 -or
        $hits[9].data.connection -ne $login.connection_generation -or
        $hits[9].data.receive_errors -ne 0 -or $hits[9].data.receive_drops -ne 6 -or
        $hits[9].data.transmit_errors -ne 0 -or $hits[9].data.transmit_drops -ne 0 -or
        (($hits[9].data.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'connection,ifindex,metric,receive_drops,receive_errors,transmit_drops,transmit_errors' -or
        $hits[10].data.metric -cne 'network-rx' -or $hits[10].data.ifindex -ne 7 -or
        $hits[10].data.connection -ne $login.connection_generation -or
        $hits[10].data.bytes_per_second -ne 12MB -or $hits[10].data.limit_bytes_per_second -ne 10MB -or
        (($hits[10].data.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'bytes_per_second,connection,ifindex,limit_bytes_per_second,metric' -or
        (($hits[2].data.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'connection,count,metric') {
        throw 'Expected one alert per held reading and no events from focus changes, cancel or resume'
    }

    Write-SpikeReading 225 4096 15
    Click-Spike 'Resume SSH Health sampling'
    $null = Wait-Until 'a cooler reading before the timed watch' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $recent.buckets[-1].peaks.memory.ram_used_percent -eq 50 -and (Find-Element 'Pause SSH Health sampling' $button)
    }
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Select-NativeComboItem 'Health watch metric' 'RAM used' -Close
    Select-NativeComboItem 'Health watch threshold' "$atLeast 75%" -Close
    Select-NativeComboItem $duration '15 seconds' -Close
    (Wait-CheckBox 'Keep watching across tabs' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox 'Keep watching across tabs' ([System.Windows.Automation.ToggleState]::On)
    Click-Spike 'Start health watch'
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'PowerShell shows the timed watch' { Find-Element $cancel $button }
    $events = @('events','--pane',"$remote",'--kind','ssh-health-spike','--timeout','0')
    Write-SpikeReading 230 2048 15
    $null = Wait-Until 'the background hit alerts before collection finishes' {
        @((Control $events).journal.events).Count -gt $hits.Count
    } 20
    Wait-Focus $local
    Write-SpikeReading 235 6144 15
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $null = Wait-Until 'returning to SSH keeps the capture running' {
        (Find-Element $finish $button) -and !(Find-Element $compare $button)
    }
    $trigger = Get-SpikeTriggerTime
    # Let the timer collect recovery samples without pressing Finish.
    $beforeRecovery = [IO.FileInfo]::new($trace).Length
    $null = Wait-Until 'a post-trigger poll while the capture is still active' {
        [IO.FileInfo]::new($trace).Length -gt $beforeRecovery -and (Find-Element $finish $button)
    }
    if ((Get-SpikeTriggerTime) -ne $trigger) { throw 'Collection replaced the trigger' }
    $null = Wait-Until 'the capture ends automatically with an interval comparison' {
        (Find-Element $compare $button) -and !(Find-Element $finish $button) -and
            (Find-Element 'Resume SSH Health sampling' $button)
    } 25
    if ((Get-SpikeTriggerTime) -ne $trigger) { throw 'The completed capture replaced the trigger' }
    $allHits = @((Control $events).journal.events)
    $hit = $allHits[-1].data
    if ($allHits.Count -ne $hits.Count + 1 -or $hit.metric -cne 'ram' -or $hit.percent -ne 75 -or
        $hit.limit -ne 75 -or $hit.connection -ne $login.connection_generation) {
        throw 'Expected one RAM alert at the trigger, none on return or completion'
    }
    Click-Spike $compare
    $stamp = ([DateTimeOffset]$trigger).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss.fff zzz', [Globalization.CultureInfo]::InvariantCulture)
    $delta = "RAM used${dot}Before 75%${dot}After 25%"
    $null = Wait-Until 'the exact trigger is the baseline for the latest recovery interval' {
        (Find-Element 'Clear interval baseline' $button) -and (Find-Element "Baseline$dot$stamp") -and
            (Get-SpikeSelection 'SSH Health history interval') -like "Latest$dot*" -and
            (Get-NativeTextLabels | Where-Object { $_ -and $_.StartsWith($delta) })
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
