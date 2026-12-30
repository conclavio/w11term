[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$button = [System.Windows.Automation.ControlType]::Button
$text = [System.Windows.Automation.ControlType]::Text
$dot = [char]0xb7
$ellipsis = [char]0x2026
$before = Join-Path $State 'baseline group Health.json'
$after = Join-Path $State 'after group Health.json'
$policy = Join-Path $State 'offline-policy.json'
$stamp = '2026-03-01T08:00:03.000+00:00'
$localStamp = [DateTimeOffset]::Parse($stamp).ToLocalTime().ToString(
    'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)

function Write-GroupReport([string]$File, [string]$Name, [object[]]$Hosts) {
    $report = @{
        kind = 'w11term-ssh-group-health'; schema_version = 1; group = $Name; sort = 'roster'
        started_at = '2026-03-01T08:00:00.000+00:00'; completed_at = $stamp; hosts = $Hosts
    }
    [IO.File]::WriteAllText($File, ($report | ConvertTo-Json -Depth 6))
}

function Reading([string]$Name, [int]$Cpu, [long]$Ram, [double]$Load) {
    @{
        pane_id = 10; name = $Name; profile = 'test profile'; endpoint = 'ops@web.example:22'
        status = 'sampled'; error = $null
        reading = @{
            sampled_at = $stamp; cpu_percent = $Cpu; memory_used_bytes = $Ram
            memory_total_bytes = 8GB; load_one_minute = $Load
        }
    }
}

function Click([string]$Name) {
    Invoke-Button (Wait-Until "'$Name' is enabled" {
        $item = Find-Element $Name $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Pick([string]$Title, [string]$Path) {
    $dialog = Wait-OwnedDialog $Title
    Enter-OpenDialogPath $dialog $Path
    $null = Wait-Until "accept '$Title'" { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Wait-Comparison {
    $null = Wait-Until 'both reports and the matched SSH endpoint delta are displayed' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'SSH group Health comparison') -and
            ($labels -contains "Baseline $dot Baseline fleet $dot $localStamp $dot baseline group Health.json") -and
            ($labels -contains "Current $dot Current fleet $dot $localStamp $dot after group Health.json") -and
            ($labels -contains "CPU +15 pp $dot RAM +1.0 GiB used $dot 1 min load +0.50 $dot Root (/) available space $([char]0x2212)2.0 GiB $dot Root (/) free inodes $([char]0x2212)350") -and
            ($labels -like 'Only in baseline report*Probe refused')
    }
}

$unavailable = @{
    pane_id = 11; name = 'Missing worker'; profile = $null; endpoint = 'ops@worker.example:22'
    status = 'error'; reading = $null; error = 'Probe refused'
}
$baselineHost = Reading 'Former web label' 20 2GB 0.25
$baselineHost.reading.root_space = @{ total_bytes = 8GB; used_bytes = 4GB; available_bytes = 2GB }
$baselineHost.reading.root_inodes = @{ total = 1000; free = 400 }
$currentHost = Reading 'Web server' 35 3GB 0.75
$currentHost.reading.root_space = @{ total_bytes = 8GB; used_bytes = 6GB; available_bytes = 0 }
$currentHost.reading.root_inodes = @{ total = 1000; free = 50 }
Write-GroupReport $before 'Baseline fleet' @($baselineHost, $unavailable)
Write-GroupReport $after 'Current fleet' @($currentHost)
$policyReceipt = & $Cli save-ssh-group-health-policy --max-cpu-increase-pp 10 --max-root-space-drop-mib 1024 --max-root-inode-drop 250 --output-file $policy | ConvertFrom-Json
$webVerdict = "CPU 15.00 pp, limit 10.00 pp (Exceeded) $dot Root (/) space drop 2.0 GiB, limit 1.0 GiB (Exceeded) $dot Root (/) inode drop 350, limit 250 (Exceeded)"
if ($LASTEXITCODE -ne 0 -or !$policyReceipt.ok) { throw 'The policy fixture could not be saved' }

$launch = @('--open-group-health-report', ('"' + $before + '"'))
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $null = Wait-Until 'the startup flag opens a single group report with Windows local time' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Saved SSH group Health report') -and
            ($labels -contains "Baseline fleet $dot $localStamp") -and
            ($labels -contains "CPU 20% $dot RAM 2.0 GiB / 8.0 GiB $dot 1 min load 0.25 $dot Root (/) 2.0 GiB available (67% used) $dot Root (/) inodes $dot 400 of 1000 free (60% used) $dot $localStamp") -and
            ($labels -contains 'Probe refused')
    }

    Click 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' "Compare saved diagnostics$ellipsis"
    Pick 'Choose baseline diagnostic' $before
    Pick 'Choose after SSH group Health report' $after
    Wait-Comparison

    Click "Open policy$ellipsis"
    Pick 'Open SSH group Health policy' $policy
    $null = Wait-Until 'the saved comparison applies the same policy verdict' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "offline-policy.json $dot Exceeded") -and
            ($labels -contains $webVerdict)
    }
    Click "Edit policy$ellipsis"
    $rootField = Wait-Until 'read the saved root space limit' {
        Find-Element 'Maximum drop in available space on / (MiB or B)' ([System.Windows.Automation.ControlType]::Edit)
    }
    $rootValue = $rootField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($rootValue.Current.Value -cne '1024') { throw 'Root space limit was rounded or lost' }
    $rootValue.SetValue('0')
    $inodeField = Wait-Until 'read the exact free inode limit' {
        Find-Element 'Maximum drop in free inodes on /' ([System.Windows.Automation.ControlType]::Edit)
    }
    $inodeValue = $inodeField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($inodeValue.Current.Value -cne '250') { throw 'Inode count limit was lost' }
    $inodeValue.SetValue('0')
    Click 'Cancel policy edit'
    $null = Wait-Until 'cancel keeps the applied disk limit' { Find-Element $webVerdict $text }
    Click "Save check report$ellipsis"
    $save = Wait-OwnedDialog 'Save SSH group Health check report'
    Set-ExportFixtureName $save 'ssh-group-health-check.json'
    $null = Wait-Until 'save the offline check report' { [FixtureDialog]::ClickButton($save, 1) }
    $output = Join-Path $State 'ssh-group-health-check.json'
    $result = Wait-Until 'the full offline check report is available' {
        if ([IO.File]::Exists($output)) { [IO.File]::ReadAllText($output) | ConvertFrom-Json }
    }
    if ($result.kind -cne 'w11term-ssh-group-health-check' -or $result.outcome -cne 'exceeded' -or
        $result.limits.cpu_increase_hundredths_pp -ne 1000 -or
        $result.limits.root_available_drop_bytes -ne 1GB -or
        $result.limits.root_free_drop_inodes -ne 250 -or
        ($result.hosts | Where-Object endpoint -eq 'ops@web.example:22').checks.root_free_drop_inodes.observed -ne 350 -or
        ($result.hosts | Where-Object endpoint -eq 'ops@web.example:22').checks.root_available_drop_bytes.observed -ne 2GB -or
        ($result.hosts | Where-Object endpoint -eq 'ops@web.example:22').root_available_delta_bytes -ne -2GB -or
        ($result.hosts | Where-Object endpoint -eq 'ops@web.example:22').root_free_delta_inodes -ne -350 -or
        ($result.hosts | Where-Object endpoint -eq 'ops@worker.example:22').outcome -cne 'inconclusive') {
        throw 'The exported verdict does not match the offline comparison'
    }

    Click 'Return to diagnostics overview'
    $pair = "SSH group Health reports $dot baseline group Health.json $([char]0x2192) after group Health.json"
    Click "Reopen comparison $pair"
    Wait-Comparison

    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $open = @('open-diagnostic', '--window', "$windowId", '--kind', 'group-health-report', '--file', $before)
    $receipt = Control ($open + @('--compare-with', $after))
    if ($receipt.kind -cne 'group-health-report' -or !$receipt.comparison) {
        throw 'The control pipe did not confirm opening the saved comparison'
    }
    Wait-Comparison
    $recoveredReading = Join-Path $State 'recovered group Health.json'
    $recoveredCheck = Join-Path $State 'recovered-health-check.json'
    $recovered = Reading 'Web server' 25 2GB 0.25
    $recovered.reading.root_space = $baselineHost.reading.root_space
    $recovered.reading.root_inodes = $baselineHost.reading.root_inodes
    Write-GroupReport $recoveredReading 'Recovered fleet' @($recovered)
    $newCheck = & $Cli check-ssh-group-health $before $recoveredReading --policy $policy --output-file $recoveredCheck | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or !$newCheck.ok) { throw 'The recovery check could not be saved' }
    [IO.File]::Move($before, (Join-Path $State 'moved-baseline.json'))
    [IO.File]::Move($after, (Join-Path $State 'moved-current.json'))
    [IO.File]::Move($recoveredReading, (Join-Path $State 'moved-recovered.json'))
    [IO.File]::Move($policy, (Join-Path $State 'moved-policy.json'))
    Click 'Return to diagnostics overview'
    Click "Open saved diagnostic$ellipsis"
    Pick 'Open saved diagnostic' $output
    $null = Wait-Until 'open a verdict with its limits and both source captions' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Saved SSH group Health check report') -and
            ($labels -contains "Overall result $dot Exceeded") -and
            ($labels -contains "Limits $dot CPU 10.00 pp $dot Root (/) space drop 1.0 GiB $dot Root (/) inode drop 250") -and
            ($labels -contains "Baseline $dot Baseline fleet $dot $localStamp") -and
            ($labels -contains "Current $dot Current fleet $dot $localStamp") -and
            ($labels -contains $webVerdict) -and
            ($labels -contains 'Showing 2 of 2 hosts')
    }
    Select-NativeComboItem 'Filter checked hosts by outcome' 'Inconclusive' -Close
    $null = Wait-Until 'the inconclusive filter shows the missing worker alone' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Showing 1 of 2 hosts') -and
            ($labels -contains "Missing worker $dot ops@worker.example:22") -and
            ($labels -notcontains "Web server $dot ops@web.example:22")
    }
    Select-NativeComboItem 'Filter checked hosts by outcome' 'Passed' -Close
    $null = Wait-Until 'the passed filter shows there are no matching hosts' {
        Find-Element 'Showing 0 of 2 hosts' $text
    }
    $openCheck = @('open-diagnostic', '--window', "$windowId", '--kind', 'group-health-check', '--file', $output)
    $checkReceipt = Control $openCheck
    if ($checkReceipt.kind -cne 'group-health-check' -or !$checkReceipt.comparison) {
        throw 'The control pipe did not confirm reopening the check verdict'
    }
    $null = Wait-Until 'reopening the check restores all hosts' { Find-Element 'Showing 2 of 2 hosts' $text }
    Click 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' "Compare saved diagnostics$ellipsis"
    Pick 'Choose baseline diagnostic' $output
    Pick 'Choose after SSH group Health check report' $recoveredCheck
    $null = Wait-Until 'the verdict comparison shows the recovered host and unchanged worker' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'SSH group Health verdict comparison') -and
            ($labels -contains "Matching baseline SHA-256 $dot Matching limits") -and
            ($labels -contains "Recovered $dot Before Exceeded $dot After Passed") -and
            ($labels -contains "Unchanged $dot Before Inconclusive $dot After Inconclusive")
    }
    $filter = Wait-Until 'the verdict comparison offers Changes only' {
        Find-Element 'Changes only' ([System.Windows.Automation.ControlType]::CheckBox) -Visible
    }
    $filter.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $null = Wait-Until 'Changes only keeps the changed verdicts' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Showing 1 of 2 hosts') -and
            ($labels -contains "Web server $dot ops@web.example:22") -and
            ($labels -notcontains "Missing worker $dot ops@worker.example:22")
    }
    Click 'Return to diagnostics overview'
    $checks = "SSH group Health check reports $dot ssh-group-health-check.json $([char]0x2192) recovered-health-check.json"
    Click "Reopen comparison $checks"
    $null = Wait-Until 'Recent diagnostics reopens the verdict pair in order' {
        Find-Element "Recovered $dot Before Exceeded $dot After Passed" $text
    }
    $receipt = Control ($openCheck + @('--compare-with', $recoveredCheck))
    if ($receipt.kind -cne 'group-health-check' -or !$receipt.comparison) {
        throw 'The control pipe did not open two check reports as a verdict comparison'
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Offline group Health opened a terminal session' }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
