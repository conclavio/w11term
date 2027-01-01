param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/syscall-reports.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$appearance = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
$appearance | Add-Member -NotePropertyName ssh_health_width -NotePropertyValue 272 -Force
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($appearance | ConvertTo-Json -Depth 8))

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$ticks = Join-Path $fixture 'thread-start-ticks'
$started = Join-Path $fixture 'syscall-started'
$verified = Join-Path $fixture 'syscall-verified'
$destination = Join-Path $State 'Health thread.strace'
$sidecar = $destination + '.json'
$saveReport = 'Save JSON report alongside capture'
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$tabItem = [System.Windows.Automation.ControlType]::TabItem
$dot = ' ' + [char]0xb7 + ' '
$peak = "TID 43 CPU history$($dot)Peak 60.0%"
$scope = "PID 42$($dot)TID 43 only"
$trace = 'Trace only TID 43'
$profileProcess = 'Profile this process'
$profileThread = 'Profile only TID 43'
$profiling = [IO.File]::Exists((Join-Path $State 'profile-thread'))
$saveTrace = 'Trace and save' + [char]0x2026

function Get-ThreadProbeCount {
    @(Read-LiveLogTrace (Join-Path $fixture 'health-trace') | Where-Object { $_ -like 'thread-probe *' }).Count
}

function Wait-PausedThread {
    $null = Wait-Until 'the paused CPU chart for the filtered worker' {
        $field = Find-Element 'Filter process threads' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '43' -and
            (Find-Element '1 of 3 threads') -and (Find-Element "hot worker$($dot)TID 43") -and
            (Find-Element $peak) -and (Find-Element 'Resume thread CPU history' $button) -and
            (Find-Element $trace $button).Current.IsEnabled -and
            (Find-Element $profileThread $button).Current.IsEnabled
    }
}

function Open-ThreadDraft {
    Click $trace
    $null = Wait-Until 'the inline trace draft fixes both the connection and the thread' {
        (Find-Element 'Linux process ID: 42') -and (Find-Element 'Only thread ID 43') -and
            !(Find-Element 'Syscall capture SSH pane') -and !(Find-Element 'Syscall capture target') -and
            !(Find-Element 'Linux process ID' $edit) -and !(Find-Element $saveTrace $button) -and
            !(Find-Element 'Syscall trace viewer' $tabItem)
    }
    Wait-Focus $remote
}

function Review-ThreadTrace {
    Click 'Review syscall capture'
    $null = Wait-Until 'the reviewed trace covers only the selected thread' {
        (Find-Element "$scope$($dot)/bin/sh") -and (Find-Element $saveTrace $button).Current.IsEnabled
    }
    # The second review must not inherit consent from the cancelled one.
    (Wait-CheckBox $saveReport Off).Toggle()
    $null = Wait-CheckBox $saveReport On
    Click $saveTrace
    $dialog = Wait-OwnedDialog 'Save syscall trace'
    if ([IO.File]::Exists($started)) { throw 'Tracing started before approving a destination' }
    return $dialog
}

function Get-ThreadTracePlan {
    $preview = @('preview-syscall-capture','--pane',"$remote",'--attach-pid',"$($scan.process_pid)",
        '--attach-tid',"$($worker.tid)",'--seconds','10',
        '--connection-generation',"$($scan.connection_generation)",'--process-start-ticks',"$($scan.process_start_ticks)",
        '--thread-start-ticks',"$($worker.thread_start_ticks)")
    [IO.File]::WriteAllText($ticks, '99')
    $rejected = & $Cli --pid $app.Id @preview | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $rejected.ok -or $rejected.result.plan.review_id -or
        $rejected.error -notlike '*sampled thread has changed*') {
        throw 'The CLI did not refuse the reused thread before issuing a review ID'
    }
    [IO.File]::WriteAllText($ticks, '8')
    $plan = (Control $preview).plan
    if ($plan.process_start_ticks -ne 7 -or $plan.thread_start_ticks -ne 8 -or
        $plan.process_start_ticks -ne $scan.process_start_ticks -or
        $plan.thread_start_ticks -ne $worker.thread_start_ticks -or
        $plan.connection_generation -ne $scan.connection_generation -or [IO.File]::Exists($started)) {
        throw 'Thread discovery and trace review disagreed or started tracing'
    }
    return $plan
}

