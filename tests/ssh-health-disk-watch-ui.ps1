[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$dot = ' ' + [char]0xb7 + ' '

function Write-DiskReading([int]$Tick, [int]$BusyMs, [switch]$Live) {
    # vdb remains busier than vda for every interval.
    $records = @(
        'w11term-health-v1',
        'boot-id 9bad41f7-3825-4cc5-b7e9-28eba53a1615',
        "uptime $Tick", 'load 0 0 0', "cpu cpu $Tick 0 0 800",
        'memory MemTotal 8192', 'memory MemAvailable 6144', 'memory MemFree 6144',
        "block-io 8 0 vda 5 $Tick 0 $BusyMs 1",
        "block-io 8 16 vdb 9 0 $Tick $($Tick * 960) 2",
        "block-io-end $Tick complete", 'end'
    ) | ForEach-Object { $_.Replace(' ', [string][char]9) }
    $data = ($records -join [char]10) + [char]10
    if (!$Live) {
        [IO.File]::WriteAllText((Join-Path $fixture 'health-sample'), $data)
        return
    }
    $sample = Join-Path $fixture ('health-samples/{0:D8}.ready' -f $Tick)
    [IO.File]::WriteAllText("$sample.tmp", $data)
    [IO.File]::Move("$sample.tmp", $sample)
}

function Click-DiskWatch([string]$Label) {
    Invoke-Button (Wait-Until $Label {
        $item = Find-Element $Label $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path (Get-ControlManifestPath $app.Id) }
    $remote = ((Control @('list')).sessions | Where-Object active).id
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')).connection_generation
    $ready = Join-Path $fixture 'health-ready'
    $release = Join-Path $fixture 'health-release'
    foreach ($scope in 'any','vda') {
        [IO.File]::Delete($ready)
        [IO.File]::Delete($release)
        Write-DiskReading 100 1000
        $log = Join-Path $State "$scope.json"
        $path = Join-Path $State "$scope snapshot.json"
        $options = @('--pid',"$($app.Id)",'wait-for-ssh-health','--pane',"$remote",'--connection-generation',"$generation",
            '--metric','disk-busy','--at-least','75','--timeout','18','--output-file',('"' + $path + '"'))
        $minor, $percent = 16, 96
        if ($scope -eq 'vda') {
            $options += @('--device','vda')
            $minor, $percent = 0, 75
        }
        $job = Start-Process -FilePath $Cli -ArgumentList $options -WindowStyle Hidden -RedirectStandardOutput $log -PassThru
        $null = Wait-Until "$scope disk baseline" { Test-Path $ready }
        Write-DiskReading 105 4750
        [IO.File]::WriteAllText($release, '')
        if (!$job.WaitForExit(21000)) { throw "The $scope disk wait never completed" }
        $job.WaitForExit()
        $reply = [IO.File]::ReadAllText($log) | ConvertFrom-Json
        $hit = $reply.result.hit
        if (!$reply.ok -or $reply.result.samples -ne 2 -or $hit.metric -cne 'disk-busy' -or
            $hit.major -ne 8 -or $hit.minor -ne $minor -or $hit.percent -ne $percent -or $hit.limit -ne 75 -or
            (($hit.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'limit,major,metric,minor,percent') {
            throw "Wrong $scope disk hit. $($reply | ConvertTo-Json -Compress)"
        }
        $snapshot = [IO.File]::ReadAllText($path) | ConvertFrom-Json
        $disk = $snapshot.block_io.devices | Where-Object device_number -eq "8:$minor"
        if ($snapshot.sampled_at -ne $reply.result.sampled_at -or $disk.interval.busy_percent -ne $percent) {
            throw "The $scope snapshot lost the matching disk interval"
        }
    }

    Write-DiskReading 200 1000 -Live
    [IO.File]::WriteAllText((Join-Path $fixture 'health-mode'), 'sequence')
    Run-Palette 'SSH Health'
    $null = Wait-Until 'initial device inventory' { Find-Element 'Pause SSH Health sampling' $button }
    Invoke-NativeMenuAction 'SSH Health options' ('Pause on health spike' + [char]0x2026)
    Select-NativeComboItem 'Health watch metric' 'Disk I/O busy' -Close
    $null = Wait-Until 'disk watch defaults to any device' {
        $picker = Find-Element 'Health watch device' ([System.Windows.Automation.ControlType]::ComboBox)
        if (!$picker) { return }
        $items = @($picker.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
        $items.Count -eq 1 -and $items[0].Current.Name -ceq 'Any device' -and (Find-Element 'Start health watch' $button).Current.IsEnabled
    }
    Select-NativeComboItem 'Health watch device' "vda${dot}8:0" -Close
    Select-NativeComboItem 'Health watch threshold' "$([char]0x2265) 75%" -Close
    Select-NativeComboItem 'Health watch consecutive readings' '2 in a row' -Close
    Click-DiskWatch 'Start health watch'
    $watching = "Watching${dot}Disk I/O busy $([char]0x2265) 75%${dot}0/2 in a row${dot}vda"
    Write-DiskReading 205 2000 -Live
    Click-DiskWatch 'Refresh SSH Health'
    $null = Wait-Until 'watch for vda after the fresh baseline' { (Get-NativeTextLabels) -like "$watching*" }
    Write-DiskReading 210 4500 -Live
    Click-DiskWatch 'Refresh SSH Health'
    $null = Wait-Until 'busy vdb cannot start the vda streak' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        $devices = $recent.buckets[-1].peaks.block_io.devices
        ($devices | Where-Object name -eq 'vda').busy_percent -eq 50 -and
            ($devices | Where-Object name -eq 'vdb').busy_percent -eq 96 -and ((Get-NativeTextLabels) -like "$watching*")
    }
    Write-DiskReading 215 8250 -Live
    Click-DiskWatch 'Refresh SSH Health'
    $null = Wait-Until 'an exact 75 percent counts once' {
        (Get-NativeTextLabels) -like ($watching.Replace('0/2','1/2') + '*')
    }
    Write-DiskReading 220 12800 -Live
    $null = Wait-Until 'the second interval pauses on vda and opens its own disk history' {
        (Find-Element "Paused${dot}vda${dot}Device 8:0${dot}91% busy${dot}Limit 75%") -and
            (Find-Element 'Resume SSH Health sampling' $button) -and (Find-Element 'Hide history for vda' $button) -and
            (Find-Element "vda busy history${dot}Peak 91%")
    } 20
    $events = Control @('events','--pane',"$remote",'--kind','ssh-health-spike','--timeout','0')
    $hits = @($events.journal.events)
    $data = $hits[0].data
    if ($hits.Count -ne 1 -or $data.connection -ne $generation -or $data.metric -cne 'disk-busy' -or
        $data.major -ne 8 -or $data.minor -ne 0 -or $data.percent -ne 91 -or $data.limit -ne 75 -or
        (($data.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'connection,limit,major,metric,minor,percent') {
        throw 'Expected one disk alert from the sidebar with no device names in the event'
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
