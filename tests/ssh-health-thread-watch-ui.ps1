param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$appearance = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
$appearance | Add-Member -NotePropertyName ssh_health_width -NotePropertyValue 272 -Force
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($appearance | ConvertTo-Json -Depth 8))

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$mode = Join-Path $fixture 'process-threads-mode'
$trace = Join-Path $fixture 'health-trace'
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$original = "TID 43 CPU history$($dot)Peak 60.0%"
$replacement = "TID 43 CPU history$($dot)Peak 10.0%"
$worker = "worker$($dot)TID 42"
$hotWorker = "hot worker$($dot)TID 43"

function Get-ProbeCount([string]$Kind) {
    @(Read-LiveLogTrace $trace | Where-Object { $_ -like "$Kind *" }).Count
}

function Wait-ThreadHistory([string]$Action, [string]$Peak) {
    $null = Wait-Until "only TID 43 with '$Peak' and '$Action'" {
        $field = Find-Element 'Filter process threads' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '43' -and
            (Find-Element '1 of 3 threads') -and (Find-Element $Peak) -and (Find-Element $Action $button)
    }
}

function Wait-ThreadOrder([string]$FirstRow, [string]$SecondRow) {
    $null = Wait-Until "'$FirstRow' before '$SecondRow', followed by the unmeasured thread" {
        $a = Find-Element $FirstRow
        $b = Find-Element $SecondRow
        $c = Find-Element "reused after$($dot)TID 44"
        $a -and $b -and $c -and
            $a.Current.BoundingRectangle.Top -lt $b.Current.BoundingRectangle.Top -and
            $b.Current.BoundingRectangle.Top -lt $c.Current.BoundingRectangle.Top
    }
}

function Wait-InspectedThread([string]$Usage) {
    $null = Wait-Until "the original TID 43 at $Usage with sample navigation and polling paused" {
        (Find-Element "1 of 3 threads$($dot)By sample CPU") -and (Find-Element $hotWorker) -and
            (Find-Element "CPU $Usage$($dot)Running$($dot)Last CPU 2") -and
            !(Find-Element "CPU 10.0%$($dot)Running$($dot)Last CPU 2") -and
            (Find-Element 'Previous thread sample' $button) -and (Find-Element 'Next thread sample' $button) -and
            (Find-Element 'Return to latest threads' $button) -and !(Find-Element 'Pause thread CPU history' $button)
    }
}