function Open-ThreadProfile {
    Click $profileThread
    $null = Wait-Until 'the CPU draft pins the sampled process and thread' {
        (Find-Element 'Linux process ID: 42') -and (Find-Element 'Only thread ID 43') -and
            (Find-Element 'Review CPU profile' $button) -and !(Find-Element 'Linux process ID' $edit) -and
            !(Find-Element 'Find Linux process' $button) -and !(Find-Element 'Record CPU profile' $button)
    }
    Set-Field 'Duration in seconds' '2'
    Wait-Focus $remote
}

function Test-ThreadProfile {
    $marker = Join-Path $fixture 'thread-profile-captured'
    $output = Join-Path $State 'Health thread.folded'
    $json = "$output.json"
    $plan = (Control @('preview-cpu-profile','--pane',"$remote",'--target-pid','42','--tid','43','--seconds','2')).plan
    if ($plan.connection_generation -ne $generation -or $plan.process_start_ticks -ne $scan.process_start_ticks -or
        $plan.options.target_tid -ne $worker.tid -or $plan.options.thread_start_ticks -ne $worker.thread_start_ticks) {
        throw 'Thread discovery and CPU profile preview disagreed'
    }
    Open-ThreadProfile
    [IO.File]::WriteAllText($ticks, '9')
    Click 'Review CPU profile'
    $null = Wait-Until 'the same PID now contains a different worker' {
        (Find-Element 'This TID now belongs to a different thread. Select a current thread in SSH Health.') -and
            !(Find-Element 'Record CPU profile' $button)
    }
    [IO.File]::WriteAllText($ticks, '8')
    Click 'Go back in active view'
    Wait-Focus $remote
    Wait-PausedThread
    if ((Get-ThreadProbeCount) -ne $paused) { throw 'CPU profile review restarted the paused thread watch' }

    Open-ThreadProfile
    Click 'Review CPU profile'
    $null = Wait-Until 'the reviewed CPU target is limited to one worker' {
        $labels = Get-NativeTextLabels
        ($labels -like '*PID 42*') -and ($labels -like '*TID 43 only*') -and
            (Find-Element 'Record CPU profile' $button).Current.IsEnabled
    }
    (Wait-CheckBox $saveReport Off).Toggle()
    $null = Wait-CheckBox $saveReport On
    Click 'Record CPU profile'
    $dialog = Wait-OwnedDialog 'Save CPU profile'
    $null = Wait-Until 'enter the worker stack destination' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $output, 'cpu-profile.folded')
    }
    if ([IO.File]::Exists($marker)) { throw 'The worker was profiled before approving a destination' }
    $null = Wait-Until 'approve the profile destination' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the worker graph and report are available' {
        [IO.File]::Exists($marker) -and [IO.File]::Exists($json) -and
            (Find-Element 'Captured CPU profile') -and (Find-Element '1 sample')
    }
    if ([IO.File]::ReadAllText($output) -cne ('worker [TID 43];thread_hot 1' + [char]10)) {
        throw 'The saved stack lost the worker identity or includes sibling frames'
    }
    $proof = & $Cli verify-cpu-profile-report $output $json | ConvertFrom-Json
    $saved = $proof.result.report
    $target = $saved.reviewed.target
    if ($LASTEXITCODE -ne 0 -or !$proof.ok -or $saved.samples -ne 1 -or $target.mode -cne 'process' -or
        $saved.reviewed.host_key_fingerprint -cne $plan.host_key_fingerprint -or $target.options.target_pid -ne 42 -or
        $target.process_start_ticks -ne 7 -or $target.options.target_tid -ne 43 -or $target.options.thread_start_ticks -ne 8) {
        throw 'The companion report does not verify the reviewed process and worker'
    }
    Set-NativeExpansion 'CPU profile capture report' $true
    $null = Wait-Until 'the graph and verified report require a new thread selection to repeat' {
        $labels = Get-NativeTextLabels
        ($labels -like '*PID 42*') -and ($labels -like '*TID 43 only*') -and
            !(Find-Element ('Repeat CPU profile' + [char]0x2026) $button).Current.IsEnabled -and
            !(Find-Element ('Repeat from report' + [char]0x2026) $button).Current.IsEnabled
    }
}

