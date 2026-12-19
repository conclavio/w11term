param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$dot = ' ' + [char]0xb7 + ' '
function Write-Reading($time, $user, $idle, $free, $ticks, $name, $rss) {
    $pressure = if ($name -eq 'private-peak') { '9.75' } else { '0.25' }
    $health = "w11term-health-v1`nuptime`t$time`nload`t0.1`t0.2`t0.3`ncpu`tcpu`t$user`t0`t0`t$idle`ncpu`tcpu12`t$user`t0`t0`t$idle`npressure`tio`tsome avg10=$pressure avg60=1.00 avg300=1.00 total=100`npressure`tio`tfull avg10=0.00 avg60=0.00 avg300=0.00 total=0`nmemory`tMemTotal`t8192`nmemory`tMemAvailable`t$free`nmemory`tMemFree`t$free`nend`n"
    $processes = "process-units`t$time`t100`t4096`nprocess`t42`t7`t$ticks`t0`t$rss`t$name`nprocess-end`tcomplete`n"
    [IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), $processes)
    [IO.File]::WriteAllText((Join-Path $fixture 'health-sample'), $health)
}
function Click-Peak([string]$name) {
    $scroll = @{}
    Invoke-Button (Wait-Until $name {
        $item = Find-Element $name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll } else { $item }
    })
}

Write-Reading '100.00' 100 400 6144 2 'starter' 256
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"palette-ssh"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = ((Control @('list')).sessions | Select-Object -First 1).id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'SSH Health'
    Set-NativeExpansion 'CPU' $true
    $null = Wait-Until 'a first process sample' { Find-Element ('Waiting for a second process sample' + [char]0x2026) }
    Write-Reading '101.00' 190 410 2048 162 'private-peak' 768
    Click-Peak 'Refresh SSH Health'
    $null = Wait-Until 'a 160 percent process in the live sample' {
        (Find-Element 'private-peak') -and (Find-Element '160.0%')
    }
    Write-Reading '102.00' 200 500 4096 172 'after-load' 512
    $history = Wait-Until 'the earlier peak and a separate current column' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        if ($recent.buckets[-1].peaks.memory.ram_used_percent -eq 50) { $recent }
    } 20
    if (($history | ConvertTo-Json -Depth 12) -match 'private-peak|after-load') { throw 'Process names leaked into history JSON' }
    Click-Peak 'Pause SSH Health sampling'
    $cpu = "CPU 12 history${dot}Peak 90%"
    $total = "Total CPU history${dot}Peak 90%"
    $ram = "RAM used history${dot}Peak 75%"
    $io = "I/O some history${dot}Peak 9.75%"
    Click-Peak $cpu
    $null = Wait-Until 'the per-core chart opens the selected core at its earlier peak' {
        (Find-Element 'Recent SSH Health history') -and
            (Find-Element "CPU core history${dot}CPU 12${dot}90%${dot}Host 90%") -and
            (Find-Element "RAM used${dot}75%")
    }
    Set-NativeExpansion 'Processes at interval peaks' $true
    $null = Wait-Until 'only the earlier rankings are visible' {
        (Find-Element 'private-peak') -and !(Find-Element 'after-load')
    }
    Click-Peak 'Return to SSH Health'
    Click-Peak $total
    $null = Wait-Until 'total CPU opens the same peak' { Find-Element "Total CPU${dot}90%" }
    Click-Peak 'Return to SSH Health'
    Set-NativeExpansion 'CPU' $false
    Set-NativeExpansion 'Memory' $true
    Click-Peak $ram
    $null = Wait-Until 'RAM opens the previous interval' {
        (Find-Element "RAM used${dot}75%") -and (Find-Element "Total CPU${dot}90%")
    }
    Click-Peak 'Return to SSH Health'
    Set-NativeExpansion 'Memory' $false
    Set-NativeExpansion 'Pressure stalls' $true
    Click-Peak $io
    $null = Wait-Until 'the pressure chart opens I/O at the selected peak' {
        Find-Element "Pressure interval history${dot}I/O${dot}Some 9.75%${dot}Full 0.00%"
    }
    Click-Peak 'Return to SSH Health'
    $null = Wait-Until 'the expanded live chart returns and sampling stays manually paused' {
        (Find-Element $io $button) -and (Find-Element 'Resume SSH Health sampling' $button)
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