[IO.File]::WriteAllText($mode, 'sample')
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click 'Processes'
    Click 'Inspect PID 42'
    Click 'Inspect process threads'
    $null = Wait-Until 'the partial manual thread sample' {
        (Find-Element $hotWorker) -and
            (Find-Element "CPU 60.0%$($dot)Running$($dot)Last CPU 2") -and
            (Find-Element "Thread scan was partial$($dot)At most 256 threads sampled")
    }
    Set-Field 'Filter process threads' '43'
    $null = Wait-Until 'one thread before enabling history' {
        (Find-Element '1 of 3 threads') -and (Find-Element 'Watch thread CPU' $button)
    }
    if ((Find-Element $original) -or (Get-ProbeCount 'thread-probe') -ne 1) {
        throw 'Inspecting and filtering threads should only read one manual sample'
    }
    Click 'Watch thread CPU'
    $null = Wait-Until 'a live thread sample' { (Get-ProbeCount 'thread-probe') -gt 1 }
    Wait-ThreadHistory 'Pause thread CPU history' $original
    [IO.File]::WriteAllText($mode, 'cooled')
    $null = Wait-Until 'TID 43 cooled to 5% but its 60% spike remains visible' {
        (Find-Element "CPU 5.0%$($dot)Running$($dot)Last CPU 2") -and
            (Find-Element 'Peak 60.0%') -and (Find-Element $original)
    }
    # Let the next slot begin so an immediate pause/resume cannot replace the
    # only 35% reading for TID 42, which is currently hidden by the filter.
    $cooled = Get-ProbeCount 'thread-probe'
    $null = Wait-Until 'a later sampling slot' { (Get-ProbeCount 'thread-probe') -gt $cooled }
    Click 'Pause thread CPU history'
    Wait-ThreadHistory 'Resume thread CPU history' $original
    $paused = Get-ProbeCount 'thread-probe'

    Set-Field 'Filter process threads' ''
    Wait-ThreadOrder $worker $hotWorker
    Select-NativeComboItem 'Sort process threads' 'Peak CPU' -Close
    Wait-ThreadOrder $hotWorker $worker
    Select-NativeComboItem 'Sort process threads' 'Thread ID' -Close
    Wait-ThreadOrder $worker $hotWorker
    Select-NativeComboItem 'Sort process threads' 'Mean CPU' -Close
    $null = Wait-Until 'a measured mean for each sampled worker' {
        @(Get-NativeTextLabels | Where-Object { $_ -match '^Mean [0-9]+(\.[0-9]+)?%$' }).Count -eq 2
    }
    Select-NativeComboItem 'Sort process threads' 'Peak CPU' -Close
    Wait-ThreadOrder $hotWorker $worker
    Set-Field 'Filter process threads' '43'
    Wait-ThreadHistory 'Resume thread CPU history' $original
    if ((Get-ProbeCount 'thread-probe') -ne $paused) { throw 'Sorting or filtering issued an SSH request' }

    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    Wait-ThreadHistory 'Resume thread CPU history' $original
    Set-Field 'Filter process threads' ''
    Wait-ThreadOrder $hotWorker $worker
    Set-Field 'Filter process threads' '43'
    Wait-ThreadHistory 'Resume thread CPU history' $original
    if ((Get-ProbeCount 'thread-probe') -ne $paused) { throw 'Switching shells restarted the paused watch' }

    # Linux recycled TID 43. Its replacement must not inherit the old peak.
    [IO.File]::WriteAllText($mode, 'reused')
    Click 'Resume thread CPU history'
    Wait-ThreadHistory 'Pause thread CPU history' $replacement
    if ((Find-Element $original) -or (Get-ProbeCount 'thread-probe') -le $paused) {
        throw 'Resuming should measure the replacement thread and discard the previous peak'
    }
    Set-Field 'Filter process threads' ''
    $null = Wait-Until 'the replacement peaks at 10% while TID 42 retains its 35% peak' {
        (Find-Element 'Peak 10.0%') -and (Find-Element 'Peak 35.0%') -and !(Find-Element 'Peak 60.0%')
    }
    Wait-ThreadOrder $worker $hotWorker
    Select-NativeComboItem 'Sort process threads' 'Latest CPU' -Close
    Wait-ThreadOrder $hotWorker $worker

    # The original worker's spike is still inspectable after Linux recycled its TID.
    Set-Field 'Filter process threads' '43'
    Wait-ThreadHistory 'Pause thread CPU history' $replacement
    Click 'Inspect peak thread CPU'
    Wait-InspectedThread '60.0%'
    $reviewed = Get-ProbeCount 'thread-probe'
    Click 'Next thread sample'
    Wait-InspectedThread '5.0%'
    Click 'Previous thread sample'
    Wait-InspectedThread '60.0%'
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-InspectedThread '60.0%'
    Click 'Return to latest threads'
    Wait-ThreadHistory 'Resume thread CPU history' $replacement
    $null = Wait-Until 'the latest reading belongs to the replacement thread' {
        (Find-Element "CPU 10.0%$($dot)Running$($dot)Last CPU 2") -and !(Find-Element $original)
    }
    if ((Get-ProbeCount 'thread-probe') -ne $reviewed) {
        throw 'Reviewing thread samples or switching shells restarted polling'
    }
    Click 'Resume thread CPU history'
    Wait-ThreadHistory 'Pause thread CPU history' $replacement
    $null = Wait-Until 'the original shell resumes live sampling' { (Get-ProbeCount 'thread-probe') -gt $reviewed }

    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    Wait-Focus $other
    $null = Wait-Until 'a separate login starts in the process list without thread history' {
        (Find-Element 'Inspect PID 42' $button) -and !(Find-Element 'Filter process threads' $edit) -and
            !(Find-Element 'Pause thread CPU history' $button) -and !(Find-Element $replacement)
    }
    $stopped = Get-ProbeCount 'thread-probe'
    $health = Get-ProbeCount 'probe'
    $null = Wait-Until 'two more health samples on the independent login' {
        (Get-ProbeCount 'probe') -ge ($health + 2)
    } 20
    if ((Get-ProbeCount 'thread-probe') -ne $stopped) { throw 'Thread polling continued after changing logins' }
} finally {
    Close-FixtureApp $app
}
