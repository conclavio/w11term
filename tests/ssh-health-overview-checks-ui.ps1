param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
# Expanding either resource requests the on-demand process ranking too.
[IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'),
    "process-units`t100.00`t100`t4096`nprocess-linked`t42`t1`t7`t4`t2`t14`tworker`nprocess-end`tcomplete`n")
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$cpu = 'Review CPU checks in SSH scratchpad'
$memory = 'Review memory checks in SSH scratchpad'
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Set-NativeExpansion 'CPU' $true
    Click $cpu
    $null = Wait-Until 'load and per-core checks appear in review' {
        (Read-AnalysisField 'Scratchpad command') -ceq 'cat /proc/loadavg' -and
            (Read-AnalysisField 'Scratchpad command 2') -ceq "grep '^cpu' /proc/stat && sleep 2 && grep '^cpu' /proc/stat"
    }
    Set-Field 'Scratchpad command' 'unsent edit'
    Click 'Cancel'
    $null = Wait-Until 'canceled review is gone' { !(Find-Element 'Scratchpad command' $edit) }
    Click 'Go back in active view'
    Wait-Focus $pane
    Click $cpu
    $null = Wait-Until 'the original load check returns after cancel' {
        (Read-AnalysisField 'Scratchpad command') -ceq 'cat /proc/loadavg' -and
            (Find-Element 'Run 2 together' $button)
    }
    foreach ($name in 'approve-loadavg','approve-counters') {
        [IO.File]::WriteAllText((Join-Path $fixture $name), '')
    }
    Click 'Run 2 together'
    Click 'Include local summaries only'
    $null = Wait-Until 'CPU summary identifies a saturated core despite lower aggregate utilization' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('Load averages (1, 5, 15 min)') -and $text.Contains('1.25, 0.50, 0.20') -and
            $text.Contains('CPU busy 50.0%') -and $text.Contains('Busiest CPU 1 at 100.0%') -and
            $text -notmatch '/proc/|13322|2/50 123' -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove scratchpad results'
    Click 'Go back in active view'
    Wait-Focus $pane
    Set-NativeExpansion 'Memory' $true
    Click $memory
    $null = Wait-Until 'memory capacity and paging checks appear together' {
        (Read-AnalysisField 'Scratchpad command') -ceq 'cat /proc/meminfo' -and
            (Read-AnalysisField 'Scratchpad command 2').Contains('/proc/vmstat && sleep 2') -and
            (Find-Element 'Run 2 together' $button)
    }
    foreach ($name in 'approve-meminfo','approve-paging') {
        [IO.File]::WriteAllText((Join-Path $fixture $name), '')
    }
    Click 'Run 2 together'
    $null = Wait-Until 'the scratchpad retains both pairs' { Find-Element 'Edit scratchpad result 4' $button }
    Click 'Include local summaries only'
    $null = Wait-Until 'the memory summary includes only the measured changes and capacity' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('6.0 MiB available of 8.0 MiB') -and $text.Contains('Swap in 7 pages') -and
            $text.Contains('Swap out 6 pages') -and $text.Contains('Major faults 9') -and
            $text -notmatch '/proc/|pgmajfault|MemAvailable' -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove scratchpad results'
    Click 'Go back in active view'
    Wait-Focus $pane
    $null = Wait-Until 'both original sections stay open' {
        (Find-Element $cpu $button) -and (Find-Element $memory $button)
    }
} finally {
    Close-FixtureApp $app
}
