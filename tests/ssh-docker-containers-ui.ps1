[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-docker.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'docker-trace'
$mode = Join-Path $fixture 'docker-mode'
$release = Join-Path $fixture 'docker-release'
$followTrace = Join-Path $fixture 'live-log-trace'
$followOutput = Join-Path $fixture 'live-log-output'
$dot = ' ' + [char]0xb7 + ' '

function Assert-LiveShell([string]$Marker) {
    $encoded = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("`r`n$Marker`r`n"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$encoded)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$Marker)
}

function Get-ContainerLogDocument {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'ssh-inventory-log')
    $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
    $text = Read-NativeDocumentText $element
    if ($null -ne $text) {
        @{ Element = $element; Text = $text }
    }
}

function Get-ContainerLog {
    (Get-ContainerLogDocument).Text
}

function Get-DockerDetails([string]$Section) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, "docker-details-$Section")
    $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
    if ($element) { $element.Current.Name }
}

function Get-DockerHealthOutput {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'docker-health-check-output')
    $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
    Read-NativeDocumentText $element
}

function Get-SelectedHealthRun {
    $selector = Find-Element 'Health check run' ([System.Windows.Automation.ControlType]::ComboBox)
    if ($selector) {
        $selection = $selector.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern)
        $items = @($selection.Current.GetSelection())
        if ($items.Count) { $items[0].Current.Name }
    }
}

function Has-BothStreams {
    $text = Get-ContainerLog
    if (!$text) { return $false }
    $first = $text.IndexOf('first docker stdout')
    $middle = $text.IndexOf('middle docker stderr')
    $last = $text.IndexOf('last docker stdout')
    return $first -ge 0 -and $middle -gt $first -and $last -gt $middle
}

function Get-UsageRequests {
    Read-LiveLogTrace $trace | Where-Object { $_ -like '*docker container stats *' }
}

function Test-UsageCapture([int]$LocalPane) {
    $rankingMode = Join-Path $fixture 'docker-ranking-mode'
    $rankingTrace = Join-Path $fixture 'docker-ranking-trace'
    $before = Join-Path $State 'docker-cli-before.json'
    $after = Join-Path $State 'docker-cli-after.json'
    $command = @('ssh-docker-usage-snapshot', '--pane', "$remote",
        '--compose-project', 'edge-prod', '--filter', 'WEB', '--sort', 'memory')
    $id = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
    $peer = ('a' * 63) + '2'
    [IO.File]::WriteAllText($rankingMode, 'unavailable')
    try {
        $inline = Control $command
        $snapshot = $inline.snapshot
        if ($inline.pane -ne $remote -or $inline.connection_generation -lt 1 -or
            $snapshot.kind -cne 'w11term-docker-usage' -or $snapshot.schema_version -ne 1 -or
            $snapshot.stale -or $snapshot.sort -cne 'memory_used' -or
            $snapshot.scope.compose_project -cne 'edge-prod' -or $snapshot.scope.filter -cne 'WEB' -or
            $snapshot.sampled_at -notmatch '[-+]\d{2}:\d{2}$' -or
            $snapshot.reported_containers -ne 1 -or $snapshot.containers.Count -ne 2 -or
            $snapshot.containers[0].id -cne $id -or $snapshot.containers[1].id -cne $peer -or
            $null -ne $snapshot.containers[1].usage) {
            throw 'Inline Docker capture lost its scope, exact IDs, missing reading, or client time zone'
        }
        $request = $command + @('--connection-generation', "$($inline.connection_generation)")
        [IO.File]::WriteAllText($rankingMode, 'ok')
        $saved = Control ($request + @('--output-file', $before))
        if ($saved.snapshot_path -cne $before -or $saved.connection_generation -ne $inline.connection_generation) {
            throw 'The Docker snapshot receipt lost the pinned generation or destination'
        }
        $original = [IO.File]::ReadAllText($before)
        $savedSnapshot = $original | ConvertFrom-Json
        if ($savedSnapshot.containers[0].id -cne $peer -or $savedSnapshot.containers[1].id -cne $id -or
            $savedSnapshot.containers[1].usage.memory_used_bytes -ne 32MB) {
            throw 'The saved Docker snapshot did not use the requested memory ranking'
        }
        $beforeRejected = @(Read-LiveLogTrace $rankingTrace).Count
        $collision = & $Cli --pid $app.Id @request --output-file $before | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $collision.ok -or [IO.File]::ReadAllText($before) -cne $original -or
            @(Read-LiveLogTrace $rankingTrace).Count -ne $beforeRejected) {
            throw 'An existing snapshot destination was overwritten or started a remote stats read'
        }
        $wrongGeneration = $inline.connection_generation + 1
        $stale = & $Cli --pid $app.Id @command --connection-generation $wrongGeneration | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $stale.ok -or @(Read-LiveLogTrace $rankingTrace).Count -ne $beforeRejected) {
            throw 'The Docker capture accepted a different SSH connection generation'
        }
        [IO.File]::WriteAllText($rankingMode, 'live')
        $null = Control ($request + @('--output-file', $after))
        $check = & $Cli check-docker-usage $before $after --max-memory-increase-bytes 0 | ConvertFrom-Json
        if ($LASTEXITCODE -ne 2 -or $check.outcome -cne 'exceeded' -or
            $check.checks[0].largest_increase.container_id -cne $id -or
            $check.checks[0].largest_increase.increase -ne 32MB) {
            throw 'The offline Docker check could not measure the change in the two CLI captures'
        }
        if (!(Sessions | Where-Object { $_.id -eq $LocalPane -and $_.active })) {
            throw 'The background Docker capture changed the active PowerShell pane'
        }
        Assert-LiveShell 'shell-after-background-docker-capture/'
    } finally {
        [IO.File]::Delete($rankingMode)
    }
}

function Test-UsageRecording([int]$LocalPane) {
    $rankingMode = Join-Path $fixture 'docker-ranking-mode'
    $rankingTrace = Join-Path $fixture 'docker-ranking-trace'
    $recording = Join-Path $State 'docker-recording.json'
    $replyPath = Join-Path $State 'docker-recording-reply.json'
    $id = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
    $previous = @(Read-LiveLogTrace $rankingTrace).Count
    [IO.File]::WriteAllText($rankingMode, 'ok')
    $start = @{
        FilePath = $Cli; RedirectStandardOutput = $replyPath; PassThru = $true; WindowStyle = 'Hidden'
        ArgumentList = @('--pid', "$($app.Id)", 'ssh-docker-usage-record', '--pane', "$remote",
            '--seconds', '10', '--compose-project', 'edge-prod', '--output-file', ('"' + $recording + '"'))
    }
    $process = Start-Process @start
    try {
        $null = $process.Handle
        $null = Wait-Until 'the Docker recording reads its initial sample' {
            $requests = @(Read-LiveLogTrace $rankingTrace)
            $requests.Count -gt $previous -and $requests[$previous] -like '* ok *'
        }
        [IO.File]::WriteAllText($rankingMode, 'replaced')
        Assert-LiveShell 'shell-during-background-docker-recording/'
        $null = Wait-Until 'the recording reaches the sample with a replaced container ID' {
            $requests = @(Read-LiveLogTrace $rankingTrace)
            $requests.Count -gt ($previous + 1) -and $requests[$previous + 1] -like '* replaced *'
        }
        [IO.File]::WriteAllText($rankingMode, 'live')
        if (!$process.WaitForExit(20000) -or $process.ExitCode -ne 0) {
            throw "The CLI did not finish the Docker recording: $([IO.File]::ReadAllText($replyPath))"
        }
        $receipt = [IO.File]::ReadAllText($replyPath) | ConvertFrom-Json
        if (!$receipt.ok -or $receipt.result.recording_path -cne $recording -or
            $receipt.result.scheduled_samples -ne 3 -or $receipt.result.captured_samples -ne 2) {
            throw 'The recording reply lost the output path or timed sample coverage'
        }
        $summary = & $Cli summarize-docker-usage-recording $recording | ConvertFrom-Json
        $row = $summary.containers | Where-Object id -ceq $id
        $memory = $row.metrics | Where-Object metric -ceq 'memory_used'
        if ($LASTEXITCODE -ne 0 -or $summary.scheduled_samples -ne 3 -or $summary.captured_samples -ne 2 -or
            $summary.gaps.Count -ne 1 -or $summary.gaps[0].offset_seconds -ne 5 -or
            $summary.gaps[0].reason -cne 'capture-failed' -or $row.present_samples -ne 2 -or
            $memory.measured_samples -ne 2 -or $memory.peak.offset_seconds -ne 10 -or $memory.peak.value -ne 64MB) {
            throw 'The offline summary did not retain the failed slot and peak of the timed recording'
        }
        $before = Join-Path $State 'docker-recording-start.json'
        $after = Join-Path $State 'docker-recording-end.json'
        $null = & $Cli extract-docker-usage-sample $recording --at-seconds 0 --output-file $before
        if ($LASTEXITCODE -ne 0) { throw 'Could not extract the first Docker sample' }
        $null = & $Cli extract-docker-usage-sample $recording --at-seconds 10 --output-file $after
        if ($LASTEXITCODE -ne 0) { throw 'Could not extract the final Docker sample' }
        $verdict = & $Cli check-docker-usage $before $after --max-memory-increase-bytes 0 | ConvertFrom-Json
        if ($LASTEXITCODE -ne 2 -or $verdict.checks[0].largest_increase.increase -ne 32MB) {
            throw 'The extracted snapshots did not support the existing Docker budget check'
        }
        if (!(Sessions | Where-Object { $_.id -eq $LocalPane -and $_.active })) {
            throw 'The timed recording changed the active PowerShell pane'
        }
    } finally {
        if (!$process.HasExited) { $process.Kill(); $process.WaitForExit() }
        $process.Dispose()
        [IO.File]::Delete($rankingMode)
    }
}

function Test-UsageRepeat([int]$LocalPane) {
    $rankingMode = Join-Path $fixture 'docker-ranking-mode'
    $rankingTrace = Join-Path $fixture 'docker-ranking-trace'
    $baseline = Join-Path $State 'docker-repeat-baseline.json'
    $archive = Join-Path $State 'docker-repeat-comparison.json'
    $id = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
    $ssh = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'
    $endpoint = @{ host = $ssh.host; user = $ssh.user; port = $ssh.port }
    $scope = @{ compose_project = 'edge-prod'; compose_service = 'gateway'; filter = 'WEB' }
    $started = [DateTimeOffset]::Parse('2026-01-01T00:00:00Z')
    $samples = @(for ($i = 0; $i -lt 2; $i++) {
        $offset = 5 * $i
        @{
            offset_seconds = $offset; status = 'captured'; sampled_at = $started.AddSeconds($offset).ToString('o')
            containers = @(@{
                id = $id; name = 'web'; usage = @{
                    cpu_basis_points = @(7000, 8000)[$i]; memory_used_bytes = 32MB; memory_limit_basis_points = 5000
                    memory_display = '32MiB / 64MiB'; network_display = '--'; block_io_display = '--'; tasks = 7
                }
            })
        }
    })
    $recording = @{
        kind = 'w11term-docker-usage-recording'; schema_version = 1
        endpoint = $endpoint; scope = $scope; sort = 'memory_used'; started_at = $started.ToString('o')
        duration_seconds = 5; interval_seconds = 5; samples = $samples
    }
    [IO.File]::WriteAllText($baseline, ($recording | ConvertTo-Json -Depth 8))
    $wrongBaseline = Join-Path $State 'docker-repeat-wrong-endpoint.json'
    $recording.endpoint = @{ host = $ssh.host; user = 'other-recorded-user'; port = $ssh.port }
    [IO.File]::WriteAllText($wrongBaseline, ($recording | ConvertTo-Json -Depth 8))

    $connection = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','3')
    $generation = $connection.connection_generation
    $verb = 'ssh-check-docker-usage-repeat'
    $options = @('--pane', "$remote", '--max-cpu-increase-pp', '125.00')
    $oldNativePreference = $PSNativeCommandUseErrorActionPreference
    try {
        $PSNativeCommandUseErrorActionPreference = $false
        $priorCount = @(Read-LiveLogTrace $rankingTrace).Count
        [IO.File]::WriteAllText($rankingMode, 'ok')
        $reply = & $Cli --pid $app.Id $verb $baseline @options --connection-generation "$generation" --output-file $archive | ConvertFrom-Json
        $result = $reply.result
        if ($LASTEXITCODE -ne 2 -or !$reply.ok -or $result.outcome -cne 'exceeded' -or
            $result.pane -ne $remote -or $result.connection_generation -ne $generation -or $result.path -cne $archive -or
            $result.endpoint.host -cne $endpoint.host -or $result.endpoint.user -cne $endpoint.user -or
            $result.endpoint.port -ne $endpoint.port -or $result.scope.compose_project -cne $scope.compose_project -or
            $result.scope.compose_service -cne $scope.compose_service -or $result.scope.filter -cne $scope.filter -or
            $result.sort -cne 'memory_used' -or $result.duration_seconds -ne 5 -or
            $result.scheduled_samples -ne 2 -or $result.captured_samples -ne 2 -or
            $result.budgets.Count -ne 1 -or $result.budgets[0].metric -cne 'cpu' -or $result.budgets[0].maximum -ne 12500) {
            throw "The Docker repeat did not preserve the verified target, baseline settings, and breach: $($reply | ConvertTo-Json -Compress -Depth 8)"
        }
        $requests = @(Read-LiveLogTrace $rankingTrace | Select-Object -Skip $priorCount)
        if ($requests.Count -ne 2 -or @($requests | Where-Object { $_.Split(' ', 2)[1] -cne "ok $id" }).Count -ne 0) {
            throw "The repeat should make two scoped usage reads for $id. Actual reads: $($requests -join ' | ')"
        }

        $original = [IO.File]::ReadAllText($archive)
        $bundle = $original | ConvertFrom-Json
        if ($bundle.kind -cne 'w11term-docker-usage-recording-comparison-archive' -or
            $bundle.gate.outcome -cne 'exceeded' -or $bundle.gate.budgets.Count -ne 1 -or
            $bundle.gate.budgets[0].metric -cne 'cpu' -or $bundle.gate.budgets[0].maximum -ne 12500 -or
            $bundle.before.name -cne [IO.Path]::GetFileName($baseline)) {
            throw 'The repeat archive did not embed the baseline and applied budget'
        }
        $recordings = @($bundle.before.report, $bundle.after.report)
        $cpu = @(@(7000, 8000), @(21875, 21875))
        for ($side = 0; $side -lt 2; $side++) {
            $saved = $recordings[$side]
            if ($saved.scope.compose_project -cne $scope.compose_project -or
                $saved.scope.compose_service -cne $scope.compose_service -or $saved.scope.filter -cne $scope.filter -or
                $saved.sort -cne 'memory_used' -or $saved.duration_seconds -ne 5 -or
                $saved.interval_seconds -ne 5 -or $saved.samples.Count -ne 2) {
                throw 'An embedded Docker recording lost its original scope, sort, or schedule'
            }
            for ($slot = 0; $slot -lt 2; $slot++) {
                $sample = $saved.samples[$slot]
                if ($sample.offset_seconds -ne (5 * $slot) -or $sample.status -cne 'captured' -or
                    $sample.containers.Count -ne 1 -or $sample.containers[0].id -cne $id -or
                    $sample.containers[0].usage.cpu_basis_points -ne $cpu[$side][$slot]) {
                    throw 'An embedded Docker recording lost its exact measured samples'
                }
            }
        }

        $inventoryBeforeRejection = [IO.File]::ReadAllText($trace)
        $missing = Join-Path $State 'docker-repeat-rejected.json'
        $rejections = @(
            @{ Case = 'a different endpoint'; Baseline = $wrongBaseline; Generation = $generation; Output = $missing },
            @{ Case = 'a stale generation'; Baseline = $baseline; Generation = $generation + 1; Output = $missing },
            @{ Case = 'an existing archive'; Baseline = $baseline; Generation = $generation; Output = $archive }
        )
        foreach ($rejection in $rejections) {
            $rejected = & $Cli --pid $app.Id $verb $rejection.Baseline @options --connection-generation "$($rejection.Generation)" --output-file $rejection.Output | ConvertFrom-Json
            if ($LASTEXITCODE -ne 1 -or $rejected.ok -or [IO.File]::Exists($missing) -or
                @(Read-LiveLogTrace $rankingTrace).Count -ne ($priorCount + 2) -or
                [IO.File]::ReadAllText($trace) -cne $inventoryBeforeRejection -or [IO.File]::ReadAllText($archive) -cne $original) {
                throw "Rejecting $($rejection.Case) did not stop before reads or archive changes"
            }
        }

        [IO.File]::Move($baseline, "$baseline.moved")
        $replay = & $Cli check-docker-usage-recordings $archive | ConvertFrom-Json
        $cpuCheck = $replay.checks[0]
        $row = $cpuCheck.containers[0]
        if ($LASTEXITCODE -ne 2 -or $replay.outcome -cne 'exceeded' -or !$replay.comparison.scope_matches -or
            !$replay.comparison.schedule_matches -or $replay.comparison.sort -cne 'memory_used' -or
            $replay.checks.Count -ne 1 -or $cpuCheck.metric -cne 'cpu' -or $cpuCheck.maximum -ne 12500 -or
            $cpuCheck.containers.Count -ne 1 -or $row.before_id -cne $id -or $row.after_id -cne $id -or
            $row.outcome -cne 'exceeded' -or $row.observed_increase -ne 13875) {
            throw 'The offline check did not replay the stored repeat budget after moving the baseline'
        }
        $override = & $Cli check-docker-usage-recordings $archive --max-cpu-increase-pp 150 | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or $override.outcome -cne 'passed' -or
            $override.checks[0].maximum -ne 15000 -or $override.checks[0].containers[0].observed_increase -ne 13875) {
            throw 'The explicit offline limit did not override the stored budget for the same evidence'
        }
        if (!(Sessions | Where-Object { $_.id -eq $LocalPane -and $_.active })) {
            throw 'Repeating the Docker baseline changed the active PowerShell pane'
        }
        Assert-LiveShell 'shell-after-background-docker-repeat/'
        $archive
    } finally {
        $PSNativeCommandUseErrorActionPreference = $oldNativePreference
        [IO.File]::Delete($rankingMode)
    }
}

