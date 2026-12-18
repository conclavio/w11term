param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'process-storage-watch-trace'
$manual = "16.0 KiB/s $([char]0xb7) 24.0 KiB total"
$peak = "Storage read rate history $([char]0xb7) Peak 1.0 KiB/s"

function Write-Counters([int]$Uptime, [int]$Read, [int]$Write) {
    $sample = "w11term-health-process-io-v1`nsample`twatch`t$Uptime`nread_bytes`t$Read`nwrite_bytes`t$Write`nsample-end`nend`n"
    [IO.File]::WriteAllText((Join-Path $fixture 'process-storage-watch'), $sample)
}

function Wait-History([string]$Action) {
    $null = Wait-Until "manual snapshot, original peak and '$Action'" {
        (Find-Element $manual) -and (Find-Element $peak) -and (Find-Element $Action $button)
    }
}

Write-Counters 100 4096 8192
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Run-Palette 'SSH Health'
    Click 'Processes'
    Click 'Inspect PID 42'
    Click 'Inspect process I/O'
    $null = Wait-Until 'the manual snapshot' { Find-Element $manual }
    Click 'Watch storage I/O'
    # The fixture appends while we poll. Count only newline-terminated channel
    # IDs and leave the file open for concurrent writes.
    $null = Wait-Until 'the fixture has read the initial counters' { @(Read-LiveLogTrace $trace).Count -gt 0 }
    Write-Counters 105 9216 18432
    Wait-History 'Pause storage history'

    # An implicit new manual read would fail. Only the watch should keep polling.
    [IO.File]::WriteAllText((Join-Path $fixture 'process-io-mode'), 'denied')
    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    Wait-History 'Pause storage history'
    $count = @(Read-LiveLogTrace $trace).Count
    $null = Wait-Until 'watch continues on the sibling' { @(Read-LiveLogTrace $trace).Count -gt $count }
    Click 'Pause storage history'
    Wait-History 'Resume storage history'
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-History 'Resume storage history'
    Click 'Back to process details'
    $null = Wait-Until 'the inspected process is still selected' {
        (Find-Element 'Inspect process I/O' $button) -and (Find-Element 'Back to processes' $button)
    }
    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    Wait-Focus $other
    $null = Wait-Until 'an independent login starts in its own process list' {
        (Find-Element 'Inspect PID 42' $button) -and !(Find-Element 'Inspect process I/O' $button) -and
            !(Find-Element $peak) -and !(Find-Element $manual)
    }
} finally {
    Close-FixtureApp $app
}
