param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$mode = Join-Path $fixture 'process-memory-mode'
$trace = Join-Path $fixture 'process-memory-trace'
$dot = ' ' + [char]0xb7 + ' '
$rss = "RSS history$($dot)Peak 4.0 MiB"
$pss = "PSS history$($dot)Peak 1.5 MiB"
$swap = "Private swap history$($dot)Peak 0 B"
$updated = "RSS history$($dot)Peak 8.0 MiB"

function Wait-FullHistory([string]$Action) {
    $null = Wait-Until "full memory history, expanded cgroup and '$Action'" {
        (Find-Element $Action $button) -and (Find-Element $rss) -and (Find-Element $pss) -and
            (Find-Element $swap) -and (Find-Element 'Group memory used') -and (Find-Element '15.0 MiB')
    }
}

function Test-WatchRecording {
    Click 'Inspect memory history'
    $null = Wait-Until 'watch review opens at the new RSS peak and retains the earlier PSS peak' {
        (Find-Element 'Process memory recording') -and (Find-Element "PID 42$($dot)Start tick 7") -and
            (Find-Element $updated) -and (Find-Element $pss) -and (Find-Element $swap) -and
            (Find-Element '8.0 MiB') -and (Find-Element 'Proportional memory unavailable')
    }
    $frozen = @(Read-LiveLogTrace $trace).Count
    $path = Join-Path $State 'memory-watch.json'
    Click ('Save process memory recording' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH process memory history'
    $null = Wait-Until 'name the watch recording' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $path) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $path, 'ssh-process-memory-history-42.json')
    }
    $null = Wait-Until 'save the watch recording' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the watch recording was committed' { [IO.File]::Exists($path) }
    $history = [IO.File]::ReadAllText($path) | ConvertFrom-Json
    $start = $history.buckets[0]
    $end = $history.buckets[-1]
    if ($history.kind -cne 'w11term-ssh-process-memory-history' -or $history.bucket_seconds -ne 5 -or
        $history.buckets.Count -lt 2 -or $history.recording_seconds -ne 5 * ($history.buckets.Count - 1) -or
        !$start -or !$end -or $start.process.pid -ne 42 -or $end.process.start_time_ticks -ne 7 -or
        $start.reading -cnotmatch '(?m)^VmRSS\t4096$' -or $start.reading -cnotmatch '(?m)^Pss\t1536$' -or
        $end.reading -cnotmatch '(?m)^VmRSS\t8192$' -or $end.reading -cmatch '(?m)^Pss\t') {
        throw 'Watch export must start at the first reading and end with fresh RSS and no fabricated PSS'
    }

    # The pause and shell switch can span a different number of five-second slots on each run.
    $last = $history.recording_seconds
    Select-NativeComboItem 'Process memory history sample' "+0 s$($dot)RSS 4.0 MiB" -Close
    $null = Wait-Until 'the first measured reading retains PSS' { Find-Element '1.5 MiB' }
    Click 'Use memory sample as baseline'
    $null = Wait-Until 'the first watch sample is pinned' { Find-Element "Baseline$($dot)+0 s$($dot)RSS 4.0 MiB" }
    Select-NativeComboItem 'Process memory history sample' "+$last s$($dot)RSS 8.0 MiB" -Close
    Click 'Compare memory samples'
    $null = Wait-Until 'compare the first and last readings across the pause' {
        (Find-Element 'SSH process memory comparison') -and
            ((Get-NativeTextLabels) -like 'Before 4.0 MiB*After 8.0 MiB*')
    }
    Click 'Go back in active view'
    $null = Wait-Until 'toolbar Back restores the selected memory reading and pinned baseline' {
        (Find-Element 'Process memory recording') -and
            (Find-Element "Baseline$($dot)+0 s$($dot)RSS 4.0 MiB") -and
            (Find-Element '8.0 MiB') -and (Find-Element 'Proportional memory unavailable') -and
            (Find-Element 'Compare memory samples' $button)
    }
    Click 'Go back in active view'
    $null = Wait-Until 'the live inspector returns paused with the same history' {
        (Find-Element 'Resume memory history' $button) -and (Find-Element 'Memory history paused') -and
            (Find-Element 'Inspect memory history' $button) -and (Find-Element $updated) -and
            (Find-Element $pss) -and (Find-Element '8.0 MiB')
    }
    if (@(Read-LiveLogTrace $trace).Count -ne $frozen) { throw 'Reviewing the watch restarted memory polling' }
}