function Test-NativeUsageRecording {
    $rankingMode = Join-Path $fixture 'docker-ranking-mode'
    $rankingTrace = Join-Path $fixture 'docker-ranking-trace'
    $healthTrace = Join-Path $fixture 'health-trace'
    $priorMode = [IO.File]::ReadAllText($rankingMode)
    $id = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
    $previous = @(Read-LiveLogTrace $rankingTrace).Count
    try {
        Select-NativeComboItem 'Sort Docker usage' 'Memory used' -Close
        [IO.File]::WriteAllText($rankingMode, 'hold')
        Invoke-NativeMenuAction 'Record Docker usage' 'Record for 30 seconds'
        $held = Wait-Until 'the recording opens a tools channel for only the matching container' {
            $requests = @(Read-LiveLogTrace $rankingTrace)
            if ($requests.Count -gt $previous -and $requests[$previous] -like "* hold $id") {
                $requests[$previous].Split(' ')[0]
            }
        }
        Assert-LiveShell 'shell-during-native-docker-recording/'
        Click-Docker 'Cancel Docker usage recording'
        $null = Wait-Until 'cancel drops the tools channel and releases the recording slot' {
            (Read-LiveLogTrace $healthTrace | Where-Object { $_ -ceq "close $held" }) -and
                (Find-Element 'Docker usage recording canceled') -and
                !(Find-Element 'Inspect Docker usage recording' $button)
        }

        [IO.File]::WriteAllText($rankingMode, 'ok')
        $previous = @(Read-LiveLogTrace $rankingTrace).Count
        Invoke-NativeMenuAction 'Record Docker usage' 'Record for 5 seconds'
        $null = Wait-Until 'the restarted recording takes its first scoped sample' {
            $requests = @(Read-LiveLogTrace $rankingTrace)
            $requests.Count -gt $previous -and $requests[$previous] -like "* ok $id"
        }
        [IO.File]::WriteAllText($rankingMode, 'live')
        $null = Wait-Until 'the timed recording is complete with both samples' {
            (Find-Element 'Docker usage recording ready') -and
                (Find-Element '2 of 2 Docker samples captured')
        }
        Click-Docker 'Inspect Docker usage recording'
        $null = Wait-Until 'the captured recording opens without saving' {
            (Find-Element 'Captured in SSH Health') -and (Find-Element '2 of 2 samples captured') -and
                (Find-Element 'Capture filter') -and (Find-Element 'gateway') -and !(Find-Element 'web-shadow')
        }
        Set-NativeExpansion 'Docker peak budgets' $true
        $cpuLimit = Wait-Until 'CPU limit on the in-memory recording' {
            Find-Element 'Max CPU (%)' ([System.Windows.Automation.ControlType]::Edit)
        }
        $cpuLimit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('218.75')
        $null = Wait-Until 'the complete recording passes at its exact peak limit' {
            (Find-Element 'Docker budgets passed') -and
                (Find-Element "CPU${dot}Passed${dot}Limit 218.75%")
        }
        Set-NativeExpansion 'Docker peak budgets' $false
        Click-Docker 'Set baseline'
        Select-NativeComboItem 'Docker recording sample' "+5 s${dot}Captured" -Close
        Click-Docker 'Compare with baseline'
        $null = Wait-Until 'the live capture can compare its two samples in memory' {
            (Find-Element 'Docker usage snapshot comparison') -and
                (Find-Element 'Docker usage recording (+0 s)') -and
                (Find-Element 'Docker usage recording (+5 s)')
        }
        Click-Docker 'Back to recording'
        $filter = Wait-Until 'the recording filter is restored' { Find-Element 'Filter recording containers' }
        $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('web')
        Test-RecordingSampleLogs 'web' $id
        Test-RecordingSampleEvents 'web' $id
        $null = Wait-Until 'returning from events restores the selected recording and review state' {
            $filter = Find-Element 'Filter recording containers'
            $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'web' -and
                (Find-Element "Baseline${dot}+0 s") -and (Find-Element "CPU 128.50%${dot}Memory 64MiB / 128MiB (50.00%)")
        }
        Click-Docker ('Save Docker usage recording' + [char]0x2026)
        $dialog = Wait-OwnedDialog 'Save Docker usage recording'
        $path = Join-Path $State 'docker-native-usage-recording.json'
        $null = Wait-Until 'enter the recording output filename' {
            [FixtureDialog]::SetCommonDialogFilename($dialog, $path) -or
                [FixtureDialog]::SetTimestampedFilename($dialog, $path, 'docker-usage-recording.json')
        }
        $null = Wait-Until 'confirm the recording save' { [FixtureDialog]::ClickButton($dialog, 1) }
        $null = Wait-Until 'the recording is written' { [IO.File]::Exists($path) }
        $saved = [IO.File]::ReadAllText($path) | ConvertFrom-Json
        if ($saved.kind -cne 'w11term-docker-usage-recording' -or
            $saved.sort -cne 'memory_used' -or $saved.duration_seconds -ne 5 -or
            $saved.scope.compose_project -cne 'edge-prod' -or $saved.scope.filter -cne 'gateway' -or
            $saved.samples.Count -ne 2 -or $saved.samples[0].offset_seconds -ne 0 -or
            $saved.samples[1].offset_seconds -ne 5 -or
            @($saved.samples | Where-Object { $_.status -cne 'captured' -or
                $_.containers.Count -ne 1 -or $_.containers[0].id -cne $id }).Count -ne 0 -or
            $saved.samples[0].containers[0].usage.cpu_basis_points -ne 21875 -or
            $saved.samples[1].containers[0].usage.cpu_basis_points -ne 12850) {
            throw 'The saved recording lost its original scope, schedule, or readings'
        }
        Click-Docker 'Return to SSH Health'
        $null = Wait-Until 'returning to Health restores the live Docker ranking and completed recording' {
            (Find-Element 'Record Docker usage' $button) -and (Find-Element 'Docker usage recording ready') -and
                (Find-Element 'Sort Docker usage') -and !(Find-Element 'web-shadow')
        }
        Click-Docker 'Dismiss Docker usage recording'
    } finally {
        [IO.File]::WriteAllText($rankingMode, $priorMode)
    }
}

function Get-RecordingSampleTime {
    $samplePrefix = "Sampled${dot}"
    $stamp = Wait-Until 'the recording displays the actual sample time' {
        Get-NativeTextLabels | Where-Object { $_.StartsWith($samplePrefix, [StringComparison]::Ordinal) } |
            Select-Object -First 1
    }
    $culture = [Globalization.CultureInfo]::InvariantCulture
    @{
        Label = $stamp
        Time = [DateTimeOffset]::ParseExact($stamp.Substring($samplePrefix.Length), 'yyyy-MM-dd HH:mm:ss zzz', $culture)
    }
}

function Test-RecordingSampleLogs([string]$Name, [string]$Id, [int]$LocalPane = 0) {
    $sample = Get-RecordingSampleTime
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $at = $sample.Time.ToUniversalTime()
    $since = $at.AddSeconds(-150).ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", $culture)
    $until = $at.AddSeconds(149).ToString("yyyy-MM-dd'T'HH:mm:ss'.999999999Z'", $culture)
    $range = "--since=$since --until=$until"
    $logTrace = Join-Path $fixture 'log-history-trace'
    $logMode = Join-Path $fixture 'log-history-mode'
    $stamp = $at.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", $culture)
    [IO.File]::WriteAllLines((Join-Path $fixture 'log-history-command-windows'), [string[]]@('', $range, "$stamp recorded sample on stderr"))
    [IO.File]::WriteAllText($logTrace, '')
    [IO.File]::WriteAllText($logMode, 'command-window')
    try {
        Click-Docker "Logs around sample for $Name"
        $null = Wait-Until 'selected sample logs load from the captured full container ID' {
            (Get-ContainerLog) -like '*recorded sample on stderr*' -and (Find-Element 'Showing line 1')
        }
        $expected = "LC_ALL=C docker container logs --timestamps $range -- $Id"
        $requests = @(Read-LiveLogTrace $logTrace | ForEach-Object { $_.Split(' ', 2)[1] })
        if ($requests.Count -ne 1 -or $requests[0] -cne $expected) {
            throw "Expected the recorded sample to open '$expected'. Actual requests: $($requests -join ' | ')"
        }
        if ($LocalPane -and !(Sessions | Where-Object { $_.id -eq $LocalPane -and $_.active })) {
            throw 'Opening logs from a recorded sample changed the active PowerShell pane'
        }
        Assert-LiveShell "shell-during-recorded-docker-logs-$([Guid]::NewGuid().ToString('N'))/"
        Click-Docker 'Back to Docker recording'
        $null = Wait-Until 'Back returns to the exact captured sample' { Find-Element $sample.Label }
    } finally {
        [IO.File]::Delete($logMode)
    }
}

function Test-RecordingSampleEvents([string]$Name, [string]$Id, [int]$LocalPane = 0) {
    $sample = Get-RecordingSampleTime
    $actual = $sample.Time.ToUnixTimeSeconds()
    $since = $actual - 150
    $through = $actual + 149
    $rangeTrace = Join-Path $fixture 'docker-events-range-trace'
    $rangeRelease = Join-Path $fixture 'docker-events-range-release'
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $timeFormat = 'yyyy-MM-dd HH:mm:ss zzz'
    $started = [DateTimeOffset]::FromUnixTimeSeconds($since).ToLocalTime().ToString($timeFormat, $culture)
    $destroyed = $sample.Time.ToLocalTime().ToString($timeFormat, $culture)
    $entries = @(
        @{ action = 'outside-before'; time = $since - 1 },
        @{ action = 'start'; time = $since },
        @{ action = 'destroy'; time = $actual },
        @{ action = 'outside-after'; time = $through + 1 }
    )
    $lines = foreach ($entry in $entries) {
        $entry.id = $Id
        $entry.kind = 'container'
        $entry.time_nano = 0
        $entry | ConvertTo-Json -Compress
    }
    [IO.File]::WriteAllLines((Join-Path $fixture 'docker-events-range'), [string[]]$lines)
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-events-range-window'), "$since $through")
    [IO.File]::WriteAllText($rangeTrace, '')
    [IO.File]::Delete($rangeRelease)
    try {
        Click-Docker "Events around sample for $Name"
        $null = Wait-Until 'the matching container event query uses the recorded sample bounds' {
            (Find-Element 'Back to Docker recording' $button) -and (Read-LiveLogTrace $rangeTrace)
        }
        Assert-LiveShell "shell-during-recorded-docker-events-$([Guid]::NewGuid().ToString('N'))/"
        [IO.File]::WriteAllText($rangeRelease, '')
        $null = Wait-Until 'the retained events preserve local time and the precise sample window' {
            $events = Get-DockerEventHistory
            $events -and $events.Contains("$started${dot}start") -and $events.Contains("$destroyed${dot}destroy") -and
                $events.IndexOf("$destroyed${dot}destroy") -lt $events.IndexOf("$started${dot}start") -and
                !$events.Contains('outside-before') -and !$events.Contains('outside-after')
        }
        $requests = @(Read-LiveLogTrace $rangeTrace | ForEach-Object { $_.Split(' ', 2)[1] })
        if ($requests.Count -ne 1 -or $requests[0] -cne "$since $through $Id") {
            throw "Expected one event query for '$since $through $Id'. Actual requests: $($requests -join ' | ')"
        }
        if ($LocalPane -and !(Sessions | Where-Object { $_.id -eq $LocalPane -and $_.active })) {
            throw 'Opening events from a recorded sample changed the active PowerShell pane'
        }
        Click-Docker 'Back to Docker recording'
        $null = Wait-Until 'Back restores the sample used to query events' { Find-Element $sample.Label }
    } finally {
        [IO.File]::WriteAllText($rangeRelease, '')
    }
}

function Test-BackgroundRecordingSampleTools([int]$LocalPane) {
    $path = Join-Path $State 'docker-recording.json'
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $id = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','docker-usage-recording','--file',$path)
    Select-NativeComboItem 'Docker recording sample' "+5 s${dot}Capture failed" -Close
    $null = Wait-Until 'a gap stays offline even with an eligible SSH pane' {
        (Find-Element "+5 s${dot}Capture failed") -and !(Find-Element 'Logs around sample for web' $button) -and
            !(Find-Element 'Events around sample for web' $button)
    }
    Select-NativeComboItem 'Docker recording sample' "+10 s${dot}Captured" -Close
    Test-RecordingSampleLogs 'web' $id $LocalPane
    Test-RecordingSampleEvents 'web' $id $LocalPane
    Click-Docker 'Close saved Docker usage'
}

function Assert-RecordingEvidenceRequests([string]$Trace, [string[]]$Expected) {
    $requests = @(Read-LiveLogTrace $Trace)
    $commands = @($requests | ForEach-Object { $_.Split(' ', 2)[1] } | Sort-Object)
    $newline = [Environment]::NewLine
    if ($requests.Count -ne $Expected.Count -or ($commands -join $newline) -cne (($Expected | Sort-Object) -join $newline)) {
        throw "The comparison issued unexpected requests in '$Trace': $($requests -join ' | ')"
    }
    $shellChannels = [IO.File]::ReadAllLines((Join-Path $fixture 'pty-trace'))
    foreach ($request in $requests) {
        if ($shellChannels -ccontains $request.Split(' ', 2)[0]) {
            throw "The paired Docker capture used a shell channel: $request"
        }
    }
}

function Assert-PeakEvidenceCommandFails([string]$Case, [string[]]$Command) {
    $previousNativePreference = $PSNativeCommandUseErrorActionPreference
    try {
        $PSNativeCommandUseErrorActionPreference = $false
        $reply = & $Cli --pid $app.Id @Command 2>&1
        if ($LASTEXITCODE -ne 1) {
            throw "Expected peak evidence command to reject $Case with exit 1. Reply: $($reply -join ' ')"
        }
    } finally {
        $PSNativeCommandUseErrorActionPreference = $previousNativePreference
    }
}

function Test-DetachedPeakEvidence([int]$LocalPane, [string[]]$Paths, [string[]]$Ids,
        [DateTimeOffset[]]$Times, [hashtable]$Expected) {
    $verb = 'compare-ssh-docker-peak-evidence'
    $connection = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','3')
    $generation = $connection.connection_generation
    $endpoint = ([IO.File]::ReadAllText($Paths[0]) | ConvertFrom-Json).endpoint
    $target = @('--pane', "$remote", '--before-id', $Ids[0], '--max-cpu-increase-pp', '34.99')
    $pair = @($verb) + $Paths + $target + @('--after-id', $Ids[1])
    $pin = @('--connection-generation', "$generation")
    $inputArchive = Join-Path $State 'docker-cli-recording-comparison.json'
    $null = & $Cli compare-docker-usage-recordings $Paths[0] $Paths[1] --filter 'excluded-by-archive-view' --archive --output-file $inputArchive
    if ($LASTEXITCODE -ne 0 -or ![IO.File]::Exists($inputArchive)) {
        throw 'The offline CLI did not save the fixture recording comparison archive'
    }
    $archivedInput = @($verb, $inputArchive) + $target + @('--after-id', $Ids[1])
    $logMode = Join-Path $fixture 'log-history-mode'
    $eventTrace = Join-Path $fixture 'docker-events-paired-trace'
    $eventWindows = Join-Path $fixture 'docker-events-paired-windows'
    $offsets = @(5, 0)
    $captures = @(
        @{ Kind = 'logs'; Input = $pair + $pin; Trace = (Join-Path $fixture 'log-history-trace'); Requests = $Expected.Logs },
        @{ Kind = 'events'; Input = $archivedInput; Trace = $eventTrace; Requests = $Expected.Events }
    )
    foreach ($capture in $captures) {
        if ($capture.Kind -eq 'events') { [IO.File]::Delete($logMode) }
        $destination = Join-Path $State "docker-cli-peak-$($capture.Kind).w11log"
        $saved = Control ($capture.Input + @("--$($capture.Kind)", '--output-file', $destination))
        if ($saved.pane -ne $remote -or $saved.connection_generation -ne $generation -or
            $saved.endpoint.host -cne $endpoint.host -or $saved.endpoint.user -cne $endpoint.user -or
            $saved.endpoint.port -ne $endpoint.port -or $saved.source -cne $capture.Kind -or $saved.metric -cne 'cpu' -or
            $saved.path -cne $destination -or ![IO.File]::Exists($destination) -or
            $saved.verdict.outcome -cne 'exceeded' -or $saved.verdict.maximum -ne 3499 -or
            $saved.verdict.observed_increase -ne 3500) {
            throw "The detached peak receipt lost its verified target, output, or budget: $($saved | ConvertTo-Json -Compress -Depth 8)"
        }
        $samples = @($saved.before, $saved.after)
        for ($i = 0; $i -lt 2; $i++) {
            $sample = $samples[$i]
            $seconds = $Times[$i].ToUnixTimeSeconds()
            if ($sample.container_id -cne $Ids[$i] -or [DateTimeOffset]$sample.sampled_at -ne $Times[$i] -or
                $sample.offset_seconds -ne $offsets[$i] -or $sample.range.from -ne ($seconds - 150) -or
                $sample.range.before -ne ($seconds + 150)) {
                throw "The detached peak receipt lost the precise sample and range: $($sample | ConvertTo-Json -Compress -Depth 5)"
            }
        }
        Assert-RecordingEvidenceRequests $capture.Trace $capture.Requests
    }
    $eventReceipt = $saved
    $originalBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($eventReceipt.path))
    [IO.File]::WriteAllText($eventTrace, '')
    $missing = Join-Path $State 'docker-cli-rejected.w11log'
    $output = @('--events', '--output-file', $missing)
    $wrongEndpointPaths = @(for ($i = 0; $i -lt 2; $i++) {
        $document = [IO.File]::ReadAllText($Paths[$i]) | ConvertFrom-Json
        $document.endpoint.user = 'other-recorded-user'
        $path = Join-Path $State "docker-cli-wrong-endpoint-$i.json"
        [IO.File]::WriteAllText($path, ($document | ConvertTo-Json -Depth 8))
        $path
    })
    Assert-PeakEvidenceCommandFails 'a different recording endpoint' `
        (@($verb) + $wrongEndpointPaths + $target + @('--after-id', $Ids[1]) + $pin + $output)
    Assert-PeakEvidenceCommandFails 'a stale SSH generation' `
        ($pair + @('--connection-generation', "$($generation + 1)") + $output)
    Assert-PeakEvidenceCommandFails 'an unpaired full container ID' `
        (@($verb) + $Paths + $target + @('--after-id', ('b' * 64)) + $pin + $output)
    Assert-PeakEvidenceCommandFails 'an existing destination' `
        ($pair + $pin + @('--events', '--output-file', $eventReceipt.path))
    if ((Read-LiveLogTrace $eventTrace) -or [IO.File]::Exists($missing) -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($eventReceipt.path)) -cne $originalBytes) {
        throw 'Rejected peak evidence requests contacted Docker or changed an output file'
    }

    [IO.File]::WriteAllLines($eventWindows, [string[]]@($Expected.Events[0]))
    Assert-PeakEvidenceCommandFails 'a failed After event read' ($pair + $pin + $output)
    Assert-RecordingEvidenceRequests $eventTrace $Expected.Events
    if ([IO.File]::Exists($missing)) { throw 'A failed After event read published a partial archive' }
    if (!(Sessions | Where-Object { $_.id -eq $LocalPane -and $_.active })) {
        throw 'Detached Docker peak evidence changed the active PowerShell pane'
    }
    Assert-LiveShell 'shell-after-detached-docker-peak-evidence/'
    $eventReceipt
}

function Test-RecordingEvidenceContext([string[]]$Recordings, [string[]]$Details, [string[]]$Sources,
        [string]$Verdict, [switch]$ReversedVerdict) {
    $labels = @(Get-NativeTextLabels)
    $before = @("Recording${dot}$($Recordings[0])", $Details[0], $Sources[0])
    $after = @("Recording${dot}$($Recordings[1])", $Details[1], $Sources[1])
    if ($ReversedVerdict) {
        $before += "Original verdict side${dot}After"
        $after += "Original verdict side${dot}Before"
    } elseif ($labels -clike "Original verdict side${dot}*") {
        return $false
    }
    $beforeIndices = @($before | ForEach-Object { [Array]::IndexOf($labels, $_) })
    $afterIndices = @($after | ForEach-Object { [Array]::IndexOf($labels, $_) })
    if ($beforeIndices -contains -1 -or $afterIndices -contains -1) { return $false }
    if ($Verdict) {
        $verdictIndex = [Array]::IndexOf($labels, $Verdict)
        if ($verdictIndex -lt 0 -or $verdictIndex -ge ($beforeIndices | Measure-Object -Minimum).Minimum) { return $false }
    } elseif ($labels -clike "Recorded * verdict${dot}*") {
        return $false
    }
    ($beforeIndices | Measure-Object -Maximum).Maximum -lt ($afterIndices | Measure-Object -Minimum).Minimum
}

