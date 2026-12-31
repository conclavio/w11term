[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_HEALTH_PICKER_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$mode = Join-Path $fixture 'health-mode'
$dot = ' ' + [char]0xb7 + ' '
$save = 'Save SSH Health snapshot' + [char]0x2026
$title = 'Save SSH Health snapshot'
$selectedPath = Join-Path $State 'selected-health.json'
$stalePath = Join-Path $State 'stale-health.json'

function Click-HealthSnapshot([string]$Name) {
    $search = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) {
            Move-NativeControlIntoView $item $search
            return
        }
        $item
    })
}

# Invoking the button queues a WinUI update. Collapsing the core chart also
# moves the pressure controls, so obtain those controls only after the old
# selector has left the automation tree and the collapsed header is mounted.
function Close-TimelineCores {
    Click-HealthSnapshot 'Hide CPU cores'
    $null = Wait-Until 'the CPU core chart collapses before changing pressure stalls' {
        (Find-Element 'Show CPU cores' $button) -and !(Find-Element 'Timeline CPU')
    }
}

function Open-RecentHealthComparison([string]$Caption, [scriptblock]$Opened) {
    $search = @{ scroll = $null; sent = $false }
    $attempt = [Diagnostics.Stopwatch]::new()
    $null = Wait-Until "reopen the recent comparison '$Caption' in order" {
        try {
            # A catalog refresh can retire the row during Invoke, even after
            # delivery. Check the destination before retrying a stale provider.
            if ($attempt.IsRunning -and (& $Opened)) { return $true }
            if ($search.sent -or ($attempt.IsRunning -and $attempt.ElapsedMilliseconds -lt 500)) { return }
            $row = Find-Element "Reopen comparison $Caption" $button
            if (!$row -or !$row.Current.IsEnabled) { return }
            if ($row.Current.IsOffscreen) {
                Move-NativeControlIntoView $row $search
                return
            }
            $attempt.Restart()
            Invoke-Button $row
            $search.sent = $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
            $search.scroll = $null
        }
    }
}

function Set-Reading([string]$Name) {
    foreach ($file in 'health-sample', 'health-process-sample') {
        [IO.File]::Copy((Join-Path $fixture "$file-$Name"), (Join-Path $fixture $file), $true)
    }
}

function Start-HealthCapture([string[]]$Arguments) {
    $start = [Diagnostics.ProcessStartInfo]::new($Cli)
    $start.Arguments = (@('--pid', "$($app.Id)") + $Arguments) -join ' '
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    [Diagnostics.Process]::Start($start)
}