[IO.File]::WriteAllText($mode, 'full')
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click 'Processes'
    Click 'Inspect PID 42'
    Click 'Inspect process memory'
    $null = Wait-Until 'the manual RSS, PSS and swap readings' {
        (Find-Element 'Watch process memory' $button) -and (Find-Element 'Resident (RSS)') -and
            (Find-Element '4.0 MiB') -and (Find-Element 'Proportional resident (PSS)') -and
            (Find-Element '1.5 MiB') -and (Find-Element 'Private anonymous swap') -and (Find-Element '0 B')
    }
    Set-NativeExpansion 'Cgroup v2 memory' $true
    if ((Find-Element $rss) -or (Find-Element $pss) -or (Find-Element $swap) -or
        @(Read-LiveLogTrace $trace).Count -ne 1) {
        throw 'Inspecting process memory should only read one manual sample'
    }
    Click 'Watch process memory'
    Wait-FullHistory 'Pause memory history'
    $marker = 'memory-watch-live'
    $null = Control @('send-text','--pane',"$first",'--no-paste',$marker)
    $null = Control @('wait-for-text','--pane',"$first",'--timeout','3',$marker)
    $null = Wait-Until 'two measured intervals enable history inspection' {
        $inspect = Find-Element 'Inspect memory history' $button
        $inspect -and $inspect.Current.IsEnabled
    }
    Click 'Pause memory history'
    Wait-FullHistory 'Resume memory history'
    $paused = @(Read-LiveLogTrace $trace).Count

    [IO.File]::WriteAllText($mode, 'resident')
    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    Wait-FullHistory 'Resume memory history'
    if (@(Read-LiveLogTrace $trace).Count -ne $paused) { throw 'Switching shells restarted the paused watch' }

    Click 'Resume memory history'
    $null = Wait-Until 'fresh RSS on the sibling and a historical PSS peak despite missing current PSS' {
        (Find-Element 'Pause memory history' $button) -and (Find-Element $updated) -and !(Find-Element $rss) -and
            (Find-Element $pss) -and (Find-Element $swap) -and (Find-Element '8.0 MiB') -and
            (Find-Element 'Proportional memory unavailable') -and (Find-Element 'Cgroup v2 memory unavailable') -and
            !(Find-Element 'Proportional resident (PSS)') -and !(Find-Element 'Group memory used') -and
            (@(Read-LiveLogTrace $trace) -contains 'resident')
    }
    Test-WatchRecording
    Click 'Resume memory history'
    $null = Wait-Until 'the watch resumes before starting the timed recorder' {
        (Find-Element 'Pause memory history' $button) -and (Find-Element $updated)
    }
    Invoke-Button (Get-NativeMenuAction 'Record process memory' 'Record for 115 seconds' -VisibleItem)
    $null = Wait-Until 'timed recording pauses the live watch and keeps its chart' {
        (Find-Element 'Cancel process memory recording' $button) -and
            (Find-Element 'Memory history paused') -and (Find-Element $updated) -and
            !(Find-Element 'Pause memory history' $button) -and !(Find-Element 'Resume memory history' $button)
    }
    Click 'Inspect memory history'
    $null = Wait-Until 'inspect the paused watch while a separate timed recording runs' {
        (Find-Element 'Process memory recording') -and (Find-Element $pss) -and
            (Find-Element $updated) -and (Find-Element 'Return to SSH Health' $button)
    }
    Click 'Return to SSH Health'
    $null = Wait-Until 'the timed recording and the paused watch both survive inspection' {
        (Find-Element 'Cancel process memory recording' $button) -and
            (Find-Element 'Memory history paused') -and (Find-Element $updated)
    }
    Click 'Cancel process memory recording'
    $null = Wait-Until 'canceling the recorder leaves the history paused' {
        (Find-Element 'Process memory recording canceled') -and (Find-Element 'Resume memory history' $button)
    }
    [IO.File]::WriteAllText($mode, 'changed')
    Click 'Resume memory history'
    $null = Wait-Until 'PID reuse stops the watch and marks the last good reading stale' {
        (@(Read-LiveLogTrace $trace) -contains 'changed') -and (Find-Element '8.0 MiB') -and
            (Find-Element $updated) -and !(Find-Element 'Pause memory history' $button) -and
            (Get-NativeTextLabels | Where-Object { $_.StartsWith("Previous reading$($dot)") -and $_.Contains('belongs to a different process') })
    }
    $stopped = @(Read-LiveLogTrace $trace).Count
    $path = Join-Path $State 'previous-memory.json'
    Click ('Save process memory report' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH process memory report'
    $null = Wait-Until 'name the last good memory reading' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $path) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $path, 'ssh-process-memory-42.json')
    }
    $null = Wait-Until 'save the previous memory reading' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the previous reading was committed' { [IO.File]::Exists($path) }
    $report = [IO.File]::ReadAllText($path) | ConvertFrom-Json
    if (!$report.stale -or $report.process.pid -ne 42 -or $report.process.start_time_ticks -ne 7 -or
        !$report.reading.Contains("VmRSS`t8192`n")) {
        throw 'The exported snapshot needs the stale flag, original process identity and last good RSS'
    }
    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    Wait-Focus $other
    $null = Wait-Until 'an independent login has its own process list and no memory history' {
        (Find-Element 'Inspect PID 42' $button) -and !(Find-Element 'Refresh process memory' $button) -and
            !(Find-Element $updated) -and !(Find-Element $pss) -and !(Find-Element $swap)
    }
    if (@(Read-LiveLogTrace $trace).Count -ne $stopped) { throw 'The stopped memory watch issued another request' }
} finally {
    Close-FixtureApp $app
}