function Test-RecordingTrendEvidence([int]$LocalPane) {
    $sshProfile = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'
    $endpoint = @{ host = $sshProfile.host; user = $sshProfile.user; port = $sshProfile.port }
    $ids = @([IO.File]::ReadAllText((Join-Path $fixture 'docker-id')), (('a' * 63) + '2'))
    $logSources = @($ids | ForEach-Object { "Docker logs for $_" })
    $eventSources = @($ids | ForEach-Object { "Docker events for $_" })
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    $actual = @(
        [DateTimeOffset]::Parse('2026-01-01T00:07:41.456Z', $invariant),
        [DateTimeOffset]::Parse('2026-07-01T00:07:52.789Z', $invariant)
    )
    $paths = @((Join-Path $State 'docker-trend-before.json'), (Join-Path $State 'docker-trend-after.json'))
    $recordingNames = @($paths | ForEach-Object { [IO.Path]::GetFileName($_) })
    $cpu = @(@(1000, 2500, 1500), @(6000, 4000, $null))
    $starts = @($actual[0].AddSeconds(-11), $actual[1].AddSeconds(-11))
    for ($i = 0; $i -lt 2; $i++) {
        $sampleTimes = @($starts[$i], $actual[$i], $actual[$i].AddSeconds(5))
        $samples = @(for ($slot = 0; $slot -lt $sampleTimes.Count; $slot++) {
            $offset = 5 * $slot
            $reading = $cpu[$i][$slot]
            if ($null -eq $reading) {
                @{ offset_seconds = $offset; status = 'gap'; reason = 'capture-failed' }
            } else {
                @{
                    offset_seconds = $offset; status = 'captured'; sampled_at = $sampleTimes[$slot].ToString('o')
                    containers = @(@{
                        id = $ids[$i]; name = 'paired-web'
                        usage = @{
                            cpu_basis_points = $reading; memory_used_bytes = 64MB; memory_limit_basis_points = 5000
                            memory_display = '64MiB / 128MiB'; network_display = '0B / 0B'
                            block_io_display = '0B / 0B'; tasks = 1
                        }
                    })
                }
            }
        })
        $recording = @{
            kind = 'w11term-docker-usage-recording'; schema_version = 1
            endpoint = $endpoint; scope = @{ filter = '' }; sort = 'cpu'
            started_at = $starts[$i].ToString('o'); duration_seconds = 10; interval_seconds = 5; samples = $samples
        }
        [IO.File]::WriteAllText($paths[$i], ($recording | ConvertTo-Json -Depth 7))
    }
    $beforeOnly = 'before-only docker event'
    $afterOnly = 'after-only docker event'
    $messages = @($beforeOnly, $afterOnly)
    $logWindows = Join-Path $fixture 'log-history-docker-windows'
    $logTrace = Join-Path $fixture 'log-history-trace'
    $logMode = Join-Path $fixture 'log-history-mode'
    $eventWindows = Join-Path $fixture 'docker-events-paired-windows'
    $eventTrace = Join-Path $fixture 'docker-events-paired-trace'
    $setWindows = {
        param([DateTimeOffset[]]$Times)
        $logs = @(for ($i = 0; $i -lt $Times.Count; $i++) {
            $since = $Times[$i].AddSeconds(-150).ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", $invariant)
            $until = $Times[$i].AddSeconds(149).ToString("yyyy-MM-dd'T'HH:mm:ss'.999999999Z'", $invariant)
            "LC_ALL=C docker container logs --timestamps --since=$since --until=$until -- $($ids[$i])"
        })
        $events = @(for ($i = 0; $i -lt $Times.Count; $i++) {
            $seconds = $Times[$i].ToUnixTimeSeconds()
            "$($seconds - 150) $($seconds + 149) $($ids[$i])"
        })
        for ($i = 0; $i -lt $Times.Count; $i++) {
            $stamp = $Times[$i].ToString('o')
            [IO.File]::WriteAllLines((Join-Path $fixture "log-history-docker-$i-stdout"), [string[]]@("$stamp shared docker event"))
            [IO.File]::WriteAllLines((Join-Path $fixture "log-history-docker-$i-stderr"), [string[]]@("$stamp $($messages[$i])"))
            $seconds = $Times[$i].ToUnixTimeSeconds()
            $entries = @(
                @{ action = 'outside-before'; time = $seconds - 151; time_nano = 0 },
                @{ action = 'start'; time = $seconds - 150; time_nano = 0 }
            )
            $entries += @{
                action = @('die', 'restart')[$i]
                time = $seconds; time_nano = $Times[$i].ToUnixTimeMilliseconds() * 1000000
                exit_code = @('137', '')[$i]
            }
            $entries += @{ action = 'outside-after'; time = $seconds + 150; time_nano = 0 }
            $lines = foreach ($entry in $entries) {
                $entry.id = $ids[$i]
                $entry.kind = 'container'
                $entry | ConvertTo-Json -Compress
            }
            [IO.File]::WriteAllLines((Join-Path $fixture "docker-events-paired-$i"), [string[]]$lines)
        }
        [IO.File]::WriteAllLines($logWindows, [string[]]$logs)
        [IO.File]::WriteAllLines($eventWindows, [string[]]$events)
        [IO.File]::WriteAllText($logTrace, '')
        [IO.File]::WriteAllText($eventTrace, '')
        [IO.File]::WriteAllText($logMode, 'docker-windows')
        @{ Logs = $logs; Events = $events }
    }
    try {
        $expected = & $setWindows $actual
        $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
        $receipt = Control @('open-diagnostic','--window',"$windowId",'--kind','docker-usage-recording',
            '--file',$paths[0],'--compare-with',$paths[1])
        if (!$receipt.comparison) { throw 'Control did not open the recording comparison' }
        (Wait-CheckBox 'Match Docker replacements by name' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
        Click-Docker 'Compare trends for paired-web'
        Select-NativeComboItem 'Docker paired trend offset' '+10 s' -Close
        $null = Wait-Until 'a missing After sample disables both paired comparisons' {
            $compareLogs = Find-Element 'Compare logs around samples' $button
            $compareEvents = Find-Element 'Compare events around samples' $button
            (Find-Element "After${dot}Capture failed") -and $compareLogs -and !$compareLogs.Current.IsEnabled -and
                $compareEvents -and !$compareEvents.Current.IsEnabled
        }
        if ((Read-LiveLogTrace $logTrace) -or (Read-LiveLogTrace $eventTrace)) {
            throw 'An unavailable sample started a paired comparison request'
        }
        Select-NativeComboItem 'Docker paired trend offset' '+5 s' -Close
        Select-NativeComboItem 'Docker paired trend metric' 'Memory used' -Close
        $beforeTime = $actual[0].ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
        $afterTime = $actual[1].ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
        $trendDetails = @(
            "Memory used 67108864 B${dot}+5 s${dot}$beforeTime",
            "Memory used 67108864 B${dot}+5 s${dot}$afterTime"
        )
        Click-Docker 'Compare logs around samples'
        $summary = "1 new${dot}1 missing${dot}0 frequency changes${dot}1 unchanged"
        $null = Wait-Until 'the trend log comparison retains both recorded memory samples' {
            (Find-Element 'SSH log comparison') -and (Find-Element $summary) -and
                (Test-RecordingEvidenceContext $recordingNames $trendDetails $logSources)
        }
        Select-NativeComboItem 'Log change category' 'All changes' -Close
        $null = Wait-Until 'exact Before and After Docker messages appear in the comparison' {
            (Find-Element $beforeOnly) -and (Find-Element $afterOnly)
        }
        Assert-RecordingEvidenceRequests $logTrace $expected.Logs
        if (!(Sessions | Where-Object { $_.id -eq $LocalPane -and $_.active })) {
            throw 'Comparing recorded Docker logs changed the active PowerShell pane'
        }
        Assert-LiveShell 'shell-during-recorded-docker-log-comparison/'

        Set-NativeExpansion $beforeOnly $true
        Click-Docker 'Open Before log entry'
        $null = Wait-Until 'Before entry comes from the original container window' {
            $text = Read-DisplayedHealthLog $window
            $text -and $text.Contains($beforeOnly) -and !$text.Contains($afterOnly)
        }
        Click-Docker 'Return to SSH log comparison'
        Set-NativeExpansion $afterOnly $true
        Click-Docker 'Open After log entry'
        $null = Wait-Until 'After entry comes from the replacement container window' {
            $text = Read-DisplayedHealthLog $window
            $text -and $text.Contains($afterOnly) -and !$text.Contains($beforeOnly)
        }
        Click-Docker 'Return to SSH log comparison'
        Click-Docker 'Back to trend comparison'
        $selectionRestored = {
            $metric = Find-Element 'Docker paired trend metric' ([System.Windows.Automation.ControlType]::ComboBox)
            if ($metric) {
                $selected = @($metric.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
                $selected.Count -eq 1 -and $selected[0].Current.Name -ceq 'Memory used' -and
                    (Find-Element "Before sampled${dot}$beforeTime") -and (Find-Element "After sampled${dot}$afterTime")
            }
        }
        $null = Wait-Until 'Back from the logs restores the selected recording offset and metric' $selectionRestored

        [IO.File]::Delete($logMode)
        Click-Docker 'Compare events around samples'
        $null = Wait-Until 'the event comparison retains both recorded memory samples across replacement IDs' {
            (Find-Element 'Docker event comparison') -and (Find-Element $summary) -and
                (Test-RecordingEvidenceContext $recordingNames $trendDetails $eventSources)
        }
        Select-NativeComboItem 'Log change category' 'All changes' -Close
        $die = "die${dot}Exit 137"
        $null = Wait-Until 'the original exit and replacement restart both appear' {
            (Find-Element $die) -and (Find-Element 'restart')
        }
        Assert-RecordingEvidenceRequests $eventTrace $expected.Events
        if (!(Sessions | Where-Object { $_.id -eq $LocalPane -and $_.active })) {
            throw 'Comparing recorded Docker events changed the active PowerShell pane'
        }
        Assert-LiveShell 'shell-during-recorded-docker-event-comparison/'

        Set-NativeExpansion $die $true
        Click-Docker 'Open Before log entry'
        $beforeEventTime = Local-LogTimestamp ($actual[0].ToString('o')) '.456'
        $null = Wait-Until 'the original exit entry keeps its precise Windows-local timestamp' {
            $text = Read-DisplayedHealthLog $window
            $text -and $text.Contains("$beforeEventTime $die") -and !$text.Contains('restart') -and
                !$text.Contains('outside-before') -and !$text.Contains('outside-after')
        }
        Click-Docker 'Return to SSH log comparison'
        Click-Docker 'Back to trend comparison'
        $null = Wait-Until 'Back from the events restores the selected recording offset and metric' $selectionRestored

        Click-Docker 'Back to recording comparison'
        $edit = [System.Windows.Automation.ControlType]::Edit
        $filter = Wait-Until 'the peak comparison filter' { Find-Element 'Filter compared Docker recordings' $edit }
        $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('paired-web')
        Select-NativeComboItem 'Docker recording comparison metric' 'Memory peak change' -Close
        Set-NativeExpansion 'Docker peak increase budgets' $true
        $limit = Wait-Until 'the CPU peak increase budget' { Find-Element 'Max CPU peak increase (pp)' $edit }
        $limit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('34.99')
        $peakAfterLocal = $starts[1].ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
        $verdict = "CPU${dot}Exceeded${dot}Limit 34.99 pp"
        $example = "paired-web${dot}Observed increase 35.00 pp"
        $recordedVerdict = "Recorded CPU verdict${dot}Exceeded${dot}Limit 34.99 pp${dot}Observed increase 35.00 pp"
        $null = Wait-Until 'the CPU verdict names peaks at different offsets across replacements' {
            (Find-Element $verdict) -and (Find-Element $example) -and
                (Find-Element "Before observed peak 25.00%${dot}+5 s${dot}$beforeTime") -and
                (Find-Element "After observed peak 60.00%${dot}+0 s${dot}$peakAfterLocal")
        }
        $peakTimes = @($actual[0], $starts[1])
        $expected = & $setWindows $peakTimes
        $cliEvidence = Test-DetachedPeakEvidence $LocalPane $paths $ids $peakTimes $expected
        $expected = & $setWindows $peakTimes
        $captures = @(
            @{ Kind = 'logs'; Title = 'SSH log comparison'; Trace = $logTrace; Commands = $expected.Logs; Sources = $logSources },
            @{ Kind = 'events'; Title = 'Docker event comparison'; Trace = $eventTrace; Commands = $expected.Events; Sources = $eventSources }
        )
        $peakDetails = @(
            "Observed CPU peak 25.00%${dot}+5 s${dot}$beforeTime",
            "Observed CPU peak 60.00%${dot}+0 s${dot}$peakAfterLocal"
        )
        $swappedEvidence = {
            (Find-Element 'Docker event comparison') -and (Find-Element $summary) -and
                (Test-RecordingEvidenceContext $recordingNames[1,0] $peakDetails[1,0] $eventSources[1,0] `
                    -Verdict $recordedVerdict -ReversedVerdict)
        }
        $archive = Join-Path $State 'docker-peak-events.w11log'
        foreach ($capture in $captures) {
            if ($capture.Kind -eq 'events') { [IO.File]::Delete($logMode) }
            Click-Docker "Compare CPU peak $($capture.Kind)"
            $null = Wait-Until "peak $($capture.Kind) preserve the verdict and its original CPU samples" {
                (Find-Element $capture.Title) -and (Find-Element $summary) -and
                    (Test-RecordingEvidenceContext $recordingNames $peakDetails $capture.Sources -Verdict $recordedVerdict)
            }
            Assert-RecordingEvidenceRequests $capture.Trace $capture.Commands
            if (!(Sessions | Where-Object { $_.id -eq $LocalPane -and $_.active })) {
                throw "Comparing Docker peak $($capture.Kind) changed the active PowerShell pane"
            }
            Assert-LiveShell "shell-during-docker-peak-$($capture.Kind)-comparison/"
            if ($capture.Kind -eq 'events') {
                Click-Docker 'Swap Before and After events'
                $null = Wait-Until 'swapping event cards keeps the recorded outcome, amounts, and original roles' $swappedEvidence
                Invoke-NativeMenuAction 'Export log comparison' ('Save reopenable log comparison' + [char]0x2026)
                $dialog = Wait-OwnedDialog 'Save SSH log comparison'
                $null = Wait-Until 'enter the Docker peak event archive path' {
                    [FixtureDialog]::SetCommonDialogFilename($dialog, $archive) -or
                        [FixtureDialog]::SetTimestampedFilename($dialog, $archive, 'ssh-log-comparison.w11log')
                }
                $null = Wait-Until 'save the Docker peak event archive' { [FixtureDialog]::ClickButton($dialog, 1) }
                $null = Wait-Until 'the Docker peak comparison was archived' { [IO.File]::Exists($archive) }
            }
            Click-Docker 'Back to regression verdict'
            $null = Wait-CheckBox 'Match Docker replacements by name' ([System.Windows.Automation.ToggleState]::On)
            $null = Wait-Until "Back from peak $($capture.Kind) restores the verdict, filter, and comparator metric" {
                $field = Find-Element 'Filter compared Docker recordings' $edit
                $metric = Find-Element 'Docker recording comparison metric' ([System.Windows.Automation.ControlType]::ComboBox)
                $selected = if ($metric) {
                    $metric.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection() |
                        ForEach-Object { $_.Current.Name }
                }
                $field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'paired-web' -and
                    $selected -ceq 'Memory peak change' -and (Find-Element $verdict) -and (Find-Element $example)
            }
        }
        $archiveText = [IO.File]::ReadAllText($archive)
        foreach ($path in $paths) {
            $encodedPath = (ConvertTo-Json -InputObject $path -Compress).Trim('"')
            if ($archiveText.Contains($path) -or $archiveText.Contains($encodedPath)) {
                throw 'The portable comparison exposed a local recording path'
            }
            [IO.File]::Move($path, "$path.moved")
        }
        $offline = & $Cli compare-ssh-logs $cliEvidence.path | ConvertFrom-Json
        $capturedVerdict = $offline.metadata.docker_peak_verdict
        if ($LASTEXITCODE -ne 0 -or $offline.kind -cne 'w11term-ssh-log-comparison' -or
            $capturedVerdict.metric -cne $cliEvidence.metric -or $capturedVerdict.original_before -cne 'before' -or
            $capturedVerdict.verdict.outcome -cne $cliEvidence.verdict.outcome -or
            $capturedVerdict.verdict.maximum -ne $cliEvidence.verdict.maximum -or
            $capturedVerdict.verdict.observed_increase -ne $cliEvidence.verdict.observed_increase -or
            $offline.metadata.before.container_id -cne $ids[0] -or $offline.metadata.after.container_id -cne $ids[1] -or
            $offline.metadata.before.docker_sample.offset_seconds -ne $cliEvidence.before.offset_seconds -or
            $offline.metadata.after.docker_sample.offset_seconds -ne $cliEvidence.after.offset_seconds) {
            throw 'The detached CLI archive lost its paired Docker samples or verdict when read offline'
        }
        $receipt = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log-comparison','--file',$archive)
        if ($receipt.kind -cne 'health-log-comparison' -or !$receipt.comparison) {
            throw 'Control did not reopen the Docker peak comparison archive'
        }
        $null = Wait-Until 'the archive restores the original verdict and reversed cards without the recordings' {
            (& $swappedEvidence) -and !(Find-Element 'Back to regression verdict' $button)
        }
        Assert-RecordingEvidenceRequests $logTrace $expected.Logs
        Assert-RecordingEvidenceRequests $eventTrace $expected.Events
        if (!(Sessions | Where-Object { $_.id -eq $LocalPane -and $_.active })) {
            throw 'Reopening the Docker peak comparison archive changed the active PowerShell pane'
        }
    } finally {
        [IO.File]::Delete($eventWindows)
        [IO.File]::Delete($logMode)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'SSH Health')
    Click-Docker 'Docker containers'
    $null = Wait-Until 'Docker inventory is waiting for the peer' {
        Read-LiveLogTrace $trace | Where-Object { $_ -like '*docker container ls *' } | Select-Object -First 1
    }
    Assert-LiveShell 'shell-before-docker-list/'
    [IO.File]::WriteAllText($mode, 'ok')
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'running and stopped containers are both listed' {
        (Find-Element '5 of 5 containers') -and (Find-Element 'Logs for web-shadow' $button) -and
            (Find-Element 'Logs for plain' $button)
    }
    $field = Wait-Until 'Docker filter' { Find-Element 'Filter Docker containers' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('nginx restarting')
    $null = Wait-Until 'container filter combines image and state' { Find-Element '1 of 5 containers' }
    $requestsBeforeProjects = @(Read-LiveLogTrace $trace).Count
    $diskTrace = Join-Path $fixture 'docker-disk-usage-trace'
    $diskMode = Join-Path $fixture 'docker-disk-usage-mode'
    if (Read-LiveLogTrace $diskTrace) { throw 'The Docker inventory fetched disk usage before it was opened' }
    Click-Docker 'Docker disk usage'
    $null = Wait-Until 'docker disk usage starts on demand' {
        (Find-Element "Reading Docker disk usage$([char]0x2026)") -and (Read-LiveLogTrace $diskTrace)
    }
    Assert-LiveShell 'shell-during-docker-disk-usage/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-disk-usage-release'), '')
    $null = Wait-Until 'all Docker storage categories are visible' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Images') -and ($labels -contains 'Containers') -and
            ($labels -contains 'Local Volumes') -and ($labels -contains 'Build Cache') -and
            ($labels -like "*12 total${dot}3 active*9.1GB used${dot}6.2GB (68%) reclaimable") -and
            ($labels -like "Sampled${dot}* $([DateTimeOffset]::Now.ToString('zzz'))")
    }
    $layerTrace = Join-Path $fixture 'docker-container-disk-trace'
    $layerMode = Join-Path $fixture 'docker-container-disk-mode'
    if (Read-LiveLogTrace $layerTrace) { throw 'The Docker summary fetched writable layers before they were opened' }
    Click-Docker 'Container writable layers'
    $null = Wait-Until 'container writable layers start on demand' {
        (Find-Element "Reading container writable layers$([char]0x2026)") -and (Read-LiveLogTrace $layerTrace)
    }
    Assert-LiveShell 'shell-during-container-disk-usage/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-container-disk-release'), '')
    $null = Wait-Until 'the stopped container with the largest layer ranks first' {
        $labels = @(Get-NativeTextLabels)
        $largest = [Array]::IndexOf($labels, 'web-shadow')
        $middle = [Array]::IndexOf($labels, 'web')
        $unknown = [Array]::IndexOf($labels, 'plain')
        $largest -ge 0 -and $middle -gt $largest -and $unknown -gt $middle -and
            ($labels -like "Writable layer${dot}1.25GB*Exited (0)${dot}alpine:latest") -and
            ($labels -like "Writable layer${dot}Unavailable*")
    }
    $layerFilter = Wait-Until 'the container disk usage filter is available' { Find-Element 'Filter container disk usage' }
    $layerFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('exited alpine')
    $null = Wait-Until 'filtering by state and image keeps the stopped container' {
        (Find-Element "1 of 3 containers${dot}Largest writable layers first") -and (Find-Element 'Inspect container web-shadow' $button)
    }
    Click-Docker 'Inspect container web-shadow'
    $null = Wait-Until 'disk usage opens the stopped container by its full ID' { Find-Element 'canonical-peer' }
    Click-Docker 'Back to container disk usage'
    $null = Wait-Until 'returning from inspection keeps the writable layer filter' {
        Find-Element "1 of 3 containers${dot}Largest writable layers first"
    }
    [IO.File]::WriteAllText($layerMode, 'invalid')
    Click-Docker 'Refresh container disk usage'
    $null = Wait-Until 'a failed refresh keeps the filtered writable layer rows' {
        ((Get-NativeTextLabels) -like "Previous result${dot}*container disk usage list") -and
            (Find-Element "1 of 3 containers${dot}Largest writable layers first")
    }
    Click-Docker 'Back to Docker disk usage'
    $null = Wait-Until 'going back restores the Docker disk usage summary' { Find-Element 'Build Cache' }
    [IO.File]::WriteAllText($diskMode, 'incomplete')
    Click-Docker 'Refresh Docker disk usage'
    $null = Wait-Until 'an incomplete summary preserves the last reading' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like "Previous result${dot}*complete disk usage summary") -and ($labels -contains 'Build Cache')
    }
    [IO.File]::WriteAllText($diskMode, 'cancel')
    Click-Docker 'Refresh Docker disk usage'
    $null = Wait-Until 'a second Docker usage refresh is in flight' {
        @(Read-LiveLogTrace $diskTrace).Count -eq 3 -and (Find-Element "Reading Docker disk usage$([char]0x2026)")
    }
    Click-Docker 'Back to containers'
    $null = Wait-Until 'back restores the container filter during a pending refresh' {
        $filter = Find-Element 'Filter Docker containers'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'nginx restarting' -and
            (Find-Element '1 of 5 containers')
    }
    Click-Docker 'Compose projects'
    $null = Wait-Until 'Compose groups show running and attention counts from the inventory' {
        (Find-Element '2 of 2 projects') -and (Find-Element 'Open Compose project edge-prod' $button) -and
            (Find-Element 'Open Compose project edge-staging' $button) -and
            (Find-Element "2 services${dot}0 of 2 running${dot}1 needs attention") -and
            !(Find-Element 'Logs for plain' $button)
    }
    Click-Docker 'Open Compose project edge-staging'
    $null = Wait-Until 'the project lists the one-off container' {
        (Find-Element '2 of 2 containers') -and (Find-Element 'Logs for staging-job' $button)
    }
    Click-Docker 'Services'
    $null = Wait-Until 'a Compose run container is counted separately from replicas' {
        (Find-Element '1 of 1 services') -and (Find-Element '1 one-off container in project containers') -and
            (Find-Element "1 of 1 replicas running${dot}0 need attention")
    }
    Click-Docker 'Open Compose service gateway'
    $null = Wait-Until 'the gateway service excludes the one-off and same-named service in another project' {
        (Find-Element '1 of 1 containers') -and (Find-Element 'Logs for staging-gateway' $button) -and
            !(Find-Element 'Logs for staging-job' $button) -and !(Find-Element 'Logs for web' $button)
    }
    Click-Docker 'Back to Compose services'
    Click-Docker 'Back to project containers'
    Click-Docker 'Back to Compose projects'
    $projectsFilter = Wait-Until 'the project filter is available' { Find-Element 'Filter Compose projects' }
    $projectsFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('worker')
    $null = Wait-Until 'a service search keeps only its Compose project' {
        (Find-Element '1 of 2 projects') -and (Find-Element 'Open Compose project edge-prod' $button) -and
            !(Find-Element 'Open Compose project edge-staging' $button)
    }
    Click-Docker 'Open Compose project edge-prod'
    $null = Wait-Until 'the project shows only its own running and stopped containers' {
        (Find-Element '2 of 2 containers') -and (Find-Element 'Logs for web-shadow' $button) -and
            !(Find-Element 'Logs for staging-gateway' $button) -and !(Find-Element 'Logs for plain' $button)
    }
    $projectConfigTrace = Join-Path $fixture 'docker-compose-config-trace'
    $projectConfigMode = Join-Path $fixture 'docker-compose-config-mode'
    if (Read-LiveLogTrace $projectConfigTrace) { throw 'Compose configuration was fetched before it was opened' }
    $projectContainerFilter = Wait-Until 'the project container filter is available' { Find-Element 'Filter project containers' }
    $projectContainerFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('gateway')
    $null = Wait-Until 'the project filter narrows the visible roster' { Find-Element '1 of 2 containers' }
    Click-Docker 'Configuration sources'
    $null = Wait-Until 'configuration inspection starts on demand' {
        (Find-Element "Reading Compose configuration$([char]0x2026)") -and
            @(Read-LiveLogTrace $projectConfigTrace).Count -eq 2
    }
    Assert-LiveShell 'shell-during-compose-configuration/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-compose-config-release'), '')
    $null = Wait-Until 'both project containers report the same ordered configuration' {
        $labels = @(Get-NativeTextLabels)
        $first = [Array]::IndexOf($labels, "1${dot}/srv/edge stack/compose.yaml")
        $second = [Array]::IndexOf($labels, "2${dot}/srv/edge stack/override.yaml")
        (Find-Element "2 of 2 containers checked${dot}1 configuration source") -and $first -ge 0 -and $second -gt $first
    }
    Click-Docker 'Open Compose configuration /srv/edge stack/override.yaml'
    $null = Wait-Until 'the override opens in the Files preview on the same SSH session' {
        $field = Find-Element 'File contents'
        $field -and $field.Current.AutomationId -eq 'sftp-preview-text' -and
            (Read-NativeDocumentText $field).Contains('exact compose override from SSH')
    }
    Click-Docker 'Close preview'
    Click-Docker 'Close files'
    $null = Wait-Until 'closing Files restores the same Compose configuration view' {
        Find-Element "2 of 2 containers checked${dot}1 configuration source"
    }
    Click-Docker 'Browse Compose working directory /srv/edge stack'
    $null = Wait-Until 'the Compose working directory opens in Files' {
        (Find-Element '/srv/edge stack') -and (Find-Element 'override.yaml')
    }
    Click-Docker 'Close files'
    $null = Wait-Until 'closing the directory restores the configuration sources again' {
        Find-Element "2 of 2 containers checked${dot}1 configuration source"
    }
    [IO.File]::WriteAllText($projectConfigMode, 'mixed')
    Click-Docker 'Refresh Compose configuration'
    $null = Wait-Until 'configuration disagreements are displayed and non-file paths offer no actions' {
        $labels = @(Get-NativeTextLabels)
        (Find-Element "2 of 2 containers checked${dot}2 configuration sources") -and
            (Find-Element 'Project containers report different configuration sources.') -and
            ($labels -like '*https://example.test/override.yaml,-*') -and
            !(Find-Element 'Open Compose configuration https://example.test/override.yaml' $button) -and
            !(Find-Element 'Browse Compose working directory C:\edge' $button)
    }
    [IO.File]::WriteAllText($projectConfigMode, 'replaced')
    Click-Docker 'Refresh Compose configuration'
    $null = Wait-Until 'an unexpected container ID leaves the previous configuration visible' {
        (Find-Element "2 of 2 containers checked${dot}2 configuration sources") -and
            ((Get-NativeTextLabels) -like "Previous result${dot}*unexpected container ID")
    }
    Click-Docker 'Back to project containers'
    $null = Wait-Until 'project container filter survives Compose configuration navigation' {
        $filter = Find-Element 'Filter project containers'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'gateway' -and
            (Find-Element '1 of 2 containers')
    }
    $composeResourceMode = Join-Path $fixture 'docker-compose-resources-mode'
    $networkListMode = Join-Path $fixture 'docker-networks-mode'
    $volumeCatalogMode = Join-Path $fixture 'docker-volumes-mode'
    [IO.File]::WriteAllText($networkListMode, 'compose')
    [IO.File]::WriteAllText($volumeCatalogMode, 'compose')
    if (Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'compose-resources *' }) {
        throw 'Compose attachments were fetched before the resource view opened'
    }
    Click-Docker 'Resources'
    $null = Wait-Until 'Compose Resources inspects members on demand' {
        (Find-Element "Reading Compose resources$([char]0x2026)") -and
            (Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'compose-resources * hold' })
    }
    Assert-LiveShell 'shell-during-compose-resources/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-compose-resources-release'), '')
    $null = Wait-Until 'the scoped networks include owned and attached resources even with a filtered container roster' {
        $labels = @(Get-NativeTextLabels)
        (Find-Element '2 of 2 networks') -and
            ($labels -like "2 of 2 project containers checked${dot}1 unresolved attachment*") -and
            ($labels -like "*From container attachments${dot}2 project containers attached") -and
            ($labels -like "*Network internal-net${dot}Project label${dot}0 project containers attached") -and
            !(Find-Element 'Inspect Docker network shared-net' $button)
    }
    $networkMode = Join-Path $fixture 'docker-network-mode'
    [IO.File]::WriteAllText($networkMode, 'ok')
    Click-Docker 'Inspect Docker network bridge'
    $null = Wait-Until 'opening an attached network uses the existing full-ID inspector' {
        (Find-Element '3 of 3 reported endpoints') -and (Find-Element 'Back to Compose resources' $button)
    }
    Click-Docker 'Back to Compose resources'
    Select-NativeComboItem 'Compose resource type' 'Volumes' -Close
    $null = Wait-Until 'switching to volumes uses the same scan and includes the stopped container attachment' {
        $labels = @(Get-NativeTextLabels)
        (Find-Element '3 of 3 volumes') -and (Find-Element 'Inspect Docker volume backup-00' $button) -and
            ($labels -like "*From container attachments${dot}1 project container attached") -and
            ($labels -like "*Volume data${dot}Project label${dot}2 project containers attached") -and
            !(Find-Element 'Inspect Docker volume backup-01' $button)
    }
    $volumeMode = Join-Path $fixture 'docker-volume-mode'
    [IO.File]::WriteAllText($volumeMode, 'ok')
    Click-Docker 'Inspect Docker volume edge_data'
    $null = Wait-Until 'a scoped volume still uses the exact-name consumer inspector' {
        Find-Element '2 of 2 attached containers'
    }
    Click-Docker 'Back to Compose resources'
    $resourceFilter = Wait-Until 'the volume filter returns with the selected resource type' { Find-Element 'Filter Docker volumes' }
    $resourceFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('snapshots')
    $null = Wait-Until 'the catalog searches the Compose volume alias' {
        (Find-Element '1 of 3 volumes') -and (Find-Element 'Inspect Docker volume nightly_store' $button)
    }
    [IO.File]::WriteAllText($composeResourceMode, 'invalid')
    Click-Docker 'Refresh Compose resources'
    $null = Wait-Until 'a failed attachment read keeps the scoped volume selection' {
        (Find-Element '1 of 3 volumes') -and
            ((Get-NativeTextLabels) -like "Previous result${dot}*Invalid Compose attachment record*")
    }
    Click-Docker 'Back to project containers'
    $null = Wait-Until 'back from resources preserves the original project container filter' {
        $filter = Find-Element 'Filter project containers'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'gateway' -and
            (Find-Element '1 of 2 containers')
    }
    [IO.File]::WriteAllText($networkMode, 'hold')
    [IO.File]::WriteAllText($volumeMode, 'hold')
    [IO.File]::WriteAllText($networkListMode, 'hold')
    [IO.File]::WriteAllText($volumeCatalogMode, 'hold')
    Click-Docker 'Compose activity'
    $null = Wait-Until 'project activity includes both services despite the roster filter' {
        (Find-Element 'edge-prod') -and
            (Find-Element "2 of 2 retained events${dot}Last hour") -and
            (Find-Element 'Inspect container web' $button) -and
            (Find-Element 'Inspect container web-shadow' $button)
    }
    Click-Docker 'Back to project containers'
    $null = Wait-Until 'returning from activity restores the project filter' {
        $filter = Find-Element 'Filter project containers'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'gateway'
    }
    (Find-Element 'Filter project containers').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('')
    $null = Wait-Until 'both project containers are visible again' { Find-Element '2 of 2 containers' }
    $composeTrace = Join-Path $fixture 'docker-compose-logs-trace'
    $composeMode = Join-Path $fixture 'docker-compose-logs-mode'
    Click-Docker 'Project logs'
    $null = Wait-Until 'both project logs start while the shell stays connected' {
        @(Read-LiveLogTrace $composeTrace).Count -eq 2
    }
    Assert-LiveShell 'shell-during-compose-project-logs/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-compose-logs-release'), '')
    $null = Wait-Until 'project entries are labeled and interleaved by nanosecond timestamp' {
        $text = Get-ContainerLog
        if (!$text) { return $false }
        $first = $text.IndexOf('[web] gateway begin')
        $second = $text.IndexOf('[web-shadow] worker saved')
        $third = $text.IndexOf('[web] gateway error')
        $first -ge 0 -and $second -gt $first -and $third -gt $second
    }
    $composeSearch = Wait-Until 'the combined log is searchable' { Find-Element 'Find in compose project logs' }
    $composeSearch.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('web-shadow')
    Click-Docker 'Find'
    $null = Wait-Until 'search finds the source container label' { Find-Element "Match 1 of 1${dot}line 2" }

    $projectLiveMode = Join-Path $fixture 'docker-compose-follow-mode'
    $projectLiveOutput = Join-Path $fixture 'docker-compose-follow-output'
    Click-Docker 'Follow log'
    $projectChannels = @(Wait-Until 'both exact project follow streams start' {
        $entries = @((Read-LiveLogTrace $followTrace) | Where-Object { $_ -like 'project-follow *' })
        if ($entries.Count -eq 2) { $entries | ForEach-Object { $_.Split(' ')[1] } }
    })
    Assert-LiveShell 'shell-during-compose-project-follow/'
    $null = Wait-Until 'the initial follow entries are ordered across both containers' {
        $text = Get-ContainerLog
        if (!(Find-Element 'Following 2 of 2 containers') -or !$text) { return $false }
        $gateway = $text.IndexOf('[web] follow gateway')
        $worker = $text.IndexOf('[web-shadow] follow worker stderr')
        $gateway -ge 0 -and $worker -gt $gateway
    }
    # The older timestamp must not move a live append into the published startup entries.
    [IO.File]::AppendAllText($projectLiveOutput, "2026-07-01T00:03:59.999999999Z live marker before pause`n")
    $null = Wait-Until 'a late-arriving entry appends after both initial follow entries' {
        $text = Get-ContainerLog
        if (!$text) { return $false }
        $gateway = $text.IndexOf('[web] follow gateway')
        $worker = $text.IndexOf('[web-shadow] follow worker stderr')
        $live = $text.IndexOf('[web] live marker before pause')
        $gateway -ge 0 -and $worker -gt $gateway -and $live -gt $worker
    }
    Click-Docker 'Pause follow'
    foreach ($channel in $projectChannels) { Wait-LiveLogClose $followTrace $channel }
    $null = Wait-Until 'pausing keeps the displayed project output' {
        (Find-Element 'Live follow paused') -and (Get-ContainerLog).Contains('[web] live marker before pause')
    }

    [IO.File]::WriteAllText($projectLiveMode, 'partial')
    Click-Docker 'Follow log'
    $null = Wait-Until 'a failed source is identified while the other still follows' {
        $text = Get-ContainerLog
        (Find-Element 'Following 1 of 2 containers') -and
            ((Get-NativeTextLabels) -like "web-shadow${dot}*project live access denied") -and
            $text -and $text.Contains('[web] follow gateway') -and !$text.Contains('project live access denied')
    }
    $runningProjectChannel = @(Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'project-follow *' -and $_ -like "* $([IO.File]::ReadAllText((Join-Path $fixture 'docker-id')))" })[-1].Split(' ')[1]
    [IO.File]::AppendAllText($projectLiveOutput, "2026-07-01T00:04:00.000000004Z live marker after failure`n")
    $null = Wait-Until 'remaining container stays live after the other fails' {
        $text = Get-ContainerLog
        $text -and $text.Contains('[web] live marker after failure')
    }
    [IO.File]::WriteAllText($composeMode, 'ok')
    Click-Docker "Time range$([char]0x2026)"
    Wait-LiveLogClose $followTrace $runningProjectChannel
    Assert-LiveShell 'shell-after-compose-project-follow/'
    $from = Wait-Until 'Compose logs range lower bound' { Find-Element 'Log range from' }
    $until = Wait-Until 'Compose logs range upper bound' { Find-Element 'Log range before' }
    $from.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('2026-07-01T00:01:00Z')
    $until.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('2026-07-01T00:03:00Z')
    Click-Docker 'Load range'
    $null = Wait-Until 'historical Compose logs use both exact range requests' {
        @(Read-LiveLogTrace $composeTrace).Count -eq 4 -and
            (Find-Element 'Recent logs' $button) -and (Get-ContainerLog).Contains('[web-shadow] worker saved')
    }
    [IO.File]::WriteAllText($composeMode, 'partial')
    Click-Docker 'Refresh Compose logs'
    $null = Wait-Until 'successful containers remain visible with per-container failure coverage' {
        $text = Get-ContainerLog
        $text -and $text.Contains('[web] gateway error') -and !$text.Contains('[web-shadow] worker saved') -and
            (Find-Element 'Received logs from 1 of 2 containers') -and
            ((Get-NativeTextLabels) -like "web-shadow${dot}*project log access denied") -and
            (Find-Element 'Some log lines were omitted or shortened')
    }
    $partialComposeLog = Join-Path $State 'partial-compose-range.txt'
    Click-Docker ('Save log snapshot' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH log snapshot'
    $null = Wait-Until 'enter the partial Compose log snapshot path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $partialComposeLog) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $partialComposeLog, 'ssh-log-snapshot.txt')
    }
    $null = Wait-Until 'save the partial Compose log snapshot' {
        [FixtureDialog]::ClickButton($dialog, 1)
    }
    $null = Wait-Until 'the partial Compose log snapshot is published' {
        Test-Path -LiteralPath $partialComposeLog
    }
    $savedSearch = & $Cli search-ssh-log $partialComposeLog 'gateway error' | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$savedSearch.ok -or !$savedSearch.result.shortened -or
        $savedSearch.result.dropped_lines -ne 0 -or $savedSearch.result.matches[0].line -ne 2) {
        throw 'The saved Compose range lost its incomplete coverage or original merged line positions'
    }
    [IO.File]::WriteAllText($composeMode, 'denied')
    Click-Docker 'Refresh Compose logs'
    $null = Wait-Until 'a totally failed refresh retains the last partial result' {
        (Find-Element 'Received logs from 1 of 2 containers') -and (Get-ContainerLog).Contains('[web] gateway error') -and
            ((Get-NativeTextLabels) -like "Previous result${dot}Could not read logs from any of the 2 project containers*")
    }
    Click-Docker 'Back to project containers'
    [IO.File]::WriteAllText($composeMode, 'ok')
    $projectFilter = Wait-Until 'the project container filter is available' { Find-Element 'Filter project containers' }
    $projectFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('gateway')
    $null = Wait-Until 'filtering the project by service keeps the matching container' {
        (Find-Element '1 of 2 containers') -and (Find-Element 'Inspect container web' $button) -and
            !(Find-Element 'Logs for web-shadow' $button)
    }
    if (@(Read-LiveLogTrace $trace).Count -ne $requestsBeforeProjects) {
        throw 'Browsing Compose projects issued a remote request before inspection'
    }
    $rankingMode = Join-Path $fixture 'docker-ranking-mode'
    [IO.File]::WriteAllText($rankingMode, 'ok')
    $projectFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('')
    $null = Wait-Until 'both project containers are eligible for usage comparison' {
        Find-Element '2 of 2 containers'
    }
    Click-Docker 'Compare Docker usage'
    $gatewayUsage = "CPU 218.75%${dot}Memory 32MiB / 64MiB (50.00%)"
    $workerUsage = "CPU 23.75%${dot}Memory 1.25GiB / 4GiB (31.25%)"
    $null = Wait-Until 'Docker usage ranks the matching project containers by CPU' {
        $labels = @(Get-NativeTextLabels)
        $gatewayIndex = [Array]::IndexOf($labels, $gatewayUsage)
        $workerIndex = [Array]::IndexOf($labels, $workerUsage)
        ($labels -like 'Usage reported for 2 of 2 containers*') -and
            $gatewayIndex -ge 0 -and $workerIndex -gt $gatewayIndex -and !(Find-Element 'staging-gateway')
    }
    Select-NativeComboItem 'Sort Docker usage' 'Memory used' -Close
    $null = Wait-Until 'Docker usage compares memory across binary units' {
        $labels = @(Get-NativeTextLabels)
        $gatewayIndex = [Array]::IndexOf($labels, $gatewayUsage)
        $workerIndex = [Array]::IndexOf($labels, $workerUsage)
        $workerIndex -ge 0 -and $gatewayIndex -gt $workerIndex
    }
    Assert-LiveShell 'shell-alongside-docker-usage/'
    [IO.File]::WriteAllText($rankingMode, 'replaced')
    Click-Docker 'Refresh Docker usage'
    $null = Wait-Until 'the usage comparison retains its snapshot after a mismatched ID' {
        ((Get-NativeTextLabels) -like "Previous result${dot}*unexpected or duplicate container ID*") -and
            (Find-Element $workerUsage) -and (Find-Element $gatewayUsage)
    }
    [IO.File]::WriteAllText($rankingMode, 'unavailable')
    Click-Docker 'Refresh Docker usage'
    $null = Wait-Until 'a missing usage reading stays in the scope without becoming zero usage' {
        ((Get-NativeTextLabels) -like 'Usage reported for 1 of 2 containers*') -and
            (Find-Element 'No usage reported') -and !(Find-Element $workerUsage)
    }
    $rankingTrace = Join-Path $fixture 'docker-ranking-trace'
    $healthTrace = Join-Path $fixture 'health-trace'
    [IO.File]::WriteAllText($rankingMode, 'hold')
    Click-Docker 'Start live Docker comparison'
    $inspectHeld = Wait-Until 'an opted-in read starts without clicking Refresh' {
        $entry = Read-LiveLogTrace $rankingTrace | Where-Object { $_ -like '* hold *' } | Select-Object -First 1
        if ($entry) { $entry.Split(' ')[0] }
    }
    Assert-LiveShell 'shell-during-live-usage-comparison/'
    Click-Docker 'Inspect container web'
    $null = Wait-Until 'the usage row inspects its exact container' {
        (Find-Element ('ID ' + [IO.File]::ReadAllText((Join-Path $fixture 'docker-id')))) -and
            (Read-LiveLogTrace $healthTrace | Where-Object { $_ -ceq "close $inspectHeld" })
    }
    [IO.File]::WriteAllText($rankingMode, 'live')
    Click-Docker 'Back to Docker usage'
    $liveUsage = "CPU 128.50%${dot}Memory 64MiB / 128MiB (50.00%)"
    $null = Wait-Until 'Back resumes live comparison with the same memory order' {
        $labels = @(Get-NativeTextLabels)
        $gatewayIndex = [Array]::IndexOf($labels, $liveUsage)
        $workerIndex = [Array]::IndexOf($labels, $workerUsage)
        $workerIndex -ge 0 -and $gatewayIndex -gt $workerIndex -and
            (Find-Element 'Pause live Docker comparison' $button)
    }
    $usageFile = Join-Path $State 'saved-usage.json'
    Click-Docker 'Save Docker usage snapshot'
    $usageDialog = Wait-OwnedDialog 'Save Docker usage snapshot'
    [IO.File]::WriteAllText($rankingMode, 'export')
    $updatedUsage = "CPU 64.25%${dot}Memory 32MiB / 64MiB (50.00%)"
    $null = Wait-Until 'the live ranking keeps updating while Save is open' { Find-Element $updatedUsage }
    [IO.File]::WriteAllText($rankingMode, 'hold')
    $null = Wait-Until 'the usage snapshot filename is entered' {
        [FixtureDialog]::SetCommonDialogFilename($usageDialog, $usageFile) -or
            [FixtureDialog]::SetTimestampedFilename($usageDialog, $usageFile, 'docker-usage.json')
    }
    $null = Wait-Until 'confirm the usage snapshot save' { [FixtureDialog]::ClickButton($usageDialog, 1) }
    $null = Wait-Until 'the versioned usage snapshot is saved' { [IO.File]::Exists($usageFile) }
    $report = [IO.File]::ReadAllText($usageFile) | ConvertFrom-Json
    $profile = ([IO.File]::ReadAllText((Join-Path $State 'profiles.json')) | ConvertFrom-Json).profiles.'palette-ssh'
    $frozen = $report.containers | Where-Object { $_.name -ceq 'web' }
    if ($report.kind -cne 'w11term-docker-usage' -or $report.schema_version -ne 1 -or
        $report.stale -or $report.sort -cne 'memory_used' -or $report.reported_containers -ne 2 -or
        $report.endpoint.host -cne $profile.host -or $report.endpoint.user -cne $profile.user -or
        $report.endpoint.port -ne $profile.port -or $report.scope.compose_project -cne 'edge-prod' -or
        $null -ne $report.scope.compose_service -or $report.scope.filter -cne '' -or
        $report.containers.Count -ne 2 -or $report.containers[0].name -cne 'web-shadow' -or
        $frozen.id -cne [IO.File]::ReadAllText((Join-Path $fixture 'docker-id')) -or
        $frozen.usage.cpu_basis_points -ne 12850 -or $frozen.usage.memory_used_bytes -ne 67108864 -or
        $frozen.usage.memory_limit_basis_points -ne 5000 -or $frozen.usage.tasks -ne 7 -or
        $report.sampled_at -notmatch '[-+]\d{2}:\d{2}$') {
        throw 'The saved usage snapshot did not preserve the sample and scope shown when Save was opened'
    }
    $pauseHeld = Wait-Until 'the next periodic read starts without an action' {
        $entries = @(Read-LiveLogTrace $rankingTrace | Where-Object { $_ -like '* hold *' })
        if ($entries.Count -ge 2) { $entries[1].Split(' ')[0] }
    }
    Click-Docker 'Pause live Docker comparison'
    $null = Wait-Until 'pausing closes the tools channel and retains the snapshot' {
        (Read-LiveLogTrace $healthTrace | Where-Object { $_ -ceq "close $pauseHeld" }) -and
            (Find-Element $updatedUsage) -and (Find-Element 'Start live Docker comparison' $button)
    }
    [IO.File]::WriteAllText($rankingMode, 'unavailable')
    $pausedRequests = @(Read-LiveLogTrace $rankingTrace).Count
    Start-Sleep -Milliseconds 5500
    if (@(Read-LiveLogTrace $rankingTrace).Count -ne $pausedRequests) {
        throw 'Pausing live Docker usage allowed an unsolicited refresh'
    }
    Click-Docker 'Back to project containers'
    $projectFilter = Wait-Until 'returning to the original container filter' { Find-Element 'Filter project containers' }
    $projectFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('gateway')
    $null = Wait-Until 'the scope is narrowed to one container' { Find-Element '1 of 2 containers' }
    Click-Docker 'Compare Docker usage'
    $null = Wait-Until 'the narrowed comparison excludes the worker' {
        ((Get-NativeTextLabels) -like 'Usage reported for 1 of 1 containers*') -and
            (Find-Element $gatewayUsage) -and !(Find-Element 'Inspect container web-shadow' $button)
    }
    Test-NativeUsageRecording
    Click-Docker 'Back to project containers'
    $null = Wait-Until 'closing the usage comparison restores the container filter' {
        $filter = Find-Element 'Filter project containers'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'gateway'
    }
    [IO.File]::Delete($rankingMode)
    Click-Docker 'Project logs'
    $null = Wait-Until 'the project log request uses the current filtered roster' {
        $text = Get-ContainerLog
        $text -and $text.Contains('[web] gateway error') -and !$text.Contains('[web-shadow]')
    }
    Click-Docker 'Back to project containers'
    Click-Docker 'Services'
    $null = Wait-Until 'the service roster is independent of the project container filter' {
        (Find-Element '2 of 2 services') -and (Find-Element "0 of 1 replicas running${dot}1 needs attention") -and
            (Find-Element "0 of 1 replicas running${dot}0 need attention")
    }
    $serviceFilter = Wait-Until 'the Compose service filter is available' { Find-Element 'Filter Compose services' }
    $serviceFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('worker')
    $null = Wait-Until 'filtering by service keeps only the worker' { Find-Element '1 of 2 services' }
    $composeDependenciesMode = Join-Path $fixture 'docker-compose-dependencies-mode'
    Click-Docker 'Dependencies'
    $null = Wait-Until 'Compose dependency inspection waits on a tool channel' {
        (Find-Element "Reading Compose dependencies$([char]0x2026)") -and
            (Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'compose-dependencies * hold' })
    }
    Assert-LiveShell 'shell-during-compose-dependencies/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-compose-dependencies-release'), '')
    $arrow = [char]0x2192
    $null = Wait-Until 'dependencies show reported conditions and observed replica states' {
        (Find-Element '2 of 2 project containers inspected') -and (Find-Element '2 of 2 relationships') -and
            (Find-Element "gateway $arrow worker") -and
            (Find-Element "Waits for healthy${dot}Restart on Compose update${dot}1 of 1 replicas report this") -and
            (Find-Element "Dependency: 0 of 1 running${dot}0 healthy${dot}1 needs attention")
    }
    $dependenciesFilter = Find-Element 'Filter Compose dependencies'
    $dependenciesFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('HEALTHY')
    $null = Wait-Until 'the dependency filter narrows to the matching startup condition' {
        (Find-Element '1 of 2 relationships') -and (Find-Element 'Inspect dependency gateway to worker' $button)
    }
    Click-Docker 'Inspect dependency gateway to worker'
    $null = Wait-Until 'the dependency and the source reporting that relationship are both available' {
        (Find-Element 'Inspect dependency replica web-shadow' $button) -and
            (Find-Element 'Inspect reporting replica web' $button) -and
            (Find-Element "Dependency replica${dot}exited${dot}unhealthy${dot}Exit 137")
    }
    Click-Docker 'Inspect dependency replica web-shadow'
    $null = Wait-Until 'the dependency replica resolves through the exact container inspector' {
        (Find-Element 'canonical-peer') -and (Find-Element 'Back to dependency replicas' $button)
    }
    Click-Docker 'Back to dependency replicas'
    $null = Wait-Until 'back from the container restores the selected relationship' {
        Find-Element 'Inspect dependency replica web-shadow' $button
    }
    Click-Docker 'Back to Compose dependencies'
    $dependenciesFilter = Wait-Until 'back from replicas restores the relationship query' {
        $filter = Find-Element 'Filter Compose dependencies'
        if ($filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'HEALTHY') { $filter }
    }
    $dependenciesFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('CACHE')
    $null = Wait-Until 'search by dependency name preserves the unobserved target' {
        (Find-Element '1 of 2 relationships') -and (Find-Element "gateway $arrow cache") -and
            (Find-Element 'No dependency replicas observed')
    }
    Click-Docker 'Inspect dependency gateway to cache'
    $null = Wait-Until 'a missing dependency can still show its reporting replica' {
        (Find-Element 'No dependency replicas observed') -and (Find-Element 'Inspect reporting replica web' $button) -and
            !(Find-Element 'Inspect dependency replica web-shadow' $button)
    }
    [IO.File]::WriteAllText($composeDependenciesMode, 'invalid')
    Click-Docker 'Refresh Compose dependencies'
    $null = Wait-Until 'the selected relationship survives an invalid refresh' {
        (Find-Element 'Inspect reporting replica web' $button) -and
            ((Get-NativeTextLabels) -like "Previous result${dot}*Invalid Compose dependency record*")
    }
    Click-Docker 'Back to Compose dependencies'
    $null = Wait-Until 'the previous filtered graph is still visible' {
        (Find-Element '1 of 2 relationships') -and (Find-Element 'Inspect dependency gateway to cache' $button)
    }
    Click-Docker 'Back to Compose services'
    $null = Wait-Until 'back from dependencies restores the existing service filter' {
        $filter = Find-Element 'Filter Compose services'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'worker'
    }
    Click-Docker 'Open Compose service worker'
    $null = Wait-Until 'the worker includes its stopped replica' {
        (Find-Element '1 of 1 containers') -and (Find-Element 'Logs for web-shadow' $button) -and
            !(Find-Element 'Logs for web' $button)
    }
    $replicaFilter = Wait-Until 'the replica filter is available' { Find-Element 'Filter service containers' }
    $replicaFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('web-shadow')
    Click-Docker 'Compose activity'
    $null = Wait-Until 'worker activity selects the exact Compose project and service' {
        (Find-Element 'edge-prod / worker') -and
            (Find-Element "1 of 1 retained events${dot}Last hour") -and
            (Find-Element 'Inspect container web-shadow' $button)
    }
    Click-Docker 'Follow Docker activity'
    $composeActivityChannel = Wait-Until 'worker activity follows on a sibling SSH channel' {
        $entry = Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'compose-activity-follow * 1h worker' } | Select-Object -First 1
        if ($entry) { $entry.Split(' ')[1] }
    }
    Assert-LiveShell 'shell-during-compose-activity-follow/'
    $null = Wait-Until 'the live replay keeps the same scope' {
        (Find-Element '1 of 1 captured events') -and (Find-Element 'Inspect container web-shadow' $button)
    }
    Click-Docker 'Pause on next matching Docker event'
    $null = Wait-Until 'watching new activity for this Compose service' { Find-Element 'Cancel Docker activity watch' $button }
    $composeLiveEvent = '{"id":"worker-old","name":"retired-worker","kind":"container","action":"destroy","time":1782864310,"time_nano":0,"compose_project":"edge-prod","compose_service":"worker"}'
    $unrelated = $composeLiveEvent.Replace('worker','unrelated')
    [IO.File]::AppendAllText((Join-Path $fixture 'docker-compose-activity-live-output'), "$unrelated`n$composeLiveEvent`n")
    $null = Wait-Until 'a destroyed worker appears even after it leaves the container roster' {
        (Find-Element 'Paused on matching Docker event') -and
            (Find-Element '2 of 2 captured events') -and (Find-Element "container${dot}retired-worker")
    }
    Click-Docker 'Back to service containers'
    Wait-LiveLogClose $followTrace $composeActivityChannel
    $null = Wait-Until 'returning from activity restores the service filter' {
        $filter = Find-Element 'Filter service containers'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'web-shadow'
    }
    Click-Docker 'Service logs'
    $null = Wait-Until 'service logs only include the worker replica' {
        $text = Get-ContainerLog
        $text -and $text.Contains('[web-shadow] worker saved') -and !$text.Contains('[web]')
    }
    Click-Docker 'Back to service containers'
    $null = Wait-Until 'returning from service logs restores the replica filter' {
        $filter = Find-Element 'Filter service containers'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'web-shadow'
    }
    Click-Docker 'Back to Compose services'
    $null = Wait-Until 'returning to services restores the roster filter' {
        $filter = Find-Element 'Filter Compose services'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'worker'
    }
    $dockerList = Join-Path $fixture 'docker-list'
    $originalRows = [IO.File]::ReadAllBytes($dockerList)
    try {
        [IO.File]::Copy((Join-Path $fixture 'docker-list-escaped-service'), $dockerList, $true)
        Click-Docker 'Refresh Compose services'
        $rawService = "worker$([char]0x202e)-fixture"
        $serviceLabel = 'worker\u{202e}-fixture'
        $serviceButton = "Open Compose service $serviceLabel"
        $serviceFilter = Find-Element 'Filter Compose services'
        $serviceFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($serviceLabel)
        $null = Wait-Until 'the display escape is not part of the service name used for lookup' {
            (Find-Element '0 of 2 services') -and !(Find-Element $serviceButton $button)
        }
        $serviceFilter = Find-Element 'Filter Compose services'
        $serviceFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($rawService)
        $null = Wait-Until 'the raw query finds an escaped service label and automation name' {
            (Find-Element '1 of 2 services') -and (Find-Element $serviceButton $button) -and
                ((Get-NativeTextLabels) -ccontains $serviceLabel)
        }
        Click-Docker $serviceButton
        $null = Wait-Until 'the raw service lookup opens the right replica under an escaped heading' {
            (Find-Element '1 of 1 containers') -and ((Get-NativeTextLabels) -ccontains $serviceLabel) -and
                (Find-Element 'Logs for web-shadow' $button) -and !(Find-Element 'Logs for web' $button)
        }
        Click-Docker 'Back to Compose services'
    } finally {
        [IO.File]::WriteAllBytes($dockerList, $originalRows)
    }
    Click-Docker 'Back to project containers'
    $null = Wait-Until 'returning to project containers restores the independent project filter' {
        $filter = Find-Element 'Filter project containers'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'gateway' -and
            (Find-Element '1 of 2 containers')
    }
    Click-Docker 'Inspect container web'
    $created = [DateTimeOffset]::Parse('2026-01-01T00:05:00Z').ToLocalTime().ToString(
        'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    $started = [DateTimeOffset]::Parse('2026-07-01T00:05:00Z').ToLocalTime().ToString(
        'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    $null = Wait-Until 'inspector shows limits, mounts, addresses and both seasonal Windows offsets' {
        $runtime = Get-DockerDetails 'runtime'
        $configuration = Get-DockerDetails 'configuration'
        $ports = Get-DockerDetails 'ports'
        $mounts = Get-DockerDetails 'mounts'
        $networks = Get-DockerDetails 'networks'
        $runtime -and $runtime.Contains("Created${dot}$created") -and
            $runtime.Contains("Last started${dot}$started") -and
            $runtime.Contains("Restarts${dot}3") -and $runtime.Contains("Exit code${dot}137") -and
            !$runtime.Contains('Last finished') -and
            $configuration -and $configuration.Contains("CPU limit${dot}1.5 cores") -and
            $configuration.Contains("Memory limit${dot}256.0 MiB") -and
            $mounts -and $mounts.Contains('/srv/site files') -and $mounts.Contains('Read-only') -and
            $ports -and $ports.Contains('[::1]:8080') -and $ports.Contains("443/tcp${dot}Exposed only") -and
            $networks -and $networks.Contains("bridge${dot}172.17.0.2")
    }
    Assert-LiveShell 'shell-during-docker-inspection/'
    $filesystemMode = Join-Path $fixture 'docker-filesystem-mode'
    if (Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'filesystem-changes *' }) {
        throw 'Ordinary Docker details read filesystem changes'
    }
    Click-Docker 'Container filesystem changes'
    $null = Wait-Until 'filesystem changes wait on a separate SSH tool channel' {
        (Find-Element "Reading Docker filesystem changes$([char]0x2026)") -and
            (Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'filesystem-changes * hold *' })
    }
    Assert-LiveShell 'shell-during-docker-filesystem-changes/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-filesystem-release'), '')
    $escapedChangePath = '/data/new file\nD forged'
    $null = Wait-Until 'Docker shows all change kinds and the newline path remains one entry' {
        (Find-Element '4 of 4 filesystem changes') -and (Find-Element $escapedChangePath) -and
            (Find-Element '/data/settings.conf') -and (Find-Element '/old/removed.cfg')
    }
    if (Find-Element 'Save container file /old/removed.cfg' $button) {
        throw 'A deleted path is available to save'
    }
    Select-NativeComboItem 'Filesystem change type' 'Added' -Close
    $null = Wait-Until 'filtering by change kind keeps the two added paths' {
        (Find-Element '2 of 4 filesystem changes') -and !(Find-Element '/data/settings.conf')
    }
    $filesystemFilter = Find-Element 'Filter container filesystem changes'
    $filesystemFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('/DATA/')
    $null = Wait-Until 'the path and kind filters combine' {
        (Find-Element '1 of 4 filesystem changes') -and (Find-Element $escapedChangePath) -and
            !(Find-Element '/tmp/other.txt')
    }
    $copiedFile = Join-Path $State 'container-copy.bin'
    Click-Docker "Save container file $escapedChangePath"
    $dialog = Wait-OwnedDialog 'Save container file'
    $null = Wait-Until 'the container file dialog accepts the selected Windows path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $copiedFile) -or
            [FixtureDialog]::SetFilename($dialog, $copiedFile, 'container-file')
    }
    $null = Wait-Until 'confirm saving the selected container file' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the selected binary file is published at the chosen path' { [IO.File]::Exists($copiedFile) }
    if ([BitConverter]::ToString([IO.File]::ReadAllBytes($copiedFile)) -cne '77-00-7A-0A') {
        throw 'Docker file copy changed the binary contents'
    }
    if ((Get-Content -LiteralPath $copiedFile -Stream Zone.Identifier -Raw) -notmatch 'ZoneId=3') {
        throw 'Docker file copy was missing its download marker'
    }
    Assert-LiveShell 'shell-after-docker-file-save/'
    [IO.File]::WriteAllText($filesystemMode, 'replaced')
    Click-Docker 'Refresh filesystem changes'
    $null = Wait-Until 'a container replacement during the read retains the previous filtered result' {
        (Find-Element '1 of 4 filesystem changes') -and (Find-Element $escapedChangePath) -and
            ((Get-NativeTextLabels) -like "Previous result${dot}*Docker no longer reports the selected container ID*")
    }
    [IO.File]::WriteAllText($filesystemMode, 'empty')
    Click-Docker 'Refresh filesystem changes'
    $null = Wait-Until 'a successful empty refresh replaces the previous results' {
        (Find-Element '0 of 0 filesystem changes') -and !(Find-Element $escapedChangePath)
    }
    Click-Docker 'Back to container details'
    $null = Wait-Until 'back from filesystem changes restores the same inspector' {
        Find-Element 'Container filesystem changes' $button
    }
    $healthTrace = Join-Path $fixture 'docker-health-trace'
    if (Read-LiveLogTrace $healthTrace) { throw 'Ordinary Docker details read probe output' }
    Click-Docker 'Health checks'
    $null = Wait-Until 'the separate health check snapshot is waiting for Docker' {
        (Find-Element "Reading Docker health checks$([char]0x2026)") -and (Read-LiveLogTrace $healthTrace)
    }
    Assert-LiveShell 'shell-during-docker-health-checks/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-health-release'), '')
    $olderRun = "$created${dot}Exit 0"
    $failedRun = "$started${dot}Exit 1"
    $null = Wait-Until 'the newest check shows its local timestamp, exit code, duration and output' {
        $output = Get-DockerHealthOutput
        (Find-Element "Health${dot}unhealthy") -and
            (Find-Element "Consecutive failures${dot}3") -and
            (Get-SelectedHealthRun) -ceq $failedRun -and
            (Find-Element "Duration${dot}120 ms") -and
            !(Find-Element 'Check output preview truncated') -and
            $output -and $output.Contains("Probe failed $([char]0x96ea)") -and
            $output.Contains('  detail: escaped\u{1b} control') -and
            $output -match '[\r\n\v\u2028]' -and !$output.Contains([string][char]27)
    }
    Select-NativeComboItem 'Health check run' $olderRun -Close
    $null = Wait-Until 'a previous health check shows the first 128 output rows and a truncation notice' {
        $output = Get-DockerHealthOutput
        (Get-SelectedHealthRun) -ceq $olderRun -and
            (Find-Element 'Check output preview truncated') -and
            $output -and $output.Contains('earlier probe passed') -and
            $output.Contains('older probe row 128') -and !$output.Contains('older probe row 129') -and
            !$output.Contains('older probe tail beyond preview')
    }
    if (@(Read-LiveLogTrace $healthTrace).Count -ne 1) { throw 'Selecting a cached run contacted Docker' }

    $checkLogTrace = Join-Path $fixture 'log-history-trace'
    $checkLogMode = Join-Path $fixture 'log-history-mode'
    $checkId = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
    [IO.File]::WriteAllText($checkLogTrace, '')
    [IO.File]::WriteAllText($checkLogMode, 'docker-windows')
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-windows'),
        "LC_ALL=C docker container logs --timestamps --since=2026-01-01T00:02:30Z --until=2026-01-01T00:07:29.999999999Z -- $checkId")
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-0-stderr'), '')
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-0-stdout'),
        "2026-01-01T00:04:59.900Z starting probe`n2026-01-01T00:05:00.005Z probe succeeded")
    $checkMenu = 'Logs around selected health check'
    Invoke-Button (Get-ScrollableMenuAction $checkMenu 'Container logs' -VisibleItem)
    $null = Wait-Until 'the selected older check opens at completion, not its start or the latest run' {
        (Find-Element 'Back to health checks' $button) -and (Find-Element '5 ms after event') -and
            (Find-Element 'Showing line 2') -and (Get-ContainerLog) -like '*probe succeeded*'
    }
    Click-Docker 'Back to health checks'
    $null = Wait-Until 'the same older check and output are still selected' {
        (Get-SelectedHealthRun) -ceq $olderRun -and (Get-DockerHealthOutput) -like '*earlier probe passed*'
    }
    if (@(Read-LiveLogTrace $checkLogTrace).Count -ne 1 -or @(Read-LiveLogTrace $healthTrace).Count -ne 1) {
        throw 'Opening one log window should not repeat the health check request'
    }
    Remove-Item -LiteralPath $checkLogMode

    $healthMode = Join-Path $fixture 'docker-health-mode'
    [IO.File]::WriteAllText($healthMode, 'replaced')
    Click-Docker 'Refresh health checks'
    $null = Wait-Until 'a different container ID cannot replace the selected check' {
        (Find-Element "Previous result${dot}Docker no longer reports the selected container ID") -and
            !(Find-Element $checkMenu $button) -and
            (Get-SelectedHealthRun) -ceq $olderRun -and (Get-DockerHealthOutput) -like '*earlier probe passed*'
    }
    [IO.File]::WriteAllText($healthMode, 'newer')
    Click-Docker 'Refresh health checks'
    $null = Wait-Until 'a good refresh keeps the chosen older check while updating the status' {
        (Find-Element "Health${dot}healthy") -and (Find-Element "Consecutive failures${dot}0") -and
            (Get-SelectedHealthRun) -ceq $olderRun -and (Get-DockerHealthOutput) -like '*earlier probe passed*'
    }
    [IO.File]::WriteAllText($healthMode, 'empty')
    Click-Docker 'Refresh health checks'
    $null = Wait-Until 'a configured health check can have no completed runs yet' {
        (Find-Element 'Docker has not reported any completed health checks.') -and !(Get-DockerHealthOutput) -and
            !(Find-Element $checkMenu $button)
    }
    Click-Docker 'Back to container details'

    $eventTrace = Join-Path $fixture 'docker-events-trace'
    if (Read-LiveLogTrace $eventTrace) { throw 'Ordinary Docker details read container events' }
    Click-Docker 'Container events'
    $null = Wait-Until 'the on-demand event query is waiting for Docker' {
        (Find-Element "Reading Docker events$([char]0x2026)") -and (Read-LiveLogTrace $eventTrace)
    }
    Assert-LiveShell 'shell-during-docker-events/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-events-release'), '')
    $fraction = $started.LastIndexOf(' ')
    $death = $started.Insert($fraction, '.001020301')
    $oom = $started.Insert($fraction, '.001020300')
    $null = Wait-Until 'the history shows the selected container events newest first in Windows time' {
        $events = Get-DockerEventHistory
        $events -and (Find-Element "3 retained events${dot}Last hour") -and
            $events.Contains("$death${dot}die${dot}Exit 137") -and
            $events.Contains("$oom${dot}oom") -and $events.Contains("$created${dot}start") -and
            $events.IndexOf("$death${dot}die") -lt $events.IndexOf("$oom${dot}oom")
    }

    $eventMode = Join-Path $fixture 'docker-events-mode'
    [IO.File]::WriteAllText($eventMode, 'replaced')
    Select-NativeComboItem 'Container event window' 'Last 15 minutes' -Close
    $null = Wait-Until 'a mismatched event preserves the last verified window' {
        (Find-Element "Previous result${dot}Docker returned an event for a different container") -and
            (Find-Element "3 retained events${dot}Last hour") -and (Get-DockerEventHistory) -like '*Exit 137*'
    }
    [IO.File]::WriteAllText($eventMode, 'empty')
    Click-Docker 'Refresh container events'
    $null = Wait-Until 'an empty refresh describes the newly selected window' {
        (Find-Element "No retained events${dot}Last 15 minutes") -and !(Get-DockerEventHistory)
    }
    [IO.File]::WriteAllText($eventMode, 'ok')
    Select-NativeComboItem 'Container event window' 'Last 24 hours' -Close
    $null = Wait-Until 'the day window loads its own history' {
        (Find-Element "3 retained events${dot}Last 24 hours") -and (Get-DockerEventHistory) -like '*Exit 137*'
    }
    Click-Docker 'Back to container details'

    $processTrace = Join-Path $fixture 'docker-processes-trace'
    if (Read-LiveLogTrace $processTrace) { throw 'Ordinary Docker details read the process table' }
    Click-Docker 'Container processes'
    $null = Wait-Until 'the process snapshot is using its own Docker tooling channel' {
        (Find-Element "Reading Docker processes$([char]0x2026)") -and (Read-LiveLogTrace $processTrace)
    }
    Assert-LiveShell 'shell-during-docker-processes/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-processes-release'), '')
    $null = Wait-Until 'the first process page is ranked by lifetime CPU' {
        $labels = @(Get-NativeTextLabels)
        $worker = [Array]::IndexOf($labels, 'worker pool')
        $cache = [Array]::IndexOf($labels, 'cache')
        (Find-Element '23 of 23 processes') -and $worker -ge 0 -and $cache -gt $worker -and
            ($labels -like "*CPU 37.5%${dot}RSS 4.0 MiB*")
    }
    Click-Docker 'Next'
    $null = Wait-Until 'the second page has the remaining processes' {
        (Find-Element '2 / 2') -and (Find-Element 'idle-1019') -and !(Find-Element 'worker pool')
    }
    Select-NativeComboItem 'Sort container processes' 'Resident memory' -Close
    $null = Wait-Until 'sorting by RSS returns to the first page' {
        $labels = @(Get-NativeTextLabels)
        $cache = [Array]::IndexOf($labels, 'cache')
        $worker = [Array]::IndexOf($labels, 'worker pool')
        (Find-Element '1 / 2') -and $cache -ge 0 -and $worker -gt $cache
    }
    $processFilter = Wait-Until 'the local process filter is available' { Find-Element 'Filter container processes' }
    $processFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('45')
    $null = Wait-Until 'a numeric filter matches process and parent IDs' {
        (Find-Element '2 of 23 processes') -and (Find-Element 'worker pool') -and (Find-Element 'cache') -and
            !(Find-Element 'supervisor')
    }
    if (@(Read-LiveLogTrace $processTrace).Count -ne 1) { throw 'Process sorting or filtering contacted Docker again' }

    $processMode = Join-Path $fixture 'docker-processes-mode'
    [IO.File]::WriteAllText($processMode, 'changed')
    Click-Docker 'Refresh container processes'
    $null = Wait-Until 'a container restart keeps the previous process snapshot and filter' {
        ((Get-NativeTextLabels) -like "Previous result${dot}*The container changed while reading its processes. Refresh the process list.") -and
            (Find-Element '2 of 23 processes') -and (Find-Element 'worker pool')
    }
    [IO.File]::WriteAllText($processMode, 'inactive')
    Click-Docker 'Refresh container processes'
    $null = Wait-Until 'an exited container shows an empty process table' {
        (Find-Element "Container state${dot}exited") -and (Find-Element 'Docker reports no running processes.') -and
            !(Find-Element 'worker pool')
    }
    Click-Docker 'Back to container details'
    $networkTrace = Join-Path $fixture 'docker-network-trace'
    if (@(Read-LiveLogTrace $networkTrace).Count -ne 1) { throw 'The network inspector was used outside the earlier resource view' }
    Click-Docker 'Inspect network'
    $null = Wait-Until 'network inspection has a dedicated SSH channel' {
        (Find-Element "Reading Docker network$([char]0x2026)") -and (Read-LiveLogTrace $networkTrace)
    }
    Assert-LiveShell 'shell-during-docker-network/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-network-release'), '')
    $null = Wait-Until 'network configuration, subnet, and endpoints identify the attached network' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like "*Driver${dot}bridge*Internal${dot}Yes*") -and
            ($labels -like "*172.17.0.0/16*Gateway${dot}fd00::1*") -and
            (Find-Element '3 of 3 reported endpoints') -and (Find-Element 'reported-load-balancer') -and
            !(Find-Element 'Inspect container reported-load-balancer')
    }
    $networkFilter = Wait-Until 'the local endpoints filter is available' { Find-Element 'Filter Docker network endpoints' }
    $networkFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('fd00::3')
    $null = Wait-Until 'the endpoint filter matches IPv6 addresses' {
        (Find-Element '1 of 3 reported endpoints') -and (Find-Element 'web-shadow') -and
            !(Find-Element 'reported-load-balancer')
    }
    Click-Docker 'Inspect container web-shadow'
    $null = Wait-Until 'the selected endpoint opens that exact container' { Find-Element 'canonical-peer' }
    Click-Docker 'Back to network details'
    $null = Wait-Until 'returning from the peer restores the local endpoint filter' {
        (Find-Element '1 of 3 reported endpoints') -and (Find-Element 'web-shadow')
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-network-mode'), 'replaced')
    Click-Docker 'Refresh Docker network'
    $null = Wait-Until 'a different Docker network ID leaves the last verified snapshot available' {
        ((Get-NativeTextLabels) -like "Previous result${dot}*selected network ID") -and
            (Find-Element '1 of 3 reported endpoints') -and (Find-Element 'web-shadow')
    }
    Click-Docker 'Back to container details'
    $volumeTrace = Join-Path $fixture 'docker-volume-trace'
    $volumeMode = Join-Path $fixture 'docker-volume-mode'
    if (@(Read-LiveLogTrace $volumeTrace).Count -ne 1) { throw 'The volume inspector was used outside the earlier resource view' }
    Click-Docker 'Inspect volume'
    $null = Wait-Until 'volume inspection starts an independent tools channel' {
        (Find-Element "Reading Docker volume$([char]0x2026)") -and (Read-LiveLogTrace $volumeTrace)
    }
    Assert-LiveShell 'shell-during-docker-volume/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-volume-release'), '')
    $null = Wait-Until 'the volume shows both mount destinations and the stopped consumer' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like "*Driver${dot}local*Mountpoint${dot}/var/lib/docker/volumes/edge_data/_data*Created${dot}$created*") -and
            ($labels -like "*/srv/data${dot}Read/write*/srv/archive${dot}Read-only*") -and
            (Find-Element '2 of 2 attached containers') -and ($labels -like "Exited (0)${dot}alpine*")
    }
    $volumeFilter = Wait-Until 'the local volume consumer filter is available' { Find-Element 'Filter Docker volume consumers' }
    $volumeFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('exited shadow')
    $null = Wait-Until 'the filter matches a stopped consumer by name and state' {
        (Find-Element '1 of 2 attached containers') -and (Find-Element 'Inspect container web-shadow' $button)
    }
    Click-Docker 'Inspect container web-shadow'
    $null = Wait-Until 'the stopped consumer opens by exact ID' { Find-Element 'canonical-peer' }
    Click-Docker 'Back to volume details'
    $null = Wait-Until 'returning to the volume keeps its consumer filter' { Find-Element '1 of 2 attached containers' }
    [IO.File]::WriteAllText($volumeMode, 'replaced')
    Click-Docker 'Refresh Docker volume'
    $null = Wait-Until 'a same-name replacement leaves the last verified volume visible' {
        ((Get-NativeTextLabels) -like "Previous result${dot}*selected volume identity") -and
            (Find-Element '1 of 2 attached containers')
    }
    [IO.File]::WriteAllText($volumeMode, 'detached')
    Click-Docker 'Refresh Docker volume'
    $null = Wait-Until 'a detached source leaves the last verified volume visible' {
        ((Get-NativeTextLabels) -like "Previous result${dot}*volume on the selected container") -and
            (Find-Element '1 of 2 attached containers')
    }
    Click-Docker 'Back to container details'
    $inspectMode = Join-Path $fixture 'docker-inspect-mode'
    $imageTrace = Join-Path $fixture 'docker-image-trace'
    if (Read-LiveLogTrace $imageTrace) { throw 'Ordinary Docker details read the image' }
    Click-Docker 'Inspect image'
    $null = Wait-Until 'image inspection starts an independent tools channel' {
        (Find-Element "Reading Docker image$([char]0x2026)") -and (Read-LiveLogTrace $imageTrace)
    }
    Assert-LiveShell 'shell-during-docker-image/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-image-release'), '')
    $null = Wait-Until 'the pinned image shows local tags, digest, platform and filesystem layers' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like "*Requested reference${dot}nginx:latest*Platform${dot}linux/amd64*Created${dot}$created*Filesystem layers${dot}1*") -and
            ($labels -contains 'nginx:current') -and ($labels -contains 'nginx@sha256:registry-digest') -and
            (Find-Element 'Filesystem layer IDs')
    }
    Click-Docker 'Containers using this image'
    $null = Wait-Until 'only containers using the exact image are listed' {
        (Find-Element '2 of 2 containers using this image') -and
            (Find-Element 'Inspect container web-shadow' $button) -and
            !(Find-Element 'Inspect container descendant' $button)
    }
    $imageFilter = Wait-Until 'the image container filter is available' { Find-Element 'Filter Docker image containers' }
    $imageFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('exited shadow')
    $null = Wait-Until 'the image container filter matches a stopped container' {
        (Find-Element '1 of 2 containers using this image') -and (Find-Element 'Inspect container web-shadow' $button)
    }
    Click-Docker 'Inspect container web-shadow'
    $null = Wait-Until 'the image consumer opens by exact ID' { Find-Element 'canonical-peer' }
    Click-Docker 'Back to image containers'
    $null = Wait-Until 'returning to the image containers keeps the filter' { Find-Element '1 of 2 containers using this image' }
    Click-Docker 'Back to image details'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-image-mode'), 'replaced')
    Click-Docker 'Refresh Docker image'
    $null = Wait-Until 'an incorrect image ID leaves the previous provenance visible' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like "Previous result${dot}*selected image ID") -and ($labels -contains 'nginx:current') -and
            !($labels -contains 'other:latest')
    }
    Click-Docker 'Back to container details'
    [IO.File]::WriteAllText($inspectMode, 'replaced')
    Click-Docker 'Refresh container details'
    $null = Wait-Until 'a different returned Docker ID keeps the last successful inspection' {
        $runtime = Get-DockerDetails 'runtime'
        $runtime -and $runtime.Contains("Restarts${dot}3") -and !$runtime.Contains('999') -and
            (Get-NativeTextLabels | Where-Object { $_.Contains('Docker no longer reports the selected container ID') })
    }
    [IO.File]::WriteAllText($inspectMode, 'ok')
    if (@(Get-UsageRequests).Count -ne 0) { throw 'Docker usage sampling started before opt-in' }
    Click-Docker 'Start live usage'
    $null = Wait-Until 'live Docker CPU, memory, I/O and tasks for the selected ID' {
        $usage = Get-DockerDetails 'usage'
        $offset = [DateTimeOffset]::Now.ToString('zzz', [Globalization.CultureInfo]::InvariantCulture)
        $usage -and $usage.Contains("Last sampled${dot}") -and $usage.Contains(" $offset") -and
            $usage.Contains("CPU${dot}23.75%") -and $usage.Contains('32MiB / 256MiB (12.50%)') -and
            $usage.Contains('20kB / 5kB') -and $usage.Contains('9kB / 3kB') -and
            $usage.Contains("Processes and threads${dot}7") -and
            (Find-Element "CPU history${dot}Peak 23.75%") -and
            (Find-Element "Memory limit usage history${dot}Peak 12.50%")
    }
    $usageMode = Join-Path $fixture 'docker-usage-mode'
    [IO.File]::WriteAllText($usageMode, 'hold')
    $held = Wait-Until 'automatic Docker usage refresh' {
        $requests = @(Get-UsageRequests)
        if ($requests.Count -ge 2) { $requests[1].Split(' ')[0] }
    }
    Assert-LiveShell 'shell-during-docker-stats/'
    Click-Docker 'Pause live usage'
    $null = Wait-Until 'pause closes the running stats request and keeps the last reading' {
        $usage = Get-DockerDetails 'usage'
        $usage -and $usage.Contains("Paused${dot}") -and $usage.Contains('23.75%') -and
            (Find-Element "CPU history${dot}Peak 23.75%") -and
            (Read-LiveLogTrace (Join-Path $fixture 'health-trace') | Where-Object { $_ -ceq "close $held" })
    }
    [IO.File]::WriteAllText($usageMode, 'replaced')
    Click-Docker 'Resume live usage'
    $null = Wait-Until 'usage refresh of a different Docker ID preserves the last verified reading' {
        $usage = Get-DockerDetails 'usage'
        $usage -and $usage.Contains('Docker no longer reports the selected container ID') -and
            $usage.Contains('23.75%') -and (Find-Element "CPU history${dot}Peak 23.75%")
    }
    [IO.File]::WriteAllText($usageMode, 'multicore')
    $null = Wait-Until 'Docker CPU history includes readings over 100 percent' {
        Find-Element "CPU history${dot}Peak 218.75%"
    }
    [IO.File]::WriteAllText($usageMode, 'ok')
    $null = Wait-Until 'the current reading falls below the recorded CPU peak' {
        $usage = Get-DockerDetails 'usage'
        $usage -and $usage.Contains("CPU${dot}23.75%")
    }
    Click-Docker 'Pause live usage'
    $prefix = "CPU peak${dot}218.75% at "
    $peak = Wait-Until 'the peak has a Windows-local sample time' {
        Get-NativeTextLabels | Where-Object { $_.StartsWith($prefix, [StringComparison]::Ordinal) } |
            Select-Object -First 1
    }
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    $at = [DateTimeOffset]::ParseExact($peak.Substring($prefix.Length), 'yyyy-MM-dd HH:mm:ss zzz', $invariant).ToUniversalTime()
    $dockerFrom = $at.AddSeconds(-150).ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", $invariant)
    $dockerUntil = $at.AddSeconds(149).ToString("yyyy-MM-dd'T'HH:mm:ss'.999999999Z'", $invariant)
    $peakTrace = Join-Path $fixture 'log-history-trace'
    $stamp = $at.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", $invariant)
    [IO.File]::WriteAllLines((Join-Path $fixture 'log-history-command-windows'), [string[]]@('', "--since=$dockerFrom --until=$dockerUntil", "$stamp CPU peak on stderr"))
    [IO.File]::WriteAllText($peakTrace, '')
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-mode'), 'command-window')
    Click-Docker 'Logs around peak'
    $menu = [System.Windows.Automation.ControlType]::MenuItem
    $null = Wait-Until 'memory is also available in the peak menu' { Find-Element 'Memory peak' $menu }
    Invoke-Button (Wait-Until 'the CPU peak log action' { Find-Element 'CPU peak' $menu })
    $null = Wait-Until 'the CPU peak opens the historical Docker logs' {
        (Get-ContainerLog) -like '*CPU peak on stderr*' -and (Find-Element 'Showing line 1')
    }
    $id = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
    $expected = "LC_ALL=C docker container logs --timestamps --since=$dockerFrom --until=$dockerUntil -- $id"
    $requests = @(Read-LiveLogTrace $peakTrace | ForEach-Object { $_.Split(' ', 2)[1] })
    if ($requests.Count -ne 1 -or $requests[0] -cne $expected) {
        throw "Expected the CPU peak to open '$expected'. Actual requests: $($requests -join ' | ')"
    }
    Assert-LiveShell 'shell-during-docker-peak-logs/'
    Click-Docker 'Back to container details'
    $null = Wait-Until 'going back restores the paused history and its original peak time' {
        $usage = Get-DockerDetails 'usage'
        $usage -and $usage.Contains("Paused${dot}") -and (Find-Element $peak)
    }
    [IO.File]::Delete((Join-Path $fixture 'log-history-mode'))
    $usageRows = [ordered]@{
        'CPU' = '23.75%'
        'Memory' = '32MiB / 256MiB (12.50%)'
        'Network received / sent' = '20kB / 5kB'
        'Block I/O read / written' = '9kB / 3kB'
        'Processes and threads' = '7'
    }
    $partialUsageModes = [ordered]@{
        'missing-cpu' = 'CPU'
        'missing-memory' = 'Memory'
        'missing-network-io' = 'Network received / sent'
        'missing-block-io' = 'Block I/O read / written'
        'missing-tasks' = 'Processes and threads'
    }
    foreach ($partialMode in $partialUsageModes.Keys) {
        $missing = $partialUsageModes[$partialMode]
        [IO.File]::WriteAllText($usageMode, $partialMode)
        Click-Docker 'Resume live usage'
        $null = Wait-Until "Docker usage stays available with missing $missing" {
            $usage = Get-DockerDetails 'usage'
            if (!$usage -or !$usage.Contains("Last sampled${dot}") -or $usage.Contains('Sampling failed')) {
                return $false
            }
            foreach ($field in $usageRows.Keys) {
                $expected = if ($field -eq $missing) { 'Unavailable' } else { $usageRows[$field] }
                if (!$usage.Contains("${field}${dot}$expected")) { return $false }
            }
            return $true
        }
        Click-Docker 'Pause live usage'
    }
    [IO.File]::WriteAllText($usageMode, 'ok')
    Click-Docker 'Back to project containers'
    $null = Wait-Until 'return from inspection keeps the project filter' {
        $filter = Find-Element 'Filter project containers'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'gateway'
    }
    Click-Docker 'Logs for web'
    $null = Wait-Until 'stdout and stderr records appear in completion order' { Has-BothStreams }
    $winter = Local-LogTimestamp '2026-01-01T00:05:00Z' '.001020300'
    $summer = Local-LogTimestamp '2026-07-01T00:05:00Z' '.000000010'
    $null = Wait-Until 'Docker logs preserve precision in both Windows seasonal offsets' {
        $text = Get-ContainerLog
        $text -and $text.Contains("$winter first docker stdout") -and $text.Contains("$summer middle docker stderr")
    }
    $id = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
    $null = Wait-Until 'full selected container ID is visible' { Find-Element "ID $id" }
    $query = Wait-Until 'container log search field' { Find-Element 'Find in container logs' }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $toggle = [System.Windows.Automation.TogglePattern]::Pattern
    $clockName = 'Windows local timestamps'
    $checkBoxType = [System.Windows.Automation.ControlType]::CheckBox
    $query.GetCurrentPattern($value).SetValue($winter)
    Click-Docker 'Find'
    $timeMatch = "Match 1 of 1${dot}line 1"
    $null = Wait-Until 'Find uses the displayed Windows timestamp' { Find-Element $timeMatch }
    (Find-Element $clockName $checkBoxType).GetCurrentPattern($toggle).Toggle()
    $null = Wait-Until 'the source timestamp returns and the stale match clears' {
        $text = Get-ContainerLog
        $text -and $text.Contains('2026-01-01T00:05:00.001020300Z first docker stdout') -and
            !(Find-Element $timeMatch)
    }
    (Find-Element $clockName $checkBoxType).GetCurrentPattern($toggle).Toggle()
    $query = Wait-Until 'container log search after switching the timestamp format' { Find-Element 'Find in container logs' }
    $query.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('docker (stdout|stderr)$')
    $regex = Wait-Until 'log regex toggle' { Find-Element 'Regex' ([System.Windows.Automation.ControlType]::CheckBox) }
    $regex.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Click-Docker 'Find'
    $null = Wait-Until 'regex searches both streams in one snapshot' { Find-Element "Match 1 of 3${dot}line 1" }
    Click-Docker 'Next match'
    $stderrMatch = "Match 2 of 3${dot}line 2"
    $null = Wait-Until 'next match reaches the stderr line' { Find-Element $stderrMatch }
    Click-Docker 'Inspect container web'
    $null = Wait-Until 'the same container can be inspected from its logs' { Get-DockerDetails 'runtime' }
    Click-Docker 'Back to container logs'
    $null = Wait-Until 'the log search and selection return after inspection' {
        (Find-Element $stderrMatch) -and (Has-BothStreams)
    }
    [IO.File]::WriteAllText($mode, 'daemon-denied')
    Click-Docker 'Refresh container logs'
    $null = Wait-Until 'daemon error is visible and prior logs are retained' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $condition = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::Text)
        $names = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition) |
            ForEach-Object { $_.Current.Name })
        ($names -like '*daemon permission denied*') -and (Find-Element $stderrMatch) -and (Has-BothStreams)
    }
    Assert-LiveShell 'shell-after-docker-log-denial/'
    Click-Docker 'Back to project containers'
    $null = Wait-Until 'the same project filter returns from logs' { Find-Element '1 of 2 containers' }
    Click-Docker 'Back to Compose projects'
    $null = Wait-Until 'the Compose project search returns after drilling down' {
        $filter = Find-Element 'Filter Compose projects'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'worker'
    }
    Click-Docker 'Back to containers'
    $null = Wait-Until 'the all-containers filter returns from the Compose browser' {
        $filter = Find-Element 'Filter Docker containers'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'nginx restarting'
    }
    [IO.File]::WriteAllText($diskMode, 'ready')
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-image-mode'), 'ready')
    $imageDiskTrace = Join-Path $fixture 'docker-image-disk-trace'
    if (Read-LiveLogTrace $imageDiskTrace) { throw 'The Docker inventory fetched ranked images before they were opened' }
    Click-Docker 'Docker disk usage'
    Click-Docker 'Image disk usage'
    $null = Wait-Until 'image disk usage starts on demand' {
        (Find-Element "Reading image disk usage$([char]0x2026)") -and (Read-LiveLogTrace $imageDiskTrace)
    }
    Assert-LiveShell 'shell-during-image-disk-usage/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-image-disk-release'), '')
    $null = Wait-Until 'an untagged image ranks by unique space ahead of a larger image' {
        $labels = @(Get-NativeTextLabels)
        $untagged = [Array]::IndexOf($labels, 'Untagged image ffffffffffff')
        $tagged = [Array]::IndexOf($labels, 'nginx:current')
        $untagged -ge 0 -and $tagged -gt $untagged -and
            ($labels -like "Unique${dot}900MB*Shared${dot}11.1GB${dot}Total${dot}12GB*Containers${dot}2")
    }
    $imageDiskFilter = Wait-Until 'image disk usage filter' { Find-Element 'Filter image disk usage' }
    $imageId = [IO.File]::ReadAllText((Join-Path $fixture 'docker-image-id'))
    $imageDiskFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($imageId)
    $imageResult = "1 of 2 images${dot}Largest unique sizes first"
    $null = Wait-Until 'filtering by full image ID keeps the tagged image' {
        (Find-Element $imageResult) -and (Find-Element 'Inspect image nginx:current' $button)
    }
    Click-Docker 'Inspect image nginx:current'
    $null = Wait-Until 'the disk view opens the existing inspector by full image ID' {
        (Find-Element "Image ID${dot}$imageId") -and (Find-Element 'Containers using this image' $button) -and
            !((Get-NativeTextLabels) -like '*Requested reference*')
    }
    Click-Docker 'Containers using this image'
    $null = Wait-Until 'host image inspection lists both exact consumers as inspectable' {
        (Find-Element '2 of 2 containers using this image') -and (Find-Element 'Inspect container web' $button) -and
            (Find-Element 'Inspect container web-shadow' $button) -and !(Find-Element 'Inspect container descendant' $button)
    }
    Click-Docker 'Inspect container web-shadow'
    $null = Wait-Until 'the host image consumer opens by full container ID' { Find-Element 'canonical-peer' }
    Click-Docker 'Back to image containers'
    Click-Docker 'Back to image details'
    Click-Docker 'Back to image disk usage'
    $null = Wait-Until 'returning to image storage restores the image filter' { Find-Element $imageResult }
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-image-disk-mode'), 'invalid')
    Click-Docker 'Refresh image disk usage'
    $null = Wait-Until 'a failed image refresh keeps the filtered results' {
        ((Get-NativeTextLabels) -like "Previous result${dot}*image disk usage list") -and (Find-Element $imageResult)
    }
    Click-Docker 'Back to Docker disk usage'
    [IO.File]::WriteAllText($volumeMode, 'ready')
    $volumeDiskTrace = Join-Path $fixture 'docker-volume-disk-trace'
    if (Read-LiveLogTrace $volumeDiskTrace) { throw 'The Docker summary fetched ranked volumes before they were opened' }
    Click-Docker 'Local volume disk usage'
    $null = Wait-Until 'volume disk usage starts on demand' {
        (Find-Element "Reading volume disk usage$([char]0x2026)") -and (Read-LiveLogTrace $volumeDiskTrace)
    }
    Assert-LiveShell 'shell-during-volume-disk-usage/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-volume-disk-release'), '')
    $null = Wait-Until 'volume sizes are ranked and unknown references stay visible' {
        $labels = @(Get-NativeTextLabels)
        $spare = [Array]::IndexOf($labels, 'spare_data')
        $edge = [Array]::IndexOf($labels, 'edge_data')
        $unknown = [Array]::IndexOf($labels, 'unknown_data')
        $spare -ge 0 -and $edge -gt $spare -and $unknown -gt $edge -and
            ($labels -like "Size${dot}900MB${dot}References${dot}2*") -and
            ($labels -like "Size${dot}Unavailable${dot}References${dot}Unavailable*")
    }
    (Wait-CheckBox 'Unreferenced only' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $volumeResult = "1 of 3 volumes${dot}Largest sizes first"
    $null = Wait-Until 'unreferenced volumes exclude unknown reference counts' {
        (Find-Element $volumeResult) -and (Find-Element 'Inspect volume spare_data' $button) -and
            !(Find-Element 'Inspect volume unknown_data' $button)
    }
    Click-Docker 'Inspect volume spare_data'
    $null = Wait-Until 'an unreferenced volume opens without a source container' {
        (Find-Element '0 of 0 attached containers') -and
            ((Get-NativeTextLabels) -like "*Mountpoint${dot}/var/lib/docker/volumes/spare_data/_data*") -and
            !(Find-Element 'Attached here')
    }
    Click-Docker 'Back to volume disk usage'
    $null = Wait-Until 'returning from the volume inspector keeps the unreferenced filter' { Find-Element $volumeResult }
    (Wait-CheckBox 'Unreferenced only' ([System.Windows.Automation.ToggleState]::On)).Toggle()
    $volumeDiskFilter = Wait-Until 'volume disk usage filter' { Find-Element 'Filter volume disk usage' }
    $volumeDiskFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('edge local')
    $null = Wait-Until 'volume name and driver can be filtered together' {
        (Find-Element $volumeResult) -and (Find-Element 'Inspect volume edge_data' $button)
    }
    Click-Docker 'Inspect volume edge_data'
    $null = Wait-Until 'volume details list both referenced containers including the stopped one' {
        (Find-Element '2 of 2 attached containers') -and (Find-Element 'Inspect container web' $button) -and
            (Find-Element 'Inspect container web-shadow' $button) -and ((Get-NativeTextLabels) -like "Exited (0)${dot}alpine*")
    }
    Click-Docker 'Inspect container web-shadow'
    $null = Wait-Until 'the volume consumer opens the full container ID' { Find-Element 'canonical-peer' }
    Click-Docker 'Back to volume details'
    Click-Docker 'Back to volume disk usage'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-volume-disk-mode'), 'invalid')
    Click-Docker 'Refresh volume disk usage'
    $null = Wait-Until 'a failed volume usage refresh retains the name and driver filter' {
        ((Get-NativeTextLabels) -like "Previous result${dot}*volume disk usage list") -and
            (Find-Element $volumeResult) -and (Find-Element 'Inspect volume edge_data' $button)
    }
    Click-Docker 'Back to Docker disk usage'
    $cacheTrace = Join-Path $fixture 'docker-build-cache-disk-trace'
    $cacheMode = Join-Path $fixture 'docker-build-cache-disk-mode'
    if (Read-LiveLogTrace $cacheTrace) { throw 'The summary fetched Build Cache records before they were opened' }
    Click-Docker 'Build cache disk usage'
    $null = Wait-Until 'a Docker daemon with an empty cache shows an empty state' {
        Find-Element 'No build cache records reported'
    }
    [IO.File]::WriteAllText($cacheMode, 'hold')
    Click-Docker 'Refresh build cache disk usage'
    $null = Wait-Until 'a Build Cache refresh uses a tools channel' {
        (Find-Element "Reading build cache disk usage$([char]0x2026)") -and
            @(Read-LiveLogTrace $cacheTrace).Count -eq 2
    }
    Assert-LiveShell 'shell-during-build-cache-disk-usage/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-build-cache-disk-release'), '')
    $lastUsed = [DateTimeOffset]::Parse('2026-07-01T00:06:00.0010203+05:30').ToLocalTime().ToString(
        'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    $null = Wait-Until 'cache records rank by size and show active, shared and local-time fields' {
        $labels = @(Get-NativeTextLabels)
        $active = [Array]::IndexOf($labels, 'active-big')
        $idle = [Array]::IndexOf($labels, 'idle-shared')
        $unknown = [Array]::IndexOf($labels, 'unknown-size')
        $active -ge 0 -and $idle -gt $active -and $unknown -gt $idle -and
            ($labels -like "Size${dot}1.25GB${dot}regular*In use${dot}Unshared${dot}Uses${dot}2*") -and
            ($labels -like "Size${dot}900MB${dot}source.local*Idle${dot}Shared${dot}Uses${dot}5*Last used${dot}$lastUsed")
    }
    (Wait-CheckBox 'Not in use only' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-Until 'the activity filter keeps the two idle cache records' {
        (Find-Element "2 of 3 records${dot}Largest sizes first") -and !(Find-Element 'active-big')
    }
    $cacheFilter = Wait-Until 'Build Cache disk usage filter' { Find-Element 'Filter build cache disk usage' }
    $cacheFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('idle source.local')
    $cacheResult = "1 of 3 records${dot}Largest sizes first"
    $null = Wait-Until 'the Build Cache filter matches both ID and type' {
        (Find-Element $cacheResult) -and (Find-Element 'idle-shared')
    }
    [IO.File]::WriteAllText($cacheMode, 'invalid')
    Click-Docker 'Refresh build cache disk usage'
    $null = Wait-Until 'failed cache refresh keeps the filtered ranking' {
        ((Get-NativeTextLabels) -like "Previous result${dot}*build cache disk usage list") -and
            (Find-Element $cacheResult) -and (Find-Element 'idle-shared')
    }
    Click-Docker 'Back to Docker disk usage'
    Click-Docker 'Build cache disk usage'
    $null = Wait-Until 'reopening Build Cache restores its filter and activity toggle' {
        (Find-Element $cacheResult) -and (Wait-CheckBox 'Not in use only' ([System.Windows.Automation.ToggleState]::On))
    }
    Click-Docker 'Back to Docker disk usage'
    Click-Docker 'Back to containers'
    $null = Wait-Until 'the original container filter is still selected' { Find-Element '1 of 5 containers' }
    $networkListMode = Join-Path $fixture 'docker-networks-mode'
    if (@(Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'networks-list *' }).Count -ne 1) {
        throw 'The network list should only have been fetched for the earlier Compose scan'
    }
    Click-Docker 'Docker networks'
    $null = Wait-Until 'network inventory fetches on a sibling SSH channel' {
        (Find-Element "Reading Docker networks$([char]0x2026)") -and
            (Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'networks-list * hold' })
    }
    Assert-LiveShell 'shell-during-docker-network-list/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-networks-release'), '')
    $null = Wait-Until 'local and swarm networks are listed' {
        (Find-Element '3 of 3 networks') -and (Find-Element 'Inspect Docker network shared-net' $button)
    }
    $networkListFilter = Wait-Until 'Docker network inventory filter' { Find-Element 'Filter Docker networks' }
    $networkListFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('edge-prod bridge')
    $null = Wait-Until 'the network list filters by Compose project and driver' {
        (Find-Element '1 of 3 networks') -and (Find-Element 'Inspect Docker network spare-net' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-network-mode'), 'ok')
    Click-Docker 'Inspect Docker network spare-net'
    $unusedNetworkId = [IO.File]::ReadAllText((Join-Path $fixture 'docker-network-unused-id'))
    $null = Wait-Until 'an unused network opens by its full ID' {
        (Find-Element "Network ID${dot}$unusedNetworkId") -and (Find-Element 'Docker reports no endpoints.')
    }
    Click-Docker 'Back to Docker networks'
    $networkListFilter = Wait-Until 'returning to the network list retains its filter' {
        $filter = Find-Element 'Filter Docker networks'
        if ($filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'edge-prod bridge') { $filter }
    }
    $networkListFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('bridge local')
    $null = Wait-Until 'matching driver and scope leaves both local networks' { Find-Element '2 of 3 networks' }
    Click-Docker 'Inspect Docker network bridge'
    $endpointFilter = Wait-Until 'network inspection from the list shows endpoints' { Find-Element 'Filter Docker network endpoints' }
    $endpointFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('fd00::3')
    $null = Wait-Until 'only the selected peer matches the endpoint filter' { Find-Element '1 of 3 reported endpoints' }
    Click-Docker 'Inspect container web-shadow'
    $null = Wait-Until 'the root network inspector opens the exact peer' { Find-Element 'canonical-peer' }
    Click-Docker 'Back to network details'
    $null = Wait-Until 'back from the peer restores network endpoint search' { Find-Element '1 of 3 reported endpoints' }
    Click-Docker 'Back to Docker networks'
    [IO.File]::WriteAllText($networkListMode, 'invalid')
    Click-Docker 'Refresh Docker networks'
    $null = Wait-Until 'an invalid inventory refresh retains the last filtered list' {
        ((Get-NativeTextLabels) -like "Previous result${dot}*Docker network list row*") -and
            (Find-Element '2 of 3 networks')
    }
    Click-Docker 'Back to containers'
    $null = Wait-Until 'leaving network inventory preserves the original container filter' { Find-Element '1 of 5 containers' }
    $activityTrace = Join-Path $fixture 'docker-activity-trace'
    $activityMode = Join-Path $fixture 'docker-activity-mode'
    if (Read-LiveLogTrace $activityTrace) { throw 'Docker activity was fetched before opening it' }
    Click-Docker 'Docker activity'
    $null = Wait-Until 'Docker activity starts a separate bounded request' {
        (Find-Element "Reading Docker activity$([char]0x2026)") -and (Read-LiveLogTrace $activityTrace)
    }
    Assert-LiveShell 'shell-during-docker-activity/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-activity-release'), '')
    $null = Wait-Until 'the latest page lists network activity and the container exit' {
        (Find-Element "28 of 28 retained events${dot}Last hour") -and
            (Find-Element "network${dot}edge-front") -and (Find-Element 'Inspect container web-shadow' $button) -and
            ((Get-NativeTextLabels) -like "*${dot}die${dot}Exit 137${dot}local*")
    }
    Click-Docker 'Older events'
    $null = Wait-Until 'older events show the volume mount' {
        (Find-Element "volume${dot}edge_data") -and !(Find-Element "network${dot}edge-front")
    }
    $volumeCatalogMode = Join-Path $fixture 'docker-volumes-mode'
    [IO.File]::WriteAllText($volumeCatalogMode, 'ok')
    [IO.File]::WriteAllText($volumeMode, 'ok')
    Click-Docker 'Find current Docker volume edge_data'
    $null = Wait-Until 'a volume event looks up the exact current name' {
        (Find-Element 'Current volume lookup') -and
            (Find-Element 'Inspect Docker volume edge_data' $button) -and
            !(Find-Element 'Inspect Docker volume nightly_store' $button)
    }
    Click-Docker 'Inspect Docker volume edge_data'
    $null = Wait-Until 'the operator can open the current volume after the lookup' {
        Find-Element '2 of 2 attached containers'
    }
    Click-Docker 'Back to volume lookup'
    Click-Docker 'Back to Docker activity'
    $null = Wait-Until 'returning from the volume lookup restores the older event page' {
        (Find-Element '2 / 2') -and (Find-Element 'Find current Docker volume edge_data' $button)
    }
    Click-Docker 'Find current Docker volume backup-0'
    $null = Wait-Until 'a missing volume is never substituted with a longer matching name' {
        (Find-Element 'No current volume found with that name.') -and
            !(Find-Element 'Inspect Docker volume backup-00' $button)
    }
    Click-Docker 'Back to Docker activity'
    $activityFilter = Wait-Until 'the Docker activity filter is available' { Find-Element 'Filter Docker activity' }
    $activityFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('swarm connect edge-front')
    $null = Wait-Until 'filtering resets the page and matches scope, action and name' {
        (Find-Element "1 of 28 retained events${dot}Last hour") -and (Find-Element "network${dot}edge-front")
    }
    Click-Docker 'Inspect Docker network edge-front'
    $networkId = [IO.File]::ReadAllText((Join-Path $fixture 'docker-network-id'))
    $null = Wait-Until 'the network event opens the exact network even if the display name changed' {
        (Find-Element "Network ID${dot}$networkId") -and (Find-Element '3 of 3 reported endpoints')
    }
    Click-Docker 'Inspect container web-shadow'
    $null = Wait-Until 'the event network can navigate to an endpoint container' { Find-Element 'canonical-peer' }
    Click-Docker 'Back to network details'
    Click-Docker 'Back to Docker activity'
    $activityFilter = Wait-Until 'returning from the network restores the timeline filter' {
        $filter = Find-Element 'Filter Docker activity'
        if ($filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'swarm connect edge-front') { $filter }
    }
    $activityFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('cataloged tag')
    Click-Docker 'Inspect Docker image cataloged:v1'
    $null = Wait-Until 'the event image opens by its full ID' {
        (Find-Element "Image ID${dot}$imageId") -and (Find-Element 'Containers using this image' $button)
    }
    Click-Docker 'Containers using this image'
    $null = Wait-Until 'image event details can list verified consumers' {
        Find-Element '2 of 2 containers using this image'
    }
    Click-Docker 'Back to image details'
    Click-Docker 'Back to Docker activity'
    $activityFilter = Wait-Until 'returning from the image restores the same timeline row' {
        $filter = Find-Element 'Filter Docker activity'
        if ($filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'cataloged tag') { $filter }
    }
    $peerId = [IO.File]::ReadAllText((Join-Path $fixture 'docker-peer-id'))
    $activityFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue("container die $peerId")
    $null = Wait-Until 'filtering by full ID finds the exact container event' {
        (Find-Element "1 of 28 retained events${dot}Last hour") -and (Find-Element 'Inspect container web-shadow' $button)
    }
    Click-Docker 'Inspect container web-shadow'
    $null = Wait-Until 'container activity opens the container by full ID' { Find-Element 'canonical-peer' }
    Click-Docker 'Back to Docker activity'
    $null = Wait-Until 'returning from container details restores the activity filter' {
        $filter = Find-Element 'Filter Docker activity'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq "container die $peerId"
    }
    [IO.File]::WriteAllText($activityMode, 'invalid')
    Select-NativeComboItem 'Docker activity window' 'Last 24 hours' -Close
    $null = Wait-Until 'a failed request keeps the earlier retained window and its filter' {
        (Find-Element "1 of 28 retained events${dot}Last hour") -and
            ((Get-NativeTextLabels) -like "Previous result${dot}*Invalid Docker event*")
    }
    [IO.File]::WriteAllText($activityMode, 'empty')
    Click-Docker 'Refresh Docker activity'
    $null = Wait-Until 'refresh obtains the newly selected time window' {
        Find-Element "0 of 0 retained events${dot}Last 24 hours"
    }
    $activityOutput = Join-Path $fixture 'docker-activity-live-output'
    Click-Docker 'Follow Docker activity'
    $activityChannel = Wait-Until 'live activity opens a distinct channel for the selected window' {
        $entry = Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'activity-follow * 24h' } | Select-Object -First 1
        if ($entry) { $entry.Split(' ')[1] }
    }
    Assert-LiveShell 'shell-during-docker-activity-follow/'
    $null = Wait-Until 'the replay replaces the empty snapshot and keeps the current filter' {
        (Find-Element 'Following Docker activity') -and (Find-Element '1 of 28 captured events') -and
            (Find-Element 'Inspect container web-shadow' $button)
    }
    $activityFilter = Wait-Until 'live activity remains searchable' { Find-Element 'Filter Docker activity' }
    $activityFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('edge-live')
    $liveEvent = '{"id":"edge-live","kind":"network","action":"connect","scope":"local","time":1782864310,"time_nano":1782864310000000000}'
    [IO.File]::AppendAllText($activityOutput, $liveEvent.Substring(0, 26))
    Assert-LiveShell 'shell-with-fragmented-docker-event/'
    if (Find-Element "network${dot}edge-live") { throw 'An incomplete event arrived in the timeline' }
    [IO.File]::AppendAllText($activityOutput, $liveEvent.Substring(26) + "`nmalformed docker event`n")
    $null = Wait-Until 'the same stream renders a new complete event once and reports a malformed record' {
        (Find-Element '1 of 29 captured events') -and (Find-Element "network${dot}edge-live") -and
            (Find-Element 'Some Docker events were dropped or could not be read.')
    }
    Click-Docker 'Pause Docker activity'
    Wait-LiveLogClose $followTrace $activityChannel
    $null = Wait-Until 'paused Docker activity keeps the captured data and filter' {
        (Find-Element 'Docker activity paused') -and (Find-Element '1 of 29 captured events')
    }
    Click-Docker 'Follow Docker activity'
    $restartedActivityChannel = Wait-Until 'resuming activity opens a fresh live stream' {
        $entries = @(Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'activity-follow * 24h' })
        if ($entries.Count -eq 2) { $entries[-1].Split(' ')[1] }
    }
    [IO.File]::AppendAllText($activityOutput, $liveEvent.Replace('edge-live', 'edge-live-resumed') + "`n")
    $null = Wait-Until 'new stream replay does not add duplicate rows' {
        (Find-Element 'Following Docker activity') -and (Find-Element '2 of 30 captured events') -and
            (Find-Element "network${dot}edge-live-resumed")
    }
    Click-Docker 'Back to containers'
    Wait-LiveLogClose $followTrace $restartedActivityChannel
    $null = Wait-Until 'leaving activity preserves the original container filter' { Find-Element '1 of 5 containers' }
    $volumeLookups = @(Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'volumes-list * ok' })
    if ($volumeLookups.Count -ne 2) {
        throw 'Volume catalog reads should only come from the two earlier activity lookups'
    }
    [IO.File]::WriteAllText($volumeCatalogMode, 'hold')
    Click-Docker 'Docker volumes'
    $null = Wait-Until 'volume catalog uses an independent SSH channel' {
        (Find-Element "Reading Docker volumes$([char]0x2026)") -and
            (Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'volumes-list * hold' })
    }
    Assert-LiveShell 'shell-during-docker-volume-catalog/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-volumes-release'), '')
    $null = Wait-Until 'volume catalog includes volumes outside disk usage' {
        (Find-Element '24 of 24 volumes') -and (Find-Element 'Inspect Docker volume backup-00' $button)
    }
    Click-Docker 'Next volumes'
    $null = Wait-Until 'the second page lists the plugin volume and Compose metadata' {
        (Find-Element '2 / 2') -and (Find-Element 'Inspect Docker volume nightly_store' $button) -and
            ((Get-NativeTextLabels) -like "Driver fixture-nfs${dot}Scope global${dot}Compose edge-prod${dot}Volume snapshots")
    }
    [IO.File]::WriteAllText($volumeMode, 'ok')
    Click-Docker 'Inspect Docker volume nightly_store'
    $null = Wait-Until 'an unreferenced plugin volume opens from the catalog' {
        (Find-Element '0 of 0 attached containers') -and
            ((Get-NativeTextLabels) -like "Driver${dot}fixture-nfs*Scope${dot}global*")
    }
    [IO.File]::WriteAllText($volumeMode, 'scope-changed')
    Click-Docker 'Refresh Docker volume'
    $null = Wait-Until 'a different scope preserves the verified plugin volume' {
        (Find-Element '0 of 0 attached containers') -and
            ((Get-NativeTextLabels) -like "Previous result${dot}*selected volume identity*") -and
            ((Get-NativeTextLabels) -like "Driver${dot}fixture-nfs*Scope${dot}global*")
    }
    Click-Docker 'Back to Docker volumes'
    $null = Wait-Until 'back preserves the volume list page' { Find-Element '2 / 2' }
    $volumeCatalogFilter = Wait-Until 'volume catalog filter' { Find-Element 'Filter Docker volumes' }
    $volumeCatalogFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('edge-prod snapshots fixture-nfs')
    $null = Wait-Until 'catalog filter matches the Compose volume alias and driver' {
        (Find-Element '1 of 24 volumes') -and (Find-Element 'Inspect Docker volume nightly_store' $button)
    }
    $volumeCatalogFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('edge_data local')
    $null = Wait-Until 'another volume can be found by daemon name and scope' {
        (Find-Element '1 of 24 volumes') -and (Find-Element 'Inspect Docker volume edge_data' $button)
    }
    [IO.File]::WriteAllText($volumeMode, 'ok')
    Click-Docker 'Inspect Docker volume edge_data'
    $volumeConsumerFilter = Wait-Until 'the catalog opens the existing volume consumers filter' { Find-Element 'Filter Docker volume consumers' }
    $volumeConsumerFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('alpine exited')
    $null = Wait-Until 'the stopped consumer matches the volume filter' { Find-Element '1 of 2 attached containers' }
    Click-Docker 'Inspect container web-shadow'
    $null = Wait-Until 'the catalog volume opens the exact stopped consumer' { Find-Element 'canonical-peer' }
    Click-Docker 'Back to volume details'
    $null = Wait-Until 'back from the consumer keeps its volume filter' { Find-Element '1 of 2 attached containers' }
    Click-Docker 'Back to Docker volumes'
    [IO.File]::WriteAllText($volumeCatalogMode, 'invalid')
    Click-Docker 'Refresh Docker volumes'
    $null = Wait-Until 'a failed refresh keeps the catalog filter and last result' {
        (Find-Element '1 of 24 volumes') -and
            ((Get-NativeTextLabels) -like "Previous result${dot}*Invalid Docker volume list row*")
    }
    Click-Docker 'Back to containers'
    $null = Wait-Until 'leaving volume catalog preserves the original container filter' { Find-Element '1 of 5 containers' }
    $imageCatalogMode = Join-Path $fixture 'docker-images-mode'
    if (Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'images-list *' }) {
        throw 'The image catalog was fetched before opening it'
    }
    Click-Docker 'Docker images'
    $null = Wait-Until 'image catalog fetches on an SSH tools channel' {
        (Find-Element "Reading Docker images$([char]0x2026)") -and
            (Read-LiveLogTrace $followTrace | Where-Object { $_ -like 'images-list * hold' })
    }
    Assert-LiveShell 'shell-during-docker-image-catalog/'
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-images-release'), '')
    $null = Wait-Until 'five reference records produce three images and deduplicated counts' {
        (Find-Element '3 of 3 images') -and (Find-Element 'Inspect Docker image nginx:current' $button) -and
            ((Get-NativeTextLabels) -like "sha256:eeeeeeeeeeee${dot}2 tags${dot}1 digest")
    }
    (Wait-CheckBox 'Untagged only' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $untaggedImage = "Inspect Docker image Untagged image${dot}sha256:ffffffffffff"
    $null = Wait-Until 'untagged includes both anonymous and digest-only images' {
        (Find-Element '2 of 3 images') -and (Find-Element $untaggedImage $button) -and
            !(Find-Element 'Inspect Docker image nginx:current' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-image-mode'), 'ok')
    Click-Docker $untaggedImage
    $untaggedId = [IO.File]::ReadAllText((Join-Path $fixture 'docker-image-untagged-id'))
    $null = Wait-Until 'an anonymous image can be inspected by exact image ID' {
        (Find-Element "Image ID${dot}$untaggedId") -and (Find-Element 'Containers using this image' $button)
    }
    Click-Docker 'Back to Docker images'
    $null = Wait-Until 'returning keeps the untagged only toggle' { Find-Element '2 of 3 images' }
    (Wait-CheckBox 'Untagged only' ([System.Windows.Automation.ToggleState]::On)).Toggle()
    $imageCatalogFilter = Wait-Until 'image catalog filter is available' { Find-Element 'Filter Docker images' }
    $imageCatalogFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('archived cccccccc')
    $null = Wait-Until 'digest and repository both match the digest-only entry' {
        (Find-Element '1 of 3 images') -and
            (Find-Element "Inspect Docker image registry.example:5000/archived@sha256:$('c' * 64)" $button)
    }
    $imageCatalogFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('stable eeeeeeee')
    $null = Wait-Until 'an alternate tag and image ID find the single shared image' {
        (Find-Element '1 of 3 images') -and (Find-Element 'Inspect Docker image registry.example:5000/web:stable' $button)
    }
    Click-Docker 'Inspect Docker image registry.example:5000/web:stable'
    $null = Wait-Until 'selecting a tag opens the image pinned by its full ID' {
        (Find-Element "Image ID${dot}$imageId") -and (Find-Element 'Containers using this image' $button)
    }
    Click-Docker 'Containers using this image'
    $null = Wait-Until 'image consumers keep only containers using the exact image' {
        (Find-Element '2 of 2 containers using this image') -and (Find-Element 'Inspect container web-shadow' $button) -and
            !(Find-Element 'Inspect container descendant' $button)
    }
    Click-Docker 'Inspect container web-shadow'
    $null = Wait-Until 'the catalog image opens the stopped consumer' { Find-Element 'canonical-peer' }
    Click-Docker 'Back to image containers'
    Click-Docker 'Back to image details'
    Click-Docker 'Back to Docker images'
    [IO.File]::WriteAllText($imageCatalogMode, 'invalid')
    Click-Docker 'Refresh Docker images'
    $null = Wait-Until 'invalid image refresh preserves the alias filter and prior result' {
        (Find-Element '1 of 3 images') -and (Find-Element 'Inspect Docker image registry.example:5000/web:stable' $button) -and
            ((Get-NativeTextLabels) -like "Previous result${dot}*Invalid Docker image list row*")
    }
    Click-Docker 'Back to containers'
    $null = Wait-Until 'leaving the image catalog preserves the original container filter' { Find-Element '1 of 5 containers' }
    Click-Docker 'Back to Health'
    $null = Wait-Until 'systemd remains accessible from Health' { Find-Element 'Systemd services' $button }
    [IO.File]::WriteAllText($mode, 'ok')
    Click-Docker 'Docker containers'
    $null = Wait-Until 'Docker inventory reopened for follow' { Find-Element 'Logs for web' $button }
    Click-Docker 'Logs for web'
    $null = Wait-Until 'reopened container snapshot' { Has-BothStreams }
    Click-Docker 'Follow log'
    $channel = Wait-LiveLogChannel $followTrace 1
    $liveStamp = Local-LogTimestamp '2026-07-01T00:06:00Z' '.000000010'
    $null = Wait-Until 'both Docker streams appear in follow mode' {
        $text = Get-ContainerLog
        $text -and $text.Contains("$liveStamp docker follow stdout") -and $text.Contains('docker follow stderr')
    }
    $burst = (1..2200 | ForEach-Object { "docker volume line $_" }) -join "`n"
    [IO.File]::AppendAllText($followOutput, "$burst`n")
    Assert-LiveShell 'shell-during-docker-follow/'
    $null = Wait-Until 'bounded live viewer scrolls to the newest lines' {
        $log = Get-ContainerLogDocument
        if ($log -and (Find-Element 'Older lines dropped from the live buffer')) {
            $scroll = Find-NativeVerticalScroll $log.Element
            $log.Text.Contains('docker volume line 2200') -and $scroll -and $scroll.Current.VerticalScrollPercent -ge 99.5
        }
    }
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    $null = Wait-Until 'PowerShell becomes the active pane' { (Sessions | Where-Object id -eq $local).active }
    Wait-LiveLogClose $followTrace $channel
    if (Find-Element 'Container logs') { throw 'The old container log survived switching to PowerShell' }
    Test-UsageCapture $local
    Test-UsageRecording $local
    $repeatArchive = Test-UsageRepeat $local
    $null = Control @('focus-pane','--pane',"$remote")
    $null = Wait-Until 'returning to the original SSH pane restores its Health sidebar' {
        (Sessions | Where-Object id -eq $remote).active -and (Find-Element 'Inspect container web' $button)
    }
    Click-Docker 'Inspect container web'
    $null = Wait-Until 'a nonrunning container has no shell action' {
        (Get-DockerDetails 'runtime') -and !(Find-Element 'Open container shell' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-inspect-mode'), 'running')
    Click-Docker 'Refresh container details'
    Click-Docker 'Open container shell'
    $container = Wait-Until 'the container shell gets its own active tab' {
        $session = Sessions | Where-Object { $_.id -ne $remote -and $_.id -ne $local -and $_.active }
        if ($session) { $session.id }
    }
    $null = Control @('wait-ssh-connected','--pane',"$container",'--timeout','10')
    $null = Control @('wait-for-text','--pane',"$container",'--timeout','5','container-shell-ready')
    Assert-LiveShell 'original-shell-during-container/'
    $probe = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("container-probe`r"))
    $null = Control @('send-text','--pane',"$container",'--no-paste','--base64',$probe)
    $null = Control @('wait-for-text','--pane',"$container",'--timeout','5','container-shell-reply')
    $exit = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("exit`r"))
    $null = Control @('send-text','--pane',"$container",'--no-paste','--base64',$exit)
    $null = Control @('wait-for-text','--pane',"$container",'--timeout','5','container-shell-ended')
    $null = Control @('close-pane','--pane',"$container")
    Assert-LiveShell 'original-shell-after-container-exit/'
    $null = Control @('focus-pane','--pane',"$local")
    Test-BackgroundRecordingSampleTools $local
    Test-RecordingTrendEvidence $local
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $reopened = Control @('open-diagnostic','--window',"$windowId",'--kind','docker-usage-recording-archive','--file',$repeatArchive)
    if (!$reopened.comparison) { throw 'Control did not open the archived repeat as a recording comparison' }
    $null = Wait-Until 'Diagnostics restores the repeat verdict and its saved CPU limit' {
        (Find-Element 'Docker recording comparison') -and (Find-Element 'Docker regression budget exceeded') -and
            (Find-Element "CPU${dot}Exceeded${dot}Limit 125.00 pp") -and
            (Find-Element "web${dot}Observed increase 138.75 pp")
    }
    if (!(Sessions | Where-Object { $_.id -eq $local -and $_.active })) {
        throw 'Opening the stored repeat verdict changed the active PowerShell pane'
    }
} catch {
    $failure = $_
    $labels = try { (Get-NativeTextLabels) -join ' | ' } catch { $_.Exception.Message }
    $events = try { Get-DockerEventHistory } catch { $_.Exception.Message }
    throw "$($failure.Exception.Message)$([char]10)$($failure.ScriptStackTrace)$([char]10)Labels: $labels$([char]10)Events: $events"
} finally {
    Close-FixtureApp $app
}