function Save-Json([IntPtr]$Dialog, [string]$Name, [string]$DefaultName = 'ssh-health.json') {
    $path = Join-Path $State $Name
    $null = Wait-Until "enter the destination for $Name" {
        [FixtureDialog]::SetCommonDialogFilename($Dialog, $path) -or
            [FixtureDialog]::SetTimestampedFilename($Dialog, $path, $DefaultName)
    }
    $null = Wait-Until "accept the destination for $Name" { [FixtureDialog]::ClickButton($Dialog, 1) }
    $null = Wait-Until "$Name was saved" { [IO.File]::Exists($path) }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $ready = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    $generation = $ready.connection_generation
    $controlSnapshot = Join-Path $State 'control-health.json'
    $capture = $null
    $initial = @{}
    foreach ($name in 'health-sample', 'health-process-sample') {
        $initial[$name] = [IO.File]::ReadAllBytes((Join-Path $fixture $name))
    }
    try {
        [IO.File]::WriteAllText($mode, 'hold')
        $capture = Start-HealthCapture @(
            'ssh-health-snapshot','--pane',"$remote",'--connection-generation',"$generation",
            '--processes','--output-file',('"' + $controlSnapshot + '"')
        )
        $snapshotResponse = $capture.StandardOutput.ReadToEndAsync()
        $snapshotError = $capture.StandardError.ReadToEndAsync()
        $null = Wait-Until 'the first control snapshot sample is held remotely' {
            [IO.File]::Exists((Join-Path $fixture 'health-ready'))
        }
        $null = Control @('send-text','--pane',"$remote",'--no-paste','health-snapshot-shell-still-live')
        $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3','health-snapshot-shell-still-live')
        Set-Reading 'selected'
        [IO.File]::WriteAllText($mode, 'sample')
        [IO.File]::WriteAllText((Join-Path $fixture 'health-release'), '')
        $null = Wait-Until 'the control snapshot command completes' {
            $capture.HasExited -and $snapshotResponse.IsCompleted -and $snapshotError.IsCompleted
        }
        $replyText = $snapshotResponse.GetAwaiter().GetResult()
        $reportReply = $replyText | ConvertFrom-Json
        if ($capture.ExitCode -ne 0 -or -not $reportReply.ok) {
            throw "Control snapshot capture failed: $replyText $($snapshotError.GetAwaiter().GetResult())"
        }
        $controlReport = [IO.File]::ReadAllText($controlSnapshot) | ConvertFrom-Json
        if ($reportReply.result.connection_generation -ne $generation -or
            !( [FixtureDialog]::SameFile($reportReply.result.snapshot_path, $controlSnapshot) ) -or
            $controlReport.kind -cne 'w11term-ssh-health' -or $controlReport.cpu.total_percent -ne 50 -or
            $controlReport.network.interfaces[0].receive_bytes_per_second -ne 2048 -or
            $controlReport.processes.entries[0].cpu_tenths_percent -ne 1600) {
            throw 'Control snapshot did not preserve the two samples, rates, and verified generation'
        }
        if (Find-Element 'SSH Health panel') { throw 'Control capture opened the Health sidebar' }
    } finally {
        if ($capture) {
            if (-not $capture.HasExited) { $capture.Kill() }
            $capture.Dispose()
        }
        [IO.File]::WriteAllText($mode, 'sample')
        foreach ($name in $initial.Keys) {
            [IO.File]::WriteAllBytes((Join-Path $fixture $name), $initial[$name])
        }
    }
    $inline = Control @('ssh-health-snapshot','--pane',"$remote")
    if ($inline.snapshot.kind -cne 'w11term-ssh-health' -or $inline.snapshot.processes.state -cne 'not_requested' -or
        $inline.snapshot.stale -or !$inline.snapshot.previous_sampled_at) {
        throw 'Inline control snapshot metadata did not match the default sampling mode'
    }
    $rejected = & $Cli --pid $app.Id ssh-health-snapshot --pane $remote --connection-generation ($generation + 1) | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $rejected.ok) { throw 'Control snapshot accepted a different generation' }
    $savedBytes = [IO.File]::ReadAllText($controlSnapshot)
    $existing = & $Cli --pid $app.Id ssh-health-snapshot --pane $remote --output-file $controlSnapshot | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $existing.ok -or [IO.File]::ReadAllText($controlSnapshot) -cne $savedBytes) {
        throw 'Control snapshot overwrote an existing report'
    }
    $unavailableHistory = & $Cli --pid $app.Id ssh-health-history --pane $remote | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $unavailableHistory.ok -or $unavailableHistory.error -notmatch 'Open SSH Health' -or
        (Find-Element 'SSH Health panel')) {
        throw 'Control history capture should require a retained reading without opening the sidebar'
    }
    $recordedPath = Join-Path $State 'recorded-health.json'
    $record = $null
    $held = Join-Path $fixture 'health-ready'
    $release = Join-Path $fixture 'health-release'
    foreach ($path in $held, $release) {
        if ([IO.File]::Exists($path)) { [IO.File]::Delete($path) }
    }
    try {
        [IO.File]::WriteAllText($mode, 'hold')
        $recordingClock = [Diagnostics.Stopwatch]::StartNew()
        $record = Start-HealthCapture @(
            'ssh-health-record','--pane',"$remote",'--seconds','5','--connection-generation',"$generation",
            '--output-file',('"' + $recordedPath + '"')
        )
        $recordResponse = $record.StandardOutput.ReadToEndAsync()
        $recordError = $record.StandardError.ReadToEndAsync()
        $null = Wait-Until 'timed capture requests a sample while the sidebar is closed' { [IO.File]::Exists($held) }
        $concurrent = & $Cli --pid $app.Id ssh-health-record --pane $remote --seconds 5 | ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -or $concurrent.ok -or $concurrent.error -notmatch 'already recording') {
            throw 'A concurrent recording was allowed on the same SSH transport'
        }
        $null = Control @('send-text','--pane',"$remote",'--no-paste','health-recording-shell-still-live')
        $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3','health-recording-shell-still-live')
        Set-Reading 'selected'
        [IO.File]::WriteAllText($mode, 'sample')
        [IO.File]::WriteAllText($release, '')
        $null = Wait-Until 'the timed Health capture completes' {
            $record.HasExited -and $recordResponse.IsCompleted -and $recordError.IsCompleted
        }
        $replyText = $recordResponse.GetAwaiter().GetResult()
        $recordReply = $replyText | ConvertFrom-Json
        if ($record.ExitCode -ne 0 -or !$recordReply.ok) {
            throw "Timed SSH Health capture failed: $replyText $($recordError.GetAwaiter().GetResult())"
        }
        $receipt = $recordReply.result
        $reportBytes = [IO.File]::ReadAllText($recordedPath)
        $history = $reportBytes | ConvertFrom-Json
        $first = $history.buckets[-2]
        $second = $history.buckets[-1]
        $bootId = '0b95c6a7-b869-42c8-9a3c-061d23ac6001'
        if ($recordingClock.Elapsed.TotalSeconds -lt 5 -or
            $receipt.connection_generation -ne $generation -or $receipt.successful_samples -ne 2 -or
            $receipt.missed_samples -ne 0 -or $receipt.stale -or
            !( [FixtureDialog]::SameFile($receipt.history_path, $recordedPath) ) -or
            $history.kind -cne 'w11term-ssh-health-history' -or $history.boot_id -cne $bootId -or $history.buckets.Count -ne 24 -or
            $history.buckets[-3].peaks -ne $null -or $first.seconds_before_latest_interval -ne 5 -or
            $first.peaks.cpu.total_percent -ne $null -or $first.peaks.memory.ram_used_percent -ne 25 -or
            $second.last_sampled_at -cne $receipt.sampled_at -or $second.peaks.cpu.total_percent -ne 50 -or
            $second.peaks.pressure.io_some_percent -ne 2.5 -or
            $second.peaks.network.interfaces[0].receive_bytes_per_second -ne 2048 -or
            $second.peaks.block_io.devices[0].busy_percent -ne 60 -or (Find-Element 'SSH Health panel')) {
            throw 'Timed Health capture did not preserve adjacent intervals, resource rates, or the background pane'
        }
        $diskCheckArgs = @('check-ssh-health-history', $recordedPath, $recordedPath, '--disk', '259:0',
            '--max-disk-read-wait-increase-ms', '0', '--min-samples', '1')
        $diskCheck = & $Cli @diskCheckArgs | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or $diskCheck.disk.before_boot_id -cne $bootId -or
            $diskCheck.disk.checks[0].before.value -ne 8333 -or $diskCheck.disk.checks[0].observed_increase -ne 0) {
            throw 'Disk regression check did not use the boot and timing evidence from the recording'
        }
        $existing = & $Cli --pid $app.Id ssh-health-record --pane $remote --seconds 5 --output-file $recordedPath |
            ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -or $existing.ok -or [IO.File]::ReadAllText($recordedPath) -cne $reportBytes) {
            throw 'Timed Health capture overwrote an existing report'
        }
        $wrongGeneration = & $Cli --pid $app.Id ssh-health-record --pane $remote --seconds 5 --connection-generation ($generation + 1) |
            ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -or $wrongGeneration.ok) {
            throw 'Timed Health capture accepted a different connection generation'
        }
    } finally {
        if ($record) {
            if (-not $record.HasExited) { $record.Kill() }
            $record.Dispose()
        }
        [IO.File]::WriteAllText($mode, 'sample')
        foreach ($name in $initial.Keys) {
            [IO.File]::WriteAllBytes((Join-Path $fixture $name), $initial[$name])
        }
    }
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    $recordButton = 'Record SSH Health history'
    Invoke-Button (Get-NativeMenuAction $recordButton 'Record for 115 seconds' -VisibleItem)
    $progress = [System.Windows.Automation.ControlType]::ProgressBar
    $null = Wait-Until 'native recording progress' { Find-Element 'SSH Health recording progress' $progress }
    Click-HealthSnapshot 'Cancel SSH Health recording'
    $null = Wait-Until 'recording cancellation completes' { Find-Element 'SSH Health recording canceled' }
    $saveRecording = 'Save SSH Health recording' + [char]0x2026
    if (Find-Element $saveRecording) { throw 'A canceled recording was offered for saving' }

    Invoke-Button (Get-NativeMenuAction $recordButton 'Record for 5 seconds' -VisibleItem)
    $null = Wait-Until 'progress for a new recording' { Find-Element 'SSH Health recording progress' $progress }
    Click-HealthSnapshot 'Close SSH Health'
    $null = Wait-Until 'SSH Health is closed during collection' { !(Find-Element 'SSH Health panel') }
    # Start a fresh terminal row so earlier echo probes cannot split this marker across a wrap.
    $null = Control @('send-text','--pane',"$remote",'--no-paste',"`r`nhealth-sidebar-echo")
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3','health-sidebar-echo')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    $null = Wait-Until 'both timed samples are ready after returning to the sidebar' {
        (Find-Element 'SSH Health recording ready') -and (Find-Element '2 of 2 samples collected')
    }
    if (Find-OwnedDialog 'Save SSH Health history') { throw 'A timed recording opened a save dialog automatically' }
    Click-HealthSnapshot 'Inspect SSH Health recording'
    $null = Wait-Until 'the in-memory inspection shows the recording coverage' {
        (Find-Element 'SSH Health recording') -and (Find-Element 'Timed recording') -and
            (Find-Element '2 of 2 samples collected') -and (Find-Element 'Inspect interval')
    }
    if (Find-OwnedDialog 'Save SSH Health history') { throw 'Inspecting a recording opened a save dialog' }
    Set-NativeExpansion 'OOM kill budget' $true
    $null = Wait-Until 'the in-memory recording shows its OOM counter coverage' {
        Find-Element 'OOM budget inconclusive'
    }
    Set-NativeExpansion 'OOM kill budget' $false
    Set-NativeExpansion 'Memory' $true
    $null = Wait-Until 'the recording shows its RAM peak' {
        Find-Element ("RAM used history" + $dot + "Peak 25%")
    }
    Set-NativeExpansion 'Inspect interval' $true
    $null = Wait-Until 'the latest interval has its recorded RAM reading' {
        (Find-Element ("RAM used" + $dot + "25%")) -and
            (Find-Element ('Logs around sample' + [char]0x2026) $button)
    }
    Click-HealthSnapshot 'Use interval as baseline'
    Select-NativeComboItem 'SSH Health history interval' ("10 s before latest" + $dot + "No sample") -Close
    $null = Wait-Until 'an unmeasured bucket remains distinct from the recorded baseline' {
        (Find-Element 'No readings were recorded in this interval.') -and
            (Find-Element ("RAM used" + $dot + "Before 25%" + $dot + "After Unavailable")) -and
            !(Find-Element ('Logs around sample' + [char]0x2026) $button)
    }
    $inspectionReportName = 'unsaved-recording-interval.md'
    Click-HealthSnapshot ('Export interval comparison as Markdown' + [char]0x2026)
    $inspectionDialog = Wait-OwnedDialog 'Export SSH Health interval comparison as Markdown'
    Save-Json $inspectionDialog $inspectionReportName 'ssh-health-interval-comparison.md'
    $inspectionReport = [IO.File]::ReadAllText((Join-Path $State $inspectionReportName))
    $sourceLabel = 'History ' + [char]96 + ' Timed recording ' + [char]96
    if (!$inspectionReport.Contains($sourceLabel) -or
        !$inspectionReport.Contains("Before 25%" + $dot + "After Unavailable") -or $inspectionReport.Contains($State)) {
        throw 'The interval report did not identify the unsaved recording and retain its gap'
    }
    $compareRecording = 'Compare with saved SSH Health history' + [char]0x2026
    $chooseRecordingBaseline = 'Choose baseline SSH Health history'
    Click-HealthSnapshot $compareRecording
    $baselineDialog = Wait-OwnedDialog $chooseRecordingBaseline
    $null = Wait-Until 'cancel selecting a recording baseline' { [FixtureDialog]::ClickButton($baselineDialog, 2) }
    $null = Wait-Until 'the original interval is still on screen after cancel' {
        !(Find-OwnedDialog $chooseRecordingBaseline) -and
            (Find-Element 'No readings were recorded in this interval.')
    }
    Click-HealthSnapshot $compareRecording
    $baselineDialog = Wait-OwnedDialog $chooseRecordingBaseline
    Enter-OpenDialogPath $baselineDialog $controlSnapshot
    $null = Wait-Until 'submit a snapshot in the history picker' { [FixtureDialog]::ClickButton($baselineDialog, 1) }
    $null = Wait-Until 'reject an incompatible baseline while keeping the recording visible' {
        (Find-Element 'No readings were recorded in this interval.') -and
            (Get-NativeTextLabels | Where-Object { $_.StartsWith('Could not compare SSH Health histories') })
    }
    $recordingBaselineName = 'recording-baseline.json'
    $recordingBaselinePath = Join-Path $State $recordingBaselineName
    $recordingBaseline = [IO.File]::ReadAllText($recordedPath) | ConvertFrom-Json
    $recordingBaseline.buckets[-1].peaks.memory.ram_used_percent = 43
    [IO.File]::WriteAllText($recordingBaselinePath, (ConvertTo-Json -InputObject $recordingBaseline -Depth 16))
    Click-HealthSnapshot $compareRecording
    $baselineDialog = Wait-OwnedDialog $chooseRecordingBaseline
    Enter-OpenDialogPath $baselineDialog $recordingBaselinePath
    $null = Wait-Until 'open the saved baseline for the unsaved recording' {
        [FixtureDialog]::ClickButton($baselineDialog, 1)
    }
    $null = Wait-Until 'the baseline is Before and the recording is After' {
        (Find-Element 'SSH Health history comparison') -and
            (Find-Element ('Before' + $dot + $recordingBaselineName)) -and
            (Find-Element ('After' + $dot + 'Timed recording'))
    }
    Select-NativeComboItem 'History resource group' 'Memory' -Close
    $null = Wait-Until 'the history comparison shows the recorded RAM change' {
        Find-Element ("Before 43%" + $dot + "After 25%" + $dot + "Change $([char]0x2212)18 pp")
    }
    [IO.File]::Move($recordingBaselinePath, "$recordingBaselinePath.moved")
    $recordingPairName = 'unsaved-recording-pair.json'
    $recordingPairPath = Join-Path $State $recordingPairName
    Click-HealthSnapshot ('Save reopenable SSH Health history comparison' + [char]0x2026)
    Save-Json (Wait-OwnedDialog 'Save SSH Health history comparison') $recordingPairName 'ssh-health-history-comparison.json'
    $recordingPair = [IO.File]::ReadAllText($recordingPairPath) | ConvertFrom-Json
    $recordingDifferences = & $Cli compare-ssh-health-history $recordingPairPath --changes-only | ConvertFrom-Json
    $ramDelta = $recordingDifferences.measurements | Where-Object { $_.metric -ceq 'ram_used' }
    if ($LASTEXITCODE -ne 0 -or $recordingPair.before.name -cne $recordingBaselineName -or
        $recordingPair.after.name -cne 'Timed recording' -or $ramDelta.delta -cne '-18') {
        throw 'The archive could not reproduce the baseline and the unsaved recording without the source file'
    }
    Click-HealthSnapshot 'Go back in active view'
    $null = Wait-Until 'return restores the chosen interval and its baseline' {
        (Find-Element 'SSH Health recording') -and (Find-Element 'No readings were recorded in this interval.') -and
            (Find-Element ("RAM used" + $dot + "Before 25%" + $dot + "After Unavailable"))
    }
    Click-HealthSnapshot $saveRecording
    $sidebarRecordingName = 'sidebar-recorded-health.json'
    Save-Json (Wait-OwnedDialog 'Save SSH Health history') $sidebarRecordingName 'ssh-health-history.json'
    $sidebarRecording = [IO.File]::ReadAllText((Join-Path $State $sidebarRecordingName)) | ConvertFrom-Json
    $latest = [DateTimeOffset]::Parse($sidebarRecording.sampled_at, [Globalization.CultureInfo]::InvariantCulture)
    if ($sidebarRecording.kind -cne 'w11term-ssh-health-history' -or $sidebarRecording.stale -or
        $sidebarRecording.buckets.Count -ne 24 -or $sidebarRecording.buckets[-3].peaks -ne $null -or
        $sidebarRecording.buckets[-2].peaks.memory.ram_used_percent -ne 25 -or
        $sidebarRecording.buckets[-1].peaks.memory.ram_used_percent -ne 25 -or
        $latest.Offset -ne $latest.ToLocalTime().Offset -or
        (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','3')).connection_generation -ne $generation) {
        throw 'The sidebar recording did not preserve the two samples and original SSH connection'
    }
    Click-HealthSnapshot 'Return to SSH Health'
    $null = Wait-Until 'return restores the live sidebar and the completed recording' {
        (Find-Element 'SSH Health panel') -and (Find-Element 'SSH Health recording ready')
    }

    # Inspect the rolling readings without saving first or replacing the timed run.
    Click-HealthSnapshot 'Inspect recent SSH Health history'
    $recent = 'Recent SSH Health history'
    $null = Wait-Until 'recent history opens directly on the latest measured column' {
        (Find-Element $recent) -and (Find-Element "Frozen live history${dot}Live sampling paused") -and
            (Find-Element 'CPU and RAM interval history') -and (Find-Element "RAM used${dot}25%") -and
            !(Find-Element 'Timed recording')
    }
    if (Find-OwnedDialog 'Save SSH Health history') { throw 'Opening recent history prompted for a file' }
    $null = Control @('send-text','--pane',"$remote",'--no-paste',"`r`nrecent-history-shell")
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3','recent-history-shell')
    Click-HealthSnapshot 'Use interval as baseline'
    Click-HealthSnapshot $compareRecording
    $baselineDialog = Wait-OwnedDialog $chooseRecordingBaseline
    Enter-OpenDialogPath $baselineDialog $recordedPath
    $null = Wait-Until 'compare the frozen live history with a file' {
        [FixtureDialog]::ClickButton($baselineDialog, 1)
    }
    $null = Wait-Until 'the comparison identifies the rolling source' {
        (Find-Element 'SSH Health history comparison') -and (Find-Element "After${dot}Frozen live history")
    }
    Click-HealthSnapshot 'Go back in active view'
    $null = Wait-Until 'the interval pin survives the comparison' {
        (Find-Element $recent) -and (Find-Element 'Clear interval baseline')
    }
    Click-HealthSnapshot ('Save SSH Health history' + [char]0x2026)
    Save-Json (Wait-OwnedDialog 'Save SSH Health history') 'recent-health.json' 'ssh-health-history.json'
    $frozen = [IO.File]::ReadAllText((Join-Path $State 'recent-health.json')) | ConvertFrom-Json
    if ($frozen.kind -cne 'w11term-ssh-health-history' -or $frozen.buckets.Count -ne 24 -or
        $frozen.buckets[-1].peaks.memory.ram_used_percent -ne 25 -or
        $frozen.buckets[-1].last_sampled_at -cne $frozen.sampled_at) {
        throw 'The frozen recent history did not preserve the latest measurements'
    }
    Click-HealthSnapshot 'Return to SSH Health'
    $null = Wait-Until 'return resumes sampling without replacing the completed recording' {
        (Find-Element 'Inspect recent SSH Health history') -and (Find-Element 'SSH Health recording ready') -and
            (Control @('ssh-health-history','--pane',"$remote",'--connection-generation',"$generation")).sampled_at -cne $frozen.sampled_at
    }
    Click-HealthSnapshot 'Dismiss SSH Health recording'
    $null = Wait-Until 'dismiss clears the saved recording' { !(Find-Element 'SSH Health recording ready') }

    Click-HealthSnapshot 'Processes'
    $null = Wait-Until 'baseline process reading' { Find-Element 'CPU for PID 42 unavailable' }

    Set-Reading 'selected'
    Click-HealthSnapshot 'Refresh processes'
    $null = Wait-Until 'the second reading has computed interval values' { Find-Element "CPU for PID 42${dot}160.0%" }
    $historyReceipt = Control @('ssh-health-history','--pane',"$remote",'--connection-generation',"$generation")
    if ($historyReceipt.pane -ne $remote -or $historyReceipt.connection_generation -ne $generation -or
        $historyReceipt.history.kind -cne 'w11term-ssh-health-history' -or
        $historyReceipt.history.buckets.Count -ne 24 -or $historyReceipt.stale -or
        $historyReceipt.sampled_at -cne $historyReceipt.history.sampled_at -or
        $historyReceipt.history.buckets[-1].peaks.memory.ram_used_percent -ne 25) {
        throw 'Inline history did not return the retained measurements and verified generation'
    }
    $rejectedHistory = & $Cli --pid $app.Id ssh-health-history --pane $remote --connection-generation ($generation + 1) | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $rejectedHistory.ok -or $rejectedHistory.error -notmatch 'generation') {
        throw 'Control history accepted a different generation'
    }
    Click-HealthSnapshot $save
    $dialog = Wait-OwnedDialog $title
    Set-Reading 'next'
    $null = Wait-Until 'Health receives another sample while the file dialog is open' {
        Find-Element 'replacement worker'
    }
    Save-Json $dialog 'selected-health.json'

    [IO.File]::WriteAllText($mode, 'reject')
    Click-HealthSnapshot 'Refresh processes'
    $null = Wait-Until 'a rejected refresh leaves the last reading available' {
        (Find-Element 'The server rejected the SSH exec request for SSH Health') -and
            (Find-Element 'replacement worker')
    }
    $staleHistoryFile = Join-Path $State 'control-health-history.json'
    $staleHistory = Control @('ssh-health-history','--pane',"$remote",'--output-file',$staleHistoryFile)
    $staleHistoryText = [IO.File]::ReadAllText($staleHistoryFile)
    $staleHistoryDocument = $staleHistoryText | ConvertFrom-Json
    $liveTime = ([DateTimeOffset]$staleHistory.sampled_at).ToLocalTime().ToString(
        'yyyy-MM-dd HH:mm:ss zzz', [cultureinfo]::InvariantCulture)
    $null = Wait-Until 'live Health shows the Windows date and offset of the stale sample' {
        Find-Element "Stale${dot}Last sampled $liveTime"
    }
    if (!( [FixtureDialog]::SameFile($staleHistory.history_path, $staleHistoryFile) ) -or
        !$staleHistory.stale -or !$staleHistoryDocument.stale -or
        $staleHistory.sampled_at -cne $staleHistoryDocument.sampled_at -or
        $staleHistoryDocument.buckets[-1].peaks.memory.ram_used_percent -ne 50 -or
        !(Find-Element 'replacement worker')) {
        throw 'Control history did not save the retained stale reading from the current pane'
    }
    $existingHistory = & $Cli --pid $app.Id ssh-health-history --pane $remote --output-file $staleHistoryFile | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $existingHistory.ok -or [IO.File]::ReadAllText($staleHistoryFile) -cne $staleHistoryText) {
        throw 'Control history overwrote an existing file'
    }
    Click-HealthSnapshot $save
    Save-Json (Wait-OwnedDialog $title) 'stale-health.json'

    $compareLive = 'Compare with saved SSH Health snapshot' + [char]0x2026
    $baselineTitle = 'Choose baseline SSH Health snapshot'
    Click-HealthSnapshot $compareLive
    $baselineDialog = Wait-OwnedDialog $baselineTitle
    $null = Wait-Until 'cancel the live comparison picker' { [FixtureDialog]::ClickButton($baselineDialog, 2) }
    $null = Wait-Until 'canceling leaves live Health open' {
        (Find-Element 'SSH Health panel') -and (Find-Element 'replacement worker')
    }

    [IO.File]::WriteAllText($mode, 'sample')
    Click-HealthSnapshot 'Refresh processes'
    $null = Wait-Until 'the live reading is current before comparing' {
        (Find-Element 'replacement worker') -and
            (-not (Find-Element 'The server rejected the SSH exec request for SSH Health'))
    }
    $invalidBaseline = Join-Path $State 'invalid-baseline.json'
    [IO.File]::WriteAllText($invalidBaseline, '{"kind":"wrong-report"}')
    Click-HealthSnapshot $compareLive
    $baselineDialog = Wait-OwnedDialog $baselineTitle
    Enter-OpenDialogPath $baselineDialog $invalidBaseline
    $null = Wait-Until 'open the invalid baseline' { [FixtureDialog]::ClickButton($baselineDialog, 1) }
    $null = Wait-Until 'an invalid baseline displays an error without closing live Health' {
        (Find-Element "Could not compare SSH Health${dot}Opening baseline SSH Health snapshot: Choose an exported SSH Health snapshot") -and
            (Find-Element 'SSH Health panel')
    }

    Click-HealthSnapshot $compareLive
    $baselineDialog = Wait-OwnedDialog $baselineTitle
    Set-Reading 'selected'
    $null = Wait-Until 'live Health takes a newer reading while choosing the baseline' { Find-Element 'worker' }
    Enter-OpenDialogPath $baselineDialog $selectedPath
    $null = Wait-Until 'open the baseline snapshot' { [FixtureDialog]::ClickButton($baselineDialog, 1) }
    $null = Wait-Until 'the saved baseline is compared to the frozen live reading' {
        (Find-Element 'SSH Health snapshot comparison') -and (Find-Element 'Frozen live reading') -and
            (Find-Element "Available${dot}Before 6.0 MiB${dot}After 8.0 MiB${dot}Change +2.0 MiB")
    }
    if ((Control @('list')).sessions[0].id -ne $remote) { throw 'Live comparison changed the SSH pane' }
    Click-HealthSnapshot ('Export comparison as Markdown' + [char]0x2026)
    $liveExport = Wait-OwnedDialog 'Export SSH Health comparison as Markdown'
    $liveMarkdown = Join-Path $State 'live-comparison.md'
    $null = Wait-Until 'select the live comparison export location' { [FixtureDialog]::SetTimestampedFilename($liveExport, $liveMarkdown, 'ssh-health-comparison.md') }
    $null = Wait-Until 'accept the live comparison export' { [FixtureDialog]::ClickButton($liveExport, 1) }
    $null = Wait-Until 'the exported report identifies the frozen live After reading' {
        [IO.File]::Exists($liveMarkdown) -and
            [IO.File]::ReadAllText($liveMarkdown).Contains('Snapshot ` Frozen live reading `')
    }
    $archiveName = 'full-health-comparison.json'
    $archivePath = Join-Path $State $archiveName
    $hiddenBaseline = Join-Path $State 'original-baseline.json'
    [IO.File]::Move($selectedPath, $hiddenBaseline)
    try {
        Click-HealthSnapshot ('Save reopenable SSH Health comparison' + [char]0x2026)
        Save-Json (Wait-OwnedDialog 'Save SSH Health comparison') $archiveName 'ssh-health-comparison.json'
        $archiveText = [IO.File]::ReadAllText($archivePath)
        $archive = $archiveText | ConvertFrom-Json
        if ($archiveText.Contains($State) -or
            $archive.kind -cne 'w11term-ssh-health-comparison' -or
            $archive.schema_version -ne 1 -or
            $archive.before.name -cne 'selected-health.json' -or
            $archive.before.sample.memory.available_bytes -ne 6MB -or
            $archive.before.sample.mounts[0].path_bytes_base64 -cne 'L2JhY2t1cP8=' -or
            $archive.after.name -cne 'Frozen live reading' -or
            $archive.after.sample.memory.available_bytes -ne 8MB) {
            throw 'The comparison file did not preserve both frozen inputs'
        }
    } finally {
        [IO.File]::Move($hiddenBaseline, $selectedPath)
    }
    Set-NativeExpansion 'Memory' $true
    Click-HealthSnapshot 'Review Memory section'
    $null = Wait-Until 'the frozen reading opens in a detached draft' {
        $field = Find-Element 'OpenRouter request preview' ([System.Windows.Automation.ControlType]::Edit)
        if (!$field) { return }
        $text = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
        $text -and $text.Contains("Available${dot}Before 6.0 MiB${dot}After 8.0 MiB") -and (Find-Element 'Frozen live reading')
    }
    Click-HealthSnapshot 'Return to SSH Health'
    $null = Wait-Until 'returning restores the newer live Health reading' {
        (Find-Element 'SSH Health panel') -and (Find-Element 'worker') -and
            !(Find-Element 'OpenRouter request preview' ([System.Windows.Automation.ControlType]::Edit))
    }

    $historyTitle = 'Save SSH Health history'
    Click-HealthSnapshot ($historyTitle + [char]0x2026)
    $historyDialog = Wait-OwnedDialog $historyTitle
    Set-Reading 'next'
    $null = Wait-Until 'Health moves on while the history save dialog is open' {
        Find-Element 'replacement worker'
    }
    $historyName = 'selected-health-history.json'
    Save-Json $historyDialog $historyName 'ssh-health-history.json'
    $historyPath = Join-Path $State $historyName
    $history = [IO.File]::ReadAllText($historyPath) | ConvertFrom-Json
    $lastBucket = $history.buckets[-1]
    $sampledAt = [DateTimeOffset]::Parse($history.sampled_at, [Globalization.CultureInfo]::InvariantCulture)
    if ($history.kind -cne 'w11term-ssh-health-history' -or $history.schema_version -ne 1 -or
        $history.endpoint.host -cne $controlReport.endpoint.host -or
        $history.endpoint.user -cne $controlReport.endpoint.user -or
        $history.endpoint.port -ne $controlReport.endpoint.port -or
        $history.bucket_seconds -ne 5 -or $history.buckets.Count -ne 24 -or
        $null -ne $history.buckets[0].peaks -or $history.stale -or
        $lastBucket.peaks.memory.ram_used_percent -ne 25 -or
        $lastBucket.peaks.pressure.io_some_percent -ne 2.5 -or
        $lastBucket.last_sampled_at -cne $history.sampled_at -or
        $sampledAt.Offset -ne $sampledAt.ToLocalTime().Offset) {
        throw 'The history export did not freeze the earlier charts and local sample time'
    }

    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'Diagnostics overview' -Submenu 'Diagnostics')
    Click-HealthSnapshot ('Open saved diagnostic' + [char]0x2026)
    $open = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $open $selectedPath
    $null = Wait-Until 'accept the Health snapshot' { [FixtureDialog]::ClickButton($open, 1) }
    $null = Wait-Until 'the generic file picker reopens Health data' {
        (Find-Element 'Saved SSH Health snapshot') -and (Find-Element '6.0 MiB available of 8.0 MiB')
    }
    Set-NativeExpansion 'CPU' $true
    $null = Wait-Until 'loaded per-core values are accessible' { Find-Element 'CPU 0' }
    Set-NativeExpansion 'CPU' $false
    Set-NativeExpansion 'Disk I/O' $true
    $null = Wait-Until 'the reopened snapshot shows disk timing' {
        Get-NativeTextLabels | Where-Object {
            $_.Contains("Read wait 8.333 ms${dot}Write wait 12.000 ms${dot}Avg queue 2.500")
        }
    }
    Set-NativeExpansion 'Disk I/O' $false
    Set-NativeExpansion 'Processes' $true
    $null = Wait-Until 'the saved process CPU reading and partial coverage are visible' {
        (Find-Element 'worker (PID 42)') -and
            (Find-Element "1 process${dot}Partial") -and
            (Find-Element "160.0% CPU${dot}2.0 MiB resident")
    }

    Close-FixtureApp $app
    $app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--open-health-snapshot',('"' + $controlSnapshot + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'snapshot-launch.log')
    $window = Wait-InputWindow
    $null = Wait-Until 'offline snapshot has a control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $null = Wait-Until 'offline launch opens the snapshot' { Find-Element '6.0 MiB available of 8.0 MiB' }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening a saved snapshot started a terminal session' }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',$recordedPath)
    $null = Wait-Until 'the timed recording opens as a saved history' { Find-Element 'Saved SSH Health history' }
    Set-NativeExpansion 'CPU' $true
    $null = Wait-Until 'the timed recording reopens offline with its CPU peak' {
        Find-Element "Total CPU history${dot}Peak 50%"
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Reopening the timed recording started a shell' }
    $comparison = & $Cli compare-ssh-health-history $recordedPath $historyPath | ConvertFrom-Json
    $totalCpu = $comparison.measurements | Where-Object { $_.metric -ceq 'total_cpu' }
    if ($LASTEXITCODE -ne 0 -or !$comparison.same_endpoint -or
        $comparison.kind -cne 'w11term-ssh-health-history-comparison' -or
        $comparison.before.measured_intervals -ne 2 -or $totalCpu.before.value -ne 50) {
        throw 'The offline comparison did not read the timed recording and the saved sidebar history'
    }
    $sidebarRamPeak = ($history.buckets | ForEach-Object { $_.peaks.memory.ram_used_percent } |
        Measure-Object -Maximum).Maximum * 100
    $budget = & $Cli check-ssh-health-history $recordedPath $historyPath --max-ram-peak-increase-pp 100 --min-samples 1 |
        ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $budget.outcome -cne 'passed' -or
        $budget.checks[0].before.value -ne 2500 -or $budget.checks[0].after.value -ne $sidebarRamPeak -or
        $budget.checks[0].observed_increase_basis_points -ne [Math]::Max(0, $sidebarRamPeak - 2500)) {
        throw 'The offline budget did not compare the RAM peaks from the timed and sidebar histories'
    }
    $invalidHistoryPath = Join-Path $State 'malformed-health-history.json'
    $history.buckets[-1].peaks.memory.ram_used_percent = 101
    [IO.File]::WriteAllText($invalidHistoryPath, (ConvertTo-Json -InputObject $history -Depth 16))
    $rejectedHistory = & $Cli --pid $app.Id open-diagnostic --window $windowId --kind health-history --file $invalidHistoryPath | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $rejectedHistory.ok -or $rejectedHistory.error -notmatch 'percentage outside') {
        throw 'The history viewer accepted a malformed percentage'
    }
    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',$historyPath)
    if ($opened.kind -cne 'health-history' -or $opened.comparison) { throw 'Control did not identify the saved history' }
    $savedTime = $sampledAt.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    $null = Wait-Until 'saved history shows the capture time offline' {
        (Find-Element 'Saved SSH Health history') -and (Find-Element "Last sampled $savedTime")
    }
    Set-NativeExpansion 'Memory' $true
    Set-NativeExpansion 'Pressure stalls' $true
    $null = Wait-Until 'saved history reuses chart labels and recorded peaks' {
        (Find-Element "RAM used history${dot}Peak 25%") -and
            (Find-Element "I/O some history${dot}Peak 2.50%")
    }
    $inspection = [IO.File]::ReadAllText($historyPath) | ConvertFrom-Json
    $older = $inspection.buckets[-3]
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    $afterMidnight = [DateTime]::new(2026, 7, 1, 0, 0, 5)
    $latestTime = [DateTimeOffset]::new($afterMidnight, [TimeZoneInfo]::Local.GetUtcOffset($afterMidnight))
    $olderTime = $latestTime.AddSeconds(-10)
    $inspection.sampled_at = $latestTime.UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ss.fffZ', $invariant)
    $inspection.buckets[-1].last_sampled_at = $inspection.sampled_at
    $older.last_sampled_at = $olderTime.UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ss.fffZ', $invariant)
    $older.peaks = $inspection.buckets[-1].peaks | ConvertTo-Json -Depth 16 | ConvertFrom-Json
    $older.peaks.cpu.total_percent = 0
    $older.peaks.cpu.logical_cpus = @(0..7 | ForEach-Object { [pscustomobject]@{ id = $_; percent = 0 } })
    $inspection.buckets[-1].peaks.cpu.total_percent = 50
    $inspection.buckets[-1].peaks.cpu.logical_cpus = @(
        [pscustomobject]@{ id = 0; percent = 0 }
        [pscustomobject]@{ id = 12; percent = 99 }
        [pscustomobject]@{ id = 19; percent = 51 }
    )
    $older.peaks.memory.ram_used_percent = 74
    $older.peaks.pressure.io_some_percent = 9.75
    $older.peaks.pressure.io_full_percent = 1.25
    $inspection.buckets[-1].peaks.pressure.io_full_percent = 0.0
    $inspection.buckets[-1].peaks.pressure.cpu_some_percent = 0.01
    $older.peaks.network.interfaces = @([pscustomobject]@{
        name = 'eth0'; ifindex = 12; receive_bytes_per_second = 4096; transmit_bytes_per_second = 0
    }, [pscustomobject]@{
        name = 'eth1'; ifindex = 24; receive_bytes_per_second = 0; transmit_bytes_per_second = 2048
        packet_problem_peaks = @{ receive_errors = 0; receive_drops = 7; transmit_errors = 0; transmit_drops = 0 }
    })
    $older.peaks.block_io.devices = @([pscustomobject]@{
        name = 'nvme0n1'; device_number = '259:0'; device_sequence = 21
        busy_percent = 60; read_bytes_per_second = 2048; write_bytes_per_second = 0
        timing = @{read_wait_micros = 20000; write_wait_micros = $null; average_queue_thousandths = 2500}
    })
    $inspection.buckets[-1].peaks.network.interfaces = @([pscustomobject]@{
        name = 'eth0'; ifindex = 12; receive_bytes_per_second = 8192; transmit_bytes_per_second = 0
    }, [pscustomobject]@{
        # The replacement reuses the name but has no packet measurements.
        name = 'eth1'; ifindex = 25; receive_bytes_per_second = 0; transmit_bytes_per_second = 1024
    })
    $inspection.buckets[-1].peaks.block_io.devices = @([pscustomobject]@{
        name = 'nvme0n1'; device_number = '259:0'; device_sequence = 22
        busy_percent = 35; read_bytes_per_second = 4096; write_bytes_per_second = 0
        timing = @{read_wait_micros = 1000; write_wait_micros = 0; average_queue_thousandths = 0}
    })
    $inspection.buckets[-2].last_sampled_at = $null
    $inspection.buckets[-2].peaks = $null
    $inspectionPath = Join-Path $State 'inspect-health-history.json'
    [IO.File]::WriteAllText($inspectionPath, (ConvertTo-Json -InputObject $inspection -Depth 16))
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',$inspectionPath)
    Set-NativeExpansion 'Inspect interval' $true
    $null = Wait-Until 'interval inspection initially shows the latest readings' {
        (Find-Element 'CPU and RAM interval history') -and (Find-Element "RAM used${dot}25%")
    }
    $gap = [char]0x2013
    $linkChart = "Network interval history${dot}eth0${dot}Interface index 12${dot}"
    $disk21 = "nvme0n1${dot}Device 259:0${dot}Sequence 21"
    $disk22 = "nvme0n1${dot}Device 259:0${dot}Sequence 22"
    $diskChart = "Disk interval history${dot}"
    $null = Wait-Until 'the busiest disk and network are aligned with the utilization plot' {
        $cpu = Find-Element 'CPU and RAM interval history'
        $rx = Find-Element ($linkChart + "RX 8.0 KiB/s${dot}TX 0 B/s")
        $read = Find-Element ($diskChart + $disk22 + "${dot}Read 4.0 KiB/s${dot}Write 0 B/s")
        if (!$cpu -or !$rx -or !$read) { return $false }
        $box = $cpu.Current.BoundingRectangle
        foreach ($plot in @($rx, $read)) {
            $bounds = $plot.Current.BoundingRectangle
            if ($box.Width -le 0 -or [Math]::Abs($bounds.Left - $box.Left) -gt 1 -or
                [Math]::Abs($bounds.Width - $box.Width) -gt 1) { return $false }
        }
        return $true
    }
    Click-HealthSnapshot 'Show CPU cores'
    $coreChart = "CPU core history${dot}CPU "
    try {
        $null = Wait-Until 'the busiest recorded core lines up with host CPU even on a later page' {
            $total = Find-Element 'CPU and RAM interval history'
            $hot = Find-Element ($coreChart + "12${dot}99%${dot}Host 50%")
            if (!$total -or !$hot) { return $false }
            $a = $total.Current.BoundingRectangle
            $b = $hot.Current.BoundingRectangle
            $b.Width -gt 0 -and [Math]::Abs($a.Left - $b.Left) -le 1 -and [Math]::Abs($a.Width - $b.Width) -le 1
        }
    } catch {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $names = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { $_.Current.Name } | Where-Object { $_ -match 'CPU|core' }
        throw "$_ CPU controls: $($names -join ', ')"
    }
    Select-NativeComboItem 'Timeline CPU' 'CPU 19' -Close
    $null = Wait-Until 'keyboard core selection uses the real ID' {
        Find-Element ($coreChart + "19${dot}51%${dot}Host 50%")
    }
    Click-HealthSnapshot 'Previous CPU group'
    $null = Wait-Until 'the first CPU group includes measured idle cores' {
        Find-Element ($coreChart + "0${dot}0%${dot}Host 50%")
    }
    Select-NativeComboItem 'Timeline CPU' 'CPU 3' -Close
    $null = Wait-Until 'offline cores keep a gap even when the host has readings' {
        Find-Element ($coreChart + "3${dot}$gap${dot}Host 50%")
    }
    Close-TimelineCores
    Click-HealthSnapshot 'Show pressure stalls'
    $null = Wait-Until 'the pressure chart and resource selector open' {
        (Find-Element 'Hide pressure stalls' $button) -and (Find-Element 'Timeline pressure resource')
    }
    $ioPlot = "Pressure interval history${dot}I/O${dot}"
    $plots = @{ total = 'not found'; pressure = 'not found' }
    try {
        $null = Wait-Until 'one CPU pressure series shares the time axis but takes less height' {
            try {
                $total = Find-Element 'CPU and RAM interval history'
                $psi = Find-Element "Pressure interval history${dot}CPU${dot}Some 0.01%"
                if ($total) { $plots.total = $total.Current.BoundingRectangle }
                if ($psi) { $plots.pressure = $psi.Current.BoundingRectangle }
                if (!$total -or !$psi) { return $false }
                $a = $plots.total
                $b = $plots.pressure
                # Focusing a core selector can scroll the first plot above the
                # viewport. WinUI then reports Empty even after layout settles.
                if ($a.IsEmpty -and !$b.IsEmpty) {
                    $scroll = Find-NativeVerticalScroll $psi
                    if ($scroll -and $scroll.Current.VerticalScrollPercent -gt 0) {
                        $scroll.SetScrollPercent(-1, 0)
                    }
                    return $false
                }
                $a.Width -gt 0 -and $b.Width -gt 0 -and $b.Height -gt 0 -and $b.Height -lt $a.Height -and
                    [Math]::Abs($a.Left - $b.Left) -le 1 -and [Math]::Abs($a.Width - $b.Width) -le 1
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
                return $false
            }
        }
    } catch {
        throw "$_ Last CPU and RAM bounds $($plots.total). Last CPU pressure bounds $($plots.pressure)."
    }
    Select-NativeComboItem 'Timeline pressure resource' 'I/O pressure' -Close
    $null = Wait-Until 'pressure keeps sub-percent precision and known zero' {
        Find-Element ($ioPlot + "Some 2.50%${dot}Full 0.00%")
    }
    Select-NativeComboItem 'Timeline disk device' $disk21 -Close
    $null = Wait-Until 'a different device at the same number has a gap in the latest interval' {
        (Find-Element ($diskChart + $disk21 + "${dot}Read $gap${dot}Write $gap")) -and
            (Find-Element "RAM used${dot}25%")
    }
    $selector = 'SSH Health history interval'
    $olderLabel = $olderTime.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
    Select-NativeComboItem $selector "10 s before latest${dot}$olderLabel" -Close
    $olderStamp = $olderTime.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss.fff zzz', $invariant)
    $null = Wait-Until 'the older interval shows its local timestamp, idle CPU, memory and pressure' {
        (Find-Element "Last sample in interval${dot}$olderStamp") -and
            (Find-Element "Total CPU${dot}0%") -and (Find-Element "RAM used${dot}74%") -and
            (Find-Element "I/O some${dot}9.75%") -and
            (Find-Element ($ioPlot + "Some 9.75%${dot}Full 1.25%"))
    }
    $null = Wait-Until 'the same interval distinguishes device identities and known zero rates' {
        (Find-Element ($linkChart + "RX 4.0 KiB/s${dot}TX 0 B/s")) -and
            (Find-Element ($diskChart + $disk21 + "${dot}Read 2.0 KiB/s${dot}Write 0 B/s")) -and
        (Find-Element "eth0${dot}Interface index 12") -and
            (Find-Element "RX 4.0 KiB/s${dot}TX 0 B/s") -and
            (Find-Element "nvme0n1${dot}Device 259:0${dot}Sequence 21") -and
            (Find-Element "60% busy${dot}Read 2.0 KiB/s${dot}Write 0 B/s${dot}Read wait 20.000 ms${dot}Avg queue 2.500")
    }
    Select-NativeComboItem $selector "5 s before latest${dot}No sample" -Close
    $null = Wait-Until 'a missing interval clears earlier metrics' {
        (Find-Element ($ioPlot + "Some $gap${dot}Full $gap")) -and
        (Find-Element ($linkChart + "RX $gap${dot}TX $gap")) -and
            (Find-Element ($diskChart + $disk21 + "${dot}Read $gap${dot}Write $gap")) -and
        (Find-Element 'No readings were recorded in this interval.') -and !(Find-Element "RAM used${dot}74%")
    }
    Select-NativeComboItem 'Timeline disk device' $disk22 -Close
    $null = Wait-Until 'the newer device is selected before jumping to the older device' {
        Find-Element ($diskChart + $disk22 + "${dot}Read $gap${dot}Write $gap")
    }
    Invoke-Button (Get-ScrollableMenuAction 'Jump to peak' "Read wait nvme0n1${dot}20.000 ms${dot}259:0${dot}Sequence 21" -VisibleItem)
    try {
        $null = Wait-Until 'jumping to a peak restores its recorded device, interval and other readings' {
            (Find-Element ($diskChart + $disk21 + "${dot}Read 2.0 KiB/s${dot}Write 0 B/s")) -and
            (Find-Element "Last sample in interval${dot}$olderStamp") -and
                (Find-Element "RAM used${dot}74%") -and (Find-Element "I/O some${dot}9.75%")
        }
    } catch {
        $chooser = Find-Element $selector ([System.Windows.Automation.ControlType]::ComboBox)
        $selection = $chooser.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
        throw "$_ Selected interval: $($selection | ForEach-Object { $_.Current.Name })"
    }
    Click-HealthSnapshot 'Use interval as baseline'
    $latestLabel = $latestTime.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
    Select-NativeComboItem $selector "Latest${dot}$latestLabel" -Close
    Invoke-Button (Get-ScrollableMenuAction 'Jump to peak' "TX eth1${dot}2.0 KiB/s${dot}Interface index 24" -VisibleItem)
    $null = Wait-Until 'the transmit peak switches the network chart without changing the disk or baseline' {
        (Find-Element "Network interval history${dot}eth1${dot}Interface index 24${dot}RX 0 B/s${dot}TX 2.0 KiB/s") -and
            (Find-Element ($diskChart + $disk21 + "${dot}Read 2.0 KiB/s${dot}Write 0 B/s")) -and
            (Find-Element "Baseline${dot}$olderStamp")
    }
    Invoke-Button (Get-ScrollableMenuAction 'Jump to peak' "CPU 12${dot}99%" -VisibleItem)
    $null = Wait-Until 'a CPU peak opens the right core and keeps both devices and the baseline' {
        (Find-Element ($coreChart + "12${dot}99%${dot}Host 50%")) -and
            (Find-Element "Network interval history${dot}eth1${dot}Interface index 24${dot}RX $gap${dot}TX $gap") -and
            (Find-Element ($diskChart + $disk21 + "${dot}Read $gap${dot}Write $gap")) -and
            (Find-Element "Baseline${dot}$olderStamp")
    }
    Close-TimelineCores
    Click-HealthSnapshot 'Hide pressure stalls'
    $null = Wait-Until 'the pressure chart closes' {
        (Find-Element 'Show pressure stalls' $button) -and !(Find-Element 'Timeline pressure resource')
    }
    Select-NativeComboItem 'Timeline network interface' "eth1${dot}Interface index 25" -Close
    $drops = "Packet drops interval history${dot}RX 7${dot}TX 0"
    $null = Wait-Until 'the replacement link has no packet history from its namesake' {
        (Find-Element "Network interval history${dot}eth1${dot}Interface index 25${dot}RX 0 B/s${dot}TX 1.0 KiB/s") -and
            !(Find-Element $drops)
    }
    $jump = Get-ScrollableMenuAction 'Jump to peak' "RX drops eth1${dot}7${dot}Interface index 24" -VisibleItem
    $menuItem = [System.Windows.Automation.ControlType]::MenuItem
    foreach ($metric in 'RX errors', 'TX errors', 'TX drops') {
        if ((Find-Element "$metric eth1${dot}0${dot}Interface index 24" $menuItem) -or
            (Find-Element "$metric eth1${dot}0${dot}Interface index 25" $menuItem) -or
            (Find-Element "$metric eth0${dot}0" $menuItem)) {
            throw "Jump to peak offered a zero or unavailable $metric reading"
        }
    }
    Invoke-Button $jump
    $null = Wait-Until 'the drop peak restores the earlier link, interval and packet counters' {
        (Find-Element $drops) -and (Find-Element "Last sample in interval${dot}$olderStamp") -and
            (Find-Element "Network interval history${dot}eth1${dot}Interface index 24${dot}RX 0 B/s${dot}TX 2.0 KiB/s") -and
            (Find-Element "Baseline${dot}$olderStamp")
    }
    Select-NativeComboItem $selector "Latest${dot}$latestLabel" -Close
    Invoke-Button (Get-ScrollableMenuAction 'Jump to peak' "I/O some${dot}9.75%" -VisibleItem)
    $null = Wait-Until 'the pressure peak opens its resource and preserves the pinned baseline' {
        (Find-Element ($ioPlot + "Some 9.75%${dot}Full 1.25%")) -and (Find-Element "Baseline${dot}$olderStamp")
    }
    Invoke-Button (Get-ScrollableMenuAction 'Jump to peak' "RX eth0${dot}8.0 KiB/s" -VisibleItem)
    $null = Wait-Until 'the receive peak is on the other interface at a later time' {
        Find-Element ($linkChart + "RX 8.0 KiB/s${dot}TX 0 B/s")
    }
    Select-NativeComboItem 'Timeline disk device' $disk22 -Close
    $minus = [char]0x2212
    $null = Wait-Until 'an interval baseline shows signed percentage point and throughput changes' {
        (Find-Element ($diskChart + $disk22 + "${dot}Read 4.0 KiB/s${dot}Write 0 B/s")) -and
            (Find-Element "Baseline${dot}$olderStamp") -and
            (Find-Element "RAM used${dot}Before 74%${dot}After 25%${dot}Change ${minus}49 pp") -and
            (Find-Element "I/O some${dot}Before 9.75%${dot}After 2.50%${dot}Change ${minus}7.25 pp") -and
            (Find-Element "RX Before 4.0 KiB/s${dot}After 8.0 KiB/s${dot}Change +4.0 KiB/s${dot}TX Before 0 B/s${dot}After 0 B/s${dot}Change 0 B/s")
    }
    (Wait-CheckBox 'Full range' Off).Toggle()
    $steady = "TX${dot}Median 0 B/s${dot}Peak 0 B/s${dot}Latest${dot}$latestLabel${dot}Seen 2/3"
    $null = Wait-Until 'the range keeps gaps, idle directions, local dates and replacement device coverage' {
        (Find-Element "Plotted range${dot}2 of 3 sampled") -and
            (Find-Element "PSI I/O some${dot}Median 6.125%${dot}Peak 9.75%${dot}10 s before latest${dot}$olderLabel${dot}Seen 2/3") -and
            (Find-Element "PSI I/O full${dot}Median 0.625%${dot}Peak 1.25%${dot}10 s before latest${dot}$olderLabel${dot}Seen 2/3") -and
            (Find-Element "RAM${dot}Median 49.5%${dot}Peak 74%${dot}10 s before latest${dot}$olderLabel${dot}Seen 2/3") -and
            (Find-Element "Read${dot}Median 4.0 KiB/s${dot}Peak 4.0 KiB/s${dot}Latest${dot}$latestLabel${dot}Seen 1/3") -and
            (Find-Element $steady)
    }
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $null = Wait-Until 'the filter hides unchanged directions and keeps recorded changes' {
        !(Find-Element $steady) -and
        (Find-Element "RX Before 4.0 KiB/s${dot}After 8.0 KiB/s${dot}Change +4.0 KiB/s") -and
            !(Find-Element "RX Before 4.0 KiB/s${dot}After 8.0 KiB/s${dot}Change +4.0 KiB/s${dot}TX Before 0 B/s${dot}After 0 B/s${dot}Change 0 B/s") -and
            !(Find-Element "Swap used${dot}Before Unavailable${dot}After Unavailable")
    }
    Click-HealthSnapshot ('Export interval comparison as Markdown' + [char]0x2026)
    $intervalDialog = Wait-OwnedDialog 'Export SSH Health interval comparison as Markdown'
    $intervalMarkdown = Join-Path $State 'interval-review.md'
    $originalInspection = [IO.File]::ReadAllBytes($inspectionPath)
    try {
        [IO.File]::WriteAllText($inspectionPath, '{"kind":"changed after opening"}')
        $null = Wait-Until 'choose the interval report path' {
            [FixtureDialog]::SetTimestampedFilename($intervalDialog, $intervalMarkdown, 'ssh-health-interval-comparison.md')
        }
        $null = Wait-Until 'save the interval report' { [FixtureDialog]::ClickButton($intervalDialog, 1) }
        $null = Wait-Until 'the interval report was saved' { [IO.File]::Exists($intervalMarkdown) }
    } finally {
        [IO.File]::WriteAllBytes($inspectionPath, $originalInspection)
    }
    $intervalText = [IO.File]::ReadAllText($intervalMarkdown)
    $latestStamp = $latestTime.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss.fff zzz', $invariant)
    if (-not $intervalText.StartsWith('# SSH Health interval comparison') -or
        !$intervalText.Contains("Before${dot}10 s before latest interval${dot}$olderStamp") -or
        !$intervalText.Contains("After${dot}Latest interval${dot}$latestStamp") -or
        !$intervalText.Contains("Scope${dot}Changes only") -or
        !$intervalText.Contains("Plotted range${dot}2 of 3 sampled") -or
        !$intervalText.Contains("| PSI I/O some | 6.125% | 9.75% | 10 s before latest${dot}$olderLabel | 2/3 |") -or
        !$intervalText.Contains("| PSI I/O full | 0.625% | 1.25% | 10 s before latest${dot}$olderLabel | 2/3 |") -or
        !$intervalText.Contains("| RAM | 49.5% | 74% | 10 s before latest${dot}$olderLabel | 2/3 |") -or
        !$intervalText.Contains("| RX | 6.0 KiB/s | 8.0 KiB/s | Latest${dot}$latestLabel | 2/3 |") -or
        $intervalText.Contains('| TX |') -or
        !$intervalText.Contains("Before 74%${dot}After 25%${dot}Change ${minus}49 pp") -or
        $intervalText.Contains('TX Before 0 B/s') -or $intervalText.Contains($State)) {
        throw 'Markdown did not preserve the displayed interval comparison and filter'
    }
    Select-NativeComboItem $selector "10 s before latest${dot}$olderLabel" -Close
    $null = Wait-Until 'comparing an interval with itself shows the empty changes state' {
        (Find-Element 'No differences in the readings') -and !(Find-Element "RAM used${dot}Before 74%${dot}After 74%${dot}Change 0 pp")
    }
    Select-NativeComboItem $selector "5 s before latest${dot}No sample" -Close
    $null = Wait-Until 'comparing with a gap shows unavailable readings without a delta' {
        (Find-Element 'No readings were recorded in this interval.') -and
            (Find-Element "RAM used${dot}Before 74%${dot}After Unavailable")
    }
    Click-HealthSnapshot 'Clear interval baseline'
    $null = Wait-Until 'clearing the baseline dismisses range inspection' {
        !(Find-Element 'Full range') -and !(Find-Element 'No matching plotted readings.')
    }
    $null = Wait-Until 'clearing the baseline restores the gap without comparison rows' {
        (Find-Element 'No readings were recorded in this interval.') -and
            !(Find-Element 'Changes only') -and
            !(Find-Element "RAM used${dot}Before 74%${dot}After Unavailable")
    }
    Click-HealthSnapshot 'Return to diagnostics overview'
    Click-HealthSnapshot "Reopen $historyName"
    $null = Wait-Until 'recent diagnostics reopens the history' { Find-Element "Last sampled $savedTime" }
    Click-HealthSnapshot 'Return to diagnostics overview'
    Click-HealthSnapshot ('Open saved diagnostic' + [char]0x2026)
    $open = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $open $historyPath
    $null = Wait-Until 'open the saved Health history' { [FixtureDialog]::ClickButton($open, 1) }
    $null = Wait-Until 'the generic picker recognizes saved Health history JSON' { Find-Element "Last sampled $savedTime" }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening a Health history started a terminal session' }

    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',$recordedPath,'--compare-with',$inspectionPath)
    if ($opened.kind -cne 'health-history' -or !$opened.comparison) { throw 'The control receipt did not identify the history pair' }
    $null = Wait-Until 'both saved histories open in a single comparison' {
        (Find-Element 'SSH Health history comparison') -and
            (Find-Element "Before${dot}recorded-health.json") -and (Find-Element "After${dot}inspect-health-history.json")
    }
    Select-NativeComboItem 'History resource group' 'Disk I/O' -Close
    $diskFilter = Wait-Until 'disk timing measurement filter' {
        Find-Element 'Filter history measurements' ([System.Windows.Automation.ControlType]::Edit)
    }
    $diskFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue(
        "Read wait${dot}Device 259:0${dot}Seq 21")
    $null = Wait-Until 'the replaced disk has its own wait chart and millisecond scale' {
        (Find-Element 'Before peak unavailable') -and
            (Find-Element "After history${dot}Peak 20.000 ms") -and
            (Find-Element "5 s per interval${dot}Shared scale 0$([char]0x2013)20.000 ms")
    }
    $diskFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('')
    Select-NativeComboItem 'History resource group' 'Memory' -Close
    $comparisonPeakTime = $olderTime.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
    $null = Wait-Until 'history comparison shows the memory peaks, shared scale, and timestamp' {
        (Find-Element "Before 25%${dot}After 74%${dot}Change +49 pp") -and
            (Find-Element "Before history${dot}Peak 25%") -and (Find-Element "After history${dot}Peak 74%") -and
            (Find-Element "5 s per interval${dot}Shared scale 0$([char]0x2013)100%") -and
            (Get-NativeTextLabels | Where-Object { $_.StartsWith("After peak 74%${dot}") -and $_.EndsWith($comparisonPeakTime) })
    }
    $comparisonFilter = Wait-Until 'comparison measurement filter' {
        Find-Element 'Filter history measurements' ([System.Windows.Automation.ControlType]::Edit)
    }
    $comparisonFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('absent measurement')
    $null = Wait-Until 'the filter hides peak rows' { Find-Element 'No matching measurements' }
    $comparisonFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('RAM')
    $null = Wait-Until 'the filter restores the matching peak row' { Find-Element "After history${dot}Peak 74%" }
    Click-HealthSnapshot 'Swap Before and After histories'
    $null = Wait-Until 'swapping keeps the selected metric and reverses the delta' {
        (Find-Element "Before${dot}inspect-health-history.json") -and
            (Find-Element "Before 74%${dot}After 25%${dot}Change $([char]0x2212)49 pp") -and
            (Find-Element "Before history${dot}Peak 74%")
    }
    $historyArchiveName = 'saved-history-comparison.json'
    $historyArchive = Join-Path $State $historyArchiveName
    $sources = @($inspectionPath, $recordedPath)
    try {
        foreach ($source in $sources) { [IO.File]::Move($source, "$source.moved") }
        (Wait-CheckBox 'Changes only' Off).Toggle()
        Click-HealthSnapshot ('Export history comparison as Markdown' + [char]0x2026)
        $markdownDialog = Wait-OwnedDialog 'Export SSH Health history comparison as Markdown'
        $historyMarkdownPath = Join-Path $State 'history-peak-review.md'
        $null = Wait-Until 'choose the history Markdown path' {
            [FixtureDialog]::SetTimestampedFilename($markdownDialog, $historyMarkdownPath, 'ssh-health-history-comparison.md')
        }
        $null = Wait-Until 'save the history Markdown' { [FixtureDialog]::ClickButton($markdownDialog, 1) }
        $null = Wait-Until 'history Markdown is saved' { [IO.File]::Exists($historyMarkdownPath) }
        $historyMarkdown = [IO.File]::ReadAllText($historyMarkdownPath)
        if (!$historyMarkdown.StartsWith('# SSH Health history comparison') -or
            !$historyMarkdown.Contains('Before' + $dot + [char]96 + ' inspect-health-history.json ') -or
            !$historyMarkdown.Contains('After' + $dot + [char]96 + ' recorded-health.json ') -or
            !$historyMarkdown.Contains('Scope' + $dot + 'Changes only') -or
            !$historyMarkdown.Contains('Before 74%' + $dot + '2 intervals measured' + $dot + $comparisonPeakTime) -or
            !$historyMarkdown.Contains("Change $([char]0x2212)49 pp") -or
            !$historyMarkdown.Contains('## Pressure stalls') -or
            $historyMarkdown.Contains($State)) {
            throw 'The history Markdown did not preserve the displayed order, coverage, and changes across resources'
        }

        Click-HealthSnapshot ('Save reopenable SSH Health history comparison' + [char]0x2026)
        Save-Json (Wait-OwnedDialog 'Save SSH Health history comparison') $historyArchiveName 'ssh-health-history-comparison.json'
        $archiveText = [IO.File]::ReadAllText($historyArchive)
        $savedHistoryPair = $archiveText | ConvertFrom-Json
        if ($archiveText.Contains($State) -or
            $savedHistoryPair.kind -cne 'w11term-ssh-health-history-comparison-archive' -or
            $savedHistoryPair.before.name -cne 'inspect-health-history.json' -or
            $savedHistoryPair.after.name -cne 'recorded-health.json' -or
            $savedHistoryPair.before.history.buckets[-3].peaks.memory.ram_used_percent -ne 74) {
            throw 'The history archive did not preserve the compared recordings and their displayed order'
        }
        $openedArchive = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history-comparison','--file',$historyArchive)
        if ($openedArchive.kind -cne 'health-history-comparison' -or !$openedArchive.comparison) {
            throw 'The control receipt did not identify the history archive'
        }
        $null = Wait-Until 'the history archive reopens with both original files moved' {
            (Find-Element "Before${dot}inspect-health-history.json") -and (Find-Element "After${dot}recorded-health.json")
        }
        Select-NativeComboItem 'History resource group' 'Memory' -Close
        $null = Wait-Until 'the archive retains the reversed memory delta and both charts' {
            (Find-Element "Before 74%${dot}After 25%${dot}Change $([char]0x2212)49 pp") -and
                (Find-Element "Before history${dot}Peak 74%") -and (Find-Element "After history${dot}Peak 25%")
        }
        Click-HealthSnapshot 'Return to diagnostics overview'
        Click-HealthSnapshot ('Open saved diagnostic' + [char]0x2026)
        $open = Wait-OwnedDialog 'Open saved diagnostic'
        Enter-OpenDialogPath $open $historyArchive
        $null = Wait-Until 'open the shared history archive' { [FixtureDialog]::ClickButton($open, 1) }
        $null = Wait-Until 'the generic picker recognizes the history archive' {
            (Find-Element 'SSH Health history comparison') -and (Find-Element "Before${dot}inspect-health-history.json") -and
                (Find-Element "After${dot}recorded-health.json")
        }
    } finally {
        foreach ($source in $sources) {
            if ([IO.File]::Exists("$source.moved")) { [IO.File]::Move("$source.moved", $source) }
        }
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Comparing Health histories started a terminal session' }
    Click-HealthSnapshot 'Return to diagnostics overview'
    $historyPair = "SSH Health histories${dot}inspect-health-history.json $([char]0x2192) recorded-health.json"
    Open-RecentHealthComparison $historyPair {
        (Find-Element "Before${dot}inspect-health-history.json") -and (Find-Element "After${dot}recorded-health.json")
    }
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',$recordedPath,'--compare-with',$recordedPath)
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $null = Wait-Until 'identical histories have no changes to show' { Find-Element 'No matching measurements' }

    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-snapshot','--file',$stalePath)
    if ($opened.kind -cne 'health-snapshot' -or $opened.comparison) { throw 'The control receipt did not identify the saved snapshot' }
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $snapshot = [IO.File]::ReadAllText($stalePath) | ConvertFrom-Json
    $stamp = [DateTimeOffset]::Parse($snapshot.sampled_at, $culture).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $culture)
    $null = Wait-Until 'the stale snapshot displays Windows local time without an SSH session' {
        (Find-Element "Stale${dot}Sampled $stamp") -and (Find-Element '8.0 MiB available of 16.0 MiB')
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Reopening through the control pipe started a terminal session' }

    $winterFile = Join-Path $State 'winter-health.json'
    $summerFile = Join-Path $State 'summer-health.json'
    $before = [IO.File]::ReadAllText($selectedPath) | ConvertFrom-Json
    $before.sampled_at = '2026-01-15T07:30:00+00:00'
    $before.previous_sampled_at = '2026-01-15T07:29:00+00:00'
    $snapshot.sampled_at = '2026-07-15T06:30:00+00:00'
    $snapshot.previous_sampled_at = '2026-07-15T06:29:00+00:00'
    $before.memory | Add-Member -Force -NotePropertyName activity -NotePropertyValue @{swap_in_millipages_per_second = 0}
    $snapshot.memory | Add-Member -Force -NotePropertyName activity -NotePropertyValue @{swap_in_millipages_per_second = 450}
    $before.processes = @{
        state = 'complete'; cpu_baseline_partial = $false
        entries = @(@{pid = 42; name = 'compile worker'; resident_bytes = 0; major_millifaults_per_second = 125})
    }
    $snapshot.processes = @{
        state = 'complete'; cpu_baseline_partial = $false
        entries = @(@{pid = 402; name = 'compile worker'; resident_bytes = 0; major_millifaults_per_second = 750})
    }
    foreach ($source in @(@{Path=$winterFile; Sample=$before}, @{Path=$summerFile; Sample=$snapshot})) {
        [IO.File]::WriteAllText($source.Path, (ConvertTo-Json -InputObject $source.Sample -Depth 16))
    }
    $winter = [DateTimeOffset]::Parse($before.sampled_at, $culture).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $culture)
    $summer = [DateTimeOffset]::Parse($snapshot.sampled_at, $culture).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $culture)
    $previous = [DateTimeOffset]::Parse($snapshot.previous_sampled_at, $culture).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $culture)
    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-snapshot','--file',$winterFile)
    $null = Wait-Until 'a standalone snapshot converts its on-disk UTC timestamp to local time' {
        Find-Element "Sampled $winter"
    }
    Set-NativeExpansion 'Process major page faults' $true
    $null = Wait-Until 'the saved process rate is shown for its original PID' {
        (Find-Element 'compile worker (PID 42)') -and (Find-Element '0.125 faults/s')
    }
    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-snapshot','--file',$winterFile,'--compare-with',$summerFile)
    if ($opened.kind -cne 'health-snapshot' -or -not $opened.comparison) { throw 'The control receipt did not identify the comparison' }
    $null = Wait-Until 'the comparison renders both samples in Windows local time and computes a memory delta' {
        (Find-Element 'SSH Health snapshot comparison') -and
            (Find-Element "Before${dot}Sampled $winter") -and
            (Find-Element "After${dot}Stale${dot}Sampled $summer") -and
            (Find-Element "After${dot}Previous sample $previous") -and
            (Find-Element "Available${dot}Before 6.0 MiB${dot}After 8.0 MiB${dot}Change +2.0 MiB")
    }
    $null = Wait-Until 'the comparison distinguishes a missing network sample' { Find-Element "Before 1 interface${dot}After Unavailable" }
    Set-NativeExpansion 'Memory' $true
    $null = Wait-Until 'the host comparison shows the increase from a measured zero' {
        (Find-Element 'Swap in') -and (Find-Element "Before 0.000 pages/s${dot}After 0.450 pages/s${dot}Change +0.450 pages/s")
    }
    Set-NativeExpansion 'Memory' $false
    Set-NativeExpansion 'Process major page faults' $true
    $null = Wait-Until 'the comparison groups fault readings across different PIDs' {
        (Find-Element 'compile worker') -and
            ((Get-NativeTextLabels) -like '*Before 0.125 faults/s*After 0.750 faults/s*Change +0.625 faults/s*')
    }
    Set-NativeExpansion 'Process major page faults' $false
    Set-NativeExpansion 'Network' $true
    $null = Wait-Until 'the comparison retains the last known interface rate' { Find-Element 'eth0' }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Comparing snapshots started a terminal session' }

    Click-HealthSnapshot 'Return to diagnostics overview'
    $pair = "SSH Health snapshots${dot}winter-health.json $([char]0x2192) summer-health.json"
    Open-RecentHealthComparison $pair {
        (Find-Element "Before${dot}Sampled $winter") -and (Find-Element "After${dot}Stale${dot}Sampled $summer")
    }

    Click-HealthSnapshot 'Return to diagnostics overview'
    $compareLabel = 'Compare saved diagnostics' + [char]0x2026
    $menuItem = [System.Windows.Automation.ControlType]::MenuItem
    $menuAttempt = [Diagnostics.Stopwatch]::new()
    Invoke-Button (Wait-Until 'the diagnostic comparison command is visible' {
        $command = Find-Element $compareLabel $menuItem -Visible
        if ($command -and $command.Current.IsEnabled) { return $command }
        if (!$menuAttempt.IsRunning -or $menuAttempt.ElapsedMilliseconds -ge 500) {
            $trigger = Find-Element 'More diagnostic file actions' $button -Visible
            if ($trigger -and $trigger.Current.IsEnabled) {
                Invoke-Button $trigger
                $menuAttempt.Restart()
            }
        }
    })
    foreach ($source in @(@{Title='Choose baseline diagnostic'; Path=$winterFile}, @{Title='Choose after SSH Health snapshot'; Path=$summerFile})) {
        $picker = Wait-OwnedDialog $source.Title
        Enter-OpenDialogPath $picker $source.Path
        $null = Wait-Until "accept the $($source.Title) file" { [FixtureDialog]::ClickButton($picker, 1) }
    }
    $null = Wait-Until 'the file pickers reopen both Health snapshots together' {
        (Find-Element "Before${dot}Sampled $winter") -and (Find-Element "After${dot}Stale${dot}Sampled $summer")
    }

    Set-NativeExpansion 'Memory' $true
    $null = Wait-Until 'all readings are initially displayed' { Find-Element 'Swap total' }
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $null = Wait-Until 'the filter keeps changed rows and hides unchanged rows' {
        (Find-Element 'Total memory') -and (-not (Find-Element 'Swap total'))
    }
    # This offline window has no terminal. Inspect the local draft only.
    Click-HealthSnapshot 'Review Memory section'
    $edit = [System.Windows.Automation.ControlType]::Edit
    $draft = Wait-Until 'a detached Memory review with the changed total' {
        $field = Find-Element 'OpenRouter request preview' $edit
        if (!$field -or !(Find-Element 'Review SSH Health section')) { return }
        $text = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
        if ($text -and $text.Contains('Total memory')) { $text }
    }
    if (!$draft.Contains("Total memory${dot}Before 8.0 MiB${dot}After 16.0 MiB") -or
        $draft -match 'Swap total|compile worker|eth0|winter-health\.json|summer-health\.json' -or
        (Find-Element 'Attach latest command output' $button) -or (Find-Element 'Send reviewed request' $button)) {
        throw 'The draft changed the memory comparison order, included unrelated readings or skipped review'
    }
    $null = Wait-Until 'the draft keeps the expanded and filtered comparison alongside it' {
        (Find-Element 'OpenRouter request preview' $edit) -and
            (Find-Element "Before${dot}Sampled $winter") -and (Find-Element "After${dot}Stale${dot}Sampled $summer") -and
            (Find-Element 'Total memory') -and !(Find-Element 'Swap total')
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Reviewing saved Memory started a terminal session' }
    (Wait-CheckBox 'Changes only' On).Toggle()
    $null = Wait-Until 'clearing the filter restores unchanged rows in the same section' {
        Find-Element 'Swap total'
    }
    $staged = Find-Element 'OpenRouter request preview' $edit
    if ($staged.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $draft) {
        throw 'Changing the saved comparison filter rewrote the draft'
    }
    Set-NativeExpansion 'Memory' $false
    (Wait-CheckBox 'Changes only' Off).Toggle()
    Set-NativeExpansion 'Network' $true
    $null = Wait-Until 'the filter keeps a network device present in only one sample' {
        (Find-Element 'eth0') -and (Find-Element "Before 1 interface${dot}After Unavailable")
    }

    $exportTitle = 'Export SSH Health comparison as Markdown'
    $exportButton = 'Export comparison as Markdown' + [char]0x2026
    $markdownPath = Join-Path $State 'reviewed-health.md'
    Click-HealthSnapshot $exportButton
    $exportDialog = Wait-OwnedDialog $exportTitle
    $suggested = Get-ExportSuggestion $exportDialog 'ssh-health-comparison.md'
    $null = Wait-Until 'cancel Markdown export' { [FixtureDialog]::ClickButton($exportDialog, 2) }
    if ([IO.File]::Exists((Join-Path $State $suggested))) { throw 'Cancelled Markdown export left a report' }
    Click-HealthSnapshot $exportButton
    $exportDialog = Wait-OwnedDialog $exportTitle
    $null = Wait-Until 'choose the Markdown export path' {
        [FixtureDialog]::SetTimestampedFilename($exportDialog, $markdownPath, 'ssh-health-comparison.md')
    }
    $original = [IO.File]::ReadAllBytes($winterFile)
    try {
        [IO.File]::WriteAllText($winterFile, '{"kind":"modified after viewing"}')
        $null = Wait-Until 'save the frozen Markdown comparison' { [FixtureDialog]::ClickButton($exportDialog, 1) }
        $null = Wait-Until 'the Markdown report was saved' { [IO.File]::Exists($markdownPath) }
    } finally {
        [IO.File]::WriteAllBytes($winterFile, $original)
    }
    $markdown = [IO.File]::ReadAllText($markdownPath)
    foreach ($line in @(
        '# SSH Health snapshot comparison',
        ('- Snapshot ` winter-health.json `'),
        "- Sampled $winter",
        "- Sampled $summer (stale)",
        "- Previous sample $previous",
        "Available${dot}Before 6.0 MiB${dot}After 8.0 MiB${dot}Change +2.0 MiB",
        "RX${dot}Before 2.0 KiB/s${dot}After Unavailable",
        'Swap total',
        '## Processes',
        '## Process major page faults',
        "Before 0.125 faults/s${dot}After 0.750 faults/s${dot}Change +0.625 faults/s"
    )) {
        if (!$markdown.Contains($line)) { throw "Missing comparison report text '$line'" }
    }
    if ($markdown.Contains($State)) { throw 'Markdown report exposed the absolute local source path' }

    $sameReadings = Join-Path $State 'same-health.json'
    [IO.File]::Copy($winterFile, $sameReadings)
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-snapshot','--file',$winterFile,'--compare-with',$sameReadings)
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $null = Wait-Until 'identical measurements show an empty filter result' {
        (Find-Element 'No differences in the readings') -and (-not (Find-Element 'Total memory'))
    }
    [IO.File]::Move($selectedPath, $hiddenBaseline)
    try {
        $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-comparison','--file',$archivePath)
        if ($opened.kind -cne 'health-comparison' -or -not $opened.comparison) { throw 'The control receipt did not identify a comparison file' }
        $null = Wait-Until 'the saved comparison reopens with the original baseline absent' {
            (Find-Element 'SSH Health snapshot comparison') -and (Find-Element 'Frozen live reading') -and
                (Find-Element "Available${dot}Before 6.0 MiB${dot}After 8.0 MiB${dot}Change +2.0 MiB")
        }
        Click-HealthSnapshot 'Return to diagnostics overview'
        Click-HealthSnapshot ('Open saved diagnostic' + [char]0x2026)
        $open = Wait-OwnedDialog 'Open saved diagnostic'
        Enter-OpenDialogPath $open $archivePath
        $null = Wait-Until 'open the comparison JSON' { [FixtureDialog]::ClickButton($open, 1) }
        $null = Wait-Until 'the generic picker recognizes the self-contained comparison' {
            (Find-Element 'SSH Health snapshot comparison') -and (Find-Element 'selected-health.json')
        }
        if ((Control @('list')).sessions.Count -ne 0) { throw 'The comparison file opened a terminal session' }
    } finally {
        [IO.File]::Move($hiddenBaseline, $selectedPath)
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
