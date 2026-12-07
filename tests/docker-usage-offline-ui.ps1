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
            [FixtureDialog]::SetFilename($save, $Path, $Suggested)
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
    if ((@((Control @('list')).sessions | ForEach-Object { $_.id }) -join ',') -ne $demoPanes) {
        throw 'An offline report opened an additional terminal pane'
    }
} finally {
    Close-FixtureApp $app
}