[IO.File]::WriteAllText((Join-Path $fixture 'process-threads-mode'), 'sample')
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')).connection_generation
    $scan = Control @('ssh-process-threads','--pane',"$remote",'--connection-generation',"$generation",
        '--process-pid','42','--process-start-ticks','7')
    $worker = $scan.threads[0]
    if (!$scan.partial -or $worker.tid -ne 43 -or $worker.cpu_tenths_percent -ne 600) {
        throw 'The CLI did not identify the busy worker in a partial sample'
    }
    if (!$profiling) { $plan = Get-ThreadTracePlan }
    Wait-Focus $remote
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click 'Processes'
    Click 'Inspect PID 42'
    Click 'Inspect process threads'
    Set-Field 'Filter process threads' '43'
    Click 'Watch thread CPU'
    $null = Wait-Until 'live CPU history for the worker' { Find-Element $peak }
    Click $profileProcess
    $null = Wait-Until 'profiling a filtered thread list pins the owning process for review' {
        (Find-Element 'Linux process ID: 42') -and (Find-Element 'Review CPU profile' $button) -and
            !(Find-Element 'Linux process ID' $edit) -and !(Find-Element 'Record CPU profile' $button)
    }
    Click 'Go back in active view'
    $null = Wait-Until 'Back restores the running thread history' {
        (Find-Element $peak) -and (Find-Element 'Pause thread CPU history' $button)
    }
    Click 'Pause thread CPU history'
    Wait-PausedThread
    $paused = Get-ThreadProbeCount
    Click 'Inspect peak thread CPU'
    $null = Wait-Until 'a historical sample cannot start a capture' {
        (Find-Element 'Return to latest threads' $button) -and (Find-Element "hot worker$($dot)TID 43") -and
            !(Find-Element $trace $button) -and !(Find-Element $profileProcess $button) -and
            !(Find-Element $profileThread $button)
    }
    Click 'Return to latest threads'
    Wait-PausedThread
    if ($profiling) {
        Test-ThreadProfile
        return
    }

    Click $profileProcess
    Set-Field 'Duration in seconds' '2'
    $processTicks = Join-Path $fixture 'profile-start-ticks'
    [IO.File]::WriteAllText($processTicks, '9')
    Click 'Review CPU profile'
    $null = Wait-Until 'a reused PID blocks profiling from the thread inspector' {
        (Find-Element 'This PID now belongs to a different process. Select a current process in SSH Health.') -and
            !(Find-Element 'Record CPU profile' $button)
    }
    [IO.File]::WriteAllText($processTicks, '7')
    Click 'Go back in active view'
    Wait-Focus $remote
    Wait-PausedThread
    if ((Get-ThreadProbeCount) -ne $paused) { throw 'Profile review restarted the paused thread watch' }

    # The process is still the same, but Linux has reassigned the worker's TID.
    [IO.File]::WriteAllText($ticks, '9')
    Open-ThreadDraft
    Click 'Review syscall capture'
    $null = Wait-Until 'a reused TID blocks the capture' {
        (Find-Element 'This TID now belongs to a different thread. Select a current thread in SSH Health.') -and
            !(Find-Element $saveTrace $button)
    }
    [IO.File]::WriteAllText($ticks, '8')
    $dialog = Review-ThreadTrace
    $null = Wait-Until 'cancel the destination' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancel preserves the reviewed inline draft' {
        !(Find-OwnedDialog 'Save syscall trace') -and (Find-Element $saveTrace $button).Current.IsEnabled -and
            (Find-Element "$scope$($dot)/bin/sh") -and !(Find-Element 'Syscall trace viewer' $tabItem)
    }
    if ([IO.File]::Exists($started) -or [IO.File]::Exists($sidecar)) { throw 'Cancel started tracing or saved a report' }
    Click 'Go back in active view'
    $null = Wait-Until 'Back returns to editing the same thread' {
        (Find-Element 'Only thread ID 43') -and !(Find-Element $saveTrace $button)
    }
    Click 'Go back in active view'
    Wait-Focus $remote
    Wait-PausedThread

    Open-ThreadDraft
    $dialog = Review-ThreadTrace
    $null = Wait-Until 'enter the trace output path' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $destination, 'syscall-trace.strace')
    }
    $null = Wait-Until 'confirm the destination' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the viewer owns the running thread trace' {
        [IO.File]::Exists($started) -and (Find-Element 'Stop syscall capture' $button -Visible)
    }
    Click 'Stop syscall capture'
    $null = Wait-Until 'the verified trace retains its thread scope' {
        [IO.File]::Exists($verified) -and [IO.File]::Exists($destination) -and
            (Find-Element "Capture coverage$($dot)Partial$($dot)Stopped by request$($dot)$scope")
    }
    $history = Join-Path $env:W11TERM_DATA_DIR 'recent-diagnostics.json'
    $null = Wait-Until 'Recent links the thread trace to the automatic report beside it' {
        if (![IO.File]::Exists($sidecar)) { return }
        $catalog = Read-AtomicFixtureJson $history
        if (!$catalog) { return }
        $catalog.entries | Where-Object { $_.kind -eq 'syscall-trace' -and $_.paths.Count -eq 1 -and $_.capture_report -and
            [FixtureDialog]::SameFile($_.paths[0], $destination) -and [FixtureDialog]::SameFile($_.capture_report, $sidecar) }
    }
    $checked = & $Cli verify-syscall-capture-report $destination $sidecar | ConvertFrom-Json
    $saved = $checked.result.report
    if ($LASTEXITCODE -ne 0 -or !$checked.ok -or $saved.file_name -cne [IO.Path]::GetFileName($destination) -or
        $saved.stop_reason -cne 'stopped' -or $saved.reviewed.host_key_fingerprint -cne $plan.host_key_fingerprint -or
        $saved.reviewed.options.target_pid -ne 42 -or $saved.reviewed.options.target_tid -ne 43 -or
        $saved.reviewed.process_start_ticks -ne 7 -or $saved.reviewed.thread_start_ticks -ne 8) {
        throw 'The automatic report did not verify against the trace and the reviewed thread'
    }
    $byListItem = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::ListItem)
    function Test-ThreadRow([string]$Actor) {
        $groups = Find-Element 'Syscall groups'
        if (!$groups) { return }
        $row = $groups.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $byListItem)
        $row -and $row.Current.Name.StartsWith("$Actor$($dot)openat")
    }
    $actor = "PID 42$($dot)TID 43"
    $null = Wait-Until 'the captured thread owns the unprefixed call' { Test-ThreadRow $actor }
    Set-NativeExpansion 'Syscall capture report' $true
    $null = Wait-Until 'a thread trace requires a fresh selection to run again' {
        (Find-Element 'To trace one thread again, select its current PID and TID for a fresh review.') -and
            !(Find-Element ('Repeat capture' + [char]0x2026) $button)
    }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $null = Wait-Until 'switching to the shell leaves Health suspended and the trace tab open' {
        (Find-Element 'Syscall trace viewer' $tabItem) -and !(Find-Element 'Syscall groups') -and
            !(Find-Element 'Filter process threads' $edit) -and !(Find-Element 'Close SSH Health' $button)
    }
    Run-Palette 'Diagnostics overview'
    Wait-DiagnosticArtifact 'Saved syscall trace' $destination 'Stopped by request'
    Click 'Open Syscall capture activity'
    $null = Wait-Until 'the activity resumes the same thread trace with its report still expanded' {
        (Test-ThreadRow $actor) -and
            (Find-Element 'To trace one thread again, select its current PID and TID for a fresh review.') -and
            !(Find-Element 'Filter process threads' $edit)
    }
    if ((Get-ThreadProbeCount) -ne $paused) { throw 'Switching away from the viewer restarted the paused thread watch' }
    Click 'Go back in active view'
    Wait-Focus $remote
    Wait-PausedThread
    if ((Get-ThreadProbeCount) -ne $paused) { throw 'Tracing restarted the paused thread watch' }
    if (!(Find-Element 'Syscall trace viewer' $tabItem)) { throw 'Back discarded the saved trace viewer' }

    Run-Palette 'Syscall trace viewer'
    $report = Join-Path $State 'Health thread.json'
    $renamed = Join-Path $State 'Unlinked worker.strace'
    Choose-Report $report $destination -Save -ExpectedName 'Health thread.strace-2.json'
    $null = Wait-Until 'the thread report is saved' { [IO.File]::Exists($report) }
    [IO.File]::Copy($destination, $renamed)
    Open-SavedTrace $renamed
    $null = Wait-Until 'the standalone file has no implicit ID' { Test-ThreadRow 'PID unknown' }
    Click 'Syscall timing summary'
    $null = Wait-Until 'the unverified summary uses PID' { Find-Element 'Summary PID' $edit }
    Click 'Back to syscall groups'
    Set-Field 'Search syscall trace' 'pending-search-with-no-matches'
    Choose-Report $sidecar $renamed
    $null = Wait-Until 'linking the report updates the row without applying the draft search' {
        (Test-ThreadRow $actor) -and (Read-AnalysisField 'Search syscall trace') -eq 'pending-search-with-no-matches'
    }
    Click 'Syscall timing summary'
    Set-Field 'Summary TID' '43'
    Click 'Apply summary TID'
    $null = Wait-Until 'the filtered worker has a timed call' {
        (Get-NativeTextLabels) -match 'PID 42.*TID 43.*1 call'
    }
} finally {
    Close-FixtureApp $app
}
