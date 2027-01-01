[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$dot = ' ' + [char]0xb7 + ' '
$atLeast = [char]0x2265
$watch = 'Pause on health spike' + [char]0x2026
$atMost = [char]0x2264
$again = 'Watch for next health spike'
. (Join-Path $PSScriptRoot 'support/health-watch.ps1')

function Write-MemoryReading([int]$Tick, [int]$Free) {
    $records = @(
        'w11term-health-v1',
        'boot-id 9bad41f7-3825-4cc5-b7e9-28eba53a1615',
        "uptime $Tick",
        'load 0 0 0',
        "cpu cpu $Tick 0 0 800",
        'memory MemTotal 8192',
        "memory MemAvailable $Free",
        "memory MemFree $Free",
        'end'
    ) | ForEach-Object { $_.Replace(' ', [string][char]9) }
    $sample = Join-Path $fixture ('health-samples/{0:D8}.ready' -f $Tick)
    [IO.File]::WriteAllText("$sample.tmp", (($records -join [char]10) + [char]10))
    [IO.File]::Move("$sample.tmp", $sample)
}

# The alert opens Memory. Rearming while it is expanded also samples processes.
$processes = @(
    "process-units`t230.00`t100`t4096",
    "process`t42`t7`t20`t10`t256`treader",
    "process-end`tcomplete"
)
[IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), ($processes -join [char]10) + [char]10)
Write-MemoryReading 220 2048
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = ((Control @('list')).sessions | Select-Object -First 1).id
    $login = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'SSH Health'
    $null = Wait-Until 'first reading' { Find-Element 'Pause SSH Health sampling' $button }
    Invoke-NativeMenuAction 'SSH Health options' $watch
    Select-NativeComboItem 'Health watch metric' 'RAM available' -Close
    Wait-WatchLimit '1 GiB' $true
    $null = Wait-Until 'available RAM shows the current amount without a mount or percentage picker' {
        (Find-Element '2 MiB available now') -and !(Find-Element 'Health watch mount') -and
            !(Find-Element 'Health watch threshold')
    }
    Wait-WatchLimit '1.5 MiB' $false -Set
    Wait-WatchLimit '1 MiB' $true -Set
    Click-Spike 'Start health watch'
    $ramWatch = "Watching${dot}RAM available $atMost 1 MiB"
    $null = Wait-Until 'watching for low available RAM' { Find-Element $ramWatch }
    Write-MemoryReading 225 1024
    $null = Wait-Until 'RAM at the exact byte limit pauses sampling' {
        (Find-Element "Paused${dot}RAM available${dot}1 MiB${dot}Limit 1 MiB") -and
            (Find-Element 'Resume SSH Health sampling' $button)
    } 20
    $heldRamTime = (Control @('ssh-health-history','--pane',"$remote")).sampled_at
    Write-MemoryReading 230 1024
    Click-Spike $again
    $null = Wait-Until 'remaining at the limit cannot clear a low RAM alert' {
        (Control @('ssh-health-history','--pane',"$remote")).sampled_at -ne $heldRamTime -and
            (Find-Element "Waiting for recovery${dot}RAM available > 1 MiB")
    } 20
    Write-MemoryReading 235 1025
    $null = Wait-Until 'one KiB above the threshold rearms the RAM watch' { Find-Element $ramWatch } 20

    $alerts = Control @('events','--pane',"$remote",'--kind','ssh-health-spike','--timeout','0')
    $hits = @($alerts.journal.events)
    if ($hits.Count -ne 1 -or
        $hits[0].data.metric -cne 'ram-available' -or $hits[0].data.connection -ne $login.connection_generation -or
        $hits[0].data.available_bytes -ne 1MB -or $hits[0].data.limit_bytes -ne 1MB -or
        (($hits[0].data.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'available_bytes,connection,limit_bytes,metric') {
        throw 'Expected a single available RAM alert on this login'
    }
} catch {
    $labels = (Get-NativeTextLabels | Select-Object -First 24) -join ' / '
    $probes = Get-Content (Join-Path $fixture 'health-trace') -Tail 5
    throw "$_ at $($_.ScriptStackTrace). Health labels: $labels. Latest probes: $probes"
} finally { Close-FixtureApp $app }
