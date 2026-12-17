param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$mode = Join-Path $fixture 'process-threads-mode'
$trace = Join-Path $fixture 'health-trace'
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$original = "TID 43 CPU history$($dot)Peak 60.0%"
$replacement = "TID 43 CPU history$($dot)Peak 10.0%"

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
        (Find-Element "hot worker$($dot)TID 43") -and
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
    Click 'Pause thread CPU history'
    Wait-ThreadHistory 'Resume thread CPU history' $original
    $paused = Get-ProbeCount 'thread-probe'

    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    Wait-ThreadHistory 'Resume thread CPU history' $original
    if ((Get-ProbeCount 'thread-probe') -ne $paused) { throw 'Switching shells restarted the paused watch' }

    # Linux recycled TID 43. Its replacement must not inherit the old peak.
    [IO.File]::WriteAllText($mode, 'reused')
    Click 'Resume thread CPU history'
    Wait-ThreadHistory 'Pause thread CPU history' $replacement
    if ((Find-Element $original) -or (Get-ProbeCount 'thread-probe') -le $paused) {
        throw 'Resuming should measure the replacement thread and discard the previous peak'
    }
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
