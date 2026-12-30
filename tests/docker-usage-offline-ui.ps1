[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_HEALTH_PICKER_SMOKE_DIR = $State
$button = [System.Windows.Automation.ControlType]::Button
$dot = ' ' + [char]0xb7 + ' '
$stamp = '2026-07-01T12:02:03.000-04:00'
$localStamp = [DateTimeOffset]::Parse($stamp).ToLocalTime().ToString(
    'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
$report = Join-Path $State 'docker-usage-offline.json'
$after = Join-Path $State 'docker-usage-after.json'
$archive = Join-Path $State 'docker-usage-archive.json'
$recording = Join-Path $State 'docker-recording-view.json'
$deployedRecording = Join-Path $State 'docker-recording-deployed.json'
$regressionBefore = Join-Path $State 'docker-regression-before.json'
$regressionAfter = Join-Path $State 'docker-regression-after.json'
$differentHost = Join-Path $State 'docker-usage-other-host.json'
$future = Join-Path $State 'future-docker-usage.json'
$profiles = Join-Path $State 'profiles.json'
$workerId = 'c' * 64
$stableId = 'e' * 64
$captureFilter = 'app `[tag](notes)`' + [char]10 + 'unexpected line'

function Reading([long]$Cpu, [long]$Bytes, [long]$Memory, [string]$Display) {
    @{
        cpu_basis_points = $Cpu; memory_used_bytes = $Bytes; memory_limit_basis_points = $Memory
        memory_display = $Display; network_display = '80kB / 4kB'; block_io_display = '16kB / 5kB'; tasks = 9
    }
}

$document = @{
    kind = 'w11term-docker-usage'; schema_version = 1
    endpoint = @{ host = 'docker.example'; user = 'ops'; port = 2222 }
    sampled_at = $stamp; stale = $true
    scope = @{ compose_project = 'edge'; compose_service = 'worker'; filter = $captureFilter }
    sort = 'memory_used'; reported_containers = 3
    containers = @(
        @{ id = 'a' * 64; name = 'memory-heavy app'; usage = (Reading 1175 1GB 5000 '1GiB / 2GiB') },
        @{ id = 'b' * 64; name = 'cpu-heavy app'; usage = (Reading 21875 64MB 2500 '64MiB / 256MiB') },
        @{ id = $stableId; name = 'stable app'; usage = (Reading 1000 16MB 2000 '16MiB / 80MiB') },
        @{ id = $workerId; name = 'missing worker app'; usage = $null }
    )
}
[IO.File]::WriteAllText($report, ($document | ConvertTo-Json -Depth 6))
$document.schema_version = 2
[IO.File]::WriteAllText($future, ($document | ConvertTo-Json -Depth 6))
$document.schema_version = 1
$document.stale = $false
$document.scope.compose_service = $null
$afterStamp = '2026-07-01T14:02:03.000-04:00'
$document.sampled_at = $afterStamp
$afterLocal = [DateTimeOffset]::Parse($afterStamp).ToLocalTime().ToString(
    'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
$renamedUsage = Reading 1250 128MB 5000 '128MiB / 256MiB'
$renamedUsage.memory_limit_basis_points = $null
$document.containers = @(
    @{ id = 'a' * 64; name = 'memory-heavy app'; usage = (Reading 2000 2GB 10000 '2GiB / 2GiB') },
    @{ id = 'b' * 64; name = 'cpu-heavy renamed'; usage = $renamedUsage },
    @{ id = $stableId; name = 'stable app'; usage = (Reading 1000 16MB 2000 '16MiB / 80MiB') },
    @{ id = 'd' * 64; name = 'missing worker app'; usage = $null }
)
[IO.File]::WriteAllText($after, ($document | ConvertTo-Json -Depth 6))
$baseline = [IO.File]::ReadAllText($report) | ConvertFrom-Json
$recordedEnd = [DateTimeOffset]::Parse($stamp).AddSeconds(11)
$recordedEndLocal = $recordedEnd.ToLocalTime().ToString(
    'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
[IO.File]::WriteAllText($recording, (@{
    kind = 'w11term-docker-usage-recording'; schema_version = 1
    endpoint = $baseline.endpoint; scope = $baseline.scope; sort = 'memory_used'
    started_at = $stamp; interval_seconds = 5; duration_seconds = 10
    samples = @(
        @{ offset_seconds = 0; status = 'captured'; sampled_at = $stamp; containers = $baseline.containers },
        @{ offset_seconds = 5; status = 'gap'; reason = 'capture-failed' },
        @{ offset_seconds = 10; status = 'captured'; sampled_at = $recordedEnd.ToString('o'); containers = $document.containers }
    )
} | ConvertTo-Json -Depth 7))
$replacementId = 'f' * 64
$deployedEnd = [DateTimeOffset]::Parse($afterStamp).AddSeconds(5)
$deployedEndLocal = $deployedEnd.ToLocalTime().ToString(
    'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
[IO.File]::WriteAllText($deployedRecording, (@{
    kind = 'w11term-docker-usage-recording'; schema_version = 1
    endpoint = $baseline.endpoint; scope = $baseline.scope; sort = 'cpu'
    started_at = $afterStamp; interval_seconds = 5; duration_seconds = 5
    samples = @(
        @{ offset_seconds = 0; status = 'captured'; sampled_at = $afterStamp; containers = @(
            @{ id = $replacementId; name = 'cpu-heavy renamed'; usage = (Reading 15000 96MB 3750 '96MiB / 256MiB') },
            @{ id = $stableId; name = 'stable app'; usage = (Reading 1000 16MB 2000 '16MiB / 80MiB') }
        ) },
        @{ offset_seconds = 5; status = 'captured'; sampled_at = $deployedEnd.ToString('o'); containers = @(
            @{ id = $replacementId; name = 'cpu-heavy renamed'; usage = (Reading 25000 128MB 5000 '128MiB / 256MiB') },
            @{ id = $stableId; name = 'stable app'; usage = (Reading 1000 16MB 2000 '16MiB / 80MiB') }
        ) }
    )
} | ConvertTo-Json -Depth 7))
[IO.File]::Copy($deployedRecording, $regressionBefore)
$regressionStart = $deployedEnd.AddMinutes(1).ToString('o')
$regressionStartLocal = [DateTimeOffset]::Parse($regressionStart).ToLocalTime().ToString(
    'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
[IO.File]::WriteAllText($regressionAfter, (@{
    kind = 'w11term-docker-usage-recording'; schema_version = 1
    endpoint = $baseline.endpoint; scope = $baseline.scope; sort = 'cpu'
    started_at = $regressionStart; interval_seconds = 5; duration_seconds = 5
    samples = @(
        @{ offset_seconds = 0; status = 'captured'; sampled_at = $regressionStart; containers = @(
            @{ id = $replacementId; name = 'cpu-heavy renamed'; usage = (Reading 28000 128MB 5000 '128MiB / 256MiB') },
            @{ id = $stableId; name = 'stable app'; usage = (Reading 1000 16MB 2000 '16MiB / 80MiB') }
        ) },
        @{ offset_seconds = 5; status = 'gap'; reason = 'capture-failed' }
    )
} | ConvertTo-Json -Depth 7))
$document.endpoint.host = 'other.example'
[IO.File]::WriteAllText($differentHost, ($document | ConvertTo-Json -Depth 6))
[IO.File]::WriteAllText($profiles, '{"profiles":{}}')

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $action = Find-Element $Name $button
        if ($action -and $action.Current.IsEnabled) { $action }
    })
}

function Pick-Report([string]$Path) {
    Click ('Open saved diagnostic' + [char]0x2026)
    Pick-File 'Open saved diagnostic' $Path
}

function Pick-File([string]$Title, [string]$Path) {
    $picker = Wait-OwnedDialog $Title
    Enter-OpenDialogPath $picker $Path
    $null = Wait-Until 'the diagnostic picker accepts the report' { [FixtureDialog]::ClickButton($picker, 1) }
}

function Save-Comparison([string]$Action, [string]$DialogTitle, [string]$Path, [string]$Suggested) {
    Invoke-NativeMenuAction 'Export Docker usage comparison' ($Action + [char]0x2026)
    $save = Wait-OwnedDialog $DialogTitle
    $null = Wait-Until "enter the filename for '$Action'" {
        [FixtureDialog]::SetCommonDialogFilename($save, $Path) -or
            [FixtureDialog]::SetTimestampedFilename($save, $Path, $Suggested)
    }
    $null = Wait-Until "confirm '$Action'" { [FixtureDialog]::ClickButton($save, 1) }
    $null = Wait-Until "'$Action' writes its output" { [IO.File]::Exists($Path) }
}

$launch = @('--demo', '--profiles', ('"' + $profiles + '"'))
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -WorkingDirectory $State -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'offline demo has a control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $demoPanes = @((Control @('list')).sessions | ForEach-Object { $_.id }) -join ','
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'Diagnostics overview' -Submenu 'Diagnostics')
    Pick-Report $report
    $null = Wait-Until 'the saved Docker report shows its scope, missing row, and local sample time' {
        (Find-Element 'Saved Docker usage snapshot') -and (Find-Element "Stale sample${dot}$localStamp") -and
            (Find-Element 'ops@docker.example:2222') -and (Find-Element 'edge / worker') -and
            (Find-Element 'Usage reported for 3 of 4 containers') -and (Find-Element 'No usage reported')
    }
    $cpu = "CPU 218.75%${dot}Memory 64MiB / 256MiB (25.00%)"
    $memory = "CPU 11.75%${dot}Memory 1GiB / 2GiB (50.00%)"
    $labels = @(Get-NativeTextLabels)
    if ([Array]::IndexOf($labels, $memory) -lt 0 -or
        [Array]::IndexOf($labels, $cpu) -le [Array]::IndexOf($labels, $memory)) {
        throw 'The viewer did not preserve the exported memory ranking'
    }
    Select-NativeComboItem 'Sort saved Docker usage' 'CPU usage' -Close
    $null = Wait-Until 'the offline list can be re-ranked by CPU' {
        $labels = @(Get-NativeTextLabels)
        $cpuIndex = [Array]::IndexOf($labels, $cpu)
        $cpuIndex -ge 0 -and [Array]::IndexOf($labels, $memory) -gt $cpuIndex
    }
    $filter = Wait-Until 'saved container filter' { Find-Element 'Filter saved Docker containers' }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('WORKER ccccc')
    $null = Wait-Until 'a combined name and full-ID filter keeps the unreported row' {
        (Find-Element "ID $workerId") -and (Find-Element 'No usage reported') -and !(Find-Element $cpu)
    }
    Click 'Return to diagnostics overview'
    Pick-Report $future
    $null = Wait-Until 'unsupported versions show a Docker-specific error' {
        Find-Element 'Unsupported Docker usage snapshot version 2'
    }
    Click 'Return to diagnostics overview'
    Click 'Reopen docker-usage-offline.json'
    $null = Wait-Until 'Diagnostics reopens the recorded sample' { Find-Element 'Usage reported for 3 of 4 containers' }
    Click 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' ('Compare saved diagnostics' + [char]0x2026)
    Pick-File 'Choose baseline diagnostic' $report
    Pick-File 'Choose after Docker usage snapshot' $after
    $renamed = 'cpu-heavy app ' + [char]0x2192 + ' cpu-heavy renamed'
    $renamedChange = "CPU $([char]0x2212)206.25 pp${dot}Memory +64.0 MiB${dot}Memory limit Unavailable"
    $null = Wait-Until 'the paired snapshots show scope, one-sided rows, and signed matched-ID changes' {
        (Find-Element 'Docker usage snapshot comparison') -and (Find-Element 'Capture scopes differ') -and
            (Find-Element "Stale sample${dot}$localStamp") -and (Find-Element "Sampled${dot}$afterLocal") -and
            (Find-Element "3 in both${dot}1 Before only${dot}1 After only") -and
            (Find-Element 'Only in Before snapshot') -and (Find-Element 'Only in After snapshot') -and
            (Find-Element "ID $stableId") -and
            (Find-Element $renamed) -and (Find-Element $renamedChange)
    }
    $labels = @(Get-NativeTextLabels)
    if ([Array]::IndexOf($labels, $renamed) -lt 0 -or
        [Array]::IndexOf($labels, 'memory-heavy app') -le [Array]::IndexOf($labels, $renamed)) {
        throw 'CPU change did not determine the default row order'
    }
    (Wait-CheckBox 'Changes only' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-Until 'Changes only excludes identical readings and retains one-sided rows' {
        !(Find-Element "ID $stableId") -and (Find-Element $renamed) -and
            (Find-Element 'Only in Before snapshot') -and (Find-Element 'Only in After snapshot')
    }
    Select-NativeComboItem 'Sort saved Docker usage' 'Largest memory change' -Close
    $null = Wait-Until 'largest absolute memory changes can be sorted independently' {
        $labels = @(Get-NativeTextLabels)
        $memoryIndex = [Array]::IndexOf($labels, 'memory-heavy app')
        $memoryIndex -ge 0 -and [Array]::IndexOf($labels, $renamed) -gt $memoryIndex
    }
    $filter = Wait-Until 'compared container filter' { Find-Element 'Filter saved Docker containers' }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('cpu-heavy app bbbbb')
    $null = Wait-Until 'the comparison still finds a container by its earlier name and full ID' {
        (Find-Element $renamed) -and !(Find-Element 'memory-heavy app')
    }
    $comparisonFile = Join-Path $State 'docker-usage-selected-comparison.md'
    Save-Comparison 'Export comparison as Markdown' 'Export Docker usage comparison as Markdown' $comparisonFile 'docker-usage-comparison.md'
    $markdown = [IO.File]::ReadAllText($comparisonFile)
    $cpuDelta = "$([char]0x2212)206.25 pp"
    foreach ($expected in @(
        'ops@docker.example:2222', 'docker-usage-offline.json', 'docker-usage-after.json',
        "**Stale sample** $localStamp", "**Sampled** $afterLocal", 'Capture scopes differ',
        'edge / worker', 'cpu-heavy app bbbbb', 'Largest memory change', '1 of 5',
        'Changes only', $renamed, ('b' * 64),
        '`` app `[tag](notes)`\nunexpected line ``',
        "| CPU usage | 218.75% | 12.50% | $cpuDelta |",
        '| Memory used | 67108864 B | 134217728 B | +67108864 B |',
        '| Memory limit usage | 25.00% | Unavailable | Unavailable |'
    )) {
        if (!$markdown.Contains($expected)) { throw "Missing from the export: $expected" }
    }
    if ($markdown.Contains($stableId) -or $markdown.Contains('memory-heavy app') -or
        $markdown.Contains($workerId)) {
        throw 'The export included containers outside the selected comparison view'
    }
    Save-Comparison 'Save reopenable Docker usage comparison' 'Save reopenable Docker usage comparison' $archive 'docker-usage-comparison.json'
    $portable = [IO.File]::ReadAllText($archive) | ConvertFrom-Json
    if ($portable.kind -ne 'w11term-docker-usage-comparison' -or
        $portable.before.name -cne 'docker-usage-offline.json' -or
        $portable.after.name -cne 'docker-usage-after.json' -or
        $portable.before.report.containers.Count -ne 4 -or $portable.after.report.containers.Count -ne 4) {
        throw 'The archive must contain both complete snapshots with the original names'
    }
    Click 'Return to diagnostics overview'
    $pair = "Docker usage snapshots${dot}docker-usage-offline.json $([char]0x2192) docker-usage-after.json"
    Click "Reopen comparison $pair"
    $null = Wait-Until 'Diagnostics reopens the Before and After pair in order' { Find-Element $renamedChange }
    Click 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' ('Compare saved diagnostics' + [char]0x2026)
    Pick-File 'Choose baseline diagnostic' $report
    Pick-File 'Choose after Docker usage snapshot' $differentHost
    $null = Wait-Until 'files from different SSH endpoints are rejected as a comparison' {
        Find-Element 'Docker usage snapshots must have the same SSH endpoint'
    }
    [IO.File]::Move($report, "$report.moved")
    [IO.File]::Move($after, "$after.moved")
    Click 'Return to diagnostics overview'
    Pick-Report $archive
    $null = Wait-Until 'the comparison reopens with its saved selection after the sources move' {
        $filter = Find-Element 'Filter saved Docker containers'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq 'cpu-heavy app bbbbb' -and
            (Find-Element $renamedChange) -and !(Find-Element 'memory-heavy app') -and
            (Find-Element 'docker-usage-offline.json') -and (Find-Element 'docker-usage-after.json')
    }
    $null = Wait-CheckBox 'Changes only' ([System.Windows.Automation.ToggleState]::On)
    $filter = Find-Element 'Filter saved Docker containers'
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('')
    $null = Wait-Until 'the archive also retained rows excluded when it was saved' {
        $labels = @(Get-NativeTextLabels)
        $memoryIndex = [Array]::IndexOf($labels, 'memory-heavy app')
        $memoryIndex -ge 0 -and [Array]::IndexOf($labels, $renamed) -gt $memoryIndex -and
            !(Find-Element "ID $stableId")
    }
    Click 'Return to diagnostics overview'
    Click 'Reopen docker-usage-archive.json'
    $null = Wait-Until 'recent diagnostics can reopen the portable comparison' { Find-Element $renamedChange }
    Click 'Return to diagnostics overview'
    Pick-Report $recording
    $null = Wait-Until 'Diagnostics opens the recording and shows its first captured sample' {
        (Find-Element 'Saved Docker usage recording') -and (Find-Element '2 of 3 samples captured') -and
            (Find-Element "Sampled${dot}$localStamp") -and (Find-Element 'cpu-heavy app') -and
            (Find-Element 'Use a matching SSH pane to view logs and events for this sample') -and
            !(Find-Element 'Logs around sample for cpu-heavy app' $button) -and
            !(Find-Element 'Events around sample for cpu-heavy app' $button)
    }
    Select-NativeComboItem 'Docker recording sample' "+5 s${dot}Capture failed" -Close
    $null = Wait-Until 'the failed slot has no sample rows or export action' {
        (Find-Element "+5 s${dot}Capture failed") -and !(Find-Element 'cpu-heavy app') -and
            !(Find-Element ('Save selected Docker sample' + [char]0x2026))
    }
    Select-NativeComboItem 'Docker recording sample' "+10 s${dot}Captured" -Close
    $null = Wait-Until 'a later sample shows its actual timestamp and newer container name' {
        (Find-Element "Sampled${dot}$recordedEndLocal") -and (Find-Element 'cpu-heavy renamed') -and
            !(Find-Element 'cpu-heavy app')
    }

    $sampleFile = Join-Path $State 'selected-docker-recording-sample.json'
    Click ('Save selected Docker sample' + [char]0x2026)
    $save = Wait-OwnedDialog 'Save Docker usage snapshot'
    $null = Wait-Until 'enter the output path for the selected sample' {
        [FixtureDialog]::SetCommonDialogFilename($save, $sampleFile) -or
            [FixtureDialog]::SetTimestampedFilename($save, $sampleFile, 'docker-usage.json')
    }
    $null = Wait-Until 'confirm the selected sample export' { [FixtureDialog]::ClickButton($save, 1) }
    $null = Wait-Until 'the selected sample was exported' { [IO.File]::Exists($sampleFile) }
    $sample = [IO.File]::ReadAllText($sampleFile) | ConvertFrom-Json
    if ($sample.kind -cne 'w11term-docker-usage' -or $sample.scope.compose_service -cne 'worker' -or
        ($sample.containers | Where-Object id -ceq ('b' * 64)).name -cne 'cpu-heavy renamed') {
        throw 'The selected sample export lost the captured scope or container reading'
    }

    Select-NativeComboItem 'Sort Docker recording usage' 'CPU usage' -Close
    $filter = Wait-Until 'Docker recording container filter' { Find-Element 'Filter recording containers' }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('cpu-heavy renamed')
    (Wait-CheckBox 'Show recording peaks' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-Until 'the container peak uses both available readings across the gap' {
        (Find-Element 'Peak 218.75%') -and (Find-Element "2 measured${dot}2 present${dot}2 captured samples")
    }
    Click 'Usage trend for cpu-heavy renamed'
    $null = Wait-Until 'the trend opens on the selected sample at its actual capture time' {
        $open = Find-Element 'Open selected sample' $button
        (Find-Element 'Container usage trend') -and (Find-Element "Sampled${dot}$recordedEndLocal") -and
            (Find-Element ('ID ' + ('b' * 64))) -and $open -and $open.Current.IsEnabled
    }
    Select-NativeComboItem 'Docker trend metric' 'Memory limit usage' -Close
    $null = Wait-Until 'changing the metric keeps the sample and reports its missing reading' {
        (Find-Element "Sampled${dot}$recordedEndLocal") -and (Find-Element 'Metric unavailable')
    }
    Select-NativeComboItem 'Docker trend sample' "+0 s${dot}25.00%" -Close
    $null = Wait-Until 'the trend follows the same ID to its earlier reading' {
        (Find-Element "Sampled${dot}$localStamp") -and (Find-Element '25.00%')
    }
    Select-NativeComboItem 'Docker trend sample' "+5 s${dot}Capture failed" -Close
    $null = Wait-Until 'a failed slot cannot open a captured sample' {
        $open = Find-Element 'Open selected sample' $button
        (Find-Element 'Capture failed') -and $open -and !$open.Current.IsEnabled
    }
    Click 'Back to recording'
    $null = Wait-CheckBox 'Show recording peaks' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-Until 'Back restores the original peak view, selection, and filter' {
        $filter = Find-Element 'Filter recording containers'
        $picker = Find-Element 'Docker recording sample' ([System.Windows.Automation.ControlType]::ComboBox)
        $selected = if ($picker) {
            $picker.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection() |
                ForEach-Object { $_.Current.Name }
        }
        $selected -ceq "+10 s${dot}Captured" -and (Find-Element 'Peak 218.75%') -and $filter -and
            $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'cpu-heavy renamed'
    }
    Click 'Open peak sample for cpu-heavy renamed'
    $null = Wait-Until 'jumping to the peak selects the older name by its stable ID' {
        (Find-Element 'cpu-heavy app') -and (Find-Element "Sampled${dot}$localStamp") -and
            (Find-Element ('ID ' + ('b' * 64))) -and !(Find-Element 'memory-heavy app')
    }
    Click 'Return to diagnostics overview'
    Click 'Reopen docker-recording-view.json'
    $null = Wait-Until 'recent diagnostics reopen the recording offline' { Find-Element 'Saved Docker usage recording' }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic', '--window', "$windowId", '--kind', 'docker-usage-recording', '--file', $recording)
    $null = Wait-Until 'the CLI can open the same saved recording' { Find-Element '2 of 3 samples captured' }
    Select-NativeComboItem 'Docker recording sample' "+10 s${dot}Captured" -Close
    Click 'Set baseline'
    $null = Wait-Until 'a sample cannot be compared with itself' {
        $compare = Find-Element 'Compare with baseline'
        (Find-Element "Baseline${dot}+10 s") -and $compare -and !$compare.Current.IsEnabled
    }
    Select-NativeComboItem 'Docker recording sample' "+5 s${dot}Capture failed" -Close
    $null = Wait-Until 'a failed sample retains the baseline without offering comparison' {
        (Find-Element "Baseline${dot}+10 s") -and !(Find-Element 'Compare with baseline')
    }
    Select-NativeComboItem 'Docker recording sample' "+0 s${dot}Captured" -Close
    $filter = Wait-Until 'recording filter for comparison' { Find-Element 'Filter recording containers' }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('bbbbb')
    Click 'Compare with baseline'
    $reverse = 'cpu-heavy renamed ' + [char]0x2192 + ' cpu-heavy app'
    $delta = "CPU +206.25 pp${dot}Memory $([char]0x2212)64.0 MiB${dot}Memory limit Unavailable"
    $null = Wait-Until 'recorded samples compare in the chosen order using both actual timestamps' {
        (Find-Element 'Docker usage snapshot comparison') -and (Find-Element $reverse) -and
            (Find-Element $delta) -and (Find-Element "Sampled${dot}$recordedEndLocal") -and
            (Find-Element "Sampled${dot}$localStamp") -and !(Find-Element 'memory-heavy app')
    }
    $recordingArchive = Join-Path $State 'recording-comparison-archive.json'
    Save-Comparison 'Save reopenable Docker usage comparison' 'Save reopenable Docker usage comparison' $recordingArchive 'docker-usage-comparison.json'
    $portable = [IO.File]::ReadAllText($recordingArchive) | ConvertFrom-Json
    if ($portable.before.name -cne 'docker-recording-view.json (+10 s)' -or
        $portable.after.name -cne 'docker-recording-view.json (+0 s)' -or $portable.view.query -cne 'bbbbb') {
        throw 'The comparison archive lost the recording offsets or current filter'
    }
    Click 'Back to recording'
    $null = Wait-Until 'going back restores the selected slot, baseline, and filter' {
        (Find-Element 'Saved Docker usage recording') -and (Find-Element "Baseline${dot}+10 s") -and
            (Find-Element "Sampled${dot}$localStamp") -and (Find-Element 'cpu-heavy app') -and
            !(Find-Element 'memory-heavy app')
    }
    Click 'Usage trend for cpu-heavy app'
    Select-NativeComboItem 'Docker trend metric' 'CPU usage' -Close
    Select-NativeComboItem 'Docker trend sample' "+10 s${dot}12.50%" -Close
    Click 'Open selected sample'
    $null = Wait-Until 'the trend opens the exact later sample and filters by the same full ID' {
        $filter = Find-Element 'Filter recording containers'
        (Find-Element "Sampled${dot}$recordedEndLocal") -and (Find-Element "Baseline${dot}+10 s") -and
            (Find-Element 'cpu-heavy renamed') -and !(Find-Element 'memory-heavy app') -and $filter -and
            $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq ('b' * 64)
    }
    $filter = Wait-Until 'recording filter for budgets' { Find-Element 'Filter recording containers' }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('cpu-heavy renamed')
    Set-NativeExpansion 'Docker peak budgets' $true
    $editType = [System.Windows.Automation.ControlType]::Edit
    $cpuLimit = Wait-Until 'Docker CPU budget field' { Find-Element 'Max CPU (%)' $editType }
    $cpuLimit = $cpuLimit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $cpuLimit.SetValue('200.001')
    $null = Wait-Until 'the budget rejects an inexact percentage' {
        (Find-Element 'Enter a nonnegative percentage with up to two decimal places for Max CPU (%).') -and
            !(Find-Element ('Save Docker budget report' + [char]0x2026) $button)
    }
    $cpuLimit.SetValue('300')
    $null = Wait-Until 'the missing sample makes a higher limit inconclusive' {
        (Find-Element 'Docker budget inconclusive') -and
            (Find-Element "CPU${dot}Inconclusive${dot}Limit 300.00%")
    }
    $cpuLimit.SetValue('200')
    $memoryLimit = Wait-Until 'Docker memory budget field' { Find-Element 'Max memory used (bytes)' $editType }
    $memoryLimit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('134217728')
    $null = Wait-Until 'an earlier measured breach is still decisive with a gap and a renamed container' {
        (Find-Element 'Docker budget exceeded') -and
            (Find-Element "cpu-heavy renamed${dot}Peak 218.75%${dot}+0 s") -and
            (Find-Element "Memory used${dot}Inconclusive${dot}Limit 134217728 B")
    }
    $budgetFile = Join-Path $State 'docker-recording-budget.json'
    Click ('Save Docker budget report' + [char]0x2026)
    $save = Wait-OwnedDialog 'Save Docker budget report'
    $null = Wait-Until 'enter the budget output filename' {
        [FixtureDialog]::SetCommonDialogFilename($save, $budgetFile) -or
            [FixtureDialog]::SetTimestampedFilename($save, $budgetFile, 'docker-usage-budget.json')
    }
    $null = Wait-Until 'confirm the Docker budget report save' { [FixtureDialog]::ClickButton($save, 1) }
    $null = Wait-Until 'the budget report was saved' { [IO.File]::Exists($budgetFile) }
    $priorNativePreference = $PSNativeCommandUseErrorActionPreference
    try {
        $PSNativeCommandUseErrorActionPreference = $false
        $cliReport = & $Cli check-docker-usage-recording $recording --filter 'cpu-heavy renamed' --max-cpu-percent 200 --max-memory-bytes 134217728
        if ($LASTEXITCODE -ne 2) { throw 'The CLI did not detect the same budget breach' }
    } finally {
        $PSNativeCommandUseErrorActionPreference = $priorNativePreference
    }
    $guiReport = [IO.File]::ReadAllText($budgetFile).Replace("`r`n", "`n").Trim()
    if ($guiReport -cne ($cliReport -join "`n").Trim()) { throw 'The native budget report differed from the CLI JSON' }
    Click 'Open CPU peak sample'
    $null = Wait-Until 'jumping from the budget selects the exact earlier sample and container' {
        (Find-Element "Sampled${dot}$localStamp") -and (Find-Element 'cpu-heavy app') -and
            (Find-Element ('ID ' + ('b' * 64))) -and !(Find-Element 'memory-heavy app') -and
            !(Find-Element ('Save Docker budget report' + [char]0x2026) $button)
    }
    Set-NativeExpansion 'Docker peak budgets' $true
    $null = Wait-Until 'the budget stays active after visiting its sample' { Find-Element 'Docker budget exceeded' }
    Set-NativeExpansion 'Docker peak budgets' $false
    Click 'Return to diagnostics overview'
    Pick-Report $recordingArchive
    $null = Wait-Until 'the saved recording comparison reopens with both embedded samples' {
        (Find-Element $delta) -and (Find-Element 'docker-recording-view.json (+10 s)') -and
            (Find-Element 'docker-recording-view.json (+0 s)') -and !(Find-Element 'Back to recording')
    }
    Click 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' ('Compare saved diagnostics' + [char]0x2026)
    Pick-File 'Choose baseline diagnostic' $recording
    Pick-File 'Choose after Docker usage recording' $deployedRecording
    $null = Wait-Until 'whole recordings open with coverage, schedule difference, and exact ID matches' {
        (Find-Element 'Docker recording comparison') -and (Find-Element 'Sampling schedules differ') -and
            (Find-Element "2 of 3 samples captured${dot}Compose${dot}edge / worker") -and
            (Find-Element "1 matched by ID${dot}0 by name${dot}4 Before only${dot}1 After only")
    }
    (Wait-CheckBox 'Match Docker replacements by name' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-Until 'the optional name match keeps the paired change marked as partial evidence' {
        (Find-Element "Replacement matched by name${dot}Observed change +31.25 pp${dot}Partial evidence") -and
            (Find-Element "1 matched by ID${dot}1 by name${dot}3 Before only${dot}0 After only")
    }
    $pairFilter = Wait-Until 'the recording comparison container filter' { Find-Element 'Filter compared Docker recordings' }
    $pairFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('bbbbb fffff')
    $null = Wait-Until 'the filter can match both IDs of the replacement' {
        Find-Element "0 matched by ID${dot}1 by name${dot}0 Before only${dot}0 After only"
    }
    Select-NativeComboItem 'Docker recording comparison metric' 'Memory peak change' -Close
    $null = Wait-Until 'the selected metric shows the memory peaks from both runs' {
        Find-Element "Replacement matched by name${dot}Observed change 0 B${dot}Partial evidence"
    }
    Select-NativeComboItem 'Docker recording comparison metric' 'CPU peak change' -Close
    Click 'Compare trends for cpu-heavy renamed'
    $null = Wait-Until 'the paired trend shows both readings and disables Docker evidence capture offline' {
        $compareLogs = Find-Element 'Compare logs around samples' $button
        $compareEvents = Find-Element 'Compare events around samples' $button
        (Find-Element 'Docker usage trends') -and (Find-Element 'Replacement matched by name') -and
            (Find-Element "Before${dot}218.75%") -and (Find-Element "After${dot}150.00%") -and
            (Find-Element "Before sampled${dot}$localStamp") -and
            (Find-Element "After sampled${dot}$afterLocal") -and
            (Find-Element "Change $([char]0x2212)68.75 pp") -and $compareLogs -and !$compareLogs.Current.IsEnabled -and
            $compareEvents -and !$compareEvents.Current.IsEnabled
    }
    Select-NativeComboItem 'Docker paired trend offset' '+5 s' -Close
    $null = Wait-Until 'the Before gap leaves the After sample available at the same offset' {
        $beforeSample = Find-Element 'Open Before sample' $button
        $afterSample = Find-Element 'Open After sample' $button
        (Find-Element "Before${dot}Capture failed") -and (Find-Element "After${dot}250.00%") -and
            (Find-Element "After sampled${dot}$deployedEndLocal") -and (Find-Element 'Change unavailable') -and
            $beforeSample -and !$beforeSample.Current.IsEnabled -and $afterSample -and $afterSample.Current.IsEnabled
    }
    Click 'Open After sample'
    $null = Wait-Until 'the After trend opens the exact replacement sample' {
        (Find-Element 'Saved Docker usage recording') -and (Find-Element "Sampled${dot}$deployedEndLocal") -and
            (Find-Element "ID $replacementId") -and !(Find-Element 'stable app')
    }
    Click 'Back to trend comparison'
    $null = Wait-Until 'returning from the After sample restores the paired offset' {
        (Find-Element "Before${dot}Capture failed") -and (Find-Element "After${dot}250.00%")
    }
    Select-NativeComboItem 'Docker paired trend offset' '+10 s' -Close
    $null = Wait-Until 'the shorter recording ends before the delayed Before sample' {
        $beforeSample = Find-Element 'Open Before sample' $button
        $afterSample = Find-Element 'Open After sample' $button
        (Find-Element "After${dot}Outside this recording") -and (Find-Element "Before${dot}12.50%") -and
            (Find-Element "Before sampled${dot}$recordedEndLocal") -and (Find-Element 'Change unavailable') -and
            $beforeSample -and $beforeSample.Current.IsEnabled -and $afterSample -and !$afterSample.Current.IsEnabled
    }
    Select-NativeComboItem 'Docker paired trend metric' 'Memory limit usage' -Close
    $null = Wait-Until 'changing metrics keeps the offset and reports an unavailable reading' {
        (Find-Element "Before sampled${dot}$recordedEndLocal") -and
            (Find-Element "Before${dot}Metric unavailable") -and (Find-Element "After${dot}Outside this recording")
    }
    Click 'Open Before sample'
    $null = Wait-Until 'the Before trend opens the original container reading by full ID' {
        (Find-Element 'Saved Docker usage recording') -and (Find-Element "Sampled${dot}$recordedEndLocal") -and
            (Find-Element ('ID ' + ('b' * 64))) -and !(Find-Element 'stable app')
    }
    Click 'Back to trend comparison'
    $null = Wait-Until 'returning from the Before sample restores the offset and trend metric' {
        (Find-Element "Before${dot}Metric unavailable") -and (Find-Element "After${dot}Outside this recording")
    }
    Click 'Back to recording comparison'
    $null = Wait-CheckBox 'Match Docker replacements by name' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-Until 'leaving the trends restores the comparison filter and peak metric' {
        $filter = Find-Element 'Filter compared Docker recordings'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'bbbbb fffff' -and
            (Find-Element "Replacement matched by name${dot}Observed change +31.25 pp${dot}Partial evidence")
    }
    $pairOutput = Join-Path $State 'docker-recording-comparison.json'
    Invoke-NativeMenuAction 'Export Docker recording comparison' ('Save Docker recording comparison' + [char]0x2026)
    $save = Wait-OwnedDialog 'Save Docker recording comparison'
    $null = Wait-Until 'enter the recording comparison output filename' {
        [FixtureDialog]::SetCommonDialogFilename($save, $pairOutput) -or
            [FixtureDialog]::SetTimestampedFilename($save, $pairOutput, 'docker-recording-comparison.json')
    }
    $null = Wait-Until 'confirm the recording comparison save' { [FixtureDialog]::ClickButton($save, 1) }
    $null = Wait-Until 'the recording comparison was saved' { [IO.File]::Exists($pairOutput) }
    $nativePair = [IO.File]::ReadAllText($pairOutput).Replace("`r`n", "`n").Trim()
    $cliPair = & $Cli compare-docker-usage-recordings $recording $deployedRecording --match-replacements-by-name --filter 'bbbbb fffff'
    if ($LASTEXITCODE -ne 0 -or $nativePair -cne ($cliPair -join "`n").Trim()) {
        throw 'The native recording comparison differed from the CLI JSON'
    }
    Select-NativeComboItem 'Docker recording comparison metric' 'Memory peak change' -Close
    $pairArchive = Join-Path $State 'docker-recording-comparison-archive.json'
    Invoke-NativeMenuAction 'Export Docker recording comparison' ('Save reopenable Docker recording comparison' + [char]0x2026)
    $save = Wait-OwnedDialog 'Save reopenable Docker recording comparison'
    $null = Wait-Until 'enter the portable recording comparison filename' {
        [FixtureDialog]::SetCommonDialogFilename($save, $pairArchive) -or
            [FixtureDialog]::SetTimestampedFilename($save, $pairArchive, 'docker-recording-comparison-archive.json')
    }
    $null = Wait-Until 'confirm the portable recording comparison save' { [FixtureDialog]::ClickButton($save, 1) }
    $null = Wait-Until 'the portable recording comparison was saved' { [IO.File]::Exists($pairArchive) }
    Select-NativeComboItem 'Docker recording comparison metric' 'CPU peak change' -Close
    Click 'Open After peak for cpu-heavy renamed'
    $null = Wait-Until 'opening the After peak reveals the actual sample and replacement ID' {
        (Find-Element 'Saved Docker usage recording') -and (Find-Element "Sampled${dot}$deployedEndLocal") -and
            (Find-Element "ID $replacementId") -and !(Find-Element 'stable app')
    }
    Click 'Back to recording comparison'
    $null = Wait-Until 'going back restores matching and filter settings' {
        (Find-Element "Replacement matched by name${dot}Observed change +31.25 pp${dot}Partial evidence") -and
            (Find-Element "0 matched by ID${dot}1 by name${dot}0 Before only${dot}0 After only")
    }
    Click 'Return to diagnostics overview'
    $pair = "Docker usage recordings${dot}docker-recording-view.json $([char]0x2192) docker-recording-deployed.json"
    Click "Reopen comparison $pair"
    $null = Wait-Until 'recent Diagnostics reopen the pair in the original order' {
        (Find-Element 'Docker recording comparison') -and
            (Find-Element "1 matched by ID${dot}0 by name${dot}4 Before only${dot}1 After only")
    }
    [IO.File]::Move($recording, "$recording.moved")
    [IO.File]::Move($deployedRecording, "$deployedRecording.moved")
    Click 'Return to diagnostics overview'
    Click 'Reopen docker-recording-comparison-archive.json'
    $null = Wait-Until 'the archive restores the metric, filter, and replacement match without its originals' {
        (Find-Element 'Docker recording comparison') -and
            (Find-Element "0 matched by ID${dot}1 by name${dot}0 Before only${dot}0 After only") -and
            (Find-Element "Replacement matched by name${dot}Observed change 0 B${dot}Partial evidence")
    }
    $savedAfterPath = Join-Path $State 'docker-recording-exported-after.json'
    $saveAfter = Get-NativeMenuAction 'Export Docker recording comparison' ('Save After recording' + [char]0x2026)
    $menuItem = [System.Windows.Automation.ControlType]::MenuItem
    $null = Wait-Until 'the same export menu offers the Before source recording' {
        $item = Find-Element ('Save Before recording' + [char]0x2026) $menuItem
        $item -and $item.Current.IsEnabled
    }
    Invoke-Button $saveAfter
    $save = Wait-OwnedDialog 'Save Docker usage recording'
    $null = Wait-Until 'enter the extracted After recording filename' {
        [FixtureDialog]::SetCommonDialogFilename($save, $savedAfterPath) -or
            [FixtureDialog]::SetTimestampedFilename($save, $savedAfterPath, 'docker-usage-recording.json')
    }
    $null = Wait-Until 'confirm the extracted recording save' { [FixtureDialog]::ClickButton($save, 1) }
    $null = Wait-Until 'the extracted After recording is saved' { [IO.File]::Exists($savedAfterPath) }
    $exported = [IO.File]::ReadAllText($savedAfterPath) | ConvertFrom-Json
    if ($exported.kind -cne 'w11term-docker-usage-recording' -or $exported.schema_version -ne 1 -or
        $exported.endpoint.host -cne $baseline.endpoint.host -or $exported.endpoint.user -cne $baseline.endpoint.user -or
        $exported.endpoint.port -ne $baseline.endpoint.port -or $exported.scope.compose_project -cne 'edge' -or
        $exported.scope.compose_service -cne 'worker' -or $exported.scope.filter -cne $captureFilter -or
        $exported.sort -cne 'cpu' -or $exported.duration_seconds -ne 5 -or $exported.interval_seconds -ne 5 -or
        [DateTimeOffset]$exported.started_at -ne [DateTimeOffset]$afterStamp -or $exported.samples.Count -ne 2) {
        throw 'The extracted recording lost the original After endpoint, scope, sort, or capture schedule'
    }
    $sampleTimes = @([DateTimeOffset]$afterStamp, $deployedEnd)
    $cpuValues = @(15000, 25000)
    $memoryValues = @(96MB, 128MB)
    for ($slot = 0; $slot -lt 2; $slot++) {
        $sample = $exported.samples[$slot]
        $replacement = $sample.containers | Where-Object id -ceq $replacementId
        $stable = $sample.containers | Where-Object id -ceq $stableId
        if ($sample.offset_seconds -ne (5 * $slot) -or $sample.status -cne 'captured' -or
            [DateTimeOffset]$sample.sampled_at -ne $sampleTimes[$slot] -or $sample.containers.Count -ne 2 -or
            $replacement.name -cne 'cpu-heavy renamed' -or $replacement.usage.cpu_basis_points -ne $cpuValues[$slot] -or
            $replacement.usage.memory_used_bytes -ne $memoryValues[$slot] -or $stable.name -cne 'stable app' -or
            $stable.usage.cpu_basis_points -ne 1000 -or $stable.usage.memory_used_bytes -ne 16MB) {
            throw 'The extracted recording lost an original sample or a container excluded by the comparison filter'
        }
    }
    $null = Wait-CheckBox 'Match Docker replacements by name' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-Until 'saving a source leaves the archive filter and memory comparison in place' {
        $filter = Find-Element 'Filter compared Docker recordings' $editType
        $metric = Find-Element 'Docker recording comparison metric' ([System.Windows.Automation.ControlType]::ComboBox)
        $selected = if ($metric) {
            $metric.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection() |
                ForEach-Object { $_.Current.Name }
        }
        (Find-Element 'Docker recording comparison') -and
            (Find-Element "Replacement matched by name${dot}Observed change 0 B${dot}Partial evidence") -and
            $selected -ceq 'Memory peak change' -and $filter -and
            $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'bbbbb fffff'
    }
    Click 'Compare trends for cpu-heavy renamed'
    $null = Wait-Until 'both trend tracks can use the archived recording samples' {
        (Find-Element 'Docker usage trends') -and (Find-Element "Before sampled${dot}$localStamp") -and
            (Find-Element "After sampled${dot}$afterLocal")
    }
    Click 'Back to recording comparison'
    Click 'Open After peak for cpu-heavy renamed'
    $null = Wait-Until 'opening a peak uses the archived sample and exact replacement identity' {
        (Find-Element "Sampled${dot}$deployedEndLocal") -and (Find-Element "ID $replacementId") -and
            !(Find-Element 'stable app')
    }
    Click 'Back to recording comparison'
    $exportReply = Control @('open-diagnostic', '--window', "$windowId", '--kind', 'docker-usage-recording', '--file', $savedAfterPath)
    if ($exportReply.comparison) { throw 'The extracted recording opened as a comparison instead of a standalone recording' }
    $null = Wait-Until 'the exported recording opens offline with the previously filtered container' {
        (Find-Element 'Saved Docker usage recording') -and (Find-Element '2 of 2 samples captured') -and
            (Find-Element "Sampled${dot}$afterLocal") -and (Find-Element "ID $replacementId") -and
            (Find-Element 'stable app') -and (Find-Element "ID $stableId")
    }
    if ((@((Control @('list')).sessions | ForEach-Object { $_.id }) -join ',') -ne $demoPanes) {
        throw 'Saving and reopening the extracted Docker recording opened an additional terminal pane'
    }
    $archiveReply = Control @('open-diagnostic', '--window', "$windowId", '--kind', 'docker-usage-recording-archive', '--file', $pairArchive)
    if (!$archiveReply.comparison) { throw 'The control plane did not identify the portable archive as a comparison' }
    $null = Wait-Until 'control opens the complete portable comparison without the original files' {
        Find-Element "Replacement matched by name${dot}Observed change 0 B${dot}Partial evidence"
    }
    Set-NativeExpansion 'Docker peak increase budgets' $true
    $limit = Wait-Until 'CPU increase limit is editable after opening the archive' {
        Find-Element 'Max CPU peak increase (pp)' $editType
    }
    $limit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('25')
    $null = Wait-Until 'the budget names the incompatible schedules as the reason' {
        (Find-Element 'Docker regression budget inconclusive') -and
            (Find-Element "CPU${dot}Inconclusive${dot}Limit 25.00 pp") -and
            (Find-Element "cpu-heavy renamed${dot}Sampling schedules differ")
    }
    $regressionOutput = Join-Path $State 'docker-recording-regression.json'
    Click ('Save Docker regression verdict' + [char]0x2026)
    $save = Wait-OwnedDialog 'Save Docker regression verdict'
    $null = Wait-Until 'enter the regression verdict filename' {
        [FixtureDialog]::SetCommonDialogFilename($save, $regressionOutput) -or
            [FixtureDialog]::SetTimestampedFilename($save, $regressionOutput, 'docker-recording-regression.json')
    }
    $null = Wait-Until 'confirm the regression verdict save' { [FixtureDialog]::ClickButton($save, 1) }
    $null = Wait-Until 'the regression verdict was saved' { [IO.File]::Exists($regressionOutput) }
    $priorNativePreference = $PSNativeCommandUseErrorActionPreference
    try {
        $PSNativeCommandUseErrorActionPreference = $false
        $cliRegression = & $Cli check-docker-usage-recordings $pairArchive --max-cpu-increase-pp 25
        if ($LASTEXITCODE -ne 1) { throw 'The CLI did not report the same inconclusive archived check' }
    } finally {
        $PSNativeCommandUseErrorActionPreference = $priorNativePreference
    }
    $guiRegression = [IO.File]::ReadAllText($regressionOutput).Replace("`r`n", "`n").Trim()
    if ($guiRegression -cne ($cliRegression -join "`n").Trim()) {
        throw 'The native regression verdict differed from the CLI JSON'
    }
    Click 'Open After CPU peak for cpu-heavy renamed'
    $null = Wait-Until 'the archived verdict opens the recorded CPU peak' {
        (Find-Element "Sampled${dot}$deployedEndLocal") -and (Find-Element "ID $replacementId")
    }
    Click 'Back to recording comparison'
    $null = Wait-Until 'returning from a peak restores the regression panel and its limit' {
        Find-Element "CPU${dot}Inconclusive${dot}Limit 25.00 pp"
    }
    $field = Wait-Until 'the archived comparison filter is ready' { Find-Element 'Filter compared Docker recordings' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('aaaaa')
    $null = Wait-Until 'the one-sided verdict offers only the available Before peak' {
        $beforePeak = Find-Element 'Open Before CPU peak for memory-heavy app' $button
        $afterPeak = Find-Element 'Open After CPU peak for memory-heavy app' $button
        (Find-Element "memory-heavy app${dot}No matching container in the other run") -and
            (Find-Element "Before observed peak 20.00%${dot}+10 s${dot}$recordedEndLocal") -and
            $beforePeak -and $beforePeak.Current.IsEnabled -and !$afterPeak -and
            !(Find-Element 'Compare CPU peak logs' $button) -and !(Find-Element 'Compare CPU peak events' $button)
    }

    Click 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' ('Compare saved diagnostics' + [char]0x2026)
    Pick-File 'Choose baseline diagnostic' $regressionBefore
    Pick-File 'Choose after Docker usage recording' $regressionAfter
    $field = Wait-Until 'the new recording comparison filter is ready' { Find-Element 'Filter compared Docker recordings' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('fffff')
    Select-NativeComboItem 'Docker recording comparison metric' 'Memory peak change' -Close
    Set-NativeExpansion 'Docker peak increase budgets' $true
    $limit = Wait-Until 'CPU limit in the comparison with a complete Before capture' {
        Find-Element 'Max CPU peak increase (pp)' $editType
    }
    $limit = $limit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $limit.SetValue('30')
    $null = Wait-Until 'an After gap makes a result at the threshold inconclusive' {
        (Find-Element 'Docker regression budget inconclusive') -and
            (Find-Element "cpu-heavy renamed${dot}Incomplete After readings")
    }
    $limit.SetValue('29.99')
    $null = Wait-Until 'the measured breach is decisive and peak capture is disabled offline' {
        $compareLogs = Find-Element 'Compare CPU peak logs' $button
        $compareEvents = Find-Element 'Compare CPU peak events' $button
        (Find-Element 'Docker regression budget exceeded') -and
            (Find-Element "CPU${dot}Exceeded${dot}Limit 29.99 pp") -and
            (Find-Element "cpu-heavy renamed${dot}Observed increase 30.00 pp") -and
            $compareLogs -and !$compareLogs.Current.IsEnabled -and $compareEvents -and !$compareEvents.Current.IsEnabled
    }
    $peaks = @(
        @{ Side = 'Before'; Offset = '+5 s'; Time = $deployedEndLocal; Cpu = '250.00%' },
        @{ Side = 'After'; Offset = '+0 s'; Time = $regressionStartLocal; Cpu = '280.00%' }
    )
    foreach ($peak in $peaks) {
        $null = Wait-Until "the verdict labels the $($peak.Side) CPU peak with its recorded time" {
            Find-Element "$($peak.Side) observed peak $($peak.Cpu)${dot}$($peak.Offset)${dot}$($peak.Time)"
        }
        Click "Open $($peak.Side) CPU peak for cpu-heavy renamed"
        $null = Wait-Until "the $($peak.Side) verdict link opens its exact CPU peak sample" {
            $picker = Find-Element 'Docker recording sample' ([System.Windows.Automation.ControlType]::ComboBox)
            $selected = if ($picker) {
                $picker.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection() |
                    ForEach-Object { $_.Current.Name }
            }
            $selected -ceq "$($peak.Offset)${dot}Captured" -and
                (Find-Element "Sampled${dot}$($peak.Time)") -and (Find-Element "ID $replacementId") -and
                (Find-Element "CPU $($peak.Cpu)${dot}Memory 128MiB / 256MiB (50.00%)") -and
                !(Find-Element "ID $stableId")
        }
        Click 'Back to recording comparison'
        $null = Wait-Until "Back from the $($peak.Side) sample restores the budget and comparison controls" {
            $filter = Find-Element 'Filter compared Docker recordings'
            $metric = Find-Element 'Docker recording comparison metric' ([System.Windows.Automation.ControlType]::ComboBox)
            $selected = if ($metric) {
                $metric.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection() |
                    ForEach-Object { $_.Current.Name }
            }
            $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'fffff' -and
                $selected -ceq 'Memory peak change' -and (Find-Element "CPU${dot}Exceeded${dot}Limit 29.99 pp") -and
                (Find-Element "cpu-heavy renamed${dot}Observed increase 30.00 pp")
        }
    }
    if ((@((Control @('list')).sessions | ForEach-Object { $_.id }) -join ',') -ne $demoPanes) {
        throw 'An offline report opened an additional terminal pane'
    }
} catch {
    $failure = $_
    $labels = try { (Get-NativeTextLabels) -join ' | ' } catch { $_.Exception.Message }
    throw "$($failure.Exception.Message)$([char]10)$($failure.ScriptStackTrace)$([char]10)Labels: $labels"
} finally {
    Close-FixtureApp $app
}
