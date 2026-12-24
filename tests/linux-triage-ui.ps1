[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
. (Join-Path $PSScriptRoot 'support/sidebar-divider.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'triage-columns.txt'

$combo = [System.Windows.Automation.ControlType]::ComboBox
$expandPattern = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$selectPattern = [System.Windows.Automation.SelectionItemPattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$report = Join-Path $State 'captured.json'
$afterReport = Join-Path $State 'after triage.json'
$comparisonReport = Join-Path $State 'saved triage comparison.txt'
$command = [IO.File]::ReadAllText((Join-Path $State 'triage-command-path'))
$streamLimit = 'Triage limit per stream'

function Assert-TriageColumnResize {
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $original = $root.Current.BoundingRectangle.Width / $scale
    foreach ($width in 1010, 665, 1010) {
        Resize-SidebarFixture $width
        $search = @{ scroll = $null }
        $null = Wait-Until "vmstat field and explanation occupy separate cells at $width DIPs" {
            $wide = $width -gt 665
            if ([bool](Find-Element 'Meaning') -ne $wide) { return }
            $label = Find-Element 'Running or ready tasks'
            Move-NativeControlIntoView $label $search -HalfPage
            if (!$label -or $label.Current.IsOffscreen) { return }
            $field = Find-Element "r${dot}Before 3${dot}After 3${dot}Change 0" -Visible
            if (!$field) { return }
            $a = $field.Current.BoundingRectangle
            $b = $label.Current.BoundingRectangle
            if ($wide) {
                $b.Left -ge $a.Right -and [Math]::Abs($a.Top - $b.Top) -le 2
            } else {
                $b.Top -ge $a.Bottom - 1 -and $b.Width -gt 2 * $a.Width
            }
        }
    }
    Resize-SidebarFixture $original
}

function Wait-TriageLimit([int]$KiB) {
    $total = 2 * 10 * $KiB
    $null = Wait-Until "review allows $KiB KiB for each stream of each check" {
        $picker = Find-Element $streamLimit $combo
        $picker -and $picker.Current.IsEnabled -and
            (Find-Element 'Per check, separately for stdout and stderr') -and
            (Find-Element "60-second deadline${dot}up to $total KiB across 10 checks")
    }
}

function Test-ReviewReturn([int]$KiB, [switch]$Repeat) {
    $label = "Return to triage review source pane $remote"
    $action = if ($Repeat) { 'Run and compare' } else { 'Run triage' }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Invoke-Button (Wait-Until 'inactive triage review can return but cannot change limits or run' {
        $run = Find-Element $action $button
        $picker = Find-Element $streamLimit $combo
        if ($run -and !$run.Current.IsEnabled -and $picker -and !$picker.Current.IsEnabled) {
            Find-Element $label
        }
    })
    Wait-Focus $remote
    Wait-TriageLimit $KiB
    $null = Wait-Until 'return restores the reviewed plan and its original baseline' {
        $run = Find-Element $action $button
        $run -and $run.Current.IsEnabled -and !(Find-Element $label) -and
            (!$Repeat -or ((Find-Element "Before${dot}captured.json") -and (Find-Element 'Cancel repeat' $button)))
    }
    if ($Repeat) {
        if ([IO.File]::ReadAllText($command) -cne 'waiting for repeat approval') { throw 'Returning to review started the repeat' }
    } elseif ([IO.File]::Exists($command)) {
        throw 'Returning to review started triage'
    }
}

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Show-KernelCheck {
    $null = Wait-Until 'kernel log permission result' {
        if (Find-Element 'Operation not permitted') { return $true }
        $samples = Find-Element 'Triage samples' $combo
        if (!$samples) { return }
        try {
            $popup = $samples.GetCurrentPattern($expandPattern)
            if ($popup.Current.ExpandCollapseState -eq [System.Windows.Automation.ExpandCollapseState]::Collapsed) {
                $samples.SetFocus()
                $popup.Expand()
            } else {
                $choice = Find-Element "dmesg${dot}Permission denied" ([System.Windows.Automation.ControlType]::ListItem)
                if ($choice) { $choice.GetCurrentPattern($selectPattern).Select() }
            }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            # Reacquire the popup when WinUI replaces its automation elements.
        }
    }
    $null = Wait-Until 'sample status and original command shown' {
        (Find-Element "Permission denied${dot}Exit 1") -and (Find-Element 'dmesg -T | tail -n 50')
    }
}

function Show-CpuEvidence {
    $null = Wait-Until 'aligned findings include values and source lines' {
        (Find-Element 'Finding') -and (Find-Element 'Value') -and (Find-Element 'Source') -and
        (Find-Element '52% user + system') -and (Find-Element "vmstat${dot}line 3") -and
        (Find-Element "uptime${dot}line 1")
    }
    Click 'Show evidence for Peak CPU busy'
    $null = Wait-Until 'finding opens the exact live vmstat row' {
        (Find-Element "Selected finding${dot}Peak CPU busy") -and
        (Find-Element 'CPU busy = us (user) + sy (system)') -and
        (Find-Element "Evidence${dot}vmstat output line 3") -and (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 40 12 46 1 1')
    }
}

function Select-TriageChange([string]$Name) {
    $change = Wait-Until "triage change '$Name'" {
        Find-Element $Name ([System.Windows.Automation.ControlType]::ListItem)
    }
    $change.GetCurrentPattern($selectPattern).Select()
}

function Select-TriageView([string]$Name, [string]$ExpectedList) {
    $null = Wait-Until "triage comparison view '$Name'" {
        if (Find-Element $ExpectedList) { return $true }
        $scope = Find-Element 'Triage comparison view' $combo
        if (!$scope) { return }
        try {
            $popup = $scope.GetCurrentPattern($expandPattern)
            if ($popup.Current.ExpandCollapseState -eq [System.Windows.Automation.ExpandCollapseState]::Collapsed) {
                $scope.SetFocus()
                $popup.Expand()
            } else {
                $choice = Find-Element $Name ([System.Windows.Automation.ControlType]::ListItem)
                if ($choice) { $choice.GetCurrentPattern($selectPattern).Select() }
            }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            # Reacquire elements after the comparison view replaces its rows.
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $local = ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'Linux performance triage'
    Wait-TriageLimit 256
    $null = Select-NativeComboItem $streamLimit '16 KiB' -Close
    Wait-TriageLimit 16
    $null = Select-NativeComboItem $streamLimit '64 KiB' -Close
    Wait-TriageLimit 64
    Click 'Review selected SSH pane'
    Wait-TriageLimit 256
    if ([IO.File]::Exists($command)) { throw 'Review opened an exec channel before confirmation' }
    Test-ReviewReturn 256
    Click 'Run triage'
    $null = Wait-Until 'remote probes started' { [IO.File]::Exists($command) }
    $null = Wait-Until 'finished probes appear while the final report is pending' {
        $picker = Find-Element $streamLimit $combo
        $picker -and !$picker.Current.IsEnabled -and
            (Find-Element '3 of 10 checks finished') -and (Find-Element 'Stop and keep report' $button)
    }
    if (![IO.File]::ReadAllText($command).EndsWith(' 256')) { throw 'The requested limit did not reach SSH' }
    Click 'Return to diagnostics overview'
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'probe count remains visible from PowerShell' {
        Find-Element '3 of 10 checks finished'
    }
    Click 'Open Linux performance triage activity'
    Click 'Stop and keep report'
    $null = Wait-Until 'stopped collection keeps its completed checks' {
        (Find-Element '7 of 10 checks complete') -and (Find-Element 'Stopped by request')
    }
    $captureStart = [DateTimeOffset]::FromUnixTimeMilliseconds(1793523598000).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss.fff zzz', [cultureinfo]::InvariantCulture)
    $captureFinish = [DateTimeOffset]::FromUnixTimeMilliseconds(1793523604000).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss.fff zzz', [cultureinfo]::InvariantCulture)
    $captureTime = "Started $captureStart${dot}Finished $captureFinish"
    $uptime = [DateTimeOffset]::FromUnixTimeSeconds(1793523598).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', [cultureinfo]::InvariantCulture)
    $null = Wait-Until 'capture window and uptime output use Windows local time' {
        (Find-Element $captureTime) -and (Find-Element "$uptime up 2 days, 1 user, load average: 0.00, 0.00, 0.00")
    }
    Click 'Return to diagnostics overview'
    $null = Wait-Until 'overview shows the completed performance report' {
        Find-Element ('Collected Linux performance report' + [char]10 + 'Stopped by request')
    }
    Click 'Open Linux performance triage activity'
    Show-CpuEvidence
    Click 'Show evidence for Peak runnable tasks'
    $null = Wait-Until 'another finding on the same vmstat line changes its explanation' {
        (Find-Element "Selected finding${dot}Peak runnable tasks") -and
        !(Find-Element "Selected finding${dot}Peak CPU busy") -and
        (Find-Element "Evidence${dot}vmstat output line 3") -and
        (Find-Element 'r = tasks running or ready to run') -and
        !(Find-Element 'CPU busy = us (user) + sy (system)')
    }
    foreach ($pair in @(
        @('Peak blocked tasks','b = tasks blocked waiting for I/O'),
        @('Peak system I/O wait','wa = system-wide CPU time waiting for I/O'),
        @('Peak system steal time','st = system-wide CPU time taken by the hypervisor')
    )) {
        Click "Show evidence for $($pair[0])"
        $null = Wait-Until 'system-wide measurement highlights the right vmstat field' {
            (Find-Element $pair[1]) -and (Find-Element "Selected finding${dot}$($pair[0])") -and
            (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 40 12 46 1 1')
        }
    }
    Click 'Show evidence for Load average (5 min)'
    $null = Wait-Until 'load average windows share one original uptime clock and source row' {
        (Find-Element '5m = load average over 5 minutes (runnable or uninterruptible tasks)') -and
        (Find-Element "Evidence${dot}uptime output line 1") -and
        (Test-TriageReading 'Up 1m 5m 15m' '2 days, 1 user 0.00 0.00 0.00' $uptime)
    }
    Show-KernelCheck
    Click 'Save report'
    $save = Wait-Until 'owned triage save dialog' { Find-OwnedDialog 'Save Linux triage report' }
    $null = Wait-Until 'name the local triage report' { [FixtureDialog]::SetTimestampedFilename($save, $report, 'linux-triage.json') }
    $null = Wait-Until 'save through native dialog' { [FixtureDialog]::ClickButton($save, 1) }
    $null = Wait-Until 'saved report published' { (Find-Element 'Saved Linux triage report') -and [IO.File]::Exists($report) }
    $saved = [IO.File]::ReadAllText($report) | ConvertFrom-Json
    if ($saved.version -ne 1 -or !$saved.collection.stopped_by_user -or
        $saved.target.max_bytes_per_stream -ne 262144 -or
        $saved.collection.samples[1].status -cne 'permission-denied' -or
        $saved.collection.samples[8].status -cne 'incomplete') { throw 'Wrong report persisted' }
    $null = Control @('close-pane','--pane',"$remote")
    Wait-Focus $local
    Click 'Close performance triage'
    Run-Palette 'Linux performance triage'
    Click 'Open report'
    $open = Wait-Until 'owned triage open dialog' { Find-OwnedDialog 'Open Linux triage report' }
    $null = Wait-Until 'enter the saved report path' { [FixtureDialog]::SetFilename($open, $report, '') }
    $null = Wait-Until 'open through native dialog' { [FixtureDialog]::ClickButton($open, 1) }
    $null = Wait-Until 'saved triage reopened without the SSH pane' {
        (Find-Element 'Opened Linux triage report') -and (Find-Element 'Stopped by request') -and
        (Find-Element $captureTime)
    }
    Show-CpuEvidence
    Show-KernelCheck
    $saved.collection.samples[1].status = 'ok'
    $saved.collection.samples[1].exit_status = 0
    $saved.collection.samples[1].stdout.text = '[Mon] system started'
    $saved.collection.samples[1].stderr.text = ''
    $vmstat = $saved.collection.samples | Where-Object id -eq 'vmstat'
    $vmstat.stdout.text = $vmstat.stdout.text.Replace('3 0 0 8 40 12 46 1 1','3 0 0 8 70 14 14 1 1')
    $vmstat.stdout.text = $vmstat.stdout.text.TrimEnd() + "`n1 0 0 0 10 6 84 0 0`n"
    $iostat = $saved.collection.samples | Where-Object id -eq 'iostat'
    $iostat.stdout.text = $iostat.stdout.text.Replace('sda 3 2.00 0.50 20', 'sda 3 3.00 0.60 26')
    $iostat.stdout.text = $iostat.stdout.text.Replace('sdb 2 1.00 0.10 19', 'sdb 2 9.00 0.50 85')
    $interfaces = $saved.collection.samples | Where-Object id -eq 'sar-dev'
    $interfaces.stdout.text = $interfaces.stdout.text.Replace('09:00:01 eth0 10.00 3.00', '09:00:01 eth0 10.00 29.00')
    $mpstat = $saved.collection.samples | Where-Object id -eq 'mpstat'
    $mpstat.stdout.text = $mpstat.stdout.text.Replace('09:00:01 2 10 0 10 6 0 0 4 0 0 70', '09:00:01 2 40 0 30 4 0 0 5 0 0 21')
    $pidstat = $saved.collection.samples | Where-Object id -eq 'pidstat'
    $pidstat.stdout.text = $pidstat.stdout.text.Replace('09:00:01 1000 36 20.0 render worker', '09:00:01 1000 88 105.0 render worker')
    $pidstat.stdout.text = $pidstat.stdout.text.Replace("09:00:02 0 77 150.0 root worker`n", '')
    ($saved.target.probes | Where-Object id -eq 'top').sampling = 'Updated interval sampling'
    [IO.File]::WriteAllText($afterReport, ($saved | ConvertTo-Json -Depth 16))
    Click 'Compare reports'
    $open = Wait-Until 'owned after report dialog' { Find-OwnedDialog 'Choose after triage report' }
    $null = Wait-Until 'enter the after report path' { [FixtureDialog]::SetFilename($open, $afterReport, '') }
    $null = Wait-Until 'compare from the native dialog' { [FixtureDialog]::ClickButton($open, 1) }
    $null = Wait-Until 'both source reports and the coverage change' {
        (Find-Element "Before${dot}captured.json") -and
        (Find-Element "After${dot}after triage.json") -and
        (Find-Element "Before${dot}Permission denied${dot}Exit 1") -and
        (Find-Element "After${dot}OK${dot}Exit 0") -and
        (Find-Element 'Operation not permitted')
    }
    $geometry = @{ last = 'navigation controls' }
    try {
        $null = Wait-Until 'comparison navigation and a single fixed row of tools at the window DPI' {
            $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
            $back = Find-Element 'Back to report' $button -Visible
            $homeButton = Find-Element 'Return to diagnostics overview' $button -Visible
            $close = Find-Element 'Close performance triage' $button -Visible
            $localTime = Find-Element 'Windows local timestamps' ([System.Windows.Automation.ControlType]::CheckBox) -Visible
            if (!$back -or !$homeButton -or !$close -or !$localTime) { return }
            $nav = $back.Current.BoundingRectangle
            $geometry.last = "Back $nav, Home $($homeButton.Current.BoundingRectangle), Close $($close.Current.BoundingRectangle), time $($localTime.Current.BoundingRectangle)"
            if ([Math]::Abs($homeButton.Current.BoundingRectangle.Top - $nav.Top) -gt 2 -or
                [Math]::Abs($close.Current.BoundingRectangle.Top - $nav.Top) -gt 2) { return }
            $row = $localTime.Current.BoundingRectangle
            if ($row.Top -lt $nav.Bottom) { return }
            $right = $row.Right
            $ellipsis = [char]0x2026
            foreach ($name in @('Swap reports', "Export comparison$ellipsis", "Save bundle$ellipsis", "Review comparison with OpenRouter$ellipsis")) {
                $tool = Find-Element $name $button -Visible
                $geometry.last += ", $name $($tool.Current.BoundingRectangle)"
                if (!$tool -or (Find-NativeVerticalScroll $tool)) { return }
                $box = $tool.Current.BoundingRectangle
                if ($box.Left -lt $right - 1 -or [Math]::Abs($box.Width - 32 * $scale) -gt 2 -or
                    [Math]::Abs($box.Height - 32 * $scale) -gt 2 -or
                    [Math]::Abs(($box.Top + $box.Bottom - $row.Top - $row.Bottom) / 2) -gt 2) { return }
                $right = $box.Right
            }
            $true
        }
    } catch { throw "$_ ($($geometry.last))" }
    Select-TriageChange 'top check or sampling changed'
    $null = Wait-Until 'sampling changes are visible with the probe commands' {
        (Find-Element 'Updated interval sampling') -and (Find-Element "After${dot}Utility missing${dot}Exit 127")
    }
    Select-TriageChange "Peak CPU busy${dot}+32.0 pp"
    $null = Wait-Until 'paired CPU values with the original interval lines' {
        (Find-Element "Before${dot}52% user + system") -and
        (Find-Element "After${dot}84% user + system") -and
        (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 40 12 46 1 1') -and
        (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 70 14 14 1 1')
    }
    Set-NativeExpansion 'Compare columns' $true
    $null = Wait-Until 'vmstat column changes use the original summary rows' {
        (Find-Element "Summary rows${dot}vmstat${dot}Before line 3${dot}After line 3") -and
        (Find-Element 'User CPU incl. nice (%)') -and (Find-Element 'CPU I/O wait (%)') -and
        (Find-Element 'Tasks blocked on I/O') -and
        (Find-Element "us${dot}Before 40${dot}After 70${dot}Change +30 pp") -and
        (Find-Element "sy${dot}Before 12${dot}After 14${dot}Change +2 pp") -and
        (Find-Element "id${dot}Before 46${dot}After 14${dot}Change -32 pp")
    }
    Assert-TriageColumnResize
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Opening columns copied without a click' }
    Click 'Copy column comparison'
    $null = Wait-Until 'copy includes the summary rows and source labels only' {
        if (!(Find-Element 'Copied column comparison')) { return }
        $copy = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE)
        $copy.StartsWith("Summary rows${dot}vmstat${dot}Before line 3${dot}After line 3") -and
            $copy.Contains('| Field | Before | After | Change | Meaning |') -and
            $copy.Contains('| us | 40 | 70 | +30 pp | User CPU incl. nice (%) |') -and
            $copy.Contains('| sy | 12 | 14 | +2 pp | Kernel CPU (%) |') -and
            $copy.EndsWith('pp = percentage points') -and
            $copy -notmatch 'SHA256:|vmstat 1|iostat|pidstat|@|127\.0\.0\.1'
    }
    Click 'Inspect After vmstat stdout line 3'
    $null = Wait-Until 'inspect keeps the measured columns and the original numbered output' {
        (Find-Element "After${dot}vmstat${dot}stdout line 3") -and
        (Find-Element 'CPU busy = us (user) + sy (system)') -and
        (Find-Element '3: 3 0 0 8 70 14 14 1 1') -and
        (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 70 14 14 1 1')
    }
    Click 'Next source line'
    $null = Wait-Until 'adjacent readings get fresh values without the selected peak highlight' {
        (Find-Element "After${dot}vmstat${dot}stdout line 4") -and
        !(Find-Element 'CPU busy = us (user) + sy (system)') -and
        (Test-TriageReading 'r b si so us sy id wa st' '1 0 0 0 10 6 84 0 0')
    }
    Click 'Previous source line'
    $null = Wait-Until 'return to the peak restores the comparison guide' {
        (Find-Element 'CPU busy = us (user) + sy (system)') -and
        (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 70 14 14 1 1')
    }
    Click 'Back to triage comparison'
    Set-NativeExpansion 'CPU busy by interval' $true
    $null = Wait-Until 'vmstat charts skip the since-boot reading and show the mean of live readings' {
        (Find-Element "Before${dot}1 of 1 intervals${dot}Mean 52.0%") -and
        (Find-Element "After${dot}2 of 2 intervals${dot}Mean 50.0%") -and
        (Find-Element "Before interval 2${dot}Outside reported intervals") -and
        (Find-Element "After interval 1${dot}84.0%") -and
        (Find-Element "Interval 1${dot}84.0%${dot}Peak${dot}vmstat output line 3")
    }
    Click "After interval 1${dot}84.0%"
    $null = Wait-Until 'clicking the bar pairs the same interval on both sides' {
        (Find-Element "Before interval 1${dot}52.0%${dot}Selected" $button) -and
        (Find-Element "After interval 1${dot}84.0%${dot}Selected" $button) -and
        (Find-Element "Interval 1${dot}vmstat${dot}Before line 3${dot}After line 3") -and
        (Find-Element "Interval 1${dot}52.0% $([char]0x2192) 84.0%${dot}+32.0 pp") -and
        !(Find-Element "Interval 2${dot}16.0%${dot}vmstat output line 4")
    }
    Click "Before interval 1${dot}52.0%${dot}Selected"
    $null = Wait-Until 'a second click restores all readings' {
        (Find-Element "After interval 1${dot}84.0%" $button) -and
        !(Find-Element "Interval 1${dot}52.0% $([char]0x2192) 84.0%${dot}+32.0 pp") -and
        (Find-Element "Interval 2${dot}16.0%${dot}vmstat output line 4")
    }
    if (Find-Element 'Inspect After vmstat interval 2 stdout line 4' $button) { throw 'All intervals should only list data' }
    Select-NativeComboItem 'Measurement interval' 'Interval 2' -Close
    $null = Wait-Until 'vmstat picker pairs the same interval and shows its own column headers' {
        (Find-Element "Before${dot}Interval 2${dot}Outside reported intervals") -and
        (Find-Element "Interval 2${dot}No paired reading") -and
        (Find-Element "Interval 2${dot}vmstat${dot}Before missing${dot}After line 4") -and
        (Find-Element "No paired reading${dot}Changes unavailable") -and
        (Find-Element "us${dot}Before $([char]0x2014)${dot}After 10${dot}Change $([char]0x2014)") -and
        (Find-Element "After interval 2${dot}16.0%${dot}Selected") -and
        (Find-Element "Interval 2${dot}16.0%${dot}vmstat output line 4") -and
        (Test-TriageReading 'r b si so us sy id wa st' '1 0 0 0 10 6 84 0 0')
    }
    if (Find-Element 'Copied column comparison') { throw 'Stale copy status on another interval' }
    Click 'Copy column comparison'
    $null = Wait-Until 'copy follows the chart and keeps gaps instead of substituting peaks' {
        if (!(Find-Element 'Copied column comparison')) { return }
        $copy = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE)
        $copy.StartsWith("Interval 2${dot}vmstat${dot}Before missing${dot}After line 4") -and
            $copy.Contains("No paired reading${dot}Changes unavailable") -and
            $copy.Contains("| us | $([char]0x2014) | 10 | $([char]0x2014) |") -and
            !$copy.Contains('pp')
    }
    Set-NativeExpansion 'Compare columns' $false
    Click 'Inspect After vmstat interval 2 stdout line 4'
    $null = Wait-Until 'a non-peak interval opens its own numbered line and guide' {
        (Find-Element "After${dot}Interval 2${dot}vmstat${dot}stdout line 4") -and
        (Find-Element '4: 1 0 0 0 10 6 84 0 0') -and (Find-Element 'CPU busy = us (user) + sy (system)') -and
        (Test-TriageReading 'r b si so us sy id wa st' '1 0 0 0 10 6 84 0 0')
    }
    Click 'Previous source line'
    $null = Wait-Until 'stepping away clears the interval label and guide' {
        (Find-Element "After${dot}vmstat${dot}stdout line 3") -and
        !(Find-Element 'CPU busy = us (user) + sy (system)')
    }
    Click 'Back to triage comparison'
    $null = Wait-Until 'Back restores the selected interval including the missing side' {
        (Find-Element "Before${dot}Interval 2${dot}Outside reported intervals") -and
        (Find-Element "After interval 2${dot}16.0%${dot}Selected") -and
        (Find-Element 'Inspect After vmstat interval 2 stdout line 4' $button)
    }
    Set-NativeExpansion 'CPU busy by interval' $false
    Select-TriageView 'All checks and findings' 'Triage checks and findings'
    $null = Wait-Until 'switching to all findings keeps the selected change' {
        (Find-Element "Before${dot}52% user + system") -and (Find-Element "After${dot}84% user + system")
    }
    $queryPattern = [System.Windows.Automation.ValuePattern]::Pattern
    $queryField = [System.Windows.Automation.ControlType]::Edit
    (Find-Element 'Filter triage comparisons' $queryField).GetCurrentPattern($queryPattern).SetValue('uptime load')
    $null = Wait-Until 'unchanged uptime windows stay separate in overview' {
        (Find-Element "Load average (1 min)${dot}Both 0.00") -and (Find-Element "Load average (15 min)${dot}Both 0.00")
    }
    Select-TriageChange "Load average (15 min)${dot}Both 0.00"
    $null = Wait-Until 'selecting another window updates its explanation without an interval chart' {
        (Find-Element '15m = load average over 15 minutes (runnable or uninterruptible tasks)') -and
        (Test-TriageReading 'Up 1m 5m 15m' '2 days, 1 user 0.00 0.00 0.00' $uptime) -and
        !(Find-Element 'Readings by interval')
    }
    (Find-Element 'Filter triage comparisons' $queryField).GetCurrentPattern($queryPattern).SetValue('vmstat system')
    Select-TriageChange "Peak system I/O wait${dot}Both 1%"
    Set-NativeExpansion 'System I/O wait by interval' $true
    $null = Wait-Until 'system I/O wait preserves the selected interval and shows a measured zero' {
        (Find-Element 'wa = system-wide CPU time waiting for I/O') -and
        (Find-Element "After${dot}2 of 2 intervals${dot}Mean 0.5%") -and
        (Find-Element "After interval 2${dot}0.0%${dot}Selected") -and
        (Find-Element "Interval 2${dot}0.0%${dot}vmstat output line 4") -and
        !(Find-Element 'I/O wait by interval')
    }
    Set-NativeExpansion 'System I/O wait by interval' $false
    (Find-Element 'Filter triage comparisons' $queryField).GetCurrentPattern($queryPattern).SetValue('vmstat runnable')
    $null = Wait-Until 'both captures keep their own evidence for the same runnable count' {
        (Find-Element "Peak runnable tasks${dot}Both 3") -and
        (Find-Element "Before${dot}3") -and (Find-Element "After${dot}3") -and
        (Find-Element 'r = tasks running or ready to run') -and
        (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 40 12 46 1 1') -and
        (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 70 14 14 1 1')
    }
    Set-NativeExpansion 'Runnable tasks by interval' $true
    $null = Wait-Until 'task readings are whole counts with a singular label for one' {
        (Find-Element "Before interval 1${dot}3 tasks") -and
        (Find-Element "After interval 2${dot}1 task${dot}Selected") -and
        (Find-Element "After${dot}2 of 2 intervals${dot}Mean 2 tasks")
    }
    Set-NativeExpansion 'Runnable tasks by interval' $false
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $null = Wait-Until 'changes only excludes the equal reading and clears its evidence' {
        (Find-Element 'No matching triage comparisons.') -and !(Find-Element "Before${dot}3")
    }
    (Wait-CheckBox 'Changes only' On).Toggle()
    $null = Wait-Until 'the equal reading returns without retyping the query' {
        Find-Element "Peak runnable tasks${dot}Both 3"
    }
    (Find-Element 'Filter triage comparisons' $queryField).GetCurrentPattern($queryPattern).SetValue('vmstat')
    $null = Wait-Until 'all findings includes checks with unchanged sampling and status' {
        Find-Element "vmstat check status${dot}Both OK${dot}Exit 0"
    }
    (Find-Element 'Filter triage comparisons' $queryField).GetCurrentPattern($queryPattern).SetValue('')
    $null = Wait-Until 'clearing the query restores all probes' { Find-Element 'top check or sampling changed' }
    Select-TriageChange "Peak CPU busy${dot}+32.0 pp"
    Select-TriageView 'Summary changes' 'Triage report changes'
    $null = Wait-Until 'summary retains the selected change without unchanged findings' {
        (Find-Element "After${dot}84% user + system") -and !(Find-Element "Peak runnable tasks${dot}Both 3")
    }
    Click ('Export comparison' + [char]0x2026)
    $save = Wait-Until 'owned comparison export dialog' { Find-OwnedDialog 'Save Linux triage comparison' }
    $null = Wait-Until 'enter the triage comparison export path' {
        [FixtureDialog]::SetTimestampedFilename($save, $comparisonReport, 'linux-triage-comparison.txt')
    }
    $null = Wait-Until 'save the comparison as text' { [FixtureDialog]::ClickButton($save, 1) }
    $null = Wait-Until 'triage comparison export published' { [IO.File]::Exists($comparisonReport) }
    $export = [IO.File]::ReadAllText($comparisonReport)
    if (!$export.Contains("Before${dot}captured.json") -or !$export.Contains("After${dot}after triage.json") -or
        !$export.Contains("Before${dot}Permission denied${dot}Exit 1") -or
        !$export.Contains("After${dot}OK${dot}Exit 0") -or
        !$export.Contains('1 | Operation not permitted') -or
        !$export.Contains("Sampling${dot}Updated interval sampling") -or
        !$export.Contains("Before${dot}52% user + system${dot}vmstat stdout line 3") -or
        !$export.Contains("After${dot}84% user + system${dot}vmstat stdout line 3") -or
        !$export.Contains("Delta${dot}+32.0 pp") -or
        !$export.Contains('3 | 3 0 0 8 40 12 46 1 1') -or !$export.Contains('3 | 3 0 0 8 70 14 14 1 1') -or
        $export.Contains("Before${dot}uptime") -or $export.Contains($State) -or
        $export.Contains($saved.target.host_key_fingerprint)) {
        throw "The export did not preserve the paired changes and source evidence. $export"
    }
    $cliOutput = Join-Path $State 'offline triage comparison.txt'
    $null = & $Cli compare-linux-triage $report $afterReport --format text --output-file $cliOutput
    if ($LASTEXITCODE -ne 0 -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliOutput)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($comparisonReport))) {
        throw 'CLI triage comparison differs from the viewer export for the same reports'
    }
    $jsonBase = Join-Path $State 'structured triage comparison'
    Click ('Export comparison' + [char]0x2026)
    Save-ComparisonDialog 'Save Linux triage comparison' $jsonBase 'JSON report (*.json)'
    $null = Wait-Until 'JSON report is published with the selected extension' {
        [IO.File]::Exists("$jsonBase.json")
    }
    $cliJson = Join-Path $State 'offline triage comparison.json'
    $null = & $Cli compare-linux-triage $report $afterReport --output-file $cliJson
    if ($LASTEXITCODE -ne 0 -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliJson)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes("$jsonBase.json"))) {
        throw 'CLI triage comparison JSON differs from the Windows export'
    }
    Click 'Swap reports'
    $null = Wait-Until 'swapping reverses the selected CPU change and keeps its evidence' {
        (Find-Element "Before${dot}after triage.json") -and (Find-Element "After${dot}captured.json") -and
            (Find-Element "Peak CPU busy${dot}-32.0 pp") -and
            (Find-Element "Before${dot}84% user + system") -and (Find-Element "After${dot}52% user + system") -and
            (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 70 14 14 1 1') -and (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 40 12 46 1 1')
    }
    $swappedPath = Join-Path $State 'swapped triage comparison.txt'
    Click ('Export comparison' + [char]0x2026)
    Save-ComparisonDialog 'Save Linux triage comparison' $swappedPath 'Text report (*.txt)'
    $null = Wait-Until 'the swapped report is published' { [IO.File]::Exists($swappedPath) }
    $cliSwapped = Join-Path $State 'offline swapped triage.txt'
    $null = & $Cli compare-linux-triage $afterReport $report --format text --output-file $cliSwapped
    if ($LASTEXITCODE -ne 0 -or [IO.File]::ReadAllText($swappedPath) -cne [IO.File]::ReadAllText($cliSwapped)) {
        throw 'The swapped triage export differs from reversed CLI inputs'
    }
    Click 'Swap reports'
    $null = Wait-Until 'swapping again restores the original selected evidence' {
        (Find-Element "Before${dot}52% user + system") -and (Find-Element "After${dot}84% user + system")
    }
    Select-TriageView 'Disk devices' 'Disk measurements'
    Select-TriageChange "sda${dot}Peak device busy time${dot}+6.0 pp"
    $null = Wait-Until 'selected disk keeps its own paired source rows' {
        (Find-Element "Before${dot}20.0%") -and (Find-Element "After${dot}26.0%") -and
        (Find-Element '%util = time with I/O in progress') -and
        (Test-TriageReading 'Device r/s await aqu-sz %util' 'sda 3 2.00 0.50 20') -and (Test-TriageReading 'Device r/s await aqu-sz %util' 'sda 3 3.00 0.60 26')
    }
    Select-TriageChange "sdb${dot}Peak device busy time${dot}+66.0 pp"
    $null = Wait-Until 'second disk shows independent evidence' {
        (Find-Element "Before${dot}19.0%") -and (Find-Element "After${dot}85.0%")
    }
    Click 'Swap reports'
    $null = Wait-Until 'disk selection follows the swapped reports' {
        (Find-Element "sdb${dot}Peak device busy time${dot}-66.0 pp") -and
        (Find-Element "Before${dot}85.0%") -and (Find-Element "After${dot}19.0%")
    }
    $savedDisks = Join-Path $State 'disk comparison.txt'
    Click ('Export comparison' + [char]0x2026)
    Save-ComparisonDialog 'Save Linux triage comparison' $savedDisks 'Text report (*.txt)'
    $null = Wait-Until 'disk comparison report is published' { [IO.File]::Exists($savedDisks) }
    $cliDisks = Join-Path $State 'offline disk comparison.txt'
    $null = & $Cli compare-linux-triage $afterReport $report --scope disks --format text --output-file $cliDisks
    if ($LASTEXITCODE -ne 0 -or [IO.File]::ReadAllText($savedDisks) -cne [IO.File]::ReadAllText($cliDisks)) {
        throw 'The Windows disk comparison export differs from the equivalent CLI report'
    }
    Click 'Swap reports'
    $null = Wait-Until 'original report order restored in disk view' { Find-Element "Before${dot}19.0%" }
    Select-TriageView 'Network interfaces' 'Interface measurements'
    Select-TriageChange "eth0${dot}Peak transmit rate${dot}+9.00 KiB/s"
    $beforeTime = [DateTimeOffset]::FromUnixTimeSeconds(1793523599).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', [cultureinfo]::InvariantCulture)
    $afterTime = [DateTimeOffset]::FromUnixTimeSeconds(1793523601).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', [cultureinfo]::InvariantCulture)
    $null = Wait-Until 'interface comparison localizes each transmit interval' {
        (Find-Element "Before${dot}20.00 KiB/s") -and (Find-Element "After${dot}29.00 KiB/s") -and
        (Test-TriageReading 'IFACE rxkB/s txkB/s' 'eth0 2.00 20.00' $beforeTime) -and (Test-TriageReading 'IFACE rxkB/s txkB/s' 'eth0 10.00 29.00' $afterTime)
    }
    Set-NativeExpansion 'Transmit rate by interval' $true
    $null = Wait-Until 'interface charts use the selected interface, its own timestamps and units' {
        (Find-Element "Before${dot}eth0${dot}2 of 2 intervals${dot}Mean 11.50 KiB/s") -and
        (Find-Element "After interval 1${dot}20.00 KiB/s") -and
        (Test-TriageReading 'IFACE rxkB/s txkB/s' 'eth0 10.00 3.00' $afterTime)
    }
    Set-NativeExpansion 'Transmit rate by interval' $false
    $clock = Wait-Until 'Windows local timestamp option' {
        Find-Element 'Windows local timestamps' ([System.Windows.Automation.ControlType]::CheckBox)
    }
    $clock.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $null = Wait-Until 'interface comparison can show the original captured clocks' {
        (Test-TriageReading 'IFACE rxkB/s txkB/s' 'eth0 2.00 20.00' '08:59:59') -and (Test-TriageReading 'IFACE rxkB/s txkB/s' 'eth0 10.00 29.00' '09:00:01')
    }
    $clock.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $null = Wait-Until 'local timestamp display is restored' { Test-TriageReading 'IFACE rxkB/s txkB/s' 'eth0 2.00 20.00' $beforeTime }
    Click 'Swap reports'
    $null = Wait-Until 'interface selection survives a swap' {
        (Find-Element "eth0${dot}Peak transmit rate${dot}-9.00 KiB/s") -and
        (Find-Element "Before${dot}29.00 KiB/s") -and (Find-Element "After${dot}20.00 KiB/s")
    }
    $savedInterfaces = Join-Path $State 'interface comparison.txt'
    Click ('Export comparison' + [char]0x2026)
    Save-ComparisonDialog 'Save Linux triage comparison' $savedInterfaces 'Text report (*.txt)'
    $null = Wait-Until 'interface comparison report is published' { [IO.File]::Exists($savedInterfaces) }
    $cliInterfaces = Join-Path $State 'offline interface comparison.txt'
    $null = & $Cli compare-linux-triage $afterReport $report --scope interfaces --format text --output-file $cliInterfaces
    if ($LASTEXITCODE -ne 0 -or [IO.File]::ReadAllText($savedInterfaces) -cne [IO.File]::ReadAllText($cliInterfaces)) {
        throw 'The Windows interface export differs from the equivalent CLI report'
    }
    Click 'Swap reports'
    $null = Wait-Until 'original report order restored in interface view' { Find-Element "Before${dot}20.00 KiB/s" }
    Select-TriageView 'Logical CPUs' 'Logical CPU measurements'
    Select-TriageChange "CPU 2${dot}Peak busy time${dot}+30.0 pp"
    $null = Wait-Until 'logical CPU comparison shows each peak interval' {
        (Find-Element "Before${dot}40.0%") -and (Find-Element "After${dot}70.0%") -and
        (Find-Element 'CPU busy = 100% - %idle - %iowait - %steal') -and
        (Test-TriageReading 'CPU %usr %nice %sys %iowait %irq %soft %steal %guest %gnice %idle' '2 20 0 20 3 0 0 2 0 0 55' $beforeTime) -and
        (Test-TriageReading 'CPU %usr %nice %sys %iowait %irq %soft %steal %guest %gnice %idle' '2 40 0 30 4 0 0 5 0 0 21' $afterTime)
    }
    Set-NativeExpansion 'Logical CPU busy by interval' $true
    Click "Largest increase${dot}Interval 2${dot}+50.0 pp"
    $null = Wait-Until 'one logical CPU across two samples with an exact per-core mean' {
        (Find-Element "Before${dot}CPU 2${dot}2 of 2 intervals${dot}Mean 30.0%") -and
        (Find-Element "After${dot}CPU 2${dot}2 of 2 intervals${dot}Mean 55.0%") -and
        (Find-Element "Before interval 2${dot}20.0%${dot}Selected") -and
        (Find-Element "After interval 2${dot}70.0%${dot}Selected") -and
        (Find-Element "Interval 2${dot}20.0% $([char]0x2192) 70.0%${dot}+50.0 pp") -and
        (Test-TriageReading 'CPU %usr %nice %sys %iowait %irq %soft %steal %guest %gnice %idle' '2 10 0 10 6 0 0 4 0 0 70' $afterTime)
    }
    Click 'Swap reports'
    $null = Wait-Until 'logical CPU comparison retains the selected CPU after swapping' {
        (Find-Element "CPU 2${dot}Peak busy time${dot}-30.0 pp") -and
        (Find-Element "Before${dot}70.0%") -and (Find-Element "After${dot}40.0%")
    }
    $null = Wait-Until 'swapping reports keeps the chosen per-core interval' {
        (Find-Element "Before interval 2${dot}70.0%${dot}Selected") -and
        (Find-Element "Largest decrease${dot}Interval 2${dot}-50.0 pp" $button) -and
        (Find-Element "Interval 2${dot}70.0% $([char]0x2192) 20.0%${dot}-50.0 pp") -and
        (Find-Element "After interval 2${dot}20.0%${dot}Selected")
    }
    Set-NativeExpansion 'Compare columns' $true
    $null = Wait-Until 'mpstat columns explain the recorded CPU and distinguish the interrupt fields' {
        (Find-Element 'Logical CPU') -and (Find-Element 'Kernel CPU excl. IRQs (%)') -and
        (Find-Element 'Hardware interrupts (%)') -and (Find-Element 'Software interrupts (%)') -and
        !(Find-Element 'Tasks blocked on I/O')
    }
    Set-NativeExpansion 'Compare columns' $false
    Click 'Inspect After mpstat interval 2 stdout line 4'
    $null = Wait-Until 'inspection after swapping follows the current side and local clock' {
        (Find-Element "After${dot}Interval 2${dot}mpstat${dot}stdout line 4") -and
        (Test-TriageReading 'CPU %usr %nice %sys %iowait %irq %soft %steal %guest %gnice %idle' '2 10 0 10 6 0 0 4 0 0 70' $afterTime) -and
        (Find-Element '4: 09:00:01 2 10 0 10 6 0 0 4 0 0 70')
    }
    Click 'Back to triage comparison'
    Set-NativeExpansion 'Logical CPU busy by interval' $false
    Click 'Swap reports'
    $null = Wait-Until 'original report order restored in CPU view' { Find-Element "Before${dot}40.0%" }
    Select-TriageView 'Processes' 'Process CPU measurements'
    Select-TriageChange "render worker${dot}UID 1000${dot}Peak process CPU${dot}+65.0 pp"
    $null = Wait-Until 'process comparison shows each contributing PID and peak row' {
        (Find-Element "Before${dot}40.0%${dot}PID 32") -and (Find-Element "After${dot}105.0%${dot}PID 88") -and
        (Find-Element '%CPU = process CPU usage (100% is one logical CPU)') -and
        (Test-TriageReading 'UID PID %CPU Command' '1000 32 40.0 render worker' $beforeTime) -and (Test-TriageReading 'UID PID %CPU Command' '1000 88 105.0 render worker' $afterTime)
    }
    $null = Wait-Until 'process interval expander is exposed to UI Automation' {
        Get-NativeExpanderElement 'Process CPU by interval'
    }
    Set-NativeExpansion 'Process CPU by interval' $true
    $null = Wait-Until 'process drill-down shows the gap and both interval readings' {
        (Find-Element "Before${dot}Process observed in 2 of 3 reported intervals") -and
        (Find-Element "After${dot}Process observed in 2 of 2 reported intervals") -and
        (Find-Element "Interval 1${dot}$beforeTime${dot}40.0%${dot}PID 32${dot}pidstat output line 3") -and
        (Find-Element "Interval 2${dot}$afterTime${dot}20.0%${dot}PID 36${dot}pidstat output line 4") -and
        (Find-Element "Interval 2${dot}$afterTime${dot}105.0%${dot}PID 88${dot}pidstat output line 4")
    }
    $null = Wait-Until 'process CPU charts share a scale and label gaps and unavailable intervals' {
        (Find-Element "Shared CPU scale 0$([char]0x2013)105%") -and
        (Find-Element 'Before process CPU chart') -and (Find-Element 'After process CPU chart') -and
        (Find-Element "Before interval 1${dot}40.0% CPU") -and
        (Find-Element "After interval 2${dot}105.0% CPU") -and
        (Find-Element "Before interval 3${dot}Process not observed") -and
        (Find-Element "After interval 3${dot}Outside reported intervals")
    }
    Click "After interval 2${dot}105.0% CPU"
    $null = Wait-Until 'the same interval is highlighted with exact evidence on both sides' {
        (Find-Element "Before interval 2${dot}20.0% CPU${dot}Selected") -and
        (Find-Element "Largest increase${dot}Interval 2${dot}+85.0 pp" $button) -and
        (Find-Element "After interval 2${dot}105.0% CPU${dot}Selected") -and
        (Find-Element "Interval 2${dot}20.0% $([char]0x2192) 105.0%${dot}+85.0 pp") -and
        (Find-Element "Interval 2${dot}$afterTime${dot}20.0%${dot}PID 36${dot}pidstat output line 4") -and
        (Find-Element "Interval 2${dot}$afterTime${dot}105.0%${dot}PID 88${dot}pidstat output line 4") -and
        !(Find-Element "Interval 1${dot}$beforeTime${dot}40.0%${dot}PID 32${dot}pidstat output line 3")
    }
    Click 'Inspect Before pidstat interval 2 stdout line 4'
    $null = Wait-Until 'process reading uses the recorded interval PID and complete command' {
        (Find-Element "Before${dot}Interval 2${dot}pidstat${dot}stdout line 4") -and
        (Test-TriageReading 'UID PID %CPU Command' '1000 36 20.0 render worker' $afterTime) -and
        (Find-Element '%CPU = process CPU usage (100% is one logical CPU)')
    }
    (Wait-CheckBox 'Windows local timestamps' On).Toggle()
    $null = Wait-Until 'the comparison inspector can switch back to the printed clock' {
        Test-TriageReading 'UID PID %CPU Command' '1000 36 20.0 render worker' '09:00:01'
    }
    Click 'Back to triage comparison'
    $null = Wait-Until 'the comparison keeps the source clock choice' {
        (Find-Element 'Inspect Before pidstat interval 2 stdout line 4') -and
            (Test-TriageReading 'UID PID %CPU Command' '1000 36 20.0 render worker' '09:00:01')
    }
    (Wait-CheckBox 'Windows local timestamps' Off).Toggle()
    $null = Wait-Until 'the same comparison interval returns to client time' {
        Test-TriageReading 'UID PID %CPU Command' '1000 36 20.0 render worker' $afterTime
    }
    Click "Before interval 3${dot}Process not observed"
    $null = Wait-Until 'the selected interval explains why its evidence is missing on each side' {
        (Find-Element "Before interval 3${dot}Process not observed${dot}Selected") -and
        (Find-Element "After interval 3${dot}Outside reported intervals${dot}Selected") -and
        (Find-Element "Before${dot}Interval 3${dot}Process not observed") -and
        (Find-Element "After${dot}Interval 3${dot}Outside reported intervals")
    }
    Click 'Swap reports'
    $null = Wait-Until 'the selected interval survives exchanging the reports' {
        (Find-Element "Before interval 3${dot}Outside reported intervals${dot}Selected") -and
        (Find-Element "After interval 3${dot}Process not observed${dot}Selected") -and
        (Find-Element "Before${dot}Interval 3${dot}Outside reported intervals") -and
        (Find-Element "After${dot}Interval 3${dot}Process not observed")
    }
    Click 'Swap reports'
    $null = Wait-Until 'interval selection survives restoring the original report order' {
        (Find-Element "Before${dot}Interval 3${dot}Process not observed") -and
        (Find-Element "After${dot}Interval 3${dot}Outside reported intervals")
    }
    Select-NativeComboItem 'Process CPU interval' 'All intervals' -Close
    $null = Wait-Until 'all intervals restores the exact readings and clears the highlight' {
        (Find-Element "Before interval 3${dot}Process not observed") -and
        (Find-Element "Interval 1${dot}$beforeTime${dot}40.0%${dot}PID 32${dot}pidstat output line 3") -and
        !(Find-Element "Before${dot}Interval 3${dot}Process not observed")
    }
    Set-NativeExpansion 'Process CPU by interval' $false
    $edit = [System.Windows.Automation.ControlType]::Edit
    $valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
    $filter = Wait-Until 'triage comparison filter' { Find-Element 'Filter triage comparisons' $edit }
    $filter.SetFocus()
    $null = Wait-Until 'triage comparison filter has keyboard focus' { (Find-Element 'Filter triage comparisons' $edit).Current.HasKeyboardFocus }
    $null = Press-FocusedKey 0x52
    $null = Wait-Until 'typing reaches the focused triage filter' {
        (Find-Element 'Filter triage comparisons' $edit).GetCurrentPattern($valuePattern).Current.Value -ieq 'r'
    }
    $filter.GetCurrentPattern($valuePattern).SetValue('RENDER PID 88')
    $null = Wait-Until 'filtering keeps the selected evidence when the row moves' {
        (Find-Element 'Showing 1 of 2 rows') -and (Find-Element "After${dot}105.0%${dot}PID 88")
    }
    $filter.GetCurrentPattern($valuePattern).SetValue('missing process')
    $null = Wait-Until 'unmatched filter clears the selected evidence' {
        (Find-Element 'No matching triage comparisons.') -and !(Find-Element "After${dot}105.0%${dot}PID 88")
    }
    $filter.GetCurrentPattern($valuePattern).SetValue('')
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $null = Wait-Until 'unchanged process is hidden and changed evidence is selected' {
        (Find-Element 'Showing 1 of 2 rows') -and (Find-Element "After${dot}105.0%${dot}PID 88")
    }
    $filter.GetCurrentPattern($valuePattern).SetValue('RENDER PID 88')
    $null = Wait-Until 'search matches the contributing PID across both sides' {
        (Find-Element 'Showing 1 of 2 rows') -and (Find-Element "After${dot}105.0%${dot}PID 88")
    }
    Click 'Swap reports'
    $null = Wait-Until 'process identity and evidence survive swapping reports' {
        (Find-Element "render worker${dot}UID 1000${dot}Peak process CPU${dot}-65.0 pp") -and
        (Find-Element "Before${dot}105.0%${dot}PID 88") -and (Find-Element "After${dot}40.0%${dot}PID 32")
    }
    Click 'Swap reports'
    $null = Wait-Until 'original report order restored in process view' { Find-Element "Before${dot}40.0%${dot}PID 32" }
    $filteredPath = Join-Path $State 'filtered processes.txt'
    Click ('Export comparison' + [char]0x2026)
    Save-ComparisonDialog 'Save Linux triage comparison' $filteredPath 'Text report (*.txt)'
    $null = Wait-Until 'filtered process report is published' { [IO.File]::Exists($filteredPath) }
    $offlineFilter = Join-Path $State 'offline filtered processes.txt'
    $null = & $Cli compare-linux-triage $report $afterReport --scope processes --query 'RENDER PID 88' --changes-only --format text --output-file $offlineFilter
    if ($LASTEXITCODE -ne 0 -or [IO.File]::ReadAllText($filteredPath) -cne [IO.File]::ReadAllText($offlineFilter)) {
        throw 'The Windows filtered export differs from the same CLI query'
    }
    Click 'Swap reports'
    $null = Wait-Until 'swapped process comparison is ready for saving' {
        (Find-Element "Before${dot}after triage.json") -and (Find-Element "Before${dot}105.0%${dot}PID 88")
    }
    $bundlePath = Join-Path $State 'paired triage.w11triage'
    Click ('Save bundle' + [char]0x2026)
    $save = Wait-Until 'owned Linux triage bundle dialog' { Find-OwnedDialog 'Save Linux triage bundle' }
    $null = Wait-Until 'enter the triage bundle path' {
        [FixtureDialog]::SetTimestampedFilename($save, $bundlePath, 'linux-triage-comparison.w11triage') -or
            [FixtureDialog]::SetCommonDialogFilename($save, $bundlePath)
    }
    $null = Wait-Until 'save the triage bundle' { [FixtureDialog]::ClickButton($save, 1) }
    $null = Wait-Until 'the triage bundle is published' { [IO.File]::Exists($bundlePath) }
    Click 'Swap reports'
    $null = Wait-Until 'original report order is restored after saving the bundle' {
        Find-Element "Before${dot}40.0%${dot}PID 32"
    }
    (Find-Element 'Filter triage comparisons' $edit).GetCurrentPattern($valuePattern).SetValue('')
    (Wait-CheckBox 'Changes only' On).Toggle()
    $null = Wait-Until 'clearing the filters restores the unchanged process' { Find-Element "root worker${dot}UID 0${dot}Peak process CPU" }
    Select-TriageView 'Summary changes' 'Triage report changes'
    Select-TriageChange "Peak CPU busy${dot}+32.0 pp"
    Set-NativeExpansion 'CPU busy by interval' $true
    Select-NativeComboItem 'Measurement interval' 'Interval 2' -Close
    $null = Wait-Until 'only second interval selected for review' { Find-Element "After interval 2${dot}16.0%${dot}Selected" }
    Click ('Review comparison with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'comparison remains open beside the paired review preview' {
        $field = Find-Element 'OpenRouter request preview' ([System.Windows.Automation.ControlType]::Edit)
        if (!$field -or !$field.Current.IsEnabled) { return }
        $preview = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
        $preview.Contains('Linux performance triage comparison') -and
            $preview.Contains("Before vmstat fields${dot}CPU busy = us (user) + sy (system)") -and
            $preview.Contains("After vmstat fields${dot}CPU busy = us (user) + sy (system)") -and
            $preview.Contains('Before vmstat stdout line 3: 3 0 0 8 40 12 46 1 1') -and
            $preview.Contains('After vmstat stdout line 3: 3 0 0 8 70 14 14 1 1') -and
            $preview.Contains("[triage:2] vmstat interval 2${dot}CPU busy${dot}Before Outside reported intervals${dot}After 16.0% (stdout line 4)") -and
            !$preview.Contains('vmstat interval 1') -and
            $preview.Contains('Before dmesg: Permission denied') -and
            $preview.Contains('+32.0 pp') -and
            !$preview.Contains('captured.json') -and !$preview.Contains('after triage.json') -and
            !$preview.Contains($saved.target.host_key_fingerprint) -and
            (Find-Element 'Triage report changes')
    }
    if (Find-Element 'Send reviewed request' $button) { throw 'Opening a comparison created a reviewed request' }
    Click 'Back to report'
    Show-KernelCheck
    Click ('Review report with OpenRouter' + [char]0x2026)
    try {
        $null = Wait-Until 'review includes measurements from other checks alongside the selected error' {
            $field = Find-Element 'OpenRouter request preview' ([System.Windows.Automation.ControlType]::Edit)
            if (!$field -or !$field.Current.IsEnabled) { return }
            $preview = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
            $preview.Contains('Locally observed findings') -and $preview.Contains('Peak CPU busy') -and
                $preview.Contains('dmesg stderr excerpt') -and $preview.Contains('Operation not permitted') -and
                $preview.Contains('uptime stdout excerpt') -and $preview.Contains('vmstat stdout excerpt') -and
                $preview.Contains('3: 3 0 0 8 40 12 46 1 1') -and
                (Find-Element 'Triage samples' $combo)
        }
    } catch {
        $field = Find-Element 'OpenRouter request preview' ([System.Windows.Automation.ControlType]::Edit)
        $text = if ($field) { $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value }
        throw "$_ Preview exists: $($null -ne $field). Enabled: $($field.Current.IsEnabled). Triage open: $($null -ne (Find-Element 'Triage samples' $combo)). Preview: $text"
    }
    if (Find-Element 'Send reviewed request' $button) { throw 'Opening the report created a reviewed request' }
    Click 'Return to diagnostics overview'
    Click 'Reopen after triage.json'
    $null = Wait-Until 'recent comparison source reopens as its own local triage report' {
        (Find-Element 'Opened Linux triage report') -and (Find-Element '8 of 10 checks complete')
    }
    Click 'Return to diagnostics overview'
    Choose-DiagnosticFileAction 'captured.json' 'Use as baseline'
    $null = Wait-Until 'saved triage baseline selected' { Find-Element "Baseline${dot}captured.json" }
    Choose-DiagnosticFileAction 'after triage.json' 'Compare with baseline'
    $null = Wait-Until 'saved triage comparison reopens both reports' {
        (Find-Element "Before${dot}captured.json") -and (Find-Element "After${dot}after triage.json") -and
        (Find-Element "Before${dot}Permission denied${dot}Exit 1") -and (Find-Element "After${dot}OK${dot}Exit 0")
    }
    Click 'Swap reports'
    $null = Wait-Until 'the new baseline is selected before returning to its report' {
        (Find-Element "Before${dot}after triage.json") -and (Find-Element "Before${dot}OK${dot}Exit 0")
    }
    Click 'Back to report'
    $null = Wait-Until 'triage returns to the new baseline report' {
        (Find-Element '8 of 10 checks complete') -and !(Find-Element 'Triage report changes')
    }
    Click 'Return to diagnostics overview'
    Click 'Reopen paired triage.w11triage'
    $null = Wait-Until 'the bundle restores its source order, process scope and filters' {
        $field = Find-Element 'Filter triage comparisons' $edit
        $field -and
            $field.GetCurrentPattern($valuePattern).Current.Value -ceq 'RENDER PID 88' -and
            (Find-Element 'Process CPU measurements') -and (Find-Element 'Showing 1 of 2 rows') -and
            (Find-Element "render worker${dot}UID 1000${dot}Peak process CPU${dot}-65.0 pp") -and
            (Find-Element "Before${dot}after triage.json") -and (Find-Element "After${dot}captured.json")
    }
    $null = Wait-CheckBox 'Changes only' On

    Click 'Return to diagnostics overview'
    Click 'Reopen captured.json'
    $null = Wait-Until 'a standalone baseline requires a live SSH pane to repeat' {
        $repeat = Find-Element 'Repeat and compare' $button
        $repeat -and !$repeat.Current.IsEnabled -and (Find-Element '7 of 10 checks complete')
    }
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    # A new connection to the same endpoint does not own the saved report.
    $null = Select-NativeComboItem 'Triage resources' 'Network' -Close
    Click 'Show evidence for Peak interface traffic'
    $null = Wait-Until 'the saved network finding remains evidence only after reconnect' {
        $capture = Find-Element 'Review packet capture on eth0' $button
        (Find-Element "Evidence${dot}sar-dev output line 3") -and (!$capture -or !$capture.Current.IsEnabled)
    }
    $fixtureRoot = Split-Path -Parent $command
    [IO.File]::Copy((Join-Path $State 'triage-repeat-response'), (Join-Path $fixtureRoot 'triage-response'), $true)
    [IO.File]::Delete((Join-Path $fixtureRoot 'triage-wait-for-stop'))
    [IO.File]::WriteAllText($command, 'waiting for repeat approval')
    $wrongIdentity = [IO.File]::ReadAllText($report) | ConvertFrom-Json
    $wrongIdentity.target.host_key_fingerprint = 'SHA256:other-fixture-host-key'
    $wrongPath = Join-Path $State 'other host key.json'
    [IO.File]::WriteAllText($wrongPath, ($wrongIdentity | ConvertTo-Json -Depth 20))
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',$report,'--compare-with',$wrongPath)
    $address = "$($saved.target.user)@$($saved.target.host):$($saved.target.port)"
    $null = Wait-Until 'a different host key keeps both report identities visible and warns about the mismatch' {
        (Find-Element "Different SSH targets or host keys${dot}Check both sources") -and
            (Find-Element "$address`nHost key $($saved.target.host_key_fingerprint)") -and
            (Find-Element "$address`nHost key $($wrongIdentity.target.host_key_fingerprint)")
    }
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',$wrongPath)
    Click 'Repeat and compare'
    $null = Wait-Until 'a different saved host key blocks repeat before any collection' {
        (Get-NativeTextLabels | Where-Object { $_.StartsWith('Select a connected SSH pane matching the baseline.') }) -and
        !(Find-Element 'Run and compare' $button)
    }
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',$report)
    Click 'Repeat and compare'
    Wait-TriageLimit 256
    $null = Wait-Until 'repeat review names the baseline and the new collection limits' {
        $run = Find-Element 'Run and compare' $button
        (Find-Element "Before${dot}captured.json") -and
        $run -and $run.Current.IsEnabled
    }
    $null = Select-NativeComboItem $streamLimit '16 KiB' -Close
    Wait-TriageLimit 16
    Test-ReviewReturn 16 -Repeat
    Click 'Cancel repeat'
    $null = Wait-Until 'cancel preserves the original saved report' {
        (Find-Element '7 of 10 checks complete') -and (Find-Element 'Stopped by request') -and
        !(Find-Element 'Run and compare' $button)
    }
    Click 'Repeat and compare'
    Wait-TriageLimit 256
    $null = Select-NativeComboItem $streamLimit '64 KiB' -Close
    Wait-TriageLimit 64
    Test-ReviewReturn 64 -Repeat
    Click 'Run and compare'
    $null = Wait-Until 'run opens a comparison with the saved baseline and live observation' {
        (Find-Element "Before${dot}captured.json") -and
        (Find-Element "After${dot}Current collection") -and
        (Find-Element "Peak CPU busy${dot}+32.0 pp")
    }
    if (![IO.File]::ReadAllText($command).EndsWith(' 64')) { throw 'Repeat used the wrong stream limit' }
    Select-TriageChange "Peak CPU busy${dot}+32.0 pp"
    $null = Wait-Until 'new collection and baseline show their exact measured rows' {
        (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 40 12 46 1 1') -and (Test-TriageReading 'r b si so us sy id wa st' '3 0 0 8 70 14 14 1 1')
    }
} catch {
    Write-Host $_.ScriptStackTrace
    throw
} finally {
    Close-FixtureApp $app
}
