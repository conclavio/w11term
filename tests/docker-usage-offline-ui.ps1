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
$future = Join-Path $State 'future-docker-usage.json'
$profiles = Join-Path $State 'profiles.json'
$workerId = 'c' * 64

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
    scope = @{ compose_project = 'edge'; compose_service = 'worker'; filter = 'app' }
    sort = 'memory_used'; reported_containers = 2
    containers = @(
        @{ id = 'a' * 64; name = 'memory-heavy app'; usage = (Reading 1175 1GB 5000 '1GiB / 2GiB') },
        @{ id = 'b' * 64; name = 'cpu-heavy app'; usage = (Reading 21875 64MB 2500 '64MiB / 256MiB') },
        @{ id = $workerId; name = 'missing worker app'; usage = $null }
    )
}
[IO.File]::WriteAllText($report, ($document | ConvertTo-Json -Depth 6))
$document.schema_version = 2
[IO.File]::WriteAllText($future, ($document | ConvertTo-Json -Depth 6))
[IO.File]::WriteAllText($profiles, '{"profiles":{}}')

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $action = Find-Element $Name $button
        if ($action -and $action.Current.IsEnabled) { $action }
    })
}

function Pick-Report([string]$Path) {
    Click ('Open saved diagnostic' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $picker $Path
    $null = Wait-Until 'the diagnostic picker accepts the report' { [FixtureDialog]::ClickButton($picker, 1) }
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
            (Find-Element 'Usage reported for 2 of 3 containers') -and (Find-Element 'No usage reported')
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
    $null = Wait-Until 'Diagnostics reopens the recorded sample' { Find-Element 'Usage reported for 2 of 3 containers' }
    if ((@((Control @('list')).sessions | ForEach-Object { $_.id }) -join ',') -ne $demoPanes) {
        throw 'An offline report opened an additional terminal pane'
    }
} finally {
    Close-FixtureApp $app
}
