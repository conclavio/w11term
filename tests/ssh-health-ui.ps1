[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'health-trace'
$mode = Join-Path $fixture 'health-mode'
$release = Join-Path $fixture 'health-release'
$tick = [char]9

function Write-Snapshot([switch]$Second) {
    $totalUser = if ($Second) { 1200 } else { 1000 }
    $totalIdle = if ($Second) { 3000 } else { 2400 }
    $lines = @('w11term-health-v1', "uptime${tick}86461.10", "load${tick}0.24${tick}0.40${tick}0.32",
        "cpu${tick}cpu${tick}${totalUser}${tick}0${tick}0${tick}$totalIdle")
    foreach ($core in 0..7) {
        $busy = if ($Second -and $core -lt 2) { 150 } else { 50 }
        $idle = if ($Second -and $core -ge 2) { 250 } else { 150 }
        $lines += "cpu${tick}cpu${core}${tick}${busy}${tick}0${tick}0${tick}$idle"
    }
    $lines += @(
        "memory${tick}MemTotal${tick}8388608", "memory${tick}MemAvailable${tick}5242880",
        "memory${tick}MemFree${tick}2097152", "memory${tick}Buffers${tick}131072",
        "memory${tick}Cached${tick}2097152", "memory${tick}SwapTotal${tick}1048576",
        "memory${tick}SwapFree${tick}786432",
        "mount${tick}21${tick}/${tick}ext4", "mount${tick}22${tick}/data\040archive${tick}xfs",
        "mount${tick}42${tick}/net${tick}nfs4",
        "space${tick}10000000000${tick}2100000000${tick}7900000000${tick}/",
        'end'
    )
    [IO.File]::WriteAllText((Join-Path $fixture 'health-sample'), ($lines -join "`n") + "`n")
}

function Click-Health([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $element = Find-Element $Name $button -Visible
        if ($element -and $element.Current.IsEnabled) { $element }
    })
}

function Get-Probes {
    @(Get-Content -LiteralPath $trace | Where-Object { $_ -match '^probe ' })
}

Write-Snapshot
[IO.File]::WriteAllText($mode, 'hold')
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $local = ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'SSH Health')
    $first = Wait-Until 'the Health exec request reaches the fixture before its reply' {
        Get-Probes | Select-Object -First 1
    }
    $shell = @(Get-Content -LiteralPath (Join-Path $fixture 'pty-trace'))[0]
    if ($first -eq "probe $shell") { throw 'Health reused the shell channel' }
    $null = Control @('send-text','--pane',"$remote",'--no-paste','shell-live-before-health/')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3','shell-live-before-health/')
    if (Find-Element 'CPU') { throw 'The fixture has not replied to the Health probe' }

    [IO.File]::WriteAllText($mode, 'sample')
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'the first reading appears without inventing CPU utilization' {
        (Find-Element 'CPU') -and (Find-Element ('Measuring' + [char]0x2026)) -and
            (Find-Element '5.0 GiB available of 8.0 GiB')
    }
    Write-Snapshot -Second
    Click-Health 'Refresh SSH Health'
    $null = Wait-Until 'the combined CPU usage uses two snapshots' { Find-Element '25%' }
    Set-NativeExpansion 'CPU' $true
    $null = Wait-Until 'the quiet aggregate shows its hot and idle logical CPUs' {
        (Find-Element 'CPU 0') -and (Find-Element 'CPU 7') -and
            (Find-Element '100%') -and (Find-Element '0%')
    }
    Set-NativeExpansion 'CPU' $false
    Set-NativeExpansion 'Memory' $true
    $null = Wait-Until 'memory opens its counters and swap' {
        (Find-Element 'Free') -and (Find-Element 'Cache and reclaimable memory') -and
            (Find-Element '256.0 MiB of 1.0 GiB')
    }
    Set-NativeExpansion 'Memory' $false
    Set-NativeExpansion 'Disk' $true
    $null = Wait-Until 'disk includes local and remote mountpoints' {
        (Find-Element '/data archive') -and (Find-Element '/net') -and (Find-Element 'nfs4')
    }
    Set-NativeExpansion 'Disk' $false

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
    $beforeClose = @(Get-Probes).Count
    Click-Health 'Refresh SSH Health'
    $started = Wait-Until 'a later Health request is held' {
        $probes = @(Get-Probes)
        if ($probes.Count -gt $beforeClose) { $probes[-1] }
    }
    $channel = $started.Substring(6)
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'leaving the SSH pane retires its readings and closes the tool channel' {
        (Find-Element 'Select a connected Linux SSH pane') -and
            !(Find-Element '5.0 GiB available of 8.0 GiB') -and
            ((Get-Content -LiteralPath $trace) -contains "close $channel")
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
    $null = Control @('send-text','--pane',"$remote",'--no-paste','shell-live-after-health/')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3','shell-live-after-health/')
    Start-Sleep -Milliseconds 5500
    if (@(Get-Probes).Count -ne $count) { throw 'Health kept sampling after closing the sidebar' }
} finally {
    Close-FixtureApp $app
}
