[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$output = Join-Path $State 'profile from triage.folded'
$savedSettings = Join-Path $State 'CPU process settings.json'
$marker = [IO.File]::ReadAllText((Join-Path $State 'capture-marker'))
$ticks = [IO.File]::ReadAllText((Join-Path $State 'profile-ticks-path'))
$repeat = 'Repeat CPU profile' + [char]0x2026
$dot = ' ' + [char]0xb7 + ' '
$measurement = [IO.File]::ReadAllText((Join-Path $State 'profile-measurement'))
$profileWorker = 'Profile worker' + $dot + 'PID 42' + $dot + '80.0% ' + $measurement
$traceWorker = 'Trace syscalls for PID 42'
$traceMarker = Join-Path ([IO.Path]::GetDirectoryName($ticks)) 'syscall-started'
$traceSave = 'Trace and save' + [char]0x2026
$tabItem = [System.Windows.Automation.ControlType]::TabItem
$valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
$editType = [System.Windows.Automation.ControlType]::Edit

function Click-CaptureButton([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Wait-Disabled([string]$Name) {
    $null = Wait-Until "disabled '$Name'" {
        $item = Find-Element $Name $button
        $item -and !$item.Current.IsEnabled
    }
}

function Return-ProfileSource([string]$Action) {
    $name = "Return to CPU profile source pane $remotePane"
    $null = Control @('focus-pane','--pane',"$localPane")
    Wait-Focus $localPane
    Wait-Disabled $Action
    Invoke-Button (Wait-Until 'link to the SSH pane that supplied the PID' {
        $link = Find-Element $name
        if ($link -and $link.Current.IsEnabled) { $link }
    })
    Wait-Focus $remotePane
    $null = Wait-Until "return restores '$Action' on the original PID" {
        $item = Find-Element $Action $button
        $target = Find-Element 'Linux process ID' $editType
        $item -and $item.Current.IsEnabled -and $target -and
            $target.GetCurrentPattern($valuePattern).Current.Value -eq '42' -and
            !(Find-Element $name)
    }
    if ([IO.File]::Exists($marker)) { throw 'Returning to the PID started recording' }
}

function Assert-TraceReviewOnly {
    if ([IO.File]::Exists($traceMarker)) { throw 'Review started a syscall trace without approval' }
    if (Find-Element 'Syscall trace viewer' $tabItem) { throw 'Review opened a separate syscall viewer' }
    Wait-Focus $remotePane
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $localPane = ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id
    $remotePane = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remotePane
    $null = Control @('wait-ssh-connected','--pane',"$remotePane",'--timeout','15')
    Run-Palette 'Linux performance triage'
    Click-CaptureButton 'Run triage'
    $null = Wait-Until 'process ranked by the recorded CPU measurement' {
        Find-Element $profileWorker $button
    }
    if (Find-Element ('Profile top-only' + $dot + 'PID 99' + $dot + '95.0% CPU in top snapshot') $button) {
        throw 'The top snapshot displaced available pidstat interval evidence'
    }
    $null = Control @('focus-pane','--pane',"$localPane")
    Wait-Focus $localPane
    Wait-Disabled $profileWorker
    Wait-Disabled $traceWorker
    if ($measurement -eq 'peak CPU') {
        Click-CaptureButton 'Show recorded CPU for PID 42'
        $null = Wait-Until 'the original capture stays available away from its SSH pane' {
            (Find-Element "Interval 1${dot}pidstat${dot}stdout line 2") -and
                (Find-Element "PID 42 interval 1${dot}80.0% CPU${dot}Selected" $button) -and
                !(Find-Element "PID 42 interval 2${dot}Process not observed" $button)
        }
        Click-CaptureButton 'Next reading'
        $null = Wait-Until 'skip an unobserved interval and keep the measured zero' {
            (Find-Element "Interval 3${dot}pidstat${dot}stdout line 5") -and
                (Find-Element "PID 42 interval 3${dot}0.0% CPU${dot}Selected" $button) -and
                !(Find-Element 'Next reading' $button).Current.IsEnabled
        }
    } else {
        Click-CaptureButton 'Show recorded CPU for PID 42'
        $null = Wait-Until 'the fallback CPU snapshot has a labeled row without an interval chart' {
            (Find-Element "top${dot}stdout line 4") -and
                (Find-Element '%CPU = process CPU usage in the top snapshot') -and
                (Test-TriageReading 'PID USER PR NI VIRT RES SHR S %CPU %MEM TIME+ COMMAND' '42 worker 20 0 100m 48m 5m R 80.0 0.5 1:20.00 worker' -Wrapped) -and
                !(Find-Element 'Next reading' $button)
        }
    }
    Click-CaptureButton 'Back to triage report'
    Wait-Disabled $profileWorker
    Wait-Disabled $traceWorker
    $null = Control @('focus-pane','--pane',"$remotePane")
    Wait-Focus $remotePane
    Click-CaptureButton $traceWorker
    $seconds = Wait-Until 'triage opens a pinned syscall draft on its original SSH pane' {
        if ((Find-Element 'Linux process ID: 42') -and (Find-Element 'Review syscall capture' $button) -and
            !(Find-Element 'Syscall capture SSH pane') -and !(Find-Element 'Syscall capture target') -and
            !(Find-Element $traceSave $button)) {
            Find-Element 'Time limit (seconds)' $editType
        }
    }
    Assert-TraceReviewOnly
    $seconds.GetCurrentPattern($valuePattern).SetValue('2')
    $null = Wait-Until 'short syscall duration is staged' {
        (Find-Element 'Time limit (seconds)' $editType).GetCurrentPattern($valuePattern).Current.Value -ceq '2'
    }
    [IO.File]::WriteAllText($ticks, '801')
    Click-CaptureButton 'Review syscall capture'
    $null = Wait-Until 'syscall review refuses a recycled triage PID' {
        (Find-Element 'This PID now belongs to a different process. Select a current process in SSH Health.') -and
            !(Find-Element $traceSave $button)
    }
    Assert-TraceReviewOnly
    [IO.File]::WriteAllText($ticks, '800')
    Click-CaptureButton 'Review syscall capture'
    $null = Wait-Until 'the original process and chosen duration can be reviewed together' {
        $save = Find-Element $traceSave $button
        $save -and $save.Current.IsEnabled -and (Find-Element "PID 42${dot}/bin/sh") -and
            (Get-NativeTextLabels | Where-Object { $_.StartsWith("2 seconds${dot}") })
    }
    Assert-TraceReviewOnly
    Click-CaptureButton 'Go back in active view'
    $null = Wait-Until 'Back keeps the pinned syscall draft and duration' {
        (Find-Element 'Linux process ID: 42') -and !(Find-Element $traceSave $button) -and
            (Find-Element 'Time limit (seconds)' $editType).GetCurrentPattern($valuePattern).Current.Value -ceq '2'
    }
    Click-CaptureButton 'Go back in active view'
    $null = Wait-Until 'Back restores both capture choices in the original triage report' {
        (Find-Element $traceWorker $button) -and (Find-Element $profileWorker $button) -and
            !(Find-Element 'Review syscall capture' $button) -and !(Find-Element 'Run triage' $button)
    }
    Assert-TraceReviewOnly
    Click-CaptureButton $profileWorker
    $null = Wait-Until 'triage filled in the target process ID' {
        $item = Find-Element 'Linux process ID' $editType
        if ($item -and $item.GetCurrentPattern($valuePattern).Current.Value -eq '42') { $item }
    }
    Click-CaptureButton 'Go back in active view'
    $cpuHeading = if ($measurement -eq 'peak CPU') { 'Peak CPU' } else { 'top CPU' }
    $null = Wait-Until 'Back restores the triage process table without a new collection' {
        (Find-Element $profileWorker $button) -and (Find-Element $cpuHeading) -and
            (Find-Element '80.0%') -and !(Find-Element 'Run triage' $button)
    }
    Click-CaptureButton $profileWorker
    $duration = Wait-Until 'CPU capture duration field' { Find-Element 'Duration in seconds' $editType }
    $duration.GetCurrentPattern($valuePattern).SetValue('2')
    Return-ProfileSource 'Review CPU profile'
    $null = Wait-Until 'the triage draft kept the duration without reviewing automatically' {
        (Find-Element 'Duration in seconds' $editType).GetCurrentPattern($valuePattern).Current.Value -eq '2' -and
            !(Find-Element 'Record CPU profile' $button)
    }
    Click-CaptureButton 'Review CPU profile'
    $null = Wait-Until 'live process identity and recording approval' {
        (Find-Element ('PID 42' + $dot + 'worker') -Visible) -and (Find-Element 'Record CPU profile' $button -Visible)
    }
    Click-CaptureButton ('Save settings' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save CPU capture settings'
    $null = Wait-Until 'choose the process settings destination' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $savedSettings, 'cpu-capture-settings.json')
    }
    $null = Wait-Until 'save the process settings' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'process settings saved' { Find-Element 'Saved CPU capture settings' }
    $saved = [IO.File]::ReadAllText($savedSettings) | ConvertFrom-Json
    if ($saved.schema_version -ne 1 -or $saved.options.mode -cne 'process' -or
        $saved.options.seconds -ne 2 -or $saved.options.frequency -ne 99 -or
        $saved.options.PSObject.Properties.Name -contains 'target_pid') {
        throw 'The process settings did not preserve portable sampling inputs'
    }
    $rate = Wait-Until 'reviewed sampling frequency field' { Find-Element 'Sampling frequency in Hz' $editType }
    $rate.GetCurrentPattern($valuePattern).SetValue('100')
    $null = Wait-Until 'changing a capture setting clears the review' {
        !(Find-Element 'Record CPU profile' $button)
    }
    Click-CaptureButton ('Load settings' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Open CPU capture settings'
    $null = Wait-Until 'select the saved process settings' {
        [FixtureDialog]::SetFilename($dialog, $savedSettings, '')
    }
    $null = Wait-Until 'load the saved process settings' { [FixtureDialog]::ClickButton($dialog, 1) }
    # Loading settings replaces the scroll viewer. Do not hold references
    # to its old controls across the transition.
    $null = Wait-Until 'process settings were loaded' { Find-Element 'Loaded CPU capture settings' }
    $null = Wait-Until 'process settings restore sampling and require a current PID' {
        $pidField = Find-Element 'Linux process ID' $editType
        $rate = Find-Element 'Sampling frequency in Hz' $editType
        $review = Find-Element 'Review CPU profile' $button
        $pidField -and !$pidField.GetCurrentPattern($valuePattern).Current.Value -and
            $rate -and $rate.GetCurrentPattern($valuePattern).Current.Value -eq '99' -and
            $review -and !$review.Current.IsEnabled
    }
    Click-CaptureButton 'Find Linux process'
    $filter = Wait-Until 'the Linux process list has loaded' {
        if (Find-Element "Select PID 817${dot}daemon" $button) {
            Find-Element 'Filter Linux processes' $editType
        }
    }
    Click-CaptureButton 'Next Linux processes'
    $null = Wait-Until 'smaller processes appear on the second page' {
        (Find-Element "Select PID 42${dot}worker" $button) -and !(Find-Element "Select PID 817${dot}daemon" $button)
    }
    Click-CaptureButton 'Previous Linux processes'
    $filter = Wait-Until 'first page restored' {
        if (Find-Element "Select PID 817${dot}daemon" $button) { Find-Element 'Filter Linux processes' $editType }
    }
    $filter.GetCurrentPattern($valuePattern).SetValue('WORk')
    $null = Wait-Until 'case-insensitive process search' {
        (Find-Element "Select PID 42${dot}worker" $button) -and !(Find-Element "Select PID 817${dot}daemon" $button)
    }
    Click-CaptureButton "Select PID 42${dot}worker"
    $null = Wait-Until 'choosing a process fills the PID without starting a recording' {
        (Find-Element 'Linux process ID' $editType).GetCurrentPattern($valuePattern).Current.Value -eq '42' -and
            !(Find-Element 'Filter Linux processes') -and !(Find-Element 'Record CPU profile' $button)
    }
    Click-CaptureButton 'Review CPU profile'
    $null = Wait-Until 'recording approval after reviewing again' { Find-Element 'Record CPU profile' $button }
    if ([IO.File]::Exists($marker)) { throw 'Review started recording before approval' }
    Return-ProfileSource 'Record CPU profile'
    $autoReport = 'Save JSON report alongside capture'
    (Wait-CheckBox $autoReport Off).Toggle()
    $null = Wait-CheckBox $autoReport On
    Click-CaptureButton 'Record CPU profile'
    $dialog = Wait-Until 'owned CPU profile save dialog' { Find-OwnedDialog 'Save CPU profile' }
    $null = Wait-Until 'enter the folded stack destination' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $output, 'cpu-profile.folded')
    }
    if ([IO.File]::Exists($marker)) { throw 'Recording started before choosing a destination' }
    $null = Wait-Until 'confirm the new profile file' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'recording started on the reviewed process' { [IO.File]::Exists($marker) }
    $null = Wait-Until 'progress and Stop remain visible during recording' {
        (Find-Element 'Stop and save profile' $button -Visible) -and
            (Find-VisibleProgressBar 'CPU capture progress') -and (Find-CaptureClock 2)
    }
    Click-CaptureButton 'Return to diagnostics overview'
    $null = Control @('focus-pane','--pane',"$localPane")
    Wait-Focus $localPane
    Click-CaptureButton 'Open CPU flame graph activity'
    Click-CaptureButton 'Stop and save profile'
    $null = Wait-Until 'open the resulting graph and expose perf diagnostics' {
        (Find-Element 'Captured CPU profile') -and
        (Find-Element 'Stopped by request') -and
        (Find-Element '1 sample') -and (Find-Element 'Perf output')
    }
    Set-NativeExpansion 'Perf output' $true
    $search = Wait-Until 'symbol search' { Find-Element 'Search flame graph symbols' $editType }
    $search.GetCurrentPattern($valuePattern).SetValue('hot_loop')
    $null = Wait-Until 'perf diagnostics stay open across a graph redraw' {
        (Get-NativeExpander 'Perf output').Current.ExpandCollapseState -eq 'Expanded' -and
        ((Get-NativeTextLabels) -match '1 matching frame') -and
        ((Get-NativeTextLabels) -match 'Processed 3 events and lost 1 chunks')
    }
    $search.GetCurrentPattern($valuePattern).SetValue('')
    Set-NativeExpansion 'Perf output' $false
    if ([IO.File]::ReadAllText($output) -cne ('worker;main;hot_loop 1' + [char]10)) {
        throw 'The saved profile does not contain the reviewed stack'
    }
    $reportPath = "$output.json"
    $null = Wait-Until 'stopped PID capture saved the companion without a second dialog' {
        [IO.File]::Exists($reportPath)
    }
    $proof = & $Cli verify-cpu-profile-report $output $reportPath | ConvertFrom-Json
    $report = $proof.result.report
    if ($LASTEXITCODE -ne 0 -or !$proof.ok -or $report.reviewed.target.mode -ne 'process' -or
        $report.reviewed.target.process_start_ticks -ne 800 -or $report.reviewed.target.options.target_pid -ne 42 -or
        $report.reviewed.target.options.seconds -ne 2 -or $report.samples -ne 1 -or !$report.stopped_by_user -or
        $report.reviewed.raw_perf_data_requested -or $report.raw_perf_data) {
        throw "PID capture report did not preserve the reviewed target and stopped result: $($proof | ConvertTo-Json -Depth 10 -Compress)"
    }
    $null = Control @('focus-pane','--pane',"$remotePane")
    Wait-Focus $remotePane
    Click-CaptureButton ('Verify capture report' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Open CPU profile report'
    $null = Wait-Until 'choose the saved PID capture report' {
        [FixtureDialog]::SetFilename($dialog, $reportPath, [IO.Path]::GetFileName($reportPath))
    }
    $null = Wait-Until 'open the saved PID capture report' { [FixtureDialog]::ClickButton($dialog, 1) }
    Click-CaptureButton ('Repeat from report' + [char]0x2026)
    $null = Wait-Until 'report repeat leaves PID blank even on the original live pane' {
        $pidField = Find-Element 'Linux process ID' $editType
        $seconds = Find-Element 'Duration in seconds' $editType
        $review = Find-Element 'Review CPU profile' $button
        $pidField -and !$pidField.GetCurrentPattern($valuePattern).Current.Value -and
            $seconds -and $seconds.GetCurrentPattern($valuePattern).Current.Value -eq '2' -and
            $review -and !$review.Current.IsEnabled -and !(Find-Element 'Record CPU profile' $button)
    }
    Click-CaptureButton 'Back to flame graph'
    Click-CaptureButton $repeat
    $null = Wait-Until 'the repeated PID draft restores its target and sampling' {
        $pidField = Find-Element 'Linux process ID' $editType
        $seconds = Find-Element 'Duration in seconds' $editType
        $pidField -and $pidField.GetCurrentPattern($valuePattern).Current.Value -eq '42' -and
            $seconds -and $seconds.GetCurrentPattern($valuePattern).Current.Value -eq '2' -and
            !(Find-Element 'Record CPU profile' $button)
    }
    [IO.File]::WriteAllText($ticks, '801')
    Click-CaptureButton 'Review CPU profile'
    $null = Wait-Until 'review rejects a recycled PID on the original SSH connection' {
        (Find-Element 'The original PID now belongs to a different process. Enter the PID you want to profile.') -and
            !(Find-Element 'Record CPU profile' $button)
    }
    Click-CaptureButton 'Back to flame graph'
    $null = Control @('close-pane','--pane',"$remotePane")
    Wait-Focus $localPane
    Click-CaptureButton 'Return to diagnostics overview'
    Wait-DiagnosticArtifact 'Saved CPU profile' $output 'Stopped by request'
    Click-CaptureButton 'Open CPU flame graph activity'
    $null = Wait-Until 'the completed graph survives closing SSH' {
        Find-Element ('All samples' + $dot + '1 sample' + $dot + '100.0% of capture')
    }
    Click-CaptureButton $repeat
    $null = Wait-Until 'an offline repeat restores sampling but leaves the PID empty' {
        $pidField = Find-Element 'Linux process ID' $editType
        $seconds = Find-Element 'Duration in seconds' $editType
        $review = Find-Element 'Review CPU profile' $button
        $pidField -and !$pidField.GetCurrentPattern($valuePattern).Current.Value -and
            $seconds -and $seconds.GetCurrentPattern($valuePattern).Current.Value -eq '2' -and
            $review -and !$review.Current.IsEnabled -and
            !(Find-Element "Return to CPU profile source pane $remotePane")
    }
} catch {
    throw ($_.Exception.Message + [Environment]::NewLine + $_.ScriptStackTrace)
} finally {
    Close-FixtureApp $app
}
