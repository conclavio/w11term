[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$profiles = Join-Path $State 'profiles.json'
$west = [IO.File]::ReadAllText((Join-Path $State 'Fleet West'))
$south = [IO.File]::ReadAllText((Join-Path $State 'Fleet South'))
$sample = Join-Path $west 'health-sample'
$mode = Join-Path $west 'health-mode'
$trace = Join-Path $west 'health-trace'
$southTrace = Join-Path $south 'health-trace'
$release = Join-Path $west 'health-release'
$ready = Join-Path $west 'health-ready'
$button = [System.Windows.Automation.ControlType]::Button
$link = [System.Windows.Automation.ControlType]::Hyperlink
$text = [System.Windows.Automation.ControlType]::Text
$edit = [System.Windows.Automation.ControlType]::Edit
$ellipsis = [char]0x2026
$dot = [char]0xb7
$saveReport = "Save Health report$ellipsis"
$reportTitle = 'Save SSH group Health report'
$reportPath = Join-Path $State 'ssh-group-health.json'
$compareReport = "Compare with baseline$ellipsis"
$rolloutCheck = "Check against rollout baseline$ellipsis"
$restoreRollout = "Restore rollout baseline$ellipsis"
$restoreRolloutTitle = 'Restore SSH group Health rollout baseline'
$saveRolloutTitle = 'Save SSH group Health rollout setup'
$baselineTitle = 'Choose baseline SSH group Health report'
$policyTitle = 'Open SSH group Health policy'
$savePolicyCheck = "Save check report$ellipsis"
$policyCheckTitle = 'Save SSH group Health check report'
$savePolicyTitle = 'Save SSH group Health policy'
$savePolicy = "Save and apply$ellipsis"
$cpuLimit = 'CPU increase limit (percentage points)'
$ramLimit = 'RAM increase limit (MiB or B)'
$loadLimit = 'One-minute load increase limit'

function Write-Sample([bool]$Second) {
    $uptime = if ($Second) { 12 } else { 10 }
    $user = if ($Second) { 125 } else { 100 }
    $idle = if ($Second) { 275 } else { 200 }
    $lines = @('w11term-health-v1', "uptime`t$uptime", "load`t0.50`t0.25`t0.10",
        "cpu`tcpu`t$user`t0`t0`t$idle", "memory`tMemTotal`t8388608", "memory`tMemAvailable`t5242880",
        "memory`tMemFree`t2097152", 'end')
    [IO.File]::WriteAllText($sample, ($lines -join "`n") + "`n")
}

function Click([string]$Name, [switch]$Scroll, [switch]$AllowOffscreen) {
    $search = @{ scroll = $null }
    $null = Wait-Until "invoke '$Name'" {
        try {
            $control = Find-Element $Name $button -Visible:(!$AllowOffscreen)
            if ($control -and $control.Current.IsEnabled) {
                Invoke-Button $control
                return $true
            }
            # Watch comparisons can be several viewports tall at high DPI.
            if ($Scroll) { Move-NativeControlIntoView (Find-Element $Name $button) $search -HalfPage }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Set-WatchComparisonOption([string]$Name, [bool]$Enabled) {
    $expected = if ($Enabled) { [System.Windows.Automation.ToggleState]::On } else { [System.Windows.Automation.ToggleState]::Off }
    $type = [System.Windows.Automation.ControlType]::CheckBox
    $search = @{ scroll = $null }
    $null = Wait-Until "set '$Name' to $expected" {
        try {
            $checkbox = Find-Element $Name $type -Visible
            if ($checkbox -and $checkbox.Current.IsEnabled) {
                $toggle = $checkbox.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
                if ($toggle.Current.ToggleState -ne $expected) { $toggle.Toggle() }
                return $true
            }
            Move-NativeControlIntoView (Find-Element $Name $type) $search -HalfPage
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Wait-WatchComparisonHosts([string]$Stage, [int]$Total, [string[]]$Titles) {
    $countLabel = "Showing $($Titles.Count) of $Total hosts"
    # Short results must expose the entire filtered list in one accessibility
    # tree, including the actions below the fold. Then visit each actual row.
    $prefix = 'Compare watch history for '
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    $null = Wait-Until $Stage {
        try {
            if (!(Find-Element $countLabel $text)) { return }
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            $shown = @(
                foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons)) {
                    $name = $item.Current.Name
                    if ($name.StartsWith($prefix, [StringComparison]::Ordinal)) { $name.Substring($prefix.Length) }
                }
            )
            $shown.Count -eq $Titles.Count -and !($Titles | Where-Object { $shown -cnotcontains $_ })
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    foreach ($title in $Titles) {
        # Ask the provider to reveal the exact button before estimating offsets
        # through a variable-height summary. Neither operation invokes the action.
        $search = @{ next = 100.0; clock = [Diagnostics.Stopwatch]::new(); last = 'no row'
            triedScrollItem = $false; triedFocus = $false }
        try { $null = Wait-Until "$Stage, scroll to $title" {
            try {
                $row = Find-Element "$prefix$title" $button
                if (!$row) { $search.last = 'row missing'; return }
                if (!$row.Current.IsEnabled) { $search.last = 'action disabled'; return }
                if (!$row.Current.IsOffscreen) { return $true }
                if ($search.clock.IsRunning -and $search.clock.ElapsedMilliseconds -lt 200) { return }
                if (!$search.triedScrollItem) {
                    $search.triedScrollItem = $true
                    $item = $null
                    if ($row.TryGetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern, [ref]$item)) {
                        $item.ScrollIntoView()
                        $search.last = 'requested ScrollIntoView'
                        $search.clock.Restart()
                        return
                    }
                }
                if (!$search.triedFocus -and $row.Current.IsKeyboardFocusable) {
                    $search.triedFocus = $true
                    try {
                        $row.SetFocus()
                        $search.last = 'requested keyboard focus on the history button'
                        $search.clock.Restart()
                        return
                    } catch [System.InvalidOperationException] {
                        # A provider may advertise keyboard focus but refuse it offscreen.
                    }
                }
                # A filter can replace the viewport while retaining the row.
                $panel = Find-NativeVerticalScroll $row
                if (!$panel) { $search.last = 'no scrollable parent'; return }
                $view = $panel.Current.VerticalViewSize
                $search.last = "offscreen at $($panel.Current.VerticalScrollPercent)% with $view% visible"
                $panel.SetScrollPercent([System.Windows.Automation.ScrollPattern]::NoScroll, $search.next)
                # WinUI sometimes reports 0% even as the scroll offset changes.
                # One-percent steps at 200 ms cannot finish in the 15 s wait.
                # Sweep short lists in 21 stops when the viewport size is unknown.
                $step = if ($view -gt 0) { [Math]::Max(1.0, $view / 2.0) } else { 5.0 }
                $search.next = if ($search.next -eq 0) { 100.0 } else { [Math]::Max(0.0, $search.next - $step) }
                $search.clock.Restart()
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
                # Keep our place and reacquire the row and its parent on retry.
                $search.last = 'scroll provider replaced'
            }
        } } catch { throw "$_ Last observation was $($search.last)" }
    }
    $panel = Find-NativeVerticalScroll (Find-Element $countLabel $text)
    if ($panel) { $panel.SetScrollPercent(-1, 0) }
}

function Save-WatchJournalComparison([string]$File, [switch]$SourceWatches) {
    $action = if ($SourceWatches) { "Save with source watches$ellipsis" } else { "Save reopenable log comparison$ellipsis" }
    Invoke-NativeMenuAction 'Export log comparison' $action
    $dialog = Wait-OwnedDialog 'Save SSH log comparison'
    $null = Wait-Until 'name the paired journal archive' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $File, 'ssh-log-comparison.w11log')
    }
    $null = Wait-Until 'save the paired journal archive' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the paired journal archive was written' { [IO.File]::Exists($File) }
}

function Get-WatchFingerprint([string]$Path) {
    $json = [IO.File]::ReadAllText($Path).Trim([char[]]@(9, 10, 13, 32))
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($json))).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}

function Open-WatchSourceFromLog([string]$Side, [string]$File) {
    Click "Open $Side source watch" -Scroll
    $dialog = Wait-OwnedDialog 'Open source SSH Health watch'
    Enter-OpenDialogPath $dialog $File
    $null = Wait-Until "choose the $Side source watch" { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Select-WatchJournalService([string]$Label) {
    $name = 'Services found in watch windows'
    $type = [System.Windows.Automation.ControlType]::ComboBox
    $search = @{ scroll = $null }
    $null = Wait-Until 'the discovered watch services are within the viewport' {
        if (Find-Element $name $type -Visible) { return $true }
        Move-NativeControlIntoView (Find-Element $name $type) $search -HalfPage
    }
    Select-NativeComboItem $name $Label -Close
}

function Pick-HealthPolicy([string]$Action, [string]$File) {
    Click $Action
    $dialog = Wait-OwnedDialog $policyTitle
    Enter-OpenDialogPath $dialog $File
    $null = Wait-Until 'open the selected Health policy' { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Get-PolicyField([string]$Name) {
    $field = Wait-Until "the policy field '$Name' is enabled" {
        $item = Find-Element $Name $edit -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
}

function Wait-HealthOrder([string]$First, [string]$Second) {
    $null = Wait-Until "SSH Health for '$First' sorts above '$Second'" {
        $top = Find-Element $healthLinks[$First] $link -Visible
        $bottom = Find-Element $healthLinks[$Second] $link -Visible
        $top -and $bottom -and ($top.Current.BoundingRectangle.Top -lt $bottom.Current.BoundingRectangle.Top)
    }
}

function Wait-SaveReportEnabled([bool]$Expected) {
    $null = Wait-Until "save Health report enabled = $Expected" {
        $control = Find-Element $saveReport $button -Visible
        $control -and ($control.Current.IsEnabled -eq $Expected)
    }
}

function Wait-HealthSave([string]$Subject, [string]$File) {
    $notice = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'text-export-status')
    $prefix = "Saved $Subject to "
    $null = Wait-Until "saving $Subject is reported" {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $status = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $notice)
        if (!$status) { return }
        $name = $status.Current.Name
        $name.StartsWith($prefix, [StringComparison]::Ordinal) -and
            [FixtureDialog]::SameFile($File, $name.Substring($prefix.Length))
    }
}

function Set-WatchRoster([string]$HostName) {
    $field = Wait-Until 'host filter' { Find-Element 'Host filter' $edit -Visible }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($HostName)
    $null = Wait-Until "$HostName is the only checked and shown host" {
        $current = (Control (@('get-ssh-group-roster') + $scope)).roster
        $checked = ($current.hosts | Where-Object { $_.shown -and $_.checked }).pane_id
        ($checked -join ',') -eq ($sessions | Where-Object label -eq $HostName).id
    }
}

function Invoke-HealthWatch([string]$Directory, [int]$Samples, [int]$Interval,
                            [int]$ExpectedExit, [string[]]$Limits, [scriptblock]$OnFirst,
                            [string]$EvidenceFile) {
    $start = [Diagnostics.ProcessStartInfo]::new($Cli)
    $arguments = @('--pid', $app.Id, 'watch-live-ssh-group-health') + $scope +
        @('--baseline', ('"' + $watchBaseline + '"'), '--output-directory', ('"' + $Directory + '"'),
          '--timeout', '8', '--samples', $Samples, '--interval', $Interval) + $Limits
    if ($EvidenceFile) { $arguments += @('--evidence-file', ('"' + $EvidenceFile + '"')) }
    $start.Arguments = $arguments -join ' '
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($start)
    try {
        $output = $process.StandardOutput.ReadToEndAsync()
        $errors = $process.StandardError.ReadToEndAsync()
        if ($OnFirst) {
            $first = Join-Path $Directory 'sample-01.json'
            $null = Wait-Until 'the first watch verdict is saved or the watch exits' {
                [IO.File]::Exists($first) -or $process.HasExited
            }
            if (![IO.File]::Exists($first)) { throw "The first verdict is missing. $($errors.Result)" }
            & $OnFirst
        }
        if (!$process.WaitForExit(25000)) { throw 'The Health watch did not finish' }
        if ($process.ExitCode -ne $ExpectedExit) {
            throw "Watch exited $($process.ExitCode), expected $ExpectedExit. $($output.Result) $($errors.Result)"
        }
        $output.Result -split '\r?\n' | Where-Object { $_ } | ForEach-Object { $_ | ConvertFrom-Json }
    } finally {
        Close-FixtureApp $process
    }
}

$launch = @('--profiles', ('"' + $profiles + '"'), '--profile','"Fleet West"',
    '--tab','"Fleet East"','--tab','"Fleet South"','--tab','Witness','--cols','110','--rows','32')
Write-Sample $false
$southSample = @('w11term-health-v1', "uptime`t60", "load`t0.20`t0.15`t0.10",
    "cpu`tcpu`t50`t0`t0`t60", "memory`tMemTotal`t2097152", "memory`tMemAvailable`t262144",
    "memory`tMemFree`t131072", "mount`t4`t/`text4`t8:1", "mount-end`tcomplete",
    "space-inodes`t8589934592`t4294967296`t2147483648`t4096`t0`t/", "space-end`tcomplete", 'end')
[IO.File]::WriteAllText((Join-Path $south 'health-sample'), ($southSample -join "`n") + "`n")
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru `
    -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $sessions = @((Control @('list')).sessions)
    if ($sessions.Count -ne 4) { throw 'Expected four SSH panes' }
    $catalog = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
    $healthLinks = @{}
    $endpoints = @{}
    foreach ($session in $sessions) {
        $null = Control @('wait-ssh-connected','--pane',"$($session.id)",'--timeout','15')
        $profile = $catalog.($session.label)
        $endpoint = "$($profile.user)@$($profile.host):$($profile.port)"
        $endpoints[$session.label] = $endpoint
        $healthLinks[$session.label] = "Open SSH Health for $($session.label) $dot $endpoint $dot Pane $($session.id)"
    }
    $westPane = ($sessions | Where-Object label -eq 'Fleet West').id
    $southSession = (Control @('list')).sessions | Where-Object label -eq 'Fleet South'
    $southEndpoint = $endpoints['Fleet South']
    Run-Palette 'SSH host group'
    Click 'Select shown'
    $field = Wait-Until 'host filter' { Find-Element 'Host filter' $edit -Visible }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Fleet')
    $null = Wait-Until 'Witness is outside the group check' { Find-Element '1 selected host is hidden by the filter.' }
    Invoke-NativeMenuAction 'Roster actions' "Check SSH Health$ellipsis"
    $null = Wait-Until 'the first West sample is held' { Test-Path -LiteralPath $ready }
    Wait-SaveReportEnabled $false

    $null = Control @('send-text','--pane',"$westPane",'--no-paste','shell-kept-working')
    $null = Control @('wait-for-text','--pane',"$westPane",'--timeout','3','shell-kept-working')
    if (Test-Path -LiteralPath $release) { throw 'The shell check should finish before releasing the health channel' }
    Write-Sample $true
    [IO.File]::WriteAllText($mode, 'normal')
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'the mixed health check has two readings and one error' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains '2 of 3 hosts sampled') -and
            ($labels | Where-Object { $_ -like "CPU 25% $dot RAM 3.0 GiB / 8.0 GiB*" }) -and
            ($labels | Where-Object { $_ -like '*RAM 1.8 GiB / 2.0 GiB (87.5%)*' }) -and
            ($labels | Where-Object { $_ -like '*server rejected the SSH exec request for SSH Health*' })
    }

    Select-NativeComboItem 'Sort Health readings' 'Highest CPU' -Close
    Wait-HealthOrder 'Fleet West' 'Fleet South'
    Wait-HealthOrder 'Fleet West' 'Fleet East'
    Select-NativeComboItem 'Sort Health readings' 'Highest one-minute load' -Close
    Wait-HealthOrder 'Fleet West' 'Fleet South'
    Wait-HealthOrder 'Fleet South' 'Fleet East'
    Select-NativeComboItem 'Sort Health readings' 'Least available space on /' -Close
    Wait-HealthOrder 'Fleet South' 'Fleet West'
    Wait-HealthOrder 'Fleet South' 'Fleet East'
    $null = Wait-Until 'measured root space, reserved blocks and unavailable capacity' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like '*Root (/) 2.0 GiB available (67% used)*') -and ($labels -like '*Root (/) unavailable*')
    }
    Select-NativeComboItem 'Sort Health readings' 'Fewest free inodes on /' -Close
    Wait-HealthOrder 'Fleet South' 'Fleet West'
    Wait-HealthOrder 'Fleet South' 'Fleet East'
    $null = Wait-Until 'inode exhaustion despite available bytes, distinct from missing counts' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like '*2.0 GiB available*inodes exhausted*0 of 4096 free*') -and ($labels -like '*inodes unavailable*')
    }
    # The inode sort put South first. Uptime must reverse the successful
    # hosts while leaving the rejected East probe below both.
    Select-NativeComboItem 'Sort Health readings' 'Shortest uptime' -Close
    Wait-HealthOrder 'Fleet West' 'Fleet South'
    Wait-HealthOrder 'Fleet South' 'Fleet East'
    $null = Wait-Until 'only sampled hosts show uptime from their final reading' {
        $labels = @(Get-NativeTextLabels)
        @($labels -like "* $dot Uptime *").Count -eq 2 -and
            ($labels -like "CPU 25% * $dot Uptime 12s") -and
            ($labels -like "*RAM 1.8 GiB / 2.0 GiB* $dot Uptime 1m 00s")
    }
    Select-NativeComboItem 'Sort Health readings' 'Highest RAM utilization' -Close
    Wait-HealthOrder 'Fleet South' 'Fleet West'
    Wait-HealthOrder 'Fleet West' 'Fleet East'

    Wait-SaveReportEnabled $true
    Click $saveReport
    $dialog = Wait-OwnedDialog $reportTitle
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($reportPath))
    $null = Wait-Until 'cancel the Health report save' { [FixtureDialog]::ClickButton($dialog, 2) }
    Wait-SaveReportEnabled $true
    if ([IO.File]::Exists($reportPath)) { throw 'Cancelling the save published a report' }

    Click $saveReport
    $dialog = Wait-OwnedDialog $reportTitle
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($reportPath))
    $null = Wait-Until 'accept the group Health report destination' { [FixtureDialog]::ClickButton($dialog, 1) }
    $reportText = Wait-Until 'the complete group Health report exists' {
        if ([IO.File]::Exists($reportPath)) { [IO.File]::ReadAllText($reportPath, [Text.UTF8Encoding]::new($false, $true)) }
    }
    $report = $reportText | ConvertFrom-Json
    if ($report.kind -cne 'w11term-ssh-group-health' -or $report.schema_version -ne 1 -or
        !$report.group -or $report.sort -cne 'memory' -or
        ($report.hosts.name -join ',') -cne 'Fleet South,Fleet West,Fleet East') {
        throw "The saved report has the wrong schema, host scope, or order. $reportText"
    }
    $savedSouth, $savedWest, $savedEast = $report.hosts
    if ($savedWest.status -cne 'sampled' -or $savedWest.pane_id -ne $westPane -or
        $savedWest.reading.uptime_seconds -ne 12 -or $savedSouth.reading.uptime_seconds -ne 60 -or
        $savedWest.reading.cpu_percent -ne 25 -or $savedWest.reading.memory_used_bytes -ne 3221225472 -or
        $savedWest.reading.memory_total_bytes -ne 8589934592 -or $savedWest.reading.load_one_minute -ne 0.5 -or
        $savedSouth.status -cne 'sampled' -or $savedSouth.profile -cne 'Fleet South' -or
        $savedSouth.reading.root_space.available_bytes -ne 2GB -or
        $savedSouth.reading.root_inodes.total -ne 4096 -or $savedSouth.reading.root_inodes.free -ne 0 -or
        $savedSouth.endpoint -cne $southEndpoint -or $null -ne $savedSouth.reading.cpu_percent -or
        $savedSouth.reading.memory_used_bytes -ne 1879048192 -or $savedEast.status -cne 'error' -or
        $null -ne $savedEast.reading -or $savedEast.error -notlike '*server rejected the SSH exec request for SSH Health*') {
        throw "The saved report did not preserve the readings and refusal. $reportText"
    }
    $stamps = [regex]::Matches($reportText, '"(?:started_at|completed_at|sampled_at)"\s*:\s*"([^"]+)"')
    if ($stamps.Count -ne 4) { throw 'The report is missing its check or sample timestamps' }
    foreach ($stamp in $stamps) {
        $time = [DateTimeOffset]::ParseExact($stamp.Groups[1].Value, "yyyy-MM-dd'T'HH:mm:ss.fffzzz",
            [Globalization.CultureInfo]::InvariantCulture)
        if ($time.Offset -ne $time.ToLocalTime().Offset) { throw 'The Health report did not use Windows local time' }
    }
    Wait-HealthSave 'SSH group Health report' $reportPath

    $baselineTime = [DateTimeOffset]::ParseExact($report.completed_at, "yyyy-MM-dd'T'HH:mm:ss.fffzzz",
        [Globalization.CultureInfo]::InvariantCulture).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz')
    $pinnedLabel = "Rollout baseline $dot $($report.group) $dot $baselineTime $dot 2 of 3 hosts sampled"
    Invoke-NativeMenuAction 'Rollout baseline actions' 'Capture current readings'
    $null = Wait-Until 'capture a rollout baseline from the completed report' {
        Find-Element $pinnedLabel $text
    }
    $rolloutPolicy = Join-Path $State 'retained-rollout-policy.json'
    $rolloutPolicyLabel = "Rollout policy $dot retained-rollout-policy.json"
    $createdRolloutPolicy = & $Cli save-ssh-group-health-policy --max-load-increase 0.100 --output-file $rolloutPolicy |
        ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$createdRolloutPolicy.ok) { throw 'Could not create the rollout policy fixture' }
    Invoke-NativeMenuAction 'Rollout baseline actions' "Choose rollout policy$ellipsis"
    $dialog = Wait-OwnedDialog $policyTitle
    $null = Wait-Until 'cancel choosing a rollout policy' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'the canceled rollout policy picker closes' { !(Find-OwnedDialog $policyTitle) }
    Invoke-NativeMenuAction 'Rollout baseline actions' "Choose rollout policy$ellipsis"
    $dialog = Wait-OwnedDialog $policyTitle
    Enter-OpenDialogPath $dialog $rolloutPolicy
    $null = Wait-Until 'retain the chosen policy with the rollout baseline' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'show the retained rollout policy' { Find-Element $rolloutPolicyLabel $text }
    [IO.File]::Move($rolloutPolicy, (Join-Path $State 'moved-rollout-policy.json'))
    $setupPath = Join-Path $State 'ssh-group-health-rollout-setup.json'
    Invoke-NativeMenuAction 'Rollout baseline actions' "Save rollout setup$ellipsis"
    $dialog = Wait-OwnedDialog $saveRolloutTitle
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($setupPath))
    $null = Wait-Until 'save the retained rollout readings and policy' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-HealthSave 'SSH group Health rollout setup' $setupPath
    $setupText = [IO.File]::ReadAllText($setupPath)
    $setup = $setupText | ConvertFrom-Json
    if ($setup.kind -cne 'w11term-ssh-group-health-rollout-setup' -or $setup.schema_version -ne 1 -or
        $setup.baseline.completed_at -cne $report.completed_at -or
        ($setup.baseline.hosts.endpoint -join ',') -cne ($report.hosts.endpoint -join ',') -or
        $setup.policy.name -cne 'retained-rollout-policy.json' -or
        $setup.policy.limits.load_increase_thousandths -ne 100) {
        throw "The saved setup lost the retained report or policy. $setupText"
    }
    $setupSummary = & $Cli inspect-ssh-group-health-rollout-setup $setupPath | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$setupSummary.ok -or $setupSummary.result.sampled_hosts -ne 2 -or
        $setupSummary.result.hosts.Count -ne 3 -or
        $setupSummary.result.policy.name -cne 'retained-rollout-policy.json' -or
        $setupSummary.result.policy.limits.load_increase_thousandths -ne 100) {
        throw 'The CLI could not inspect the rollout setup saved from the native menu'
    }
    $invalidRolloutPolicy = Join-Path $State 'invalid-rollout-policy.json'
    [IO.File]::WriteAllText($invalidRolloutPolicy, '{}')
    Invoke-NativeMenuAction 'Rollout baseline actions' "Change rollout policy$ellipsis"
    $dialog = Wait-OwnedDialog $policyTitle
    Enter-OpenDialogPath $dialog $invalidRolloutPolicy
    $null = Wait-Until 'test an invalid replacement rollout policy' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the invalid file leaves the previous rollout policy available' {
        (Find-Element $rolloutPolicyLabel $text) -and
            (@(Get-NativeTextLabels) -like 'Could not open rollout policy.*Invalid SSH group Health policy*')
    }

    $baseline = $reportText | ConvertFrom-Json
    $baseline.group = 'Earlier check'
    $baseline.started_at = '2026-01-10T12:00:00.000-08:00'
    $baseline.completed_at = '2026-01-10T12:00:02.000-08:00'
    $beforeWest = $baseline.hosts | Where-Object name -eq 'Fleet West'
    $beforeWest.name = 'Former West label'
    $beforeWest.pane_id = 900
    $beforeWest.reading.sampled_at = '2026-01-10T12:00:01.000-08:00'
    # Older group reports did not record uptime.
    $beforeWest.reading.PSObject.Properties.Remove('uptime_seconds')
    $beforeWest.reading.cpu_percent = 15
    $beforeWest.reading.memory_used_bytes = 2147483648
    $beforeWest.reading.load_one_minute = 0.25
    $beforeEast = $baseline.hosts | Where-Object name -eq 'Fleet East'
    $beforeEast.error = 'Earlier probe refused'
    $baseline.hosts = @($beforeWest, $beforeEast, @{
        pane_id = 901; name = 'Retired host'; profile = $null; endpoint = 'test@retired.invalid:22'
        status = 'error'; reading = $null; error = 'Offline in baseline'
    })
    $baselinePath = Join-Path $State 'earlier-health.json'
    [IO.File]::WriteAllText($baselinePath, ($baseline | ConvertTo-Json -Depth 8))
    $offlineComparison = & $Cli compare-ssh-group-health $baselinePath $reportPath | ConvertFrom-Json
    $westChange = $offlineComparison.hosts | Where-Object name -eq 'Fleet West'
    if ($LASTEXITCODE -ne 0 -or $westChange.status -cne 'compared' -or
        $westChange.cpu_delta_percent_points -ne 10 -or $westChange.memory_used_delta_bytes -ne 1073741824 -or
        $westChange.load_one_minute_delta -ne 0.25) {
        throw 'The offline command did not compare the exported group Health reports'
    }
    Click $compareReport
    $dialog = Wait-OwnedDialog $baselineTitle
    $null = Wait-Until 'cancel choosing a baseline' { [FixtureDialog]::ClickButton($dialog, 2) }
    Wait-SaveReportEnabled $true
    Click $compareReport
    $dialog = Wait-OwnedDialog $baselineTitle
    Enter-OpenDialogPath $dialog $baselinePath
    $null = Wait-Until 'open the saved Health baseline' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the comparison shows deltas, both scopes, and probe failures' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'SSH group Health comparison') -and
            ($labels | Where-Object { $_ -like "Baseline $dot Earlier check $dot *" }) -and
            ($labels -contains "CPU +10 pp $dot RAM +1.0 GiB used $dot 1 min load +0.25") -and
            ($labels -contains 'Only in current check') -and
            ($labels | Where-Object { $_ -like 'Only in baseline report*Offline in baseline' }) -and
            ($labels | Where-Object { $_ -like '*Earlier probe refused*' -and $_ -like '*server rejected the SSH exec request for SSH Health*' })
    }
    $comparisonPolicy = Join-Path $State 'comparison-policy.json'
    $limits = @('--max-cpu-increase-pp', '8.5', '--max-ram-increase-mib', '1024', '--max-load-increase', '0.300')
    $policyReceipt = & $Cli save-ssh-group-health-policy @limits --output-file $comparisonPolicy | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$policyReceipt.ok) { throw 'Could not save the comparison policy' }
    Pick-HealthPolicy "Open policy$ellipsis" $comparisonPolicy
    $metricResults = "CPU 10.00 pp, limit 8.50 pp (Exceeded) $dot RAM used 1.0 GiB, limit 1.0 GiB (Passed) $dot 1 min load 0.250, limit 0.300 (Passed)"
    $policyResult = "comparison-policy.json $dot Exceeded"
    $null = Wait-Until 'the saved policy shows the breach, passing metrics, and inconclusive hosts' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains $policyResult) -and ($labels -contains $metricResults) -and
            ($labels -contains "Policy result $dot Inconclusive")
    }

    $expectedCheck = & $Cli check-ssh-group-health $baselinePath $reportPath --policy $comparisonPolicy
    if ($LASTEXITCODE -ne 2) { throw 'The CLI policy check did not report the expected breach' }
    $checkPath = Join-Path $State 'ssh-group-health-check.json'
    Click $savePolicyCheck
    $dialog = Wait-OwnedDialog $policyCheckTitle
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($checkPath))
    $null = Wait-Until 'cancel saving the policy check' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'the policy check can be saved again after cancel' {
        $save = Find-Element $savePolicyCheck $button -Visible
        $save -and $save.Current.IsEnabled
    }
    if ([IO.File]::Exists($checkPath)) { throw 'Canceling the policy check save published a file' }

    # The export uses the policy and baseline already loaded in the comparison.
    $originalBaseline = [IO.File]::ReadAllText($baselinePath)
    [IO.File]::WriteAllText($baselinePath, '{}')
    [IO.File]::WriteAllText($comparisonPolicy, '{}')
    Click $savePolicyCheck
    $dialog = Wait-OwnedDialog $policyCheckTitle
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($checkPath))
    $null = Wait-Until 'accept the policy check destination' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-HealthSave 'SSH group Health check report' $checkPath
    $savedCheck = [IO.File]::ReadAllText($checkPath, [Text.UTF8Encoding]::new($false, $true))
    if ($savedCheck.TrimEnd() -cne ($expectedCheck -join [char]10)) {
        throw "The GUI export differs from the CLI check against the same reports. $savedCheck"
    }
    [IO.File]::WriteAllText($baselinePath, $originalBaseline)

    Click "Change policy$ellipsis"
    $dialog = Wait-OwnedDialog $policyTitle
    $null = Wait-Until 'cancel replacing the Health policy' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancel keeps the applied Health policy' {
        $change = Find-Element "Change policy$ellipsis" $button -Visible
        $change -and $change.Current.IsEnabled -and (Find-Element $policyResult $text)
    }
    Pick-HealthPolicy "Change policy$ellipsis" $baselinePath
    $null = Wait-Until 'an invalid policy leaves the prior policy and comparison visible' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains $policyResult) -and ($labels -contains $metricResults) -and
            ($labels -like 'Could not open Health policy.*Invalid SSH group Health policy*')
    }

    $inclusivePolicy = Join-Path $State 'inclusive-policy.json'
    $policyReceipt = & $Cli save-ssh-group-health-policy --max-cpu-increase-pp 10 --output-file $inclusivePolicy | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$policyReceipt.ok) { throw 'Could not save the replacement policy' }
    Pick-HealthPolicy "Change policy$ellipsis" $inclusivePolicy
    $null = Wait-Until 'the replacement policy passes the exact limit and clears the previous error' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "inclusive-policy.json $dot Inconclusive") -and
            ($labels -contains 'CPU 10.00 pp, limit 10.00 pp (Passed)') -and
            ($labels -notcontains $policyResult) -and -not ($labels -like 'Could not open Health policy.*')
    }
    Click 'Clear policy'
    $null = Wait-Until 'clearing the policy leaves the original comparison' {
        $labels = @(Get-NativeTextLabels)
        (Find-Element "Open policy$ellipsis" $button -Visible) -and
            !(Find-Element $savePolicyCheck $button) -and
            ($labels -contains "CPU +10 pp $dot RAM +1.0 GiB used $dot 1 min load +0.25") -and
            -not ($labels -like "Policy result $dot *")
    }
    Click "New policy$ellipsis"
    $null = Wait-Until 'the new policy editor opens' { Find-Element 'New Health policy' $text }
    (Get-PolicyField $cpuLimit).SetValue('101')
    Click $savePolicy
    $null = Wait-Until 'an invalid CPU threshold is rejected before Save' {
        Find-Element 'CPU increase must be from 0 to 100 with up to two decimal places' $text
    }
    (Get-PolicyField $cpuLimit).SetValue('10.00')
    (Get-PolicyField $ramLimit).SetValue('1073741825 B')
    (Get-PolicyField $loadLimit).SetValue('0.275')
    $createdPolicy = Join-Path $State 'ssh-group-health-policy.json'
    Click $savePolicy
    $dialog = Wait-OwnedDialog $savePolicyTitle
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($createdPolicy))
    $null = Wait-Until 'cancel the policy file dialog' { [FixtureDialog]::ClickButton($dialog, 2) }
    if ((Get-PolicyField $loadLimit).Current.Value -cne '0.275' -or [IO.File]::Exists($createdPolicy)) {
        throw 'Canceling the Save dialog lost the policy draft or saved it'
    }
    Click $savePolicy
    $dialog = Wait-OwnedDialog $savePolicyTitle
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($createdPolicy))
    $null = Wait-Until 'save and apply the new policy' { [FixtureDialog]::ClickButton($dialog, 1) }
    $createdLabel = "ssh-group-health-policy.json $dot Inconclusive"
    $null = Wait-Until 'the created policy is applied' { Find-Element $createdLabel $text }
    $createdText = [IO.File]::ReadAllText($createdPolicy)
    $created = $createdText | ConvertFrom-Json
    if ($created.kind -cne 'w11term-ssh-group-health-policy' -or $created.schema_version -ne 1 -or
        $created.limits.cpu_increase_hundredths_pp -ne 1000 -or
        $created.limits.memory_used_increase_bytes -ne 1073741825 -or
        $created.limits.load_increase_thousandths -ne 275) {
        throw "The Windows-created policy lost its exact thresholds. $createdText"
    }
    $createdCheck = & $Cli check-ssh-group-health $baselinePath $reportPath --policy $createdPolicy | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $createdCheck.outcome -cne 'inconclusive') {
        throw 'The CLI could not reuse the Windows-created policy'
    }

    Click "Edit policy$ellipsis"
    if ((Get-PolicyField $ramLimit).Current.Value -cne '1073741825 B') {
        throw 'The editor rounded the RAM limit from an existing policy'
    }
    (Get-PolicyField $loadLimit).SetValue('0.200')
    Click 'Cancel policy edit'
    $null = Wait-Until 'canceling the edit keeps the prior policy' { Find-Element $createdLabel $text }

    Click "Edit policy$ellipsis"
    if ((Get-PolicyField $loadLimit).Current.Value -cne '0.275') {
        throw 'Canceling the edit changed the applied load limit'
    }
    (Get-PolicyField $loadLimit).SetValue('0.200')
    Click $savePolicy
    $dialog = Wait-OwnedDialog $savePolicyTitle
    $revisedPolicy = Join-Path $State 'tightened-health-policy.json'
    $null = Wait-Until 'enter a new path for the revised policy' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $revisedPolicy, 'ssh-group-health-policy.json')
    }
    $null = Wait-Until 'save and apply the revised policy' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the revised load threshold reports a breach' {
        (Find-Element "tightened-health-policy.json $dot Exceeded" $text) -and
            (@(Get-NativeTextLabels) -like '*1 min load 0.250, limit 0.200 (Exceeded)*')
    }
    $revised = [IO.File]::ReadAllText($revisedPolicy) | ConvertFrom-Json
    if ($revised.limits.memory_used_increase_bytes -ne 1073741825 -or
        $revised.limits.load_increase_thousandths -ne 200 -or
        [IO.File]::ReadAllText($createdPolicy) -cne $createdText) {
        throw 'Saving the revision changed the original policy or lost one of its limits'
    }
    Click 'Back to Health report'
    $null = Wait-Until 'comparison returns to the same completed report' { Find-Element '2 of 3 hosts sampled' $text }
    Wait-HealthOrder 'Fleet South' 'Fleet West'

    Invoke-Button (Wait-Until 'Fleet South health link' { Find-Element $healthLinks['Fleet South'] $link -Visible })
    $null = Wait-Until 'Fleet South is active with its own SSH Health sidebar' {
        $active = (Control @('list')).sessions | Where-Object id -eq $southSession.id
        $active.active -and $active.connection_generation -eq $southSession.connection_generation -and
            (Find-Element 'Close SSH Health' $button) -and (Find-Element $southEndpoint $text) -and
            @(Get-Content -LiteralPath $southTrace | Where-Object { $_ -like 'probe *' }).Count -gt 2
    }
    Click 'Close SSH Health'
    Run-Palette 'SSH host group'
    $null = Wait-Until 'the same group report remains open' { Find-Element '2 of 3 hosts sampled' $text }
    Wait-HealthOrder 'Fleet South' 'Fleet West'

    [IO.File]::Delete($ready)
    [IO.File]::Delete($release)
    [IO.File]::WriteAllText($mode, 'hold')
    Click 'Refresh readings'
    $null = Wait-Until 'the refreshed West probe is held' { Test-Path -LiteralPath $ready }
    $probe = (Get-Content -LiteralPath $trace | Where-Object { $_ -like 'probe *' } | Select-Object -Last 1)
    $closeLine = $probe -replace '^probe ', 'close '
    Click 'Cancel health check'
    $null = Wait-Until 'the check reports cancellation' { Find-Element 'Health check canceled' $text }
    Wait-SaveReportEnabled $false
    $null = Wait-Until "cancel closes $probe" {
        (Get-Content -LiteralPath $trace) -contains $closeLine
    }
    Click 'Back to host group'
    $null = Wait-Until 'the checked roster retains its filter' { Find-Element '1 selected host is hidden by the filter.' }

    $windowGroups = (Control @('list-ssh-groups')).windows | Where-Object { $_.groups.Count -eq 1 }
    $tabId = $windowGroups.groups[0].tab_id
    $scope = @('--window', "$($windowGroups.window_id)", '--tab', "$tabId")
    Set-WatchRoster 'Fleet South'
    $southTraceBeforeMismatch = [IO.File]::ReadAllText($southTrace)
    Invoke-NativeMenuAction 'Roster actions' $rolloutCheck
    $null = Wait-Until 'a different visible roster cannot use the captured baseline' {
        (Find-Element $pinnedLabel $text) -and
            (Find-Element 'The checked, shown SSH hosts differ from the rollout baseline. Restore that selection or capture a new baseline.' $text)
    }
    if ([IO.File]::ReadAllText($southTrace) -cne $southTraceBeforeMismatch) {
        throw 'A mismatched rollout roster started an SSH Health probe'
    }
    Click 'Back to host group'
    $field = Wait-Until 'show the original rollout roster' { Find-Element 'Host filter' $edit -Visible }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Fleet')
    $null = Wait-Until 'the three original rollout hosts are checked and shown again' {
        $current = (Control (@('get-ssh-group-roster') + $scope)).roster
        @($current.hosts | Where-Object { $_.shown -and $_.checked }).Count -eq 3
    }
    $roster = (Control (@('get-ssh-group-roster') + $scope)).roster
    $expectedOrder = ($roster.hosts | Where-Object { $_.shown -and $_.checked }).pane_id -join ','
    $witnessPane = ($sessions | Where-Object label -eq 'Witness').id
    $null = Control @('focus-pane', '--pane', "$witnessPane")
    $snapshotPath = Join-Path $State 'cli-health.json'
    $capture = @('ssh-group-health-snapshot') + $scope
    $saved = Control ($capture + @('--timeout', '4', '--output-file', $snapshotPath))
    if ($saved.snapshot_path -ne $snapshotPath) { throw 'The control reply did not identify the saved file' }
    $savedText = [IO.File]::ReadAllText($snapshotPath)
    $snapshot = $savedText | ConvertFrom-Json
    $cliWest = $snapshot.hosts | Where-Object name -eq 'Fleet West'
    $cliEast = $snapshot.hosts | Where-Object name -eq 'Fleet East'
    $cliSouth = $snapshot.hosts | Where-Object name -eq 'Fleet South'
    if ($snapshot.kind -cne 'w11term-ssh-group-health' -or $snapshot.schema_version -ne 1 -or
        $snapshot.group -cne $roster.label -or ($snapshot.hosts.pane_id -join ',') -ne $expectedOrder -or
        $cliWest.status -cne 'error' -or $cliWest.error -notlike '*timed out*' -or
        $cliEast.status -cne 'error' -or $cliEast.error -notlike '*server rejected*' -or
        $cliSouth.reading.uptime_seconds -ne 60 -or $cliSouth.reading.root_space.available_bytes -ne 2GB -or
        $cliSouth.reading.root_inodes.total -ne 4096 -or $cliSouth.reading.root_inodes.free -ne 0 -or
        $cliSouth.status -cne 'sampled' -or $cliSouth.reading.memory_used_bytes -ne 1879048192) {
        throw "The background snapshot did not preserve the requested hosts, successful reading, and errors. $savedText"
    }
    $cliComparison = & $Cli compare-ssh-group-health $reportPath $snapshotPath | ConvertFrom-Json
    $westDifference = $cliComparison.hosts | Where-Object name -eq 'Fleet West'
    if ($LASTEXITCODE -ne 0 -or $cliComparison.hosts.Count -ne 3 -or
        $westDifference.status -cne 'reading_unavailable' -or $westDifference.current_error -notlike '*timed out*') {
        throw 'The saved control snapshot did not round-trip through the offline comparison'
    }
    $lastProbe = (Get-Content -LiteralPath $trace | Where-Object { $_ -like 'probe *' } | Select-Object -Last 1)
    $cliClose = $lastProbe -replace '^probe ', 'close '
    $null = Wait-Until 'the CLI deadline closed its held probe' {
        (Get-Content -LiteralPath $trace) -contains $cliClose
    }
    $overwriteRejected = $false
    try {
        $null = Control ($capture + @('--output-file', $snapshotPath))
    } catch {
        if ($_ -notlike '*destination already exists*') { throw }
        $overwriteRejected = $true
    }
    if (!$overwriteRejected -or [IO.File]::ReadAllText($snapshotPath) -cne $savedText) {
        throw 'The command overwrote an existing report'
    }

    [IO.File]::WriteAllText($mode, 'normal')
    [IO.File]::WriteAllText($release, '')
    $inline = (Control $capture).snapshot
    if ($inline.kind -cne $snapshot.kind -or ($inline.hosts.pane_id -join ',') -ne $expectedOrder -or
        ($inline.hosts | Where-Object name -eq 'Fleet West').status -cne 'sampled') {
        throw 'The inline report did not capture the same roster with West available'
    }

    $southPath = Join-Path $south 'health-sample'
    $higherLoad = [IO.File]::ReadAllText($southPath).Replace("load`t0.20", "load`t0.95")
    [IO.File]::WriteAllText($southPath, $higherLoad)
    $policyPath = Join-Path $State 'health-policy.json'
    $policyReply = & $Cli save-ssh-group-health-policy --max-load-increase 0.100 --output-file $policyPath | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$policyReply.ok) { throw 'The group Health policy could not be saved' }

    Run-Palette 'SSH host group'
    Invoke-NativeMenuAction 'Roster actions' $rolloutCheck
    $null = Wait-Until 'a fresh rollout comparison opens with the captured baseline' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'SSH group Health comparison') -and
            ($labels -contains "Baseline $dot $($report.group) $dot $baselineTime") -and
            ($labels -contains "CPU unavailable $dot RAM 0 B used $dot 1 min load +0.75 $dot Root (/) available space unchanged $dot Root (/) free inodes unchanged")
    }
    $null = Wait-Until 'apply the retained policy from memory to the new comparison' {
        (Find-Element "retained-rollout-policy.json $dot Exceeded" $text) -and
            (@(Get-NativeTextLabels) -like '*1 min load 0.750, limit 0.100 (Exceeded)*')
    }
    Click "Watch Health$ellipsis"
    $null = Wait-Until 'the retained baseline comparison can start a watch' {
        (Find-Element 'Start watch' $button -Visible) -and
            (Find-Element "Policy $dot retained-rollout-policy.json" $text)
    }
    Click 'Back to Health comparison'
    Click 'Back to Health report'
    Invoke-NativeMenuAction 'Rollout baseline actions' 'Clear rollout policy'
    $null = Wait-Until 'clear the policy while retaining the captured baseline' {
        (Find-Element $pinnedLabel $text) -and !(Find-Element $rolloutPolicyLabel $text)
    }
    Invoke-NativeMenuAction 'Rollout baseline actions' 'Replace with current readings'
    $null = Wait-Until 'replace the rollout baseline with the new report' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like "Rollout baseline $dot $($report.group) $dot * $dot 2 of 3 hosts sampled") -and
            ($labels -notcontains $pinnedLabel)
    }
    Invoke-NativeMenuAction 'Rollout baseline actions' 'Clear rollout baseline'
    $null = Wait-Until 'clear the in-memory rollout baseline' {
        -not (@(Get-NativeTextLabels) -like "Rollout baseline $dot *")
    }
    Click 'Back to host group'

    $savedRollout = $reportText | ConvertFrom-Json
    $savedRollout.group = 'Saved before rollout'
    foreach ($hostRow in $savedRollout.hosts) {
        $hostRow.pane_id += 900
        $hostRow.name = "Former $($hostRow.name)"
    }
    $savedRolloutPath = Join-Path $State 'saved-rollout.json'
    [IO.File]::WriteAllText($savedRolloutPath, ($savedRollout | ConvertTo-Json -Depth 12))
    $restoredLabel = "Rollout baseline $dot Saved before rollout $dot $baselineTime $dot 2 of 3 hosts sampled"
    $westBeforeRestore = [IO.File]::ReadAllText($trace)
    $southBeforeRestore = [IO.File]::ReadAllText($southTrace)
    Invoke-NativeMenuAction 'Roster actions' $restoreRollout
    $dialog = Wait-OwnedDialog $restoreRolloutTitle
    Enter-OpenDialogPath $dialog $savedRolloutPath
    $null = Wait-Until 'open the previous rollout baseline' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'show the restored baseline on the roster' { Find-Element $restoredLabel $text }
    [IO.File]::Delete($savedRolloutPath)

    Invoke-NativeMenuAction 'Roster actions' $restoreRollout
    $dialog = Wait-OwnedDialog $restoreRolloutTitle
    $null = Wait-Until 'cancel switching to a different rollout baseline' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancel keeps the restored baseline' {
        !(Find-OwnedDialog $restoreRolloutTitle) -and
            !(Find-Element "Opening rollout baseline$ellipsis" $text) -and
            (Find-Element $restoredLabel $text)
    }
    Invoke-NativeMenuAction 'Roster actions' $restoreRollout
    $dialog = Wait-OwnedDialog $restoreRolloutTitle
    Enter-OpenDialogPath $dialog $baselinePath
    $null = Wait-Until 'try a baseline with a different SSH address' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'reject the mismatched baseline and keep the restored one' {
        (Find-Element $restoredLabel $text) -and
            (Find-Element 'Could not restore rollout baseline. The saved baseline and the checked, shown hosts must have the same SSH addresses' $text)
    }
    $badSetup = $setupText | ConvertFrom-Json
    $badSetup.policy.limits = @{}
    $badSetupPath = Join-Path $State 'invalid-rollout-setup.json'
    [IO.File]::WriteAllText($badSetupPath, ($badSetup | ConvertTo-Json -Depth 12))
    Invoke-NativeMenuAction 'Roster actions' $restoreRollout
    $dialog = Wait-OwnedDialog $restoreRolloutTitle
    Enter-OpenDialogPath $dialog $badSetupPath
    $null = Wait-Until 'try a setup with invalid limits' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'reject invalid setup limits without replacing the earlier report' {
        (Find-Element $restoredLabel $text) -and !(Find-Element $rolloutPolicyLabel $text) -and
            (@(Get-NativeTextLabels) -like 'Could not restore rollout baseline.*Specify at least one SSH group Health limit*')
    }

    # A setup carried from an earlier app session has different pane IDs and labels.
    $setup.baseline = $savedRollout
    [IO.File]::WriteAllText($setupPath, ($setup | ConvertTo-Json -Depth 12))
    Invoke-NativeMenuAction 'Roster actions' $restoreRollout
    $dialog = Wait-OwnedDialog $restoreRolloutTitle
    Enter-OpenDialogPath $dialog $setupPath
    $null = Wait-Until 'open the portable rollout setup' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'show the setup readings and policy before collecting fresh data' {
        (Find-Element $restoredLabel $text) -and (Find-Element $rolloutPolicyLabel $text)
    }
    [IO.File]::Delete($setupPath)
    if ([IO.File]::ReadAllText($trace) -cne $westBeforeRestore -or
        [IO.File]::ReadAllText($southTrace) -cne $southBeforeRestore) {
        throw 'Restoring a rollout baseline started an SSH Health probe'
    }

    Invoke-NativeMenuAction 'Roster actions' $rolloutCheck
    $null = Wait-Until 'the first restored check applies the setup policy to readings from new pane IDs' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Baseline $dot Saved before rollout $dot $baselineTime") -and
            ($labels -contains "CPU unavailable $dot RAM 0 B used $dot 1 min load +0.75 $dot Root (/) available space unchanged $dot Root (/) free inodes unchanged") -and
            ($labels -contains "retained-rollout-policy.json $dot Exceeded") -and
            ($labels -like '*1 min load 0.750, limit 0.100 (Exceeded)*')
    }
    Click 'Back to Health report'
    Invoke-NativeMenuAction 'Rollout baseline actions' 'Clear rollout baseline'
    $null = Wait-Until 'clear the restored rollout baseline' { !(Find-Element $restoredLabel $text) }
    Click 'Back to host group'
    $null = Control @('focus-pane', '--pane', "$witnessPane")

    $cliSetupPath = Join-Path $State 'CLI rollout setup.json'
    [IO.File]::WriteAllText($cliSetupPath, ($setup | ConvertTo-Json -Depth 12))
    $wrongSetupPath = Join-Path $State 'wrong rollout roster.json'
    $wrongSetup = $setupText | ConvertFrom-Json
    $wrongSetup.baseline = $baseline
    [IO.File]::WriteAllText($wrongSetupPath, ($wrongSetup | ConvertTo-Json -Depth 12))
    $eastTrace = Join-Path ([IO.File]::ReadAllText((Join-Path $State 'Fleet East'))) 'health-trace'
    $eastBeforeReject = [IO.File]::ReadAllText($eastTrace)
    $westBeforeReject = [IO.File]::ReadAllText($trace)
    $southBeforeReject = [IO.File]::ReadAllText($southTrace)
    $reviewRollout = "Use in SSH group$ellipsis"
    $null = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)",
        '--kind', 'group-health-rollout-setup', '--file', $wrongSetupPath)
    Click $reviewRollout
    $null = Wait-Until 'review explains the missing and extra addresses before installing the setup' {
        $labels = @(Get-NativeTextLabels)
        $apply = Find-Element 'Apply rollout setup' $button
        $apply -and !$apply.Current.IsEnabled -and
            (@($labels -like '*Missing from checked roster*test@retired.invalid:22*').Count -eq 1) -and
            (@($labels -like "*Extra checked addresses*$southEndpoint*").Count -eq 1)
    }
    Click 'Back to saved rollout setup'
    $null = Wait-Until 'Back leaves the saved setup available for review' { Find-Element $reviewRollout $button }
    $null = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)",
        '--kind', 'group-health-rollout-setup', '--file', $cliSetupPath)
    Click $reviewRollout
    $null = Wait-Until 'the live group has the exact setup addresses and can apply it' {
        (Find-Element '3 checked SSH addresses match the setup.' $text) -and
            (Find-Element 'Apply rollout setup' $button).Current.IsEnabled
    }
    $movedCliSetup = Join-Path $State 'moved CLI rollout setup.json'
    [IO.File]::Move($cliSetupPath, $movedCliSetup)
    Click 'Apply rollout setup'
    $null = Wait-Until 'applying the reviewed setup returns to the group with the baseline and policy' {
        (Find-Element 'Host filter' $edit -Visible) -and
            (Find-Element $restoredLabel $text) -and (Find-Element $rolloutPolicyLabel $text)
    }
    [IO.File]::Move($movedCliSetup, $cliSetupPath)

    Click 'Deselect shown'
    $null = Wait-Until 'the previously shown rollout hosts are unchecked' {
        $hosts = (Control (@('get-ssh-group-roster') + $scope)).roster.hosts
        @($hosts | Where-Object { $_.shown -and $_.checked }).Count -eq 0
    }
    $hostFilter = Wait-Until 'the group roster filter is editable' { Find-Element 'Host filter' $edit -Visible }
    $hostFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Witness')
    $null = Wait-Until 'the roster filter shows only Witness' {
        $shown = (Control (@('get-ssh-group-roster') + $scope)).roster.hosts | Where-Object shown
        ($shown.pane_id -join ',') -eq "$witnessPane"
    }
    $witnessRow = (Control (@('get-ssh-group-roster') + $scope)).roster.hosts |
        Where-Object pane_id -eq $witnessPane
    if (!$witnessRow.checked) { Click 'Select shown' }
    $null = Wait-Until 'the unrelated Witness is the only checked host before matching the setup' {
        $checked = (Control (@('get-ssh-group-roster') + $scope)).roster.hosts | Where-Object checked
        ($checked.pane_id -join ',') -eq "$witnessPane"
    }
    $null = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)",
        '--kind', 'group-health-rollout-setup', '--file', $cliSetupPath)
    Click $reviewRollout
    $null = Wait-Until 'the setup review previews checking, unchecking, and revealing matching panes' {
        $labels = @(Get-NativeTextLabels)
        (Find-Element 'Match roster and apply setup' $button).Current.IsEnabled -and
            (@($labels -like "Select 3 setup hosts $dot Check 3 $dot Uncheck 1 $dot Clear roster filters*").Count -eq 1)
    }
    $stillChecked = (Control (@('get-ssh-group-roster') + $scope)).roster.hosts | Where-Object checked
    if (($stillChecked.pane_id -join ',') -ne "$witnessPane") {
        throw 'Previewing the setup changed the checked roster before approval'
    }
    Click 'Match roster and apply setup'
    $null = Wait-Until 'applying checks exactly the setup hosts and reveals them in the roster' {
        $afterMatch = (Control (@('get-ssh-group-roster') + $scope)).roster.hosts
        $checked = @($afterMatch | Where-Object checked)
        $filterAfter = Find-Element 'Host filter' $edit -Visible
        ($checked.Count -eq 3) -and (@($checked | Where-Object shown).Count -eq 3) -and
            @($checked | Where-Object pane_id -eq $witnessPane).Count -eq 0 -and
            $filterAfter -and !$filterAfter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -and
            (Find-Element $restoredLabel $text) -and (Find-Element $rolloutPolicyLabel $text)
    }
    $null = Control @('focus-pane', '--pane', "$witnessPane")
    if ([IO.File]::ReadAllText($trace) -cne $westBeforeReject -or
        [IO.File]::ReadAllText($eastTrace) -cne $eastBeforeReject -or
        [IO.File]::ReadAllText($southTrace) -cne $southBeforeReject) {
        throw 'Reviewing and applying the setup started SSH Health probes'
    }
    $guardOutput = Join-Path $State 'rejected-rollout-check.json'
    $guardError = Join-Path $State 'rejected-rollout-check.err'
    $guardArgs = @('--pid', "$($app.Id)", 'check-live-ssh-group-health') + $scope +
        @('--setup', ('"' + $wrongSetupPath + '"'), '--output-file', ('"' + $guardOutput + '"'))
    $rejected = Start-Process -FilePath $Cli -ArgumentList $guardArgs -WindowStyle Hidden -PassThru -Wait `
        -RedirectStandardError $guardError
    $guardReply = [IO.File]::ReadAllText($guardError) | ConvertFrom-Json
    if ($rejected.ExitCode -ne 1 -or $guardReply.ok -or
        $guardReply.error -notlike '*checked, shown hosts must have the same SSH addresses*' -or
        [IO.File]::Exists($guardOutput) -or [IO.File]::ReadAllText($trace) -cne $westBeforeReject -or
        [IO.File]::ReadAllText($eastTrace) -cne $eastBeforeReject -or
        [IO.File]::ReadAllText($southTrace) -cne $southBeforeReject) {
        throw 'A saved setup with a different roster did not stop before opening SSH tool channels'
    }

    $liveCheckPath = Join-Path $State 'live-health-check.json'
    $liveArgs = @('check-live-ssh-group-health') + $scope +
        @('--setup', $cliSetupPath, '--timeout', '8', '--output-file', $liveCheckPath)
    $liveReply = & $Cli --pid $app.Id @liveArgs | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$liveReply.ok -or
        ![FixtureDialog]::SameFile($liveCheckPath, $liveReply.result.path)) {
        throw 'The live Health budget did not report the breach and save its result'
    }
    $liveCheck = [IO.File]::ReadAllText($liveCheckPath) | ConvertFrom-Json
    $southCheck = $liveCheck.hosts | Where-Object name -eq 'Fleet South'
    $eastCheck = $liveCheck.hosts | Where-Object name -eq 'Fleet East'
    if ($liveCheck.outcome -cne 'exceeded' -or ($liveCheck.hosts.Count -ne 3) -or
        $liveCheck.limits.load_increase_thousandths -ne 100 -or
        $southCheck.checks.load_one_minute_increase.observed -ne 0.75 -or
        $southCheck.outcome -cne 'exceeded' -or $eastCheck.outcome -cne 'inconclusive') {
        throw 'The live Health budget did not preserve the sampled regression and the refused probe'
    }
    $activePane = (Control @('list')).sessions | Where-Object active
    if ($activePane.id -ne $witnessPane) { throw 'Collecting and checking group Health changed the active pane' }

    # Use a different limit so the later comparison can distinguish the two watch policies.
    $wideSetupPath = Join-Path $State 'wide watch setup.json'
    $setup.policy.name = 'wide-watch-policy.json'
    $setup.policy.limits.load_increase_thousandths = 200
    [IO.File]::WriteAllText($wideSetupPath, ($setup | ConvertTo-Json -Depth 12))
    $wideWatch = Join-Path $State 'full-roster-watch.json'
    $wideArgs = @('watch-live-ssh-group-health') + $scope +
        @('--setup', $wideSetupPath, '--samples', '2', '--interval', '1',
          '--timeout', '8', '--evidence-file', $wideWatch)
    $wideEvents = @(& $Cli --pid $app.Id @wideArgs | ForEach-Object { ConvertFrom-Json $_ })
    if ($LASTEXITCODE -ne 2 -or $wideEvents[-1].outcome -cne 'exceeded' -or
        $wideEvents[-1].samples_completed -ne 1 -or $wideEvents[0].report.hosts.Count -ne 3 -or
        $wideEvents[0].report.limits.load_increase_thousandths -ne 200) {
        throw 'The full-roster watch failed to preserve three host results and an early breach'
    }
    $portableWatch = & $Cli summarize-ssh-group-health-watch $wideWatch | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $portableWatch.result.watch.policy -cne 'wide-watch-policy.json') {
        throw 'The watch evidence did not preserve the setup policy name'
    }

    $lowLoad = $higherLoad.Replace("load`t0.95", "load`t0.20")
    [IO.File]::WriteAllText($southPath, $lowLoad)
    $recoveredWatch = Join-Path $State 'recovered-roster-watch.json'
    $recoveryArgs = $wideArgs[0..($wideArgs.Length - 2)] + $recoveredWatch
    $recoveryEvents = @(& $Cli --pid $app.Id @recoveryArgs | ForEach-Object { ConvertFrom-Json $_ })
    if ($LASTEXITCODE -ne 1 -or $recoveryEvents[-1].outcome -cne 'inconclusive' -or
        $recoveryEvents[-1].samples_completed -ne 2) {
        throw 'The recovery watch did not retain two rounds with East still inconclusive'
    }

    Run-Palette 'SSH host group'
    Set-WatchRoster 'Fleet South'
    $southBaseline = $savedText | ConvertFrom-Json
    $southBaseline.hosts = @($southBaseline.hosts | Where-Object name -eq 'Fleet South')
    $watchBaseline = Join-Path $State 'watch-baseline.json'
    [IO.File]::WriteAllText($watchBaseline, ($southBaseline | ConvertTo-Json -Depth 12))
    $watchLimits = @('--policy', ('"' + $policyPath + '"'))
    $null = Control @('focus-pane', '--pane', "$witnessPane")

    $passing = Join-Path $State 'watch pass'
    $passEvents = @(Invoke-HealthWatch $passing 2 1 0 $watchLimits)
    if (($passEvents.type -join ',') -cne 'sample,sample,finished' -or
        ($passEvents[0..1].index -join ',') -ne '1,2' -or
        ($passEvents[0..1].report.outcome -join ',') -cne 'passed,passed' -or
        $passEvents[-1].outcome -cne 'passed' -or $passEvents[-1].reason -cne 'all_samples' -or
        $passEvents[-1].samples_completed -ne 2) {
        throw 'The passing watch did not emit both verdicts and a passing summary'
    }

    $writeFailure = Join-Path $State 'watch blocked sample write'
    $writeFailureEvidence = Join-Path $State 'watch blocked sample evidence.json'
    $retainedSample = Join-Path $writeFailure 'sample-01.json'
    $blockedSample = Join-Path $writeFailure 'sample-02.json'
    $sentinel = 'existing sample destination'
    $firstSample = @{ bytes = $null }
    $writeEvents = @(Invoke-HealthWatch $writeFailure 3 4 1 $watchLimits {
        $sharing = [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
        $completed = [IO.File]::Open($retainedSample, [IO.FileMode]::Open, [IO.FileAccess]::Read, $sharing)
        $buffer = [IO.MemoryStream]::new()
        try {
            $completed.CopyTo($buffer)
            $firstSample.bytes = [Convert]::ToBase64String($buffer.ToArray())
        } finally {
            $buffer.Dispose()
            $completed.Dispose()
        }
        $file = [IO.StreamWriter]::new([IO.File]::Open($blockedSample, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write))
        try { $file.Write($sentinel) } finally { $file.Dispose() }
    } -EvidenceFile $writeFailureEvidence)
    $writeFinished = $writeEvents[-1]
    if (($writeEvents.type -join ',') -cne 'sample,finished' -or $writeEvents[0].index -ne 1 -or
        $writeEvents[0].report.outcome -cne 'passed' -or
        ![FixtureDialog]::SameFile($retainedSample, $writeEvents[0].path) -or
        $writeFinished.samples_completed -ne 1 -or $writeFinished.samples_requested -ne 3 -or
        $writeFinished.reason -cne 'collection_failed' -or $writeFinished.outcome -cne 'inconclusive' -or
        $writeFinished.error -notlike '*sample-02.json*' -or
        ![FixtureDialog]::SameFile($writeFailureEvidence, $writeFinished.evidence_path)) {
        throw 'The watch did not report its completed sample and the failed report write'
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($retainedSample)) -cne $firstSample.bytes -or
        [IO.File]::ReadAllText($blockedSample) -cne $sentinel -or
        [IO.File]::Exists((Join-Path $writeFailure 'sample-03.json'))) {
        throw 'The failed watch changed an existing sample file or kept collecting'
    }
    $writeArchive = [IO.File]::ReadAllText($writeFailureEvidence) | ConvertFrom-Json
    if ($writeArchive.watch.status -cne 'failed' -or $writeArchive.watch.outcome -cne 'inconclusive' -or
        $writeArchive.watch.error -cne $writeFinished.error -or @($writeArchive.rounds).Count -ne 1 -or
        $writeArchive.rounds[0].outcome -cne 'passed') {
        throw 'The saved watch did not preserve its completed round and report write failure'
    }
    $writeSummary = & $Cli summarize-ssh-group-health-watch $writeFailureEvidence | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$writeSummary.ok -or $writeSummary.result.samples_completed -ne 1 -or
        $writeSummary.result.watch.status -cne 'failed' -or $writeSummary.result.watch.error -cne $writeFinished.error -or
        $writeSummary.result.rounds[0].outcome -cne 'passed') {
        throw 'The CLI could not reload the completed sample and write failure from saved evidence'
    }

    $incomplete = Join-Path $State 'watch missing readings'
    $gapEvents = @(Invoke-HealthWatch $incomplete 2 1 1 @('--max-cpu-increase-pp', '5'))
    if (($gapEvents.type -join ',') -cne 'sample,sample,finished' -or
        $gapEvents[-1].outcome -cne 'inconclusive' -or $gapEvents[-1].reason -cne 'all_samples') {
        throw 'The watch lost or passed an incomplete sample'
    }

    $regressed = Join-Path $State 'watch regression'
    $cliEvidence = Join-Path $regressed 'watch evidence.json'
    $regressionEvents = @(Invoke-HealthWatch $regressed 4 4 2 $watchLimits {
        [IO.File]::WriteAllText($southPath, $higherLoad)
    } -EvidenceFile $cliEvidence)
    $firstVerdict = Join-Path $regressed 'sample-01.json'
    $secondVerdict = Join-Path $regressed 'sample-02.json'
    if (($regressionEvents.type -join ',') -cne 'sample,sample,finished' -or
        $regressionEvents[-1].samples_requested -ne 4 -or $regressionEvents[-1].samples_completed -ne 2 -or
        $regressionEvents[-1].reason -cne 'limit_exceeded' -or $regressionEvents[-1].outcome -cne 'exceeded' -or
        ![FixtureDialog]::SameFile($cliEvidence, $regressionEvents[-1].evidence_path) -or
        ![FixtureDialog]::SameFile($secondVerdict, $regressionEvents[1].path) -or
        [IO.File]::Exists((Join-Path $regressed 'sample-03.json'))) {
        throw 'The watch kept collecting after a breach or lost the second verdict'
    }
    $regression = & $Cli compare-ssh-group-health-checks $firstVerdict $secondVerdict | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $regression.hosts[0].change -cne 'regressed') {
        throw 'The watch reports could not be compared with the existing offline command'
    }
    $summary = & $Cli summarize-ssh-group-health-watch $cliEvidence | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$summary.ok -or $summary.result.watch.status -cne 'finished' -or
        $summary.result.watch.policy -cne 'health-policy.json' -or $summary.result.watch.group -cne $roster.label -or
        $summary.result.samples_completed -ne 2 -or ($summary.result.rounds.outcome -join ',') -cne 'passed,exceeded') {
        throw 'The CLI evidence summary lost live watch results or their provenance'
    }
    $extracted = Join-Path $State 'extracted watch round.json'
    $extractReply = & $Cli extract-ssh-group-health-watch-round $cliEvidence --round 2 --output-file $extracted | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$extractReply.ok -or ![FixtureDialog]::SameFile($extracted, $extractReply.result.path)) {
        throw 'The CLI could not extract the second round from its evidence file'
    }
    $extractedRegression = & $Cli compare-ssh-group-health-checks $firstVerdict $extracted | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $extractedRegression.hosts[0].change -cne 'regressed') {
        throw 'The extracted round is not equivalent to the live verdict'
    }
    $activePane = (Control @('list')).sessions | Where-Object active
    if ($activePane.id -ne $witnessPane) { throw 'Watching SSH group Health changed the active pane' }

    [IO.File]::WriteAllText($southPath, $lowLoad)
    Run-Palette 'SSH host group'
    $changed = Join-Path $State 'watch changed roster'
    $changedEvidence = Join-Path $State 'partial failure evidence.json'
    $changedEvents = @(Invoke-HealthWatch $changed 3 10 1 $watchLimits {
        Set-WatchRoster 'Fleet West'
    } -EvidenceFile $changedEvidence)
    if (($changedEvents.type -join ',') -cne 'sample,finished' -or
        $changedEvents[-1].samples_completed -ne 1 -or $changedEvents[-1].reason -cne 'snapshot_failed' -or
        ![FixtureDialog]::SameFile($changedEvidence, $changedEvents[-1].evidence_path) -or
        $changedEvents[-1].outcome -cne 'inconclusive' -or $changedEvents[-1].error -notlike '*roster changed*') {
        throw 'The watch accepted a changed roster or lost its previously completed sample'
    }
    $partial = & $Cli summarize-ssh-group-health-watch $changedEvidence | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$partial.ok -or $partial.result.watch.status -cne 'failed' -or
        $partial.result.watch.error -notlike '*roster changed*' -or $partial.result.samples_completed -ne 1 -or
        $partial.result.rounds[0].outcome -cne 'passed') {
        throw 'A failed CLI watch did not preserve the successful round and terminal error'
    }

    Set-WatchRoster 'Fleet South'
    Invoke-NativeMenuAction 'Roster actions' "Check SSH Health$ellipsis"
    $null = Wait-Until 'the South-only Health report has a sample' { Find-Element '1 of 1 hosts sampled' $text }
    Click $compareReport
    $dialog = Wait-OwnedDialog $baselineTitle
    Enter-OpenDialogPath $dialog $watchBaseline
    $null = Wait-Until 'open the watch baseline' { [FixtureDialog]::ClickButton($dialog, 1) }
    Pick-HealthPolicy "Open policy$ellipsis" $policyPath
    Click "Watch Health$ellipsis"
    (Get-PolicyField 'Watch samples').SetValue('1')
    Click 'Start watch'
    $null = Wait-Until 'the native watch validates sample count' {
        Find-Element 'Sample count must be from 2 to 60' $text
    }
    (Get-PolicyField 'Watch samples').SetValue('4')
    (Get-PolicyField 'Watch interval (seconds)').SetValue('6')
    Click 'Start watch'
    $null = Wait-Until 'the first native watch round passed' {
        (Find-Element "Watch running $dot 1 of 4 rounds" $text) -and
            (Find-Element "Policy result $dot Passed" $text) -and
            (Find-Element 'Attention inbox, 0 unread' $button)
    }
    $southProbes = @(Get-Content -LiteralPath $southTrace | Where-Object { $_ -like 'probe *' }).Count
    [IO.File]::WriteAllText($southPath, $higherLoad)
    $null = Control @('focus-pane', '--pane', "$witnessPane")
    $null = Wait-Until 'the native watch probes South while the Witness pane is active' {
        @(Get-Content -LiteralPath $southTrace | Where-Object { $_ -like 'probe *' }).Count -ge ($southProbes + 2)
    }
    $null = Wait-Until 'the background breach creates one unread alert' {
        Find-Element 'Attention inbox, 1 unread' $button
    }
    $activePane = (Control @('list')).sessions | Where-Object active
    if ($activePane.id -ne $witnessPane) { throw 'The native watch stole focus from the Witness pane' }
    $breachMessage = "Health watch exceeded limits $dot Round 2 $dot Fleet South $dot $southEndpoint"
    Click 'Attention inbox, 1 unread'
    Click "Unread $dot $($roster.label) $dot $breachMessage"
    $null = Wait-Until 'the alert opens the breached round and marks itself read' {
        (Find-Element "Watch finished $dot 2 of 4 rounds $dot Exceeded" $text) -and
            (Find-Element "Policy result $dot Exceeded" $text) -and
            (Find-Element 'Attention inbox, 0 unread' $button)
    }

    # Record any shell DATA from this point, after the earlier intentional West input.
    # The watch filter shows South, while West and East remain checked in the source group.
    $wireDirs = foreach ($session in $sessions) {
        $peer = [IO.File]::ReadAllText((Join-Path $State $session.label))
        [IO.Directory]::CreateDirectory((Join-Path $peer 'split-inputs')).FullName
    }
    $beforeGroup = (Control (@('get-ssh-group-roster') + $scope)).roster
    $breachTab = "SSH group $dot Over limits"
    Click 'Group hosts over limits' -Scroll
    $null = Wait-Until 'the temporary group is active' {
        $tab = Find-Element $breachTab ([System.Windows.Automation.ControlType]::TabItem)
        $tab -and $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected
    }
    $null = Wait-CheckBox "Fleet South $dot $southEndpoint $dot Pane $($southSession.id)" On
    $breachWindow = (Control @('list-ssh-groups')).windows | Where-Object window_id -eq $windowGroups.window_id
    $breachGroup = @($breachWindow.groups | Where-Object label -ceq $breachTab)
    if ($breachGroup.Count -ne 1 -or $breachWindow.groups.Count -ne 2 -or $breachGroup[0].runs.Count -ne 0) {
        throw 'Expected a single temporary group with no submitted commands beside the original group'
    }
    $affected = (Control @('get-ssh-group-roster', '--window', "$($windowGroups.window_id)",
        '--tab', "$($breachGroup[0].tab_id)")).roster
    if ($affected.scope -cne 'group' -or $affected.counts.hosts -ne 1 -or
        $affected.counts.checked_shown -ne 1 -or $affected.hosts[0].pane_id -ne $southSession.id -or
        !$affected.hosts[0].connected) {
        throw 'Expected only the original South shell in the over-limit group'
    }
    Run-Palette 'Close tab    Ctrl+Shift+W'
    $null = Wait-Until 'only the source group remains' {
        $owner = (Control @('list-ssh-groups')).windows | Where-Object window_id -eq $windowGroups.window_id
        $owner.groups.Count -eq 1 -and $owner.groups[0].tab_id -eq $tabId
    }
    Run-Palette 'SSH host group'
    $null = Wait-Until 'return to the original watch with the breach still selected' {
        (Find-Element "Watch finished $dot 2 of 4 rounds $dot Exceeded" $text) -and
            (Find-Element "Policy result $dot Exceeded" $text) -and (Find-Element 'Group hosts over limits' $button)
    }
    $afterGroup = (Control (@('get-ssh-group-roster') + $scope)).roster
    if ($afterGroup.filter.query -cne $beforeGroup.filter.query -or
        (($afterGroup.hosts | Where-Object checked).pane_id -join ',') -cne
        (($beforeGroup.hosts | Where-Object checked).pane_id -join ',') -or
        @((Control @('list')).sessions).Count -ne $sessions.Count) {
        throw 'The temporary group changed the source roster or session count'
    }
    foreach ($directory in $wireDirs) {
        if ([IO.Directory]::GetFiles($directory).Length) { throw "Grouping sent shell input to $directory" }
    }

    Select-NativeComboItem 'Health watch round' "Round 1 $dot Passed" -Close
    $null = Wait-Until 'the earlier passing verdict is still inspectable' {
        (Find-Element "Policy result $dot Passed" $text) -and !(Find-Element 'Group hosts over limits' $button)
    }
    $nativeVerdict = Join-Path $State 'native-watch-round-1.json'
    Click "Save round report$ellipsis"
    $dialog = Wait-OwnedDialog $policyCheckTitle
    $null = Wait-Until 'name the native watch verdict' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $nativeVerdict, 'ssh-group-health-check.json')
    }
    $null = Wait-Until 'save the native watch verdict' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-HealthSave 'SSH group Health check report' $nativeVerdict
    $nativeComparison = & $Cli compare-ssh-group-health-checks $nativeVerdict $secondVerdict | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $nativeComparison.hosts[0].change -cne 'regressed') {
        throw 'The selected native watch verdict is not a compatible passing report'
    }
    $watchArchive = Join-Path $State 'ssh-group-health-watch.json'
    Click "Save watch$ellipsis"
    $dialog = Wait-OwnedDialog 'Save SSH group Health watch'
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($watchArchive))
    $null = Wait-Until 'save the complete watch evidence' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-HealthSave 'SSH group Health watch' $watchArchive
    $archive = [IO.File]::ReadAllText($watchArchive) | ConvertFrom-Json
    if ($archive.kind -cne 'w11term-ssh-group-health-watch' -or $archive.watch.status -cne 'finished' -or
        $archive.watch.outcome -cne 'exceeded' -or $archive.watch.samples_requested -ne 4 -or
        $archive.watch.policy -cne 'health-policy.json' -or
        ($archive.rounds.outcome -join ',') -cne 'passed,exceeded') {
        throw 'The watch export did not include both rounds and the early breach'
    }

    Click 'Back to Health comparison'
    Click 'Clear policy'
    Click 'Attention inbox, 0 unread'
    Click "Read $dot $($roster.label) $dot $breachMessage"
    $null = Wait-Until 'the acknowledged alert still opens round two under its original policy' {
        (Find-Element "Policy result $dot Exceeded" $text) -and
            (Find-Element "Policy $dot health-policy.json" $text)
    }
    Click 'Back to Health comparison'
    Pick-HealthPolicy "Open policy$ellipsis" $policyPath
    Click "Watch Health$ellipsis"
    Click "New watch$ellipsis"
    [IO.File]::WriteAllText((Join-Path $south 'health-mode'), 'hold')
    Click 'Start watch'
    $null = Wait-Until 'the native watch has a probe in flight' {
        Test-Path -LiteralPath (Join-Path $south 'health-ready')
    }
    $held = Get-Content -LiteralPath $southTrace | Where-Object { $_ -like 'probe *' } | Select-Object -Last 1
    Click 'Cancel watch'
    $null = Wait-Until 'canceling the native watch closes its SSH probe' {
        (Get-Content -LiteralPath $southTrace) -contains ($held -replace '^probe ', 'close ')
    }
    $null = Wait-Until 'the canceled watch shows no fabricated verdict' {
        (Find-Element "Watch canceled $dot 0 of 4 rounds" $text) -and
            (Find-Element 'Attention inbox, 0 unread' $button)
    }
    $canceledArchive = Join-Path $State 'canceled-watch.json'
    Click "Save watch$ellipsis"
    $dialog = Wait-OwnedDialog 'Save SSH group Health watch'
    $null = Wait-Until 'name the canceled watch evidence' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $canceledArchive, 'ssh-group-health-watch.json')
    }
    $null = Wait-Until 'save the canceled watch evidence' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-HealthSave 'SSH group Health watch' $canceledArchive
    $canceled = [IO.File]::ReadAllText($canceledArchive) | ConvertFrom-Json
    if ($canceled.watch.status -cne 'canceled' -or $canceled.watch.outcome -cne 'inconclusive' -or
        @($canceled.rounds).Count -ne 0) {
        throw 'The canceled watch evidence did not preserve its state and empty rounds'
    }
    Click 'Attention inbox, 0 unread'
    $null = Wait-Until 'an older watch alert cannot open its replacement' {
        $old = Find-Element "Read $dot $($roster.label) (watch results unavailable) $dot $breachMessage" $button -Visible
        $old -and !$old.Current.IsEnabled
    }

    [IO.File]::WriteAllText((Join-Path $south 'health-mode'), 'sample')
    Run-Palette 'SSH host group'
    Click 'Back to Health comparison'
    Pick-HealthPolicy "Change policy$ellipsis" $inclusivePolicy
    $null = Wait-Until 'the CPU policy has been applied before starting another watch' {
        Find-Element "inclusive-policy.json $dot Inconclusive" $text
    }
    Click "Watch Health$ellipsis"
    Click "New watch$ellipsis"
    (Get-PolicyField 'Watch samples').SetValue('2')
    (Get-PolicyField 'Watch interval (seconds)').SetValue('1')
    Click 'Start watch'
    $null = Wait-Until 'an inconclusive watch creates one alert when it finishes' {
        (Find-Element "Watch finished $dot 2 of 2 rounds $dot Inconclusive" $text) -and
            (Find-Element 'Attention inbox, 1 unread' $button)
    }
    Click 'Attention inbox, 1 unread'
    Click "Unread $dot $($roster.label) $dot Health watch inconclusive $dot Round 1 $dot Fleet South $dot $southEndpoint"
    $null = Wait-Until 'the inconclusive alert opens its first incomplete round' {
        try {
            $roundPicker = Find-Element 'Health watch round' ([System.Windows.Automation.ControlType]::ComboBox) -Visible
            if (!$roundPicker) { return }
            $selected = @($roundPicker.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
            ($selected.Count -eq 1) -and ($selected[0].Current.Name -ceq "Round 1 $dot Inconclusive") -and
                (Find-Element "Policy result $dot Inconclusive" $text) -and
                (Find-Element 'Attention inbox, 0 unread' $button) -and !(Find-Element 'Group hosts over limits' $button)
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }

    [IO.File]::Move($watchBaseline, (Join-Path $State 'moved-watch-baseline.json'))
    [IO.File]::Move($policyPath, (Join-Path $State 'moved-watch-policy.json'))
    Run-Palette 'Diagnostics overview'
    Click "Open saved diagnostic$ellipsis"
    $dialog = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $dialog $watchArchive
    $null = Wait-Until 'open the watch through the generic Diagnostics picker' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the archived watch opens its final round without the original inputs' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Saved SSH group Health watch') -and
            ($labels -contains "Finished $dot 2 of 4 rounds $dot Exceeded") -and
            ($labels -contains "Policy $dot health-policy.json") -and
            ($labels -contains "Policy result $dot Exceeded") -and !(Find-Element 'Group hosts over limits' $button)
    }
    Select-NativeComboItem 'Saved Health watch round' "Round 1 $dot Passed" -Close
    $null = Wait-Until 'the saved watch can inspect an earlier passing round' {
        Find-Element "Policy result $dot Passed" $text
    }
    $openCanceled = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)",
        '--kind', 'group-health-watch', '--file', $canceledArchive)
    if ($openCanceled.kind -cne 'group-health-watch' -or $openCanceled.comparison) {
        throw 'The control pipe failed to open a single watch evidence file'
    }
    $null = Wait-Until 'the archived canceled watch retains its stop state' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains "Canceled $dot 0 of 4 rounds $dot Inconclusive") -and
            ($labels -contains 'No completed rounds')
    }

    Run-Palette 'Diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' "Compare saved diagnostics$ellipsis"
    foreach ($source in @(
        @{ Title = 'Choose baseline diagnostic'; Path = $canceledArchive },
        @{ Title = 'Choose after SSH group Health watch'; Path = $watchArchive }
    )) {
        $dialog = Wait-OwnedDialog $source.Title
        Enter-OpenDialogPath $dialog $source.Path
        $null = Wait-Until "choose $($source.Title)" { [FixtureDialog]::ClickButton($dialog, 1) }
    }
    $coverageScroll = @{ panel = $null }
    $null = Wait-Until 'the watch pair shows coverage and the first breach' {
        $labels = @(Get-NativeTextLabels)
        $pairReady = ($labels -contains 'SSH group Health watch comparison') -and
            ($labels -contains "Matching baseline SHA-256 $dot Matching limits") -and
            ($labels -contains 'Showing 1 of 1 hosts')
        if (!$pairReady) { return }
        if (($labels -contains "Before $dot No recorded rounds") -and
            (@($labels -like "*First breach in round 2*").Count -eq 1)) { return $true }
        if (!$coverageScroll.panel) {
            $count = Find-Element 'Showing 1 of 1 hosts' $text
            if ($count) { $coverageScroll.panel = Find-NativeVerticalScroll $count }
        }
        if ($coverageScroll.panel -and $coverageScroll.panel.Current.VerticalScrollPercent -lt 100) {
            $coverageScroll.panel.Scroll([System.Windows.Automation.ScrollAmount]::NoAmount,
                [System.Windows.Automation.ScrollAmount]::SmallIncrement)
        }
    }
    if ($coverageScroll.panel) { $coverageScroll.panel.SetScrollPercent(-1, 0) }
    $evidenceFilter = 'Filter watch host evidence'
    Select-NativeComboItem $evidenceFilter 'Gaps in After' -Close
    $null = Wait-Until 'a passing round followed by a breach supplies both After verdicts' {
        Find-Element 'Showing 0 of 1 hosts' $text
    }
    Select-NativeComboItem $evidenceFilter 'Gaps in Before' -Close
    $null = Wait-Until 'a watch with zero recorded rounds is a gap for the visible host' {
        (Find-Element 'Showing 1 of 1 hosts' $text) -and
            (Find-Element "Before $dot No recorded rounds" $text)
    }
    # The evidence filter can leave the inspection button above the viewport.
    Click 'Inspect Before watch' -AllowOffscreen
    $null = Wait-Until 'inspect the canceled Before watch' {
        (Find-Element "Before watch $dot canceled-watch.json" $text) -and
            (Find-Element 'No completed rounds' $text)
    }
    Click 'Back to watch comparison'
    Click 'Return to diagnostics overview'
    Click "Reopen comparison SSH group Health watches $dot canceled-watch.json $([char]0x2192) ssh-group-health-watch.json"
    $null = Wait-Until 'recent diagnostics reopens the watch pair in order' {
        @(Get-NativeTextLabels | Where-Object { $_ -like "Before $dot *Canceled*canceled-watch.json" }).Count -eq 1
    }
    $openedPair = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)",
        '--kind', 'group-health-watch', '--file', $watchArchive, '--compare-with', $wideWatch)
    if ($openedPair.kind -cne 'group-health-watch' -or !$openedPair.comparison) {
        throw 'The control pipe failed to open a watch comparison'
    }
    $null = Wait-Until 'the control pipe respects the supplied order and shows the mismatched policy' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Showing 3 of 3 hosts') -and
            ($labels -contains "Different baselines $dot Different limits") -and
            (@($labels -like "Repeat gate $dot Inconclusive*Baseline changed*").Count -eq 1) -and
            (@($labels -like "Before $dot *Finished*ssh-group-health-watch.json").Count -eq 1)
    }
    Select-NativeComboItem $evidenceFilter 'Gaps in Before' -Close
    $beforeGapHosts = @("Fleet West $dot $($cliWest.endpoint)", "Fleet East $dot $($cliEast.endpoint)")
    Wait-WatchComparisonHosts 'the gap filter finds the hosts missing from the recorded Before rounds' 3 $beforeGapHosts
    Select-NativeComboItem $evidenceFilter 'Gaps in After' -Close
    Wait-WatchComparisonHosts 'the After gap filter finds the host with an inconclusive verdict' 3 @("Fleet East $dot $($cliEast.endpoint)")
    Select-NativeComboItem $evidenceFilter 'Breaches in both watches' -Close
    $null = Wait-Until 'the breach filter keeps the host with a breach in each watch' {
        (Find-Element 'Showing 1 of 3 hosts' $text) -and
            (Find-Element "Fleet South $dot $southEndpoint" $text)
    }

    Click "Inspect Before breach in round 2 for Fleet South $dot $southEndpoint" -Scroll
    $null = Wait-Until 'the breach opens the original Before watch' {
        (Find-Element "Before watch $dot ssh-group-health-watch.json" $text) -and
            (Find-Element "Policy result $dot Exceeded" $text)
    }
    Select-NativeComboItem 'Saved Health watch round' "Round 1 $dot Passed" -Close
    $null = Wait-Until 'inspect an earlier round of the Before watch' {
        Find-Element "Policy result $dot Passed" $text
    }
    Click 'Back to watch comparison'
    $null = Wait-Until 'the comparison restores its breach filter after inspecting Before' {
        Find-Element 'Showing 1 of 3 hosts' $text
    }
    Click "Inspect After breach in round 1 for Fleet South $dot $southEndpoint" -Scroll
    $roundOrderScroll = @{ scroll = $null }
    $null = Wait-Until 'the After breach puts South above the first roster host' {
        $target = Find-Element "Show watch history for Fleet South $dot $southEndpoint" $button
        $west = Find-Element "Show watch history for Fleet West $dot $($cliWest.endpoint)" $button
        if ((Find-Element "After watch $dot full-roster-watch.json" $text) -and
            $target -and $west -and !$target.Current.IsOffscreen -and !$west.Current.IsOffscreen) {
            return $target.Current.BoundingRectangle.Top -lt $west.Current.BoundingRectangle.Top
        }
        if ($west -and $west.Current.IsOffscreen) { Move-NativeControlIntoView $west $roundOrderScroll -HalfPage }
        elseif ($target -and $target.Current.IsOffscreen) { Move-NativeControlIntoView $target $roundOrderScroll -HalfPage }
    }
    Click 'Back to watch comparison'
    $comparisonArchive = Join-Path $State 'ssh-group-health-watch-comparison.json'
    Invoke-NativeMenuAction 'Export watch comparison' "Save watch comparison$ellipsis"
    $dialog = Wait-OwnedDialog 'Save SSH group Health watch comparison'
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($comparisonArchive))
    $null = Wait-Until 'save the self-contained watch comparison' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-HealthSave 'SSH group Health watch comparison archive' $comparisonArchive
    [IO.File]::Move($watchArchive, (Join-Path $State 'moved-watch.json'))
    [IO.File]::Move($wideWatch, (Join-Path $State 'moved-full-roster-watch.json'))
    Click 'Return to diagnostics overview'
    Click "Open saved diagnostic$ellipsis"
    $dialog = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $dialog $comparisonArchive
    $null = Wait-Until 'open the comparison archive from Diagnostics' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the archive restores both original watches and all host rows' {
        $labels = @(Get-NativeTextLabels)
        $selectedFile = @($labels | Where-Object {
            $_ -like '*ssh-group-health-watch-comparison.json' -and [FixtureDialog]::SameFile($comparisonArchive, $_)
        })
        ($labels -contains 'SSH group Health watch comparison') -and
            ($selectedFile.Count -eq 1) -and
            ($labels -contains 'Showing 3 of 3 hosts') -and
            (@($labels -like "Before $dot *Finished*ssh-group-health-watch.json").Count -eq 1) -and
            (@($labels -like "After $dot *full-roster-watch.json").Count -eq 1)
    }
    $archiveReceipt = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)",
        '--kind', 'group-health-watch-comparison', '--file', $comparisonArchive)
    if ($archiveReceipt.kind -cne 'group-health-watch-comparison' -or !$archiveReceipt.comparison) {
        throw 'The control pipe failed to open a standalone watch comparison archive'
    }
    Set-WatchComparisonOption 'Show peak increases' $true
    $westPeak = "Inspect After 1 min load peak in round 1 for Fleet West $dot $($cliWest.endpoint)"
    Click $westPeak -Scroll
    $null = Wait-Until 'open the original round for the passing peak on West' {
        (Find-Element "After watch $dot full-roster-watch.json" $text) -and
            (Find-Element "Fleet West $dot $($cliWest.endpoint)" $text) -and
            (Find-Element "Policy result $dot Passed" $text)
    }
    Click "Review rollout setup$ellipsis" -Scroll
    $null = Wait-Until 'the inspected side of an archived comparison opens its embedded setup' {
        (Find-Element 'Saved SSH group Health rollout setup' $text) -and
            (Find-Element "Policy $dot wide-watch-policy.json" $text) -and
            (Find-Element "After watch $dot full-roster-watch.json" $text)
    }
    Click 'Back to saved watch'
    $null = Wait-Until 'Back restores the inspected side, original round and focused host' {
        (Find-Element "After watch $dot full-roster-watch.json" $text) -and
            (Find-Element "Fleet West $dot $($cliWest.endpoint)" $text) -and
            (Find-Element "Policy result $dot Passed" $text)
    }
    Click 'Back to watch comparison'
    $null = Wait-Until 'Back restores the peak display' { Find-Element $westPeak $button }
    Set-WatchComparisonOption 'Show peak increases' $false
    Select-NativeComboItem $evidenceFilter 'Any observed breach' -Close
    $null = Control @('focus-pane', '--pane', "$witnessPane")
    Click "Inspect After breach in round 1 for Fleet South $dot $southEndpoint" -Scroll
    $null = Wait-Until 'inspect the archived original after both watch files move' {
        (Find-Element "After watch $dot full-roster-watch.json" $text) -and
            (Find-Element "Policy result $dot Exceeded" $text)
    }
    $systemJournal = "System journal around this round for Fleet South $dot $southEndpoint"
    $kernelJournal = "Kernel journal around this round for Fleet South $dot $southEndpoint"
    $serviceJournal = "Service journal around this round for Fleet South $dot $southEndpoint"
    if ((Find-Element $systemJournal $button) -or (Find-Element $kernelJournal $button) -or
        (Find-Element $serviceJournal $button)) {
        throw 'An unrelated active SSH pane can open the saved round journal'
    }

    $originalAfter = [IO.File]::ReadAllText((Join-Path $State 'moved-full-roster-watch.json')) | ConvertFrom-Json
    $completeSecond = ([DateTimeOffset]::Parse($originalAfter.rounds[0].current.completed_at)).ToUnixTimeSeconds()
    $journalWindow = "--since=@$($completeSecond - 150) --until=@$($completeSecond + 149).999999 --system"
    $kernelWindow = "$journalWindow -- _TRANSPORT=kernel"
    $afterShortWindow = "--since=@$($completeSecond - 15) --until=@$($completeSecond + 14).999999"
    $shortKernelWindow = "$afterShortWindow --system -- _TRANSPORT=kernel"
    $journalTrace = Join-Path $south 'log-history-trace'
    [IO.File]::WriteAllText($journalTrace, '')
    [IO.File]::WriteAllText((Join-Path $south 'log-history-journal-windows'), "$journalWindow`n$shortKernelWindow`n")
    [IO.File]::WriteAllText((Join-Path $south 'log-history-journal-window-0'), "saved round system event`n")
    [IO.File]::WriteAllText((Join-Path $south 'log-history-journal-window-1'), "saved round kernel event`n")
    [IO.File]::WriteAllText((Join-Path $south 'log-history-mode'), 'journal-windows')
    $null = Control @('focus-pane', '--pane', "$($southSession.id)")
    Click $systemJournal -Scroll
    $null = Wait-Until 'the journal reads the selected round window' {
        (Read-DisplayedHealthLog $window) -like '*saved round system event*'
    }
    $null = Control @('send-text', '--pane', "$($southSession.id)", '--no-paste', 'journal-shell-still-active')
    $null = Control @('wait-for-text', '--pane', "$($southSession.id)", '--timeout', '3', 'journal-shell-still-active')
    Click 'Back to watch round'
    $null = Wait-Until 'Back restores the original round and host' {
        (Find-Element "After watch $dot full-roster-watch.json" $text) -and
            (Find-Element "Fleet South $dot $southEndpoint" $text) -and
            (Find-Element "Policy result $dot Exceeded" $text) -and
            (Find-Element $kernelJournal $button)
    }
    Select-NativeComboItem 'Saved round journal window' '30 seconds' -Close
    Click $kernelJournal -Scroll
    $null = Wait-Until 'the alternate journal reads kernel records for the same window' {
        (Read-DisplayedHealthLog $window) -like '*saved round kernel event*'
    }
    $requests = @(Get-Content -LiteralPath $journalTrace)
    if ($requests.Count -ne 2 -or !$requests[0].EndsWith(" $journalWindow") -or
        !$requests[1].EndsWith(" $shortKernelWindow")) {
        throw "Expected exactly the two reviewed historical journal queries: $requests"
    }
    $null = Control @('focus-pane', '--pane', "$witnessPane")
    $null = Wait-Until 'switching away returns to the watch without a journal action for Witness' {
        (Find-Element "After watch $dot full-roster-watch.json" $text) -and
            !(Find-Element $systemJournal $button) -and !(Find-Element $kernelJournal $button) -and
            !(Find-Element $serviceJournal $button)
    }

    $roundUnit = 'retired@watch.service'
    $roundServiceWindow = $journalWindow -replace ' --system$', " --unit='$roundUnit'"
    $roundWarningWindow = "$roundServiceWindow --priority=warning"
    [IO.File]::AppendAllText((Join-Path $south 'log-history-journal-windows'), "$roundServiceWindow`n$roundWarningWindow`n")
    [IO.File]::WriteAllText((Join-Path $south 'log-history-journal-window-2'), "saved service info`n")
    [IO.File]::WriteAllText((Join-Path $south 'log-history-journal-window-3'), "saved service warning`n")
    $scanPrefix = 'LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --system --no-pager --quiet --reverse --output=json --output-fields=_SYSTEMD_UNIT,UNIT,OBJECT_SYSTEMD_UNIT,COREDUMP_UNIT,_PID,_UID,MESSAGE_ID --lines=2049'
    $scanTrace = Join-Path $south 'journal-services-trace'
    $roundScanCommand = "$scanPrefix $($journalWindow -replace ' --system$')"
    [IO.File]::WriteAllText($scanTrace, '')
    [IO.File]::WriteAllLines((Join-Path $south 'journal-services-command'), [string[]]@($roundScanCommand))
    [IO.File]::WriteAllLines((Join-Path $south 'journal-services-output-0'),
        [string[]]@('{"_SYSTEMD_UNIT":"retired@watch.service"}', '{"_SYSTEMD_UNIT":"other-watch.service"}'))

    $singleJournalPane = 'Saved round journal SSH pane'
    $savedSouthPane = "Fleet South $dot pane $($southSession.id)"
    Select-NativeComboItem $singleJournalPane $savedSouthPane -Close
    if (((Control @('list')).sessions | Where-Object active).id -ne $witnessPane -or
        @(Get-Content -LiteralPath $scanTrace).Count -ne 0 -or @(Get-Content -LiteralPath $journalTrace).Count -ne 2) {
        throw 'Selecting the single-round journal pane moved focus or sent an unsolicited query'
    }
    Select-NativeComboItem 'Saved round journal window' '5 minutes' -Close
    Click $serviceJournal -Scroll
    $null = Wait-Until 'the round lists services that appeared in its journal' {
        (Find-Element "Journal for $roundUnit" $button) -and
            (Find-Element 'Journal for other-watch.service' $button)
    }
    $serviceFilter = Wait-Until 'the historical services are searchable' { Find-Element 'Filter systemd services' $edit }
    $serviceFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('retired')
    $null = Wait-Until 'filtering keeps the selected historical unit' {
        (Find-Element "Journal for $roundUnit" $button) -and !(Find-Element 'Journal for other-watch.service' $button)
    }
    if (@(Get-Content -LiteralPath $journalTrace).Count -ne 2) {
        throw 'Opening the service list unexpectedly started a journal capture'
    }
    Click "Journal for $roundUnit" -Scroll
    $null = Wait-Until 'the historical service journal reads the same round window' {
        (Read-DisplayedHealthLog $window) -like '*saved service info*' -and
            (((Control @('list')).sessions | Where-Object active).id -eq $witnessPane)
    }
    $null = Control @('focus-pane', '--pane', "$westPane")
    Select-NativeComboItem 'Journal severity' 'Warnings and above' -Close
    $null = Wait-Until 'severity filters the historical service journal in place' {
        (Read-DisplayedHealthLog $window) -like '*saved service warning*' -and
            (((Control @('list')).sessions | Where-Object active).id -eq $westPane)
    }
    $requests = @(Get-Content -LiteralPath $journalTrace)
    $roundScans = @(Get-Content -LiteralPath $scanTrace)
    if ($roundScans.Count -ne 1 -or !$roundScans[0].EndsWith(" $roundScanCommand") -or
        $requests.Count -ne 4 -or !$requests[2].EndsWith(" $roundServiceWindow") -or
        !$requests[3].EndsWith(" $roundWarningWindow")) {
        throw "Expected one bounded discovery and the two exact service journal queries: $roundScans / $requests"
    }
    Click 'Back to services'
    $null = Wait-Until 'Back keeps the historical services filter' {
        (Find-Element "Journal for $roundUnit" $button) -and !(Find-Element 'Journal for other-watch.service' $button)
    }
    Click 'Back to watch round'
    $null = Wait-Until 'Back restores the inspected round and host' {
        $picker = Find-Element $singleJournalPane ([System.Windows.Automation.ControlType]::ComboBox)
        $selection = [System.Windows.Automation.SelectionPattern]::Pattern
        (Find-Element "After watch $dot full-roster-watch.json" $text) -and
            (Find-Element "Fleet South $dot $southEndpoint" $text) -and
            (Find-Element "Policy result $dot Exceeded" $text) -and
            (Find-Element $serviceJournal $button) -and $picker -and
            $picker.GetCurrentPattern($selection).Current.GetSelection()[0].Current.Name -ceq $savedSouthPane
    }
    $null = Control @('focus-pane', '--pane', "$witnessPane")
    Click 'Back to watch comparison'
    Click "Compare watch history for Fleet South $dot $southEndpoint" -Scroll
    $null = Wait-Until 'the paired host history opens from the independent archive' {
        Find-Element 'Watch host history comparison' $text
    }
    $compareJournals = 'Compare watch journals'
    $journalSource = 'Watch journal source'
    $journalSeverity = 'Watch journal severity'
    $journalPane = 'Watch journal SSH pane'
    $southJournalPane = "Fleet South $dot pane $($southSession.id)"
    if (Find-Element $compareJournals $button) {
        throw 'An unrelated active SSH pane can start a paired watch journal comparison'
    }
    $null = Control @('focus-pane', '--pane', "$($southSession.id)")
    $null = Wait-Until 'the matching active SSH pane remains the default' {
        Find-Element $compareJournals $button
    }
    $null = Control @('focus-pane', '--pane', "$witnessPane")
    $null = Wait-Until 'the default follows focus until a source is explicitly chosen' {
        !(Find-Element $compareJournals $button)
    }
    $queriesBeforePanePick = @(Get-Content -LiteralPath $journalTrace).Count
    Select-NativeComboItem $journalPane $southJournalPane -Close
    $null = Wait-Until 'the selected background SSH pane enables the paired journal comparison' {
        (Find-Element $compareJournals $button) -and
            (((Control @('list')).sessions | Where-Object active).id -eq $witnessPane)
    }
    if (@(Get-Content -LiteralPath $journalTrace).Count -ne $queriesBeforePanePick) {
        throw 'Selecting a background pane started a journal query before Compare'
    }
    Select-NativeComboItem 'Compared watch history round' 'Round 2' -Close
    $null = Wait-Until 'an unpaired selection has no journal comparison action' {
        (Find-Element "After $dot Round 2 was not recorded" $text) -and
            !(Find-Element $compareJournals $button)
    }
    Select-NativeComboItem 'Watch history alignment' 'Elapsed time' -Close
    Select-NativeComboItem 'Compared watch history time' '0 s' -Close

    $originalBefore = [IO.File]::ReadAllText((Join-Path $State 'moved-watch.json')) | ConvertFrom-Json
    $beforeSecond = ([DateTimeOffset]::Parse($originalBefore.rounds[0].current.completed_at)).ToUnixTimeSeconds()
    $beforeJournal = "--since=@$($beforeSecond - 150) --until=@$($beforeSecond + 149).999999 --system"
    $beforeShortWindow = "--since=@$($beforeSecond - 15) --until=@$($beforeSecond + 14).999999"
    $overlapNotice = 'The journal windows overlap and may contain the same entries.'
    $identicalNotice = 'Both rounds have the same journal window.'
    $windowGap = [Math]::Abs($completeSecond - $beforeSecond)
    $null = Wait-Until 'the journal comparison discloses overlap between its default windows' {
        if ($windowGap -eq 0) { Find-Element $identicalNotice $text }
        elseif ($windowGap -lt 300) { Find-Element $overlapNotice $text }
        else { !(Find-Element $overlapNotice $text) -and !(Find-Element $identicalNotice $text) }
    }
    $unitName = 'worker@demo.service'
    $serviceRestriction = " --unit='$unitName' --priority=warning"
    $pairedWindows = @(
        $beforeJournal, $journalWindow, "$beforeJournal -- _TRANSPORT=kernel", $kernelWindow,
        "$beforeShortWindow$serviceRestriction", "$afterShortWindow$serviceRestriction"
    )
    [IO.File]::WriteAllLines((Join-Path $south 'log-history-journal-windows'), [string[]]$pairedWindows)
    [IO.File]::WriteAllText($journalTrace, '')
    $scopeResults = @(
        'Before watch system event', 'After watch system event', 'Before watch kernel event', 'After watch kernel event',
        'Before watch service warning', 'After watch service warning'
    )
    for ($i = 0; $i -lt $scopeResults.Length; $i++) {
        [IO.File]::WriteAllText((Join-Path $south "log-history-journal-window-$i"), "$($scopeResults[$i])`n")
    }
    $logSummary = "1 new $dot 1 missing $dot 0 frequency changes $dot 0 unchanged"
    Click $compareJournals -Scroll
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    $null = Wait-Until 'the paired system journals open both dated snapshots' {
        (Find-Element $logSummary $text) -and
            (Find-Element $scopeResults[0] $text) -and (Find-Element $scopeResults[1] $text)
    }
    $journalArchive = Join-Path $State 'watch-round-journals.w11log'
    Save-WatchJournalComparison $journalArchive
    Click 'Back to watch host history'
    $null = Wait-Until 'Back restores the elapsed-time selection and both rounds' {
        (Find-Element 'Compared watch history time') -and
            (Find-Element "Journal windows $dot Before round 1 $dot After round 1" $text)
    }
    Select-NativeComboItem $journalSource 'Kernel journal' -Close
    Click $compareJournals -Scroll
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    $null = Wait-Until 'the same selection compares both kernel journals' {
        (Find-Element $logSummary $text) -and
            (Find-Element $scopeResults[2] $text) -and (Find-Element $scopeResults[3] $text)
    }
    Click 'Back to watch host history'
    Select-NativeComboItem $journalSource 'Service journal' -Close
    Select-NativeComboItem $journalSeverity 'Warnings and above' -Close
    $pairedWindowPicker = 'Compared watch journal window'
    Select-NativeComboItem $pairedWindowPicker '30 seconds' -Close
    $unitField = Wait-Until 'choose an exact systemd service' { Find-Element 'Watch journal service unit' $edit }
    $unitField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('worker*.service')
    $null = Wait-Until 'a service wildcard cannot start a watch journal comparison' {
        $compare = Find-Element $compareJournals $button
        $compare -and !$compare.Current.IsEnabled -and
            (Find-Element 'Enter an exact systemd service instance.' $text)
    }
    if (@(Get-Content -LiteralPath $journalTrace).Count -ne 4) {
        throw 'Editing the service and severity unexpectedly started a journal query'
    }
    $scanCommands = @("$scanPrefix $beforeShortWindow", "$scanPrefix $afterShortWindow")
    [IO.File]::WriteAllText($scanTrace, '')
    [IO.File]::WriteAllLines((Join-Path $south 'journal-services-command'), [string[]]$scanCommands)
    $beforeRecords = @('{"_SYSTEMD_UNIT":"watch-before.service"}', '{"_SYSTEMD_UNIT":"worker@demo.service"}') +
        (@('{"_SYSTEMD_UNIT":"worker@demo.service"}') * 2046) + '{"_SYSTEMD_UNIT":"hidden-after-cap.service"}'
    [IO.File]::WriteAllLines((Join-Path $south 'journal-services-output-0'), [string[]]$beforeRecords)
    [IO.File]::WriteAllLines((Join-Path $south 'journal-services-output-1'),
        [string[]]@('{"_SYSTEMD_UNIT":"watch-after.service"}', '{"_SYSTEMD_UNIT":"worker@demo.service"}'))

    $unitField = Wait-Until 'the service unit is editable before discovery' { Find-Element 'Watch journal service unit' $edit }
    $unitField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('')
    Click 'Find services in watch windows' -Scroll
    $null = Wait-Until 'discovery explains the scan cap on the Before window' {
        Find-Element "Before $dot Newest 2048 journal entries scanned" $text
    }
    Select-WatchJournalService "watch-before.service $dot Seen in Before"
    $null = Wait-Until 'the Before-only suggestion fills the service field' {
        $unit = Find-Element 'Watch journal service unit' $edit
        $unit -and $unit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'watch-before.service'
    }
    $unitField = Wait-Until 'clear the Before-only suggestion' { Find-Element 'Watch journal service unit' $edit }
    $unitField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('')
    Select-WatchJournalService "watch-after.service $dot Seen in After"
    $null = Wait-Until 'the After-only suggestion fills the service field' {
        $unit = Find-Element 'Watch journal service unit' $edit
        $unit -and $unit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'watch-after.service'
    }
    $unitField = Wait-Until 'the service unit is editable' { Find-Element 'Watch journal service unit' $edit }
    $unitField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('worker')
    Select-WatchJournalService "$unitName $dot Seen in both"
    $null = Wait-Until 'selecting the shared service fills the exact instance' {
        $unit = Find-Element 'Watch journal service unit' $edit
        $unit -and $unit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $unitName
    }
    $seenScans = @(Get-Content -LiteralPath $scanTrace)
    if ($seenScans.Count -ne 2 -or !$seenScans[0].EndsWith(" $($scanCommands[0])") -or
        !$seenScans[1].EndsWith(" $($scanCommands[1])") -or
        @(Get-Content -LiteralPath $journalTrace).Count -ne 4) {
        throw "Expected two exact discovery reads and no additional journal captures: $seenScans"
    }
    Select-NativeComboItem $pairedWindowPicker '5 minutes' -Close
    $null = Wait-Until 'changing window length retires suggestions from the previous scope' {
        !(Find-Element 'Services found in watch windows' ([System.Windows.Automation.ControlType]::ComboBox)) -and
            !(Find-Element "Before $dot Newest 2048 journal entries scanned" $text)
    }
    Select-NativeComboItem $pairedWindowPicker '30 seconds' -Close
    Click $compareJournals -Scroll
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    $null = Wait-Until 'the paired service journals include only the selected warning windows' {
        (Find-Element $logSummary $text) -and
            (Find-Element $scopeResults[4] $text) -and (Find-Element $scopeResults[5] $text) -and
            @(Get-NativeTextLabels | Where-Object { $_ -ceq "Journal severity $dot Warnings and above" }).Count -eq 2
    }
    $serviceArchive = Join-Path $State 'watch-round-service-journals.w11log'
    Save-WatchJournalComparison $serviceArchive
    $pairedPortable = Join-Path $State 'paired-capture-with-source-watches.w11log'
    $movedComparison = Join-Path $State 'comparison-moved-after-journal-capture.json'
    [IO.File]::Move($comparisonArchive, $movedComparison)
    try {
        Save-WatchJournalComparison $pairedPortable -SourceWatches
    } finally {
        [IO.File]::Move($movedComparison, $comparisonArchive)
    }
    $serviceReport = & $Cli compare-ssh-logs $serviceArchive --category all | ConvertFrom-Json
    $scopeBefore = $serviceReport.metadata.before
    $scopeAfter = $serviceReport.metadata.after
    if ($LASTEXITCODE -ne 0 -or $scopeBefore.journal_minimum_severity -cne 'warning' -or
        $scopeAfter.journal_minimum_severity -cne 'warning' -or
        $scopeBefore.source -cne "Systemd journal for $unitName" -or
        $scopeAfter.source -cne "Systemd journal for $unitName") {
        throw "The service archive lost the exact service or warning cutoff: $($serviceReport.metadata | ConvertTo-Json -Compress -Depth 5)"
    }
    $beforeWatchHash = Get-WatchFingerprint (Join-Path $State 'moved-watch.json')
    $afterWatchHash = Get-WatchFingerprint (Join-Path $State 'moved-full-roster-watch.json')
    if ($scopeBefore.watch_round.watch_name -cne [IO.Path]::GetFileName($watchArchive) -or
        $scopeAfter.watch_round.watch_name -cne [IO.Path]::GetFileName($wideWatch) -or
        $scopeBefore.watch_round.watch_sha256 -cne $beforeWatchHash -or
        $scopeAfter.watch_round.watch_sha256 -cne $afterWatchHash -or
        $scopeBefore.watch_round.round -ne 1 -or $scopeAfter.watch_round.round -ne 1 -or
        ([DateTimeOffset]::Parse($scopeBefore.watch_round.completed_at)).ToUnixTimeSeconds() -ne $beforeSecond -or
        ([DateTimeOffset]::Parse($scopeAfter.watch_round.completed_at)).ToUnixTimeSeconds() -ne $completeSecond) {
        throw 'A journal captured from paired watch evidence lost the provenance of one of its sources'
    }
    $portablePair = & $Cli verify-ssh-watch-journals $pairedPortable | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$portablePair.verified -or !$portablePair.before.watch_attached -or
        !$portablePair.after.watch_attached -or
        $portablePair.before.watch_round.watch_sha256 -cne $beforeWatchHash -or
        $portablePair.after.watch_round.watch_sha256 -cne $afterWatchHash) {
        throw 'Saving with source watches did not use the captured paired evidence'
    }
    if (((Control @('list')).sessions | Where-Object active).id -ne $witnessPane) {
        throw 'Finding services and comparing journals on a background pane moved focus'
    }
    $requests = @(Get-Content -LiteralPath $journalTrace)
    if ($requests.Count -ne $pairedWindows.Length) {
        throw "Expected exactly six watch comparison journal queries: $requests"
    }
    for ($i = 0; $i -lt $requests.Length; $i++) {
        if (!$requests[$i].EndsWith(" $($pairedWindows[$i])")) {
            throw "Watch journal query $i used the wrong side, time, or scope: $($requests[$i])"
        }
    }
    $archivedComparison = & $Cli compare-ssh-logs $journalArchive --category all | Out-String
    if ($LASTEXITCODE -ne 0 -or !$archivedComparison.Contains('Before watch round 1 journal.txt') -or
        !$archivedComparison.Contains('After watch round 1 journal.txt') -or
        !$archivedComparison.Contains($scopeResults[0]) -or !$archivedComparison.Contains($scopeResults[1])) {
        throw "The portable journal comparison lost its source rounds or messages: $archivedComparison"
    }
    Click 'Back to watch host history'
    $null = Wait-Until 'Back retains the source, severity, and exact unit in host history' {
        $source = Find-Element $journalSource ([System.Windows.Automation.ControlType]::ComboBox)
        $severity = Find-Element $journalSeverity ([System.Windows.Automation.ControlType]::ComboBox)
        $windowPicker = Find-Element $pairedWindowPicker ([System.Windows.Automation.ControlType]::ComboBox)
        $panePicker = Find-Element $journalPane ([System.Windows.Automation.ControlType]::ComboBox)
        $unit = Find-Element 'Watch journal service unit' $edit
        $selection = [System.Windows.Automation.SelectionPattern]::Pattern
        $value = [System.Windows.Automation.ValuePattern]::Pattern
        $source -and $severity -and $windowPicker -and $panePicker -and $unit -and
            $source.GetCurrentPattern($selection).Current.GetSelection()[0].Current.Name -ceq 'Service journal' -and
            $severity.GetCurrentPattern($selection).Current.GetSelection()[0].Current.Name -ceq 'Warnings and above' -and
            $windowPicker.GetCurrentPattern($selection).Current.GetSelection()[0].Current.Name -ceq '30 seconds' -and
            $panePicker.GetCurrentPattern($selection).Current.GetSelection()[0].Current.Name -ceq $southJournalPane -and
            $unit.GetCurrentPattern($value).Current.Value -ceq $unitName
    }
    Click 'Back to watch comparison'
    $null = Control @('focus-pane', '--pane', "$witnessPane")
    $beforeTwoSecond = ([DateTimeOffset]::Parse($originalBefore.rounds[1].current.completed_at)).ToUnixTimeSeconds()
    $beforeTwoService = "--since=@$($beforeTwoSecond - 3) --until=@$($beforeTwoSecond + 3).999999$serviceRestriction"
    $afterOneService = "--since=@$($completeSecond - 3) --until=@$($completeSecond + 3).999999$serviceRestriction"
    $cliWatchLogs = Join-Path $State 'cli-watch-round-journals.w11log'
    $watchArgs = @('--pid', "$($app.Id)", 'compare-ssh-watch-journals', '--watch-comparison', $comparisonArchive,
        '--before-round', '2', '--window', '7s', '--service', $unitName, '--severity', 'warning',
        '--include-source-watches', '--output-file', $cliWatchLogs)
    $southArgs = @('--pane', "$($southSession.id)", '--connection-generation', "$($southSession.connection_generation)")
    [IO.File]::WriteAllText($journalTrace, '')
    $wrongHost = & $Cli @watchArgs --pane "$witnessPane" --after-round 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $wrongHost.ok -or $wrongHost.error -notlike '*selected SSH endpoint uniquely*') {
        throw "The CLI did not refuse an endpoint missing from the watch rounds: $($wrongHost.error)"
    }
    $missingRound = & $Cli @watchArgs @southArgs --after-round 99 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $missingRound.ok -or $missingRound.error -notlike '*After round 99 was not recorded*' -or
        (Test-Path -LiteralPath $cliWatchLogs) -or @(Get-Content -LiteralPath $journalTrace).Count -ne 0) {
        throw "The CLI did not refuse an unrecorded round before running journal commands: $($missingRound.error)"
    }
    [IO.File]::WriteAllLines((Join-Path $south 'log-history-journal-windows'), [string[]]@($beforeTwoService))
    [IO.File]::WriteAllText((Join-Path $south 'log-history-journal-window-0'), "Before round 2 warning`n")
    $refusedAfter = & $Cli @watchArgs @southArgs --after-round 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $refusedAfter.ok -or $refusedAfter.error -notlike '*Capturing the After watch round journal*' -or
        (Test-Path -LiteralPath $cliWatchLogs)) {
        throw "The CLI left a bundle after the second journal failed: $($refusedAfter.error)"
    }

    [IO.File]::WriteAllText($journalTrace, '')
    [IO.File]::WriteAllLines((Join-Path $south 'log-history-journal-windows'), [string[]]@($beforeTwoService, $afterOneService))
    [IO.File]::WriteAllText((Join-Path $south 'log-history-journal-window-1'), "After round 1 warning`n")
    $cliCapture = & $Cli @watchArgs @southArgs --after-round 1 | ConvertFrom-Json
    $requests = @(Get-Content -LiteralPath $journalTrace)
    if ($LASTEXITCODE -ne 0 -or !$cliCapture.ok -or !$cliCapture.result.source_watches_attached -or
        $cliCapture.result.pane -ne $southSession.id -or
        $cliCapture.result.connection_generation -ne $southSession.connection_generation -or
        $cliCapture.result.endpoint -cne $southEndpoint -or $cliCapture.result.before_round -ne 2 -or
        $cliCapture.result.after_round -ne 1 -or $cliCapture.result.window_seconds -ne 7 -or
        $cliCapture.result.overlapping_windows -ne ([Math]::Abs($completeSecond - $beforeTwoSecond) -lt 7) -or
        $cliCapture.result.before_range.from -ne ($beforeTwoSecond - 3) -or
        $cliCapture.result.after_range.before -ne ($completeSecond + 4) -or $cliCapture.result.severity -cne 'warning' -or
        ![FixtureDialog]::SameFile($cliCapture.result.path, $cliWatchLogs) -or
        $requests.Count -ne 2 -or !$requests[0].EndsWith(" $beforeTwoService") -or !$requests[1].EndsWith(" $afterOneService")) {
        throw "The CLI did not capture the two exact watch rounds: $($cliCapture | ConvertTo-Json -Compress -Depth 5) / $requests"
    }
    $offline = & $Cli compare-ssh-logs $cliWatchLogs --category all | Out-String
    if ($LASTEXITCODE -ne 0 -or !$offline.Contains('Before watch round 2 journal.txt') -or
        !$offline.Contains('After watch round 1 journal.txt') -or !$offline.Contains('Before round 2 warning') -or
        !$offline.Contains('After round 1 warning') -or
        ((Control @('list')).sessions | Where-Object active).id -ne $witnessPane -or
        !(Find-Element 'SSH group Health watch comparison' $text)) {
        throw 'The CLI bundle lost its contents or changed the active pane or Diagnostics view'
    }
    $verifiedCapture = & $Cli verify-ssh-watch-journals $cliWatchLogs | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$verifiedCapture.verified -or
        $verifiedCapture.before.watch_round.watch_sha256 -cne $beforeWatchHash -or
        $verifiedCapture.after.watch_round.watch_sha256 -cne $afterWatchHash -or
        $verifiedCapture.before.watch_round.round -ne 2 -or $verifiedCapture.after.watch_round.round -ne 1) {
        throw 'The scripted comparison did not attach both verified watch sources'
    }
    $pairedCaptureDir = Join-Path $State 'unpacked-cli-watch-rounds'
    $pairedCapture = & $Cli unpack-ssh-logs $cliWatchLogs --output-dir $pairedCaptureDir | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$pairedCapture.ok -or
        $pairedCapture.result.before.watch_path -cne $pairedCapture.result.after.watch_path -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($pairedCapture.result.before.watch_path)) -cne
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($comparisonArchive))) {
        throw 'The scripted capture did not preserve the original paired watch file byte for byte'
    }
    $timerName = 'cache-refresh.timer'
    $timerSource = "Systemd journal for $timerName"
    $timerRestriction = " --system --unit='$timerName' --priority=warning"
    $beforeTimer = "--since=@$($beforeTwoSecond - 3) --until=@$($beforeTwoSecond + 3).999999$timerRestriction"
    $afterTimer = "--since=@$($completeSecond - 3) --until=@$($completeSecond + 3).999999$timerRestriction"
    $timerWindows = Join-Path $south 'log-history-journal-windows'
    $savedWindows = [IO.File]::ReadAllText($timerWindows)
    $savedTrace = [IO.File]::ReadAllText($journalTrace)
    try {
        [IO.File]::WriteAllLines($timerWindows, [string[]]@($beforeTimer, $afterTimer))
        [IO.File]::WriteAllText($journalTrace, '')
        $timerLogs = Join-Path $State 'watch timer journal.w11log'
        $timerArgs = @('compare-ssh-watch-journals', '--watch-comparison', $comparisonArchive,
            '--before-round', '2', '--after-round', '1', '--window', '7s', '--timer', $timerName,
            '--severity', 'warning', '--include-source-watches', '--output-file', $timerLogs)
        $timerCapture = Control ($timerArgs + $southArgs)
        $timerRequests = [IO.File]::ReadAllLines($journalTrace)
        $timerReport = & $Cli compare-ssh-logs $timerLogs --category all | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or $timerCapture.source.kind -cne 'timer' -or
            $timerCapture.source.unit -cne $timerName -or !$timerCapture.source_watches_attached -or
            $timerReport.metadata.before.source -cne $timerSource -or $timerReport.metadata.after.source -cne $timerSource -or
            $timerReport.metadata.before.journal_minimum_severity -cne 'warning' -or
            $timerReport.metadata.after.journal_minimum_severity -cne 'warning' -or
            $timerRequests.Count -ne 2 -or !$timerRequests[0].EndsWith(" $beforeTimer") -or
            !$timerRequests[1].EndsWith(" $afterTimer") -or
            ((Control @('list')).sessions | Where-Object active).id -ne $witnessPane) {
            throw 'The timer watch capture lost its exact selector, time windows, or focus'
        }
    } finally {
        [IO.File]::WriteAllText($timerWindows, $savedWindows)
        [IO.File]::WriteAllText($journalTrace, $savedTrace)
    }
    Select-NativeComboItem $evidenceFilter 'Gaps in Before' -Close
    Select-NativeComboItem 'Sort watch comparison hosts' 'Most After gaps' -Close
    $hostSearch = Wait-Until 'the archived comparison host search is available' {
        Find-Element 'Find watch comparison hosts' ([System.Windows.Automation.ControlType]::Edit)
    }
    $hostSearch.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Fleet')
    Wait-WatchComparisonHosts 'the archive shows the two hosts with gaps in Before' 3 $beforeGapHosts
    $shownMarkdown = Join-Path $State 'ssh-group-health-watch-shown-hosts.md'
    Invoke-NativeMenuAction 'Export watch comparison' "Export shown hosts as Markdown$ellipsis"
    $dialog = Wait-OwnedDialog 'Export shown SSH group Health watch hosts as Markdown'
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($shownMarkdown))
    $null = Wait-Until 'export the archived shortlist' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-HealthSave 'Shown SSH group Health watch hosts Markdown' $shownMarkdown
    $shownText = [IO.File]::ReadAllText($shownMarkdown)
    $shownHeadings = @($shownText -split '\r?\n' | Where-Object { $_ -like '## *' })
    if ($shownHeadings.Count -ne 2 -or $shownHeadings[0] -notlike "*Fleet East $dot $($cliEast.endpoint)*" -or
        $shownHeadings[1] -notlike "*Fleet West $dot $($cliWest.endpoint)*" -or
        !$shownText.Contains("Shown hosts $dot 2 of 3") -or
        !$shownText.Contains("Host evidence $dot Gaps in Before") -or
        !$shownText.Contains("Host order $dot Most After gaps") -or
        !$shownText.Contains("Host search $dot Fleet") -or
        !$shownText.Contains("Before source $dot ssh-group-health-watch.json") -or
        !$shownText.Contains("After source $dot full-roster-watch.json") -or
        !$shownText.Contains("Repeat gate scope $dot Full comparison")) {
        throw "The shown-host report lost the selected row or its scope and provenance:`n$shownText"
    }
    $cliShownMarkdown = Join-Path $State 'cli-watch-shown-hosts.md'
    $null = & $Cli compare-ssh-group-health-watches $comparisonArchive --host-query 'Fleet' `
        --host-evidence before-gap --sort after-gaps --format markdown --output-file $cliShownMarkdown
    if ($LASTEXITCODE -ne 0 -or [IO.File]::ReadAllText($cliShownMarkdown) -cne $shownText) {
        throw 'The CLI and Windows shown-host exports differ for the same saved comparison and filters'
    }
    $comparisonMarkdown = Join-Path $State 'ssh-group-health-watch-comparison.md'
    Invoke-NativeMenuAction 'Export watch comparison' "Export full comparison as Markdown$ellipsis"
    $dialog = Wait-OwnedDialog 'Export SSH group Health watch comparison as Markdown'
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($comparisonMarkdown))
    $null = Wait-Until 'export Markdown from the archived pair' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-HealthSave 'SSH group Health watch comparison Markdown' $comparisonMarkdown
    $markdownText = [IO.File]::ReadAllText($comparisonMarkdown)
    if (!$markdownText.Contains('First breach in round 2') -or !$markdownText.Contains('Different baselines') -or
        !$markdownText.Contains("After peak $dot 1 min load") -or
        @($markdownText -split '\r?\n' | Where-Object { $_ -like '## *' }).Count -ne 3) {
        throw 'Markdown from the archived pair did not retain the breach, peaks, and baseline provenance'
    }

    $wideOriginal = Join-Path $State 'moved-full-roster-watch.json'
    $null = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)",
        '--kind', 'group-health-watch', '--file', $wideOriginal, '--compare-with', $recoveredWatch)
    $null = Wait-Until 'the compatible comparison shows both watch sources' {
        (Find-Element 'Showing 3 of 3 hosts' $text) -and
            @(Get-NativeTextLabels | Where-Object { $_ -like "After $dot *recovered-roster-watch.json" }).Count -eq 1
    }
    Select-NativeComboItem $evidenceFilter 'Recovered' -Close
    $null = Wait-Until 'only South recovered despite the incomplete verdicts on East' {
        (Find-Element 'Showing 1 of 3 hosts' $text) -and
            (Find-Element "Regression gate $dot Inconclusive $dot Verified pairs 1 $dot Regressions 0 $dot Unresolved 2" $text) -and
            (Find-Element "Fleet South $dot $southEndpoint" $text) -and
            (Find-Element "Recovered $dot Before Exceeded $dot After Passed" $text)
    }
    Click 'Swap Before and After watches'
    $null = Wait-Until 'swapping the watches removes South from the recovery filter' {
        Find-Element 'Showing 0 of 3 hosts' $text
    }
    Select-NativeComboItem $evidenceFilter 'Regressed' -Close
    $null = Wait-Until 'the same host is now a regression in the swapped comparison' {
        (Find-Element 'Showing 1 of 3 hosts' $text) -and
            (Find-Element "Regression gate $dot Inconclusive" $text) -and
            (Find-Element "Repeat gate $dot Inconclusive $dot After contains rounds at or before the end of Before" $text) -and
            (Find-Element "Fleet South $dot $southEndpoint" $text) -and
            (Find-Element "Regressed $dot Before Passed $dot After Exceeded" $text)
    }

    $tracesBeforePreview = @($trace, $eastTrace, $southTrace) |
        ForEach-Object { [IO.File]::ReadAllText($_) }
    Click 'Return to diagnostics overview'
    Click "Open saved diagnostic$ellipsis"
    $dialog = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $dialog $cliSetupPath
    $null = Wait-Until 'open the rollout setup through the generic Diagnostics picker' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'show the setup baseline, captured rows, and embedded policy' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains 'Saved SSH group Health rollout setup') -and
            ($labels -contains "Baseline $dot Saved before rollout $dot $baselineTime $dot 2 of 3 hosts sampled") -and
            ($labels -contains "Policy $dot retained-rollout-policy.json") -and
            ($labels -contains "Limits $dot 1 min load 0.100") -and
            (@($labels -like "Former Fleet East $dot test@*").Count -eq 1) -and
            (@($labels -like '*The server rejected the SSH exec request for SSH Health*').Count -ge 1)
    }
    $openSetup = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)",
        '--kind', 'group-health-rollout-setup', '--file', $cliSetupPath)
    if ($openSetup.kind -cne 'group-health-rollout-setup' -or $openSetup.comparison) {
        throw 'The control pipe did not open the setup as an individual diagnostic'
    }
    $null = Wait-Until 'the opened setup is listed in saved diagnostics' {
        $list = & $Cli list-saved-diagnostics --kind group-health-rollout-setup --path-contains 'CLI rollout setup.json' |
            ConvertFrom-Json
        $list.ok -and $list.result.entries.Count -eq 1 -and
            [FixtureDialog]::SameFile($cliSetupPath, $list.result.entries[0].paths[0])
    }
    $tracesAfterPreview = @($trace, $eastTrace, $southTrace) |
        ForEach-Object { [IO.File]::ReadAllText($_) }
    if (Compare-Object $tracesBeforePreview $tracesAfterPreview -SyncWindow 0) {
        throw 'Opening the rollout setup in Diagnostics changed the SSH probe traces'
    }

    $null = Control @('focus-pane', '--pane', "$witnessPane")
    $singleWatch = Join-Path $State 'moved-watch.json'
    $null = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)", '--kind', 'group-health-watch',
        '--file', $singleWatch)
    $sameBeforeWindow = "$beforeShortWindow$serviceRestriction"
    $sameAfterBounds = "--since=@$($beforeTwoSecond - 15) --until=@$($beforeTwoSecond + 14).999999"
    $sameAfterWindow = "$sameAfterBounds$serviceRestriction"
    $sameScans = @("$scanPrefix $beforeShortWindow", "$scanPrefix $sameAfterBounds")
    [IO.File]::WriteAllText($scanTrace, '')
    [IO.File]::WriteAllLines((Join-Path $south 'journal-services-command'), [string[]]$sameScans)
    foreach ($index in 0, 1) {
        [IO.File]::WriteAllText((Join-Path $south "journal-services-output-$index"),
            ((@{ _SYSTEMD_UNIT = $unitName } | ConvertTo-Json -Compress) + "`n"))
    }
    [IO.File]::WriteAllText($journalTrace, '')
    [IO.File]::WriteAllLines((Join-Path $south 'log-history-journal-windows'),
        [string[]]@($sameBeforeWindow, $sameAfterWindow))
    [IO.File]::WriteAllText((Join-Path $south 'log-history-journal-window-0'), "same watch Before warning`n")
    [IO.File]::WriteAllText((Join-Path $south 'log-history-journal-window-1'), "same watch After warning`n")
    Select-NativeComboItem $singleJournalPane $savedSouthPane -Close
    Select-NativeComboItem 'Saved round journal window' '30 seconds' -Close
    Set-NativeExpansion 'Compare journals' $true
    $null = Wait-Until 'the saved watch compares its current round with the previous one' {
        $earlier = Find-Element 'Before watch journal' ([System.Windows.Automation.ControlType]::ComboBox)
        $selection = [System.Windows.Automation.SelectionPattern]::Pattern
        (Find-Element "After $dot Round 2" $text) -and $earlier -and
            $earlier.GetCurrentPattern($selection).Current.GetSelection()[0].Current.Name -ceq 'Round 1'
    }
    Select-NativeComboItem 'Round comparison journal source' 'Service journal' -Close
    Select-NativeComboItem 'Round comparison journal severity' 'Warnings and above' -Close
    Click 'Find services in watch windows' -Scroll
    Select-WatchJournalService "$unitName $dot Seen in both"
    $null = Wait-Until 'the shared service fills the same-watch comparison' {
        $unit = Find-Element 'Round comparison journal service unit' $edit
        $unit -and $unit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $unitName
    }
    $requests = @(Get-Content -LiteralPath $scanTrace)
    if ($requests.Count -ne 2 -or !$requests[0].EndsWith(" $($sameScans[0])") -or
        !$requests[1].EndsWith(" $($sameScans[1])") -or @(Get-Content -LiteralPath $journalTrace).Count -ne 0) {
        throw "Discovery must scan both selected windows without capturing the journal: $requests"
    }
    Click 'Compare round journals' -Scroll
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    $null = Wait-Until 'the GUI compares two journal windows from the same watch' {
        (Find-Element 'same watch Before warning' $text) -and (Find-Element 'same watch After warning' $text) -and
            (((Control @('list')).sessions | Where-Object active).id -eq $witnessPane)
    }
    $sameGui = Join-Path $State 'same-watch-gui.w11log'
    Save-WatchJournalComparison $sameGui
    $singlePortable = Join-Path $State 'single-capture-with-source-watch.w11log'
    Click 'Swap Before and After logs'
    $null = Wait-Until 'the captured second round is now Before' {
        Find-Element "Before $dot After watch round 2 journal.txt" $text
    }
    Save-WatchJournalComparison $singlePortable -SourceWatches
    $portableSingle = & $Cli verify-ssh-watch-journals $singlePortable | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$portableSingle.verified -or
        $portableSingle.before.watch_round.round -ne 2 -or $portableSingle.after.watch_round.round -ne 1) {
        throw 'Saving with the shared source watch did not preserve the selected journal order'
    }
    Click 'Back to watch round'
    $null = Wait-Until 'Back restores the saved round and its same-watch comparison scope' {
        (Find-Element 'Saved SSH group Health watch' $text) -and
            (Find-Element "After $dot Round 2" $text) -and (Find-Element 'Compare round journals' $button)
    }
    $sameCli = Join-Path $State 'same-watch-cli.w11log'
    $singleArgs = @('--watch', $singleWatch, '--before-round', '1', '--after-round', '2', '--window', '30s',
        '--service', $unitName, '--severity', 'warning', '--include-source-watches', '--output-file', $sameCli)
    $same = & $Cli --pid $app.Id compare-ssh-watch-journals @southArgs @singleArgs | ConvertFrom-Json
    $sameRequests = @(Get-Content -LiteralPath $journalTrace)
    if ($LASTEXITCODE -ne 0 -or !$same.ok -or !$same.result.source_watches_attached -or
        $same.result.before_round -ne 1 -or $same.result.after_round -ne 2 -or
        $same.result.before_range.from -ne ($beforeSecond - 15) -or $same.result.after_range.before -ne ($beforeTwoSecond + 15) -or
        $sameRequests.Count -ne 4 -or !$sameRequests[0].EndsWith(" $sameBeforeWindow") -or
        !$sameRequests[1].EndsWith(" $sameAfterWindow") -or !$sameRequests[2].EndsWith(" $sameBeforeWindow") -or
        !$sameRequests[3].EndsWith(" $sameAfterWindow")) {
        throw "The GUI and CLI used different same-watch journal scopes: $($same.error) / $sameRequests"
    }
    $verifiedSingleCapture = & $Cli verify-ssh-watch-journals $sameCli | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$verifiedSingleCapture.verified -or
        $verifiedSingleCapture.before.watch_round.watch_sha256 -cne $beforeWatchHash -or
        $verifiedSingleCapture.after.watch_round.watch_sha256 -cne $beforeWatchHash -or
        $verifiedSingleCapture.before.watch_round.round -ne 1 -or $verifiedSingleCapture.after.watch_round.round -ne 2) {
        throw 'The scripted comparison could not verify both rounds from its attached watch'
    }
    foreach ($archive in $sameGui, $sameCli) {
        $offline = & $Cli compare-ssh-logs $archive --category all | Out-String
        if ($LASTEXITCODE -ne 0 -or !$offline.Contains('Before watch round 1 journal.txt') -or
            !$offline.Contains('After watch round 2 journal.txt') -or !$offline.Contains('same watch Before warning') -or
            !$offline.Contains('same watch After warning')) {
            throw "The portable same-watch comparison did not preserve both round labels and messages: $archive"
        }
        $metadata = ($offline | ConvertFrom-Json).metadata
        if ($metadata.before.watch_round.watch_name -cne 'moved-watch.json' -or
            $metadata.after.watch_round.watch_name -cne 'moved-watch.json' -or
            $metadata.before.watch_round.watch_sha256 -cne $beforeWatchHash -or
            $metadata.after.watch_round.watch_sha256 -cne $beforeWatchHash -or
            $metadata.before.watch_round.round -ne 1 -or $metadata.after.watch_round.round -ne 2) {
            throw "The portable comparison lost the original watch fingerprint: $archive"
        }
    }
    $swappedWatchLogs = Join-Path $State 'reversed-same-watch.w11log'
    $null = & $Cli compare-ssh-logs $sameGui --archive --swap --output-file $swappedWatchLogs
    if ($LASTEXITCODE -ne 0) { throw 'Could not swap the portable watch logs' }
    $watchLogFiles = Join-Path $State 'unpacked-watch-journals'
    $unpacked = & $Cli unpack-ssh-logs $swappedWatchLogs --output-dir $watchLogFiles | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$unpacked.ok -or
        $unpacked.result.before.watch_path -or $unpacked.result.after.watch_path) {
        throw 'The regular archive should unpack without source watch attachments'
    }
    $reopened = & $Cli compare-ssh-logs $unpacked.result.before.path $unpacked.result.after.path --category all |
        ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $reopened.metadata.before.watch_round.round -ne 2 -or
        $reopened.metadata.after.watch_round.round -ne 1 -or
        $reopened.metadata.before.watch_round.watch_sha256 -cne $beforeWatchHash -or
        $reopened.metadata.after.watch_round.watch_sha256 -cne $beforeWatchHash) {
        throw 'Watch provenance must travel with each swapped and unpacked snapshot'
    }
    $verified = & $Cli verify-ssh-watch-journals $serviceArchive --watch $comparisonArchive | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$verified.verified -or !$verified.before.verified -or !$verified.after.verified -or
        $verified.before.watch_round.watch_sha256 -cne $beforeWatchHash -or
        $verified.after.watch_round.watch_sha256 -cne $afterWatchHash -or
        $verified.before.ssh_endpoint -cne $scopeBefore.ssh_endpoint -or
        $verified.after.ssh_endpoint -cne $scopeAfter.ssh_endpoint) {
        throw 'The paired watch evidence did not verify both captured journal sources'
    }
    $verifyPaths = @($unpacked.result.before.path, $unpacked.result.after.path, '--watch', $singleWatch)
    $verifiedSwapped = & $Cli verify-ssh-watch-journals @verifyPaths | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$verifiedSwapped.verified -or
        $verifiedSwapped.before.watch_round.round -ne 2 -or $verifiedSwapped.after.watch_round.round -ne 1) {
        throw 'Verification did not follow the saved order of the unpacked snapshots'
    }
    $verificationReport = Join-Path $State 'watch-journal-verification.json'
    $verifyMismatch = @($sameCli, '--before-watch', $singleWatch, '--after-watch',
        (Join-Path $State 'moved-full-roster-watch.json'), '--output-file', $verificationReport)
    $verificationReceipt = & $Cli verify-ssh-watch-journals @verifyMismatch | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or !$verificationReceipt.ok -or $verificationReceipt.result.path -ne $verificationReport) {
        throw 'A mismatched watch did not return exit 1 with a receipt for the report'
    }
    $mismatch = Get-Content -LiteralPath $verificationReport -Raw | ConvertFrom-Json
    if ($mismatch.verified -or !$mismatch.before.verified -or $mismatch.after.verified -or
        $mismatch.after.error -notlike '*source watch SHA-256*') {
        throw 'Verification did not distinguish the matching and mismatched sources'
    }
    $sharedEvidence = Join-Path $State 'shared-watch-evidence.w11log'
    $packed = & $Cli pack-ssh-watch-journals $sameGui --watch $singleWatch --output-file $sharedEvidence |
        ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $packed.result.path -ne $sharedEvidence) {
        throw 'Could not attach one source watch for both journal captures'
    }
    $sharedDestination = Join-Path $State 'unpacked-shared-watch-evidence'
    $sharedFiles = & $Cli unpack-ssh-logs $sharedEvidence --output-dir $sharedDestination | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$sharedFiles.ok -or
        $sharedFiles.result.before.watch_path -cne $sharedFiles.result.after.watch_path -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($sharedFiles.result.before.watch_path)) -cne
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($singleWatch))) {
        throw 'The attached shared watch was not recovered once with the original bytes'
    }
    $separateEvidence = Join-Path $State 'separate-watch-evidence.w11log'
    $originalAfterWatch = Join-Path $State 'moved-full-roster-watch.json'
    $packSources = @($serviceArchive, '--before-watch', $singleWatch,
        '--after-watch', $originalAfterWatch, '--output-file', $separateEvidence)
    $packed = & $Cli pack-ssh-watch-journals @packSources | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$packed.ok) { throw 'Could not attach separate watch sources' }
    $swappedEvidence = Join-Path $State 'swapped-watch-evidence.w11log'
    $null = & $Cli compare-ssh-logs $separateEvidence --archive --swap --group-regex '[0-9]+' --output-file $swappedEvidence
    if ($LASTEXITCODE -ne 0) { throw 'Could not repack the attached watches in the new order' }
    $verifiedAttached = & $Cli verify-ssh-watch-journals $swappedEvidence | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$verifiedAttached.verified -or !$verifiedAttached.before.watch_attached -or
        !$verifiedAttached.after.watch_attached -or $verifiedAttached.before.watch_path -ne $swappedEvidence -or
        $verifiedAttached.before.watch_round.watch_sha256 -cne $afterWatchHash -or
        $verifiedAttached.after.watch_round.watch_sha256 -cne $beforeWatchHash) {
        throw 'Offline verification did not keep the attached evidence with each swapped capture'
    }
    $invalidEvidence = Join-Path $State 'invalid-watch-evidence.w11log'
    $tampered = [IO.File]::ReadAllBytes($swappedEvidence)
    $tampered[-1] = [byte][char]'x'
    [IO.File]::WriteAllBytes($invalidEvidence, $tampered)
    $verifiedInvalid = & $Cli verify-ssh-watch-journals $invalidEvidence | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $verifiedInvalid.verified -or !$verifiedInvalid.before.verified -or
        $verifiedInvalid.after.verified -or !$verifiedInvalid.after.error) {
        throw 'The verifier did not identify the unreadable After attachment'
    }
    $null = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)", '--kind', 'health-log-comparison',
        '--file', $sameGui)
    $null = Wait-Until 'the offline comparison shows each source watch and completion' {
        $labels = @(Get-NativeTextLabels)
        @($labels -like "Watch moved-watch.json $dot Round 1 $dot Completed *").Count -eq 1 -and
            @($labels -like "Watch moved-watch.json $dot Round 2 $dot Completed *").Count -eq 1
    }
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    Click 'Swap Before and After logs'
    $null = Wait-Until 'the second journal is now displayed on the Before side' {
        Find-Element "Before $dot After watch round 2 journal.txt" $text
    }
    Open-WatchSourceFromLog 'Before' (Join-Path $State 'moved-full-roster-watch.json')
    $null = Wait-Until 'a different watch is rejected without leaving the comparison' {
        (Find-Element "The selected file does not match this journal's source watch SHA-256" $text) -and
            (Find-Element "Before $dot After watch round 2 journal.txt" $text)
    }
    Open-WatchSourceFromLog 'Before' $singleWatch
    $selection = [System.Windows.Automation.SelectionPattern]::Pattern
    $combo = [System.Windows.Automation.ControlType]::ComboBox
    $null = Wait-Until 'the moved watch opens on the selected log source round and host' {
        $round = Find-Element 'Saved Health watch round' $combo
        if ($round) {
            $selected = @($round.GetCurrentPattern($selection).Current.GetSelection())
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq "Round 2 $dot Exceeded" -and
                (Find-Element "Fleet South $dot $southEndpoint" $text) -and
                (Find-Element 'Back to SSH log comparison' $button)
        }
    }
    Click 'Back to SSH log comparison'
    $null = Wait-Until 'Back restores the comparison orientation and selected category' {
        $categories = Find-Element 'Log change category' $combo
        if ($categories) {
            $selected = @($categories.GetCurrentPattern($selection).Current.GetSelection())
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq 'All changes' -and
                (Find-Element "Before $dot After watch round 2 journal.txt" $text)
        }
    }
    Open-WatchSourceFromLog 'After' $comparisonArchive
    $null = Wait-Until 'the matching embedded watch opens on its own first round' {
        $round = Find-Element 'Saved Health watch round' $combo
        if ($round) {
            $selected = @($round.GetCurrentPattern($selection).Current.GetSelection())
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq "Round 1 $dot Passed" -and
                (Find-Element "Fleet South $dot $southEndpoint" $text) -and
                (Find-Element 'Back to SSH log comparison' $button)
        }
    }
    Click 'Back to SSH log comparison'
    $null = Wait-Until 'walking back to the comparison kept terminal focus' {
        (Find-Element "Before $dot After watch round 2 journal.txt" $text) -and
            (((Control @('list')).sessions | Where-Object active).id -eq $witnessPane)
    }
    $null = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)", '--kind', 'health-log-comparison',
        '--file', $singlePortable)
    $null = Wait-Until 'the portable comparison opened with attached watches' {
        (Find-Element "Before $dot After watch round 2 journal.txt" $text) -and
            (Find-Element 'Open Before source watch' $button)
    }
    Click 'Open Before source watch' -Scroll
    $null = Wait-Until 'the attached watch opens at the recorded round without a picker' {
        $round = Find-Element 'Saved Health watch round' $combo
        if ($round) {
            $selected = @($round.GetCurrentPattern($selection).Current.GetSelection())
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq "Round 2 $dot Exceeded" -and
                (Find-Element "Fleet South $dot $southEndpoint" $text) -and
                (Find-Element 'Back to SSH log comparison' $button)
        }
    }
    Click 'Back to SSH log comparison'
    $null = Wait-Until 'Back restores the archived journal display with attachments' {
        Find-Element "Before $dot After watch round 2 journal.txt" $text
    }
    if (@(Get-Content -LiteralPath $journalTrace).Count -ne 4) {
        throw 'Opening the archived journals or source watches started new SSH journal queries'
    }

    $null = Control @('open-diagnostic', '--window', "$($windowGroups.window_id)", '--kind', 'group-health-watch',
        '--file', (Join-Path $State 'moved-full-roster-watch.json'))
    $peerWatch = Join-Path $State 'moved-full-roster-watch.json'
    $peerRound = @($originalAfter.rounds).Count
    $peerSecond = ([DateTimeOffset]::Parse($originalAfter.rounds[-1].current.completed_at)).ToUnixTimeSeconds()
    $peerBounds = "--since=@$($peerSecond - 15) --until=@$($peerSecond + 14).999999"
    $peerWindow = "$peerBounds$serviceRestriction"
    $peerScan = "$scanPrefix $peerBounds"
    $westSession = (Control @('list')).sessions | Where-Object id -eq $westPane
    $westRoot = [IO.File]::ReadAllText((Join-Path $State 'Fleet West'))
    $westEndpoint = $cliWest.endpoint
    $peerTraces = @((Join-Path $westRoot 'log-history-trace'), $journalTrace)
    $peerScanTraces = @((Join-Path $westRoot 'journal-services-trace'), $scanTrace)
    foreach ($side in @(
        @{ Root = $westRoot; Message = 'healthy West peer warning'; OwnUnit = 'west-only.service' },
        @{ Root = $south; Message = 'changed South host warning'; OwnUnit = 'south-only.service' }
    )) {
        [IO.File]::WriteAllText((Join-Path $side.Root 'log-history-trace'), '')
        [IO.File]::WriteAllText((Join-Path $side.Root 'log-history-mode'), 'journal-windows')
        [IO.File]::WriteAllText((Join-Path $side.Root 'log-history-journal-windows'), "$peerWindow`n")
        [IO.File]::WriteAllText((Join-Path $side.Root 'log-history-journal-window-0'), "$($side.Message)`n")
        [IO.File]::WriteAllText((Join-Path $side.Root 'journal-services-trace'), '')
        [IO.File]::WriteAllText((Join-Path $side.Root 'journal-services-command'), "$peerScan`n")
        $records = @($unitName, $side.OwnUnit) | ForEach-Object { @{ _SYSTEMD_UNIT = $_ } | ConvertTo-Json -Compress }
        [IO.File]::WriteAllLines((Join-Path $side.Root 'journal-services-output-0'), [string[]]$records)
    }
    Select-NativeComboItem $singleJournalPane $savedSouthPane -Close
    Select-NativeComboItem 'Saved round journal window' '30 seconds' -Close
    Set-NativeExpansion 'Compare journals' $true
    $null = Wait-Until 'the first round requires an explicit Before peer' {
        $action = Find-Element 'Compare round journals' $button
        $action -and !$action.Current.IsEnabled
    }
    $beforePeer = "Round $peerRound $dot $westEndpoint $dot pane $westPane"
    Select-NativeComboItem 'Before watch journal' $beforePeer -Close
    Select-NativeComboItem 'Round comparison journal source' 'Service journal' -Close
    Select-NativeComboItem 'Round comparison journal severity' 'Warnings and above' -Close
    Click 'Find services in watch windows' -Scroll
    Select-WatchJournalService "west-only.service $dot Seen in Before"
    Select-NativeComboItem 'Saved round journal window' '5 minutes' -Close
    $null = Wait-Until 'peer discovery results are retired when the window changes' {
        !(Find-Element 'Services found in watch windows' ([System.Windows.Automation.ControlType]::ComboBox))
    }
    Select-NativeComboItem 'Saved round journal window' '30 seconds' -Close
    $unitField = Wait-Until 'the peer comparison has an editable service' {
        Find-Element 'Round comparison journal service unit' $edit
    }
    $unitField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('')
    Click 'Find services in watch windows' -Scroll
    foreach ($result in @(
        @{ Unit = 'south-only.service'; Side = 'Seen in After' },
        @{ Unit = $unitName; Side = 'Seen in both' }
    )) {
        Select-WatchJournalService "$($result.Unit) $dot $($result.Side)"
        $unitField = Wait-Until "the peer comparison selects $($result.Unit)" {
            $unit = Find-Element 'Round comparison journal service unit' $edit
            if ($unit -and $unit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $result.Unit) {
                $unit
            }
        }
        if ($result.Unit -cne $unitName) {
            $unitField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('')
        }
    }
    foreach ($path in $peerScanTraces) {
        $queries = @(Get-Content -LiteralPath $path)
        if ($queries.Count -ne 2 -or @($queries | Where-Object { $_.EndsWith(" $peerScan") }).Count -ne 2) {
            throw "Both discoveries must query the reviewed peer and round: $queries"
        }
    }
    $peerCli = Join-Path $State 'peer-watch-cli.w11log'
    $peerFlags = @('--watch', $peerWatch, '--before-round', "$peerRound", '--after-round', "$peerRound",
        '--window', '30s', '--service', $unitName, '--severity', 'warning', '--output-file', $peerCli, '--pane', "$westPane",
        '--connection-generation', "$($westSession.connection_generation)")
    $unmatched = & $Cli --pid $app.Id compare-ssh-watch-journals @peerFlags --after-pane "$witnessPane" | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $unmatched.ok -or $unmatched.error -notlike '*After round*uniquely*' -or
        (Test-Path -LiteralPath $peerCli) -or @(Get-Content -LiteralPath $peerTraces).Count -ne 0) {
        throw 'An After pane outside the saved round started a comparison or left an archive'
    }
    Click 'Compare round journals' -Scroll
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    $null = Wait-Until 'the round comparison keeps both authenticated hosts and terminal focus' {
        (Find-Element "SSH $westEndpoint" $text) -and (Find-Element "SSH $southEndpoint" $text) -and
            (Find-Element 'healthy West peer warning' $text) -and (Find-Element 'changed South host warning' $text) -and
            (((Control @('list')).sessions | Where-Object active).id -eq $witnessPane)
    }
    $peerGui = Join-Path $State 'peer-watch-gui.w11log'
    Save-WatchJournalComparison $peerGui
    Click 'Back to watch round'
    $null = Wait-Until 'Back restores the selected peer' {
        $before = Find-Element 'Before watch journal' ([System.Windows.Automation.ControlType]::ComboBox)
        $selection = [System.Windows.Automation.SelectionPattern]::Pattern
        $before -and $before.GetCurrentPattern($selection).Current.GetSelection()[0].Current.Name -ceq $beforePeer
    }
    $peer = & $Cli --pid $app.Id compare-ssh-watch-journals @peerFlags --after-pane "$($southSession.id)" `
        --after-connection-generation "$($southSession.connection_generation)" | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$peer.ok -or $peer.result.source_watches_attached -ne $false -or
        $peer.result.endpoint -cne $westEndpoint -or
        $peer.result.after_endpoint -cne $southEndpoint -or $peer.result.after_pane -ne $southSession.id -or
        $peer.result.after_connection_generation -ne $southSession.connection_generation -or
        $peer.result.before_range.from -ne ($peerSecond - 15) -or $peer.result.after_range.before -ne ($peerSecond + 15)) {
        throw "The CLI did not use the reviewed two-host scope: $($peer.error)"
    }
    foreach ($peerTrace in $peerTraces) {
        $queries = @(Get-Content -LiteralPath $peerTrace)
        if ($queries.Count -ne 2 -or @($queries | Where-Object { $_.EndsWith(" $peerWindow") }).Count -ne 2) {
            throw "The GUI and CLI must send one identical journal query to each selected host: $queries"
        }
    }
    foreach ($archive in $peerGui, $peerCli) {
        $offline = & $Cli compare-ssh-logs $archive --category all | Out-String
        if ($LASTEXITCODE -ne 0 -or !$offline.Contains("Before watch round $peerRound journal.txt") -or
            !$offline.Contains("After watch round $peerRound journal.txt") -or !$offline.Contains($westEndpoint) -or
            !$offline.Contains($southEndpoint) -or !$offline.Contains('healthy West peer warning') -or
            !$offline.Contains('changed South host warning')) {
            throw "The bundle lost a host, round or journal message: $archive"
        }
    }
    [IO.File]::WriteAllText($journalTrace, '')
    [IO.File]::WriteAllLines((Join-Path $south 'log-history-journal-windows'), [string[]]@($journalWindow))
    [IO.File]::WriteAllText((Join-Path $south 'log-history-journal-window-0'), "bound to Fleet South`n")
    Select-NativeComboItem $singleJournalPane $savedSouthPane -Close
    Select-NativeComboItem 'Saved round journal window' '5 minutes' -Close
    Click $systemJournal -Scroll
    $null = Wait-Until 'the single-round journal is open on its background source' {
        (Read-DisplayedHealthLog $window) -like '*bound to Fleet South*'
    }
    $null = Control @('close-pane', '--pane', "$($southSession.id)")
    $null = Wait-Until 'closing the bound pane returns to the saved round without choosing another host' {
        (Find-Element 'Saved SSH group Health watch' $text) -and
            !(Find-Element 'Back to watch round' $button) -and
            !(Find-Element $systemJournal $button) -and
            (((Control @('list')).sessions | Where-Object active).id -eq $witnessPane)
    }

    Close-FixtureApp $app
    $profileFile = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
    $southProfile = $profileFile.profiles.'Fleet South'
    $profileFile.profiles.PSObject.Properties.Remove('Fleet South')
    $profileFile.profiles | Add-Member -NotePropertyName 'East alternate profile' -NotePropertyValue $profileFile.profiles.'Fleet East'
    [IO.File]::WriteAllText($profiles, ($profileFile | ConvertTo-Json -Depth 12))
    $restart = @('--profiles', ('"' + $profiles + '"'), '--open-group-health-rollout-setup',
        ('"' + $cliSetupPath + '"'), '--cols','110','--rows','32')
    $app = Start-Process -FilePath $Gui -ArgumentList $restart -WindowStyle Hidden -PassThru `
        -RedirectStandardError (Join-Path $State 'reopened-setup-gui.log')
    $window = Wait-InputWindow
    $null = Wait-Until 'restarted control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $sessionCount = @((Control @('list')).sessions).Count
    Click "Open new SSH group$ellipsis" -Scroll
    $profilePicker = "SSH profile for $($endpoints['Fleet East'])"
    $openNewGroup = 'Open group with setup'
    $null = Wait-Until 'review reports missing and ambiguous local profiles and disables launch' {
        $launchButton = Find-Element $openNewGroup $button
        $launchButton -and !$launchButton.Current.IsEnabled -and
            (Find-Element "$southEndpoint $dot No matching local SSH profile" $text) -and
            (Find-Element $profilePicker ([System.Windows.Automation.ControlType]::ComboBox))
    }
    $profileFile.profiles | Add-Member -NotePropertyName 'Fleet South' -NotePropertyValue $southProfile
    $restoredCatalog = $profileFile | ConvertTo-Json -Depth 12
    [IO.File]::WriteAllText($profiles, $restoredCatalog)
    Click 'Refresh local profiles'
    $null = Wait-Until 'refresh finds the restored profile while launch still requires the East choice' {
        $launchButton = Find-Element $openNewGroup $button
        $launchButton -and !$launchButton.Current.IsEnabled -and
            (Find-Element "$southEndpoint $dot Fleet South" $text)
    }
    Select-NativeComboItem $profilePicker 'East alternate profile' -Close
    $profileFile.profiles.'East alternate profile' |
        Add-Member -NotePropertyName connect_timeout_seconds -NotePropertyValue 12 -Force
    [IO.File]::WriteAllText($profiles, ($profileFile | ConvertTo-Json -Depth 12))
    Click $openNewGroup
    $null = Wait-Until 'the launch rejects a matching profile whose options changed after review' {
        Find-Element 'Matching SSH profiles changed. Refresh the review before opening the group.' $text
    }
    if (@((Control @('list')).sessions).Count -ne $sessionCount -or
        @((Control @('list-ssh-groups')).windows | ForEach-Object groups).Count -ne 0) {
        throw 'The review or stale launch opened a group or SSH session'
    }
    [IO.File]::WriteAllText($profiles, $restoredCatalog)
    Click 'Refresh local profiles'
    Select-NativeComboItem $profilePicker 'East alternate profile' -Close
    Click $openNewGroup
    $newWindow = Wait-Until 'the reviewed setup opens a single new SSH group' {
        (Control @('list-ssh-groups')).windows | Where-Object { $_.groups.Count -eq 1 }
    }
    $newScope = @('--window', "$($newWindow.window_id)", '--tab', "$($newWindow.groups[0].tab_id)")
    $newHosts = @((Control (@('get-ssh-group-roster') + $newScope)).roster.hosts)
    if ($newHosts.Count -ne 3 -or @($newHosts | Where-Object { $_.checked -and $_.shown }).Count -ne 3 -or
        (($newHosts.profile | Sort-Object) -join ',') -cne 'East alternate profile,Fleet South,Fleet West') {
        throw 'The reopened group does not contain exactly the reviewed local profiles'
    }
    foreach ($entry in $newHosts) {
        $null = Control @('wait-ssh-connected','--pane',"$($entry.pane_id)",'--timeout','15')
    }
    $null = Wait-Until 'the fresh group retains the original rollout baseline and policy' {
        (Find-Element $restoredLabel $text) -and (Find-Element $rolloutPolicyLabel $text)
    }
    $tracesAfterLaunch = @($trace, $eastTrace, $southTrace) |
        ForEach-Object { [IO.File]::ReadAllText($_) }
    # The old app can close tool channels while it exits. Compare new probe requests.
    for ($i = 0; $i -lt $tracesBeforePreview.Count; $i++) {
        $before = $tracesBeforePreview[$i] -split '\r?\n' | Where-Object { $_ -like 'probe *' }
        $after = $tracesAfterLaunch[$i] -split '\r?\n' | Where-Object { $_ -like 'probe *' }
        if (($before -join "`n") -cne ($after -join "`n")) {
            throw 'The reviewed setup unexpectedly started a Health probe'
        }
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)`nWest Health trace: $((Get-Content -LiteralPath $trace) -join ' | ')`nSouth Health trace: $((Get-Content -LiteralPath $southTrace) -join ' | ')`nUI: $((Get-NativeTextLabels) -join ' | ')"
} finally {
    [IO.File]::WriteAllText($release, '')
    Close-FixtureApp $app
}
