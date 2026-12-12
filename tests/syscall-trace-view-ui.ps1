param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$trace = Join-Path $State 'reviewed calls.strace'
$first = Join-Path $State 'split trace.501'
$second = Join-Path $State 'split trace.502'
$clockBefore = Join-Path $State 'clock trace.601'
$clockAfter = Join-Path $State 'clock trace.602'
$working = Join-Path $State 'working diag.strace'
$failing = Join-Path $State 'failing diag.strace'
$openLabel = 'Open syscall trace' + [char]0x2026
$swapLabel = 'Swap working and failing traces'
$dot = ' ' + [char]0xb7 + ' '
$times = [char]0xd7
$combo = [System.Windows.Automation.ControlType]::ComboBox
$listItem = [System.Windows.Automation.ControlType]::ListItem
$expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$select = [System.Windows.Automation.SelectionItemPattern]::Pattern
$rawId = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'syscall-original-text')
$summaryId = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'syscall-summary-original-text')
$descriptorId = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'descriptor-original-text')
$workingId = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'comparison-working-original')
$failingId = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'comparison-failing-original')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$byListItem = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $listItem)
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-trace-paths.txt'
[IO.File]::WriteAllText($profiles, '{"profiles":{}}')
[IO.File]::WriteAllText($trace, @'
501 1740000000.000000 openat(AT_FDCWD, "/tmp/retry", O_RDONLY) = -1 ENOENT (No such file or directory) <0.000001>
501 1740000000.000100 openat(AT_FDCWD, "/tmp/retry", O_RDONLY) = 3</tmp/retry> <0.000002>
501 1740000000.001000 read(3</tmp/retry>, "a", 1) = 1 <0.000002>
501 1740000000.002000 read(3</tmp/retry>,  <unfinished ...>
502 1740000000.002100 execve("/usr/bin/cat", ["cat"], 0x0) = 0 <0.000005>
501 1740000000.003000 <... read resumed>"b", 1) = 1 <0.000003>
501 1740000000.004000 openat(AT_FDCWD, "/tmp/missing", O_RDONLY) = -1 ENOENT (No such file or directory) <0.000001>
501 1740000000.005000 close(3</tmp/retry>) = 0 <0.000001>
501 1740000000.006000 openat(AT_FDCWD, "/tmp/reused", O_WRONLY) = 3</tmp/reused> <0.000001>
501 1740000000.007000 write(3</tmp/reused>, "x", 1) = 1 <0.000001>
501 1740000000.008000 dup(3</tmp/reused>) = 7</tmp/reused> <0.000001>
501 1740000000.009000 close(7</tmp/reused>) = 0 <0.000001>
501 1740000000.010000 close(3</tmp/reused>) = 0 <0.000001>
'@ + [char]10)
[IO.File]::WriteAllText($first, '1793523600.005000 close(5</tmp/split>) = 0 <0.000002>' + [char]10)
[IO.File]::WriteAllText($second, '1793523599.995000 open("/tmp/split", O_RDONLY) = 5</tmp/split> <0.000003>' + [char]10)
[IO.File]::WriteAllText($clockBefore, @'
23:59:59.980000 open("/tmp/clock-split", O_RDONLY) = 5</tmp/clock-split>
23:59:59.985000 clone(child_stack=NULL, flags=SIGCHLD) = 602
00:00:00.020000 close(5</tmp/clock-split>) = 0
'@ + [char]10)
[IO.File]::WriteAllText($clockAfter, '00:00:00.010000 close(5</tmp/clock-split>) = 0' + [char]10)
[IO.File]::WriteAllText($working, @'
21 1700000000.000000 (+     0.000000) execve("/bin/diag", ["diag"], NULL) = 0 <0.000001>
21 1700000000.001000 (+     0.001000) openat(AT_FDCWD, "/tmp/settings", O_RDONLY) = 3</tmp/settings> <0.000001>
21 1700000000.002000 (+     0.001000) close(3</tmp/settings>) = 0 <0.000001>
21 1700000000.003000 (+     0.001000) openat(AT_FDCWD, "/tmp/data", O_RDONLY) = 3</tmp/data> <0.000001>
21 1700000000.004000 (+     0.001000) read(3</tmp/data>, "a", 1) = 1 <0.000001>
21 1700000000.005000 (+     0.001000) read(3</tmp/data>, "b", 1) = 1 <0.000001>
21 1700000000.006000 (+     0.001000) close(3</tmp/data>) = 0 <0.000001>
'@ + [char]10)
[IO.File]::WriteAllText($failing, @'
77      0.000000 execve("/bin/diag", ["diag"], NULL) = 0 <0.000001>
77      0.001000 openat(AT_FDCWD, "/tmp/settings", O_RDONLY) = -1 ENOENT (No such file or directory) <0.010001>
77      0.002000 openat(AT_FDCWD, "/tmp/data", O_RDONLY) = 8</tmp/data> <0.000001>
77      0.001000 read(8</tmp/data>, "a", 1) = 1 <0.000001>
77      0.002000 close(8</tmp/data>) = 0 <0.004001>
'@ + [char]10)
$before = [Convert]::ToBase64String([IO.File]::ReadAllBytes($trace))

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Open-DiagnosticFromPalette([string]$Name) {
    Click 'Command palette'
    Set-TraceField 'Search commands' $Name
    Invoke-PaletteResult $Name
}

function Open-Trace([string]$Text, [string]$Start = $openLabel) {
    Click $Start
    $dialog = Wait-Until 'owned trace file dialog' { Find-OwnedDialog 'Open syscall trace' }
    $null = Wait-Until 'enter trace source path' { [FixtureDialog]::SetFilename($dialog, $Text, '') }
    $null = Wait-Until 'select trace source' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'trace file dialog closes' { !(Find-OwnedDialog 'Open syscall trace') }
}

function Find-TraceGroup([string]$Pattern) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $byListItem)) {
        if ($item.Current.Name -like $Pattern) { return $item }
    }
}

function Raw-Text($Which = $rawId) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $raw = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $Which)
    if ($raw) { $raw.Current.Name }
}

function Format-ClientTime([long]$Milliseconds) {
    $instant = [DateTimeOffset]::FromUnixTimeMilliseconds($Milliseconds)
    [TimeZoneInfo]::ConvertTime($instant, [TimeZoneInfo]::Local).ToString(
        'yyyy-MM-dd HH:mm:ss.fff zzz', [Globalization.CultureInfo]::InvariantCulture)
}

function Set-TraceField([string]$Name, [string]$Text) {
    $null = Wait-Until "'$Name' accepts '$Text'" {
        try {
            $current = Find-Element $Name $edit -Visible
            if (!$current -or !$current.Current.IsEnabled) { return }
            $provider = $current.GetCurrentPattern($value)
            if ($provider.Current.Value -ceq $Text) { return $true }
            $provider.SetValue($Text)
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            # Reacquire the editor after WinUI updates the comparison.
        }
    }
}

function Apply-ChangeFilter([string]$Text) {
    Set-TraceField 'Filter syscall changes' $Text
    Click 'Apply change filter'
}

function Apply-TimingThresholds([string]$Milliseconds, [string]$Percent) {
    $durationName = 'Minimum timing change (ms)'
    $relativeName = 'Minimum share of slower call (%)'
    Set-TraceField $durationName $Milliseconds
    Set-TraceField $relativeName $Percent
    $null = Wait-Until 'both timing editors contain the values to apply' {
        try {
            $duration = Find-Element $durationName $edit -Visible
            $relative = Find-Element $relativeName $edit -Visible
            $duration -and $relative -and
                $duration.GetCurrentPattern($value).Current.Value -ceq $Milliseconds -and
                $relative.GetCurrentPattern($value).Current.Value -ceq $Percent
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            # Read the current values from the next published comparison view.
        }
    }
    Click 'Apply timing thresholds'
}

function Apply-TimeWindow([string]$From, [string]$Through) {
    $name = 'Syscall comparison time window'
    $group = Wait-Until 'time window controls' {
        $item = Find-Element $name
        if ($item -and $item.Current.IsEnabled) { $item }
    }
    $group.GetCurrentPattern($expand).Expand()
    Set-TraceField 'Time from (ms)' $From
    Set-TraceField 'Time through (ms)' $Through
    Click 'Apply time window'
    $group = Wait-Until 'the time window was applied' {
        $export = Find-Element ('Export comparison' + [char]0x2026) $button
        $item = Find-Element $name
        if ($export -and $export.Current.IsEnabled -and $item) { $item }
    }
    $group.GetCurrentPattern($expand).Collapse()
}

function Save-Comparison([string]$Destination, [switch]$Json) {
    Click ('Export comparison' + [char]0x2026)
    $dialog = Wait-Until 'owned comparison save dialog' { Find-OwnedDialog 'Save syscall comparison' }
    $format = if ($Json) { 'JSON report (*.json)' } else { 'Text report (*.txt)' }
    # Changing the filter can update the Shell's suggested extension after
    # the combo changes. Recheck both controls on the next dialog turn.
    $ready = @{ previous = $false }
    $null = Wait-Until "confirm $format and the comparison export path" {
        $current = [FixtureDialog]::SelectFileType($dialog, $format) -and
            [FixtureDialog]::SetCommonDialogFilename($dialog, $Destination)
        $confirmed = $current -and $ready.previous
        $ready.previous = $current
        $confirmed
    }
    $null = Wait-Until 'confirm comparison export' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'comparison save dialog closes' { !(Find-OwnedDialog 'Save syscall comparison') }
}

function Load-ComparisonSettings([string]$Source) {
    Click ('Load comparison settings' + [char]0x2026)
    $title = 'Load syscall comparison settings'
    $dialog = Wait-Until 'owned comparison settings dialog' { Find-OwnedDialog $title }
    $null = Wait-Until 'enter saved comparison report' {
        [FixtureDialog]::SetFilename($dialog, $Source, '')
    }
    $null = Wait-Until 'confirm comparison settings import' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'comparison settings dialog closes' { !(Find-OwnedDialog $title) }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    Open-DiagnosticFromPalette 'Syscall trace viewer'
    Open-Trace $trace
    $readGroup = Wait-Until 'two adjacent reads grouped with aggregate timing' {
        Find-TraceGroup "*PID 501*read*3</tmp/retry>*2$times*0.005 ms in calls*"
    }
    $readGroup.GetCurrentPattern($select).Select()
    $null = Wait-Until 'raw records include both sides of the resumed call' {
        $raw = Raw-Text
        $raw -and $raw.Contains('<unfinished ...>') -and
            $raw.Contains('<... read resumed>') -and $raw.Contains('Line 6')
    }

    Click 'Syscall timing summary'
    $readTiming = Wait-Until 'timing summary counts and ranks the grouped reads' {
        Find-TraceGroup 'read*2 calls*2 timed*total 0.005 ms*max 0.003 ms'
    }
    $readTiming.GetCurrentPattern($select).Select()
    $null = Wait-Until 'slowest read shows both source records' {
        $raw = Raw-Text $summaryId
        $raw -and $raw.Contains('<unfinished ...>') -and $raw.Contains('<... read resumed>') -and
            $raw.Contains('Line 4') -and $raw.Contains('Line 6')
    }
    $sortPicker = Wait-Until 'summary sort selector' { Find-Element 'Syscall summary sort' $combo }
    $sortPopup = $sortPicker.GetCurrentPattern($expand)
    $sortPopup.Expand()
    $sortErrors = Wait-Until 'error count ranking' { Find-Element 'Error count' $listItem -Visible }
    $sortErrors.GetCurrentPattern($select).Select()
    if ($sortPopup.Current.ExpandCollapseState -eq 'Expanded') { $sortPopup.Collapse() }
    $null = Wait-Until 'error ranking selects the call with most errors' {
        $raw = Raw-Text $summaryId
        $raw -and $raw.Contains('openat') -and $raw.Contains('Line 2')
    }
    Set-TraceField 'Summary PID' '502'
    Click 'Apply summary PID'
    $null = Wait-Until 'only the requested process is summarized' {
        (Find-TraceGroup 'execve*1 calls*1 timed*') -and !(Find-TraceGroup 'read*2 calls*')
    }
    Click 'Back to syscall groups'
    $null = Wait-Until 'returning to groups restores the selected raw records' {
        $raw = Raw-Text
        $raw -and $raw.Contains('<... read resumed>')
    }

    $picker = Wait-Until 'syscall filter selector' { Find-Element 'Syscall filter' $combo }
    $popup = $picker.GetCurrentPattern($expand)
    $popup.Expand()
    $errorFilter = Wait-Until 'error filter choice' { Find-Element 'Errors and abnormal exits' $listItem -Visible }
    $errorFilter.GetCurrentPattern($select).Select()
    if ($popup.Current.ExpandCollapseState -eq 'Expanded') { $popup.Collapse() }
    Click 'Apply filters'
    $null = Wait-Until 'error filtering shows observed retry and unresolved failure' {
        (Find-Element "2 groups${dot}Page 1 of 1") -and
        (Find-TraceGroup '*openat*"/tmp/retry"*ENOENT*Later success on same path*') -and
        (Find-TraceGroup '*openat*"/tmp/missing"*ENOENT*')
    }
    if (Find-TraceGroup '*read*0.005 ms in calls*') { throw 'A successful read survived error filtering' }

    Click 'File descriptors'
    Set-TraceField 'Search descriptor lifetimes' 'FD 3'
    Click 'Filter descriptors'
    $secondOpen = Wait-Until 'reused FD 3 appears as two separate closed lifetimes' {
        if ((Find-Element "2 descriptor lifetimes${dot}Page 1 of 1") -and
            (Find-TraceGroup '*/tmp/retry*PID 501*FD 3*Lifetime 1*Closed')) {
            Find-TraceGroup '*/tmp/reused*PID 501*FD 3*Lifetime 2*Closed'
        }
    }
    $secondOpen.GetCurrentPattern($select).Select()
    $null = Wait-Until 'new lifetime shows its own write and closing evidence' {
        $evidence = Raw-Text $descriptorId
        $evidence -and $evidence.Contains('write(3</tmp/reused>') -and
            $evidence.Contains('close(3</tmp/reused>)') -and !$evidence.Contains('/tmp/retry')
    }
    Click 'Show related lifetimes'
    $alias = Wait-Until 'duplicate is related only to the new open file' {
        if (Find-Element "2 descriptor lifetimes${dot}Page 1 of 1") {
            Find-TraceGroup '*/tmp/reused*PID 501*FD 7*Lifetime 3*Closed'
        }
    }
    $alias.GetCurrentPattern($select).Select()
    $null = Wait-Until 'original dup and close lines explain the alias' {
        $evidence = Raw-Text $descriptorId
        $evidence -and $evidence.Contains('Duplicated from lifetime 2') -and $evidence.Contains('close(7</tmp/reused>)')
    }
    Click 'Back to syscall groups'

    Open-Trace ('"' + $first + '" "' + $second + '"')
    $earlierTime = Format-ClientTime 1793523599995
    $laterTime = Format-ClientTime 1793523600005
    $later = Wait-Until 'split trace opens on the earlier record with its Windows time' {
        $raw = Raw-Text
        if ((Find-Element 'Files merged by epoch timestamp') -and $raw -and
            $raw.Contains("split trace.502${dot}Line 1${dot}$earlierTime") -and
            $raw.Contains('1793523599.995000 open')) {
            Find-TraceGroup '*PID 501*close*10.000 ms*'
        }
    }
    $later.GetCurrentPattern($select).Select()
    $null = Wait-Until 'later record uses the Windows offset in effect at that instant' {
        $raw = Raw-Text
        $raw -and $raw.Contains("split trace.501${dot}Line 1${dot}$laterTime") -and
            $raw.Contains('1793523600.005000 close')
    }

    Open-Trace ('"' + $clockAfter + '" "' + $clockBefore + '"')
    $null = Wait-Until 'time-of-day files merge across midnight with relative elapsed time' {
        $raw = Raw-Text
        (Find-Element 'Files merged by time of day') -and
        (Find-TraceGroup '*PID 602*close*+30.000 ms*') -and
        (Find-TraceGroup '*PID 601*close*+40.000 ms*') -and
        $raw -and $raw.Contains("clock trace.601${dot}Line 1") -and
        !$raw.Contains("Line 1${dot}") -and $raw.Contains('23:59:59.980000 open')
    }
    Click 'File descriptors'
    $childDescriptor = Wait-Until 'child descriptor inherited across midnight' {
        Find-TraceGroup '*/tmp/clock-split*PID 602*FD 5*Closed'
    }
    $childDescriptor.GetCurrentPattern($select).Select()
    $null = Wait-Until 'child lifetime links the original clone and the later close' {
        $evidence = Raw-Text $descriptorId
        $evidence -and $evidence.Contains('Inherited from lifetime 1') -and
            $evidence.Contains('23:59:59.985000 clone') -and $evidence.Contains('00:00:00.010000 close')
    }
    Click 'Back to syscall groups'

    Open-Trace $working
    $null = Wait-Until 'working trace replaces split inputs' {
        Find-TraceGroup '*PID 21*openat*"/tmp/settings"*OK*'
    }
    Open-Trace $failing ('Compare with failing trace' + [char]0x2026)
    $null = Wait-Until 'first divergence identifies the failed open and the per-call delta' {
        $left = Raw-Text $workingId
        $right = Raw-Text $failingId
        (Find-TraceGroup 'First divergence*Changed result*openat*"/tmp/settings"*') -and
            (Find-Element 'Selected call duration delta +10.000 ms') -and
            $left -and $right -and $left.Contains('3</tmp/settings>') -and
            $right.Contains('ENOENT') -and $left.Contains('(+     0.001000) openat') -and
            $right.Contains('77      0.001000 openat') -and $left.Contains('+1.000 ms from run start') -and
            $right.Contains('+1.000 ms from run start')
    }
    Click 'Use selected pair as time zero'
    $null = Wait-Until 'both records start at zero on the selected reference' {
        $left = Raw-Text $workingId
        $right = Raw-Text $failingId
        $left -and $right -and $left.Contains('+0.000 ms from timing reference') -and
            $right.Contains('+0.000 ms from timing reference')
    }
    Apply-ChangeFilter 'OPENAT enoent /BIN/DIAG'
    $null = Wait-Until 'filter narrows by syscall, errno, and executable' {
        $right = Raw-Text $failingId
        (Find-Element "1 matching change row${dot}Page 1 of 1") -and
            !(Find-TraceGroup 'Changed count*read*') -and
            $right -and $right.Contains('ENOENT')
    }
    $cliReport = & $Cli compare-syscall-traces --working $working --failing $failing --filter 'OPENAT enoent /BIN/DIAG' |
        ConvertFrom-Json
    $cliChange = $cliReport.changes[0]
    if ($LASTEXITCODE -ne 0 -or $cliReport.changes.Count -ne 1 -or !$cliChange.first_divergence -or
        $cliChange.syscall -cne 'openat' -or $cliChange.failing_evidence.errno -cne 'ENOENT' -or
        $cliChange.failing_evidence.elapsed_ns -ne 1000000 -or $cliChange.duration_delta_ms -ne 10) {
        throw 'The offline CLI and viewer disagreed on the first filtered syscall divergence'
    }
    Select-NativeComboItem 'Change type' 'Changed count' -Close
    $null = Wait-Until 'the selected change type intersects the already applied errno filter' {
        (Find-Element 'No changes match the filter.') -and
            !(Find-TraceGroup 'Changed result*openat*')
    }
    Apply-ChangeFilter 'read /TMP/DATA'
    $reads = Wait-Until 'FD reuse is normalized before comparing read counts' {
        Find-TraceGroup 'Changed count*read*/tmp/data*'
    }
    $reads.GetCurrentPattern($select).Select()
    $null = Wait-Until 'the excess read has its own evidence' {
        $left = Raw-Text $workingId
        $right = Raw-Text $failingId
        (Find-Element "Working 2${dot}Failing 1${dot}Count delta -1") -and
            $left -and $right -and $left.Contains('read(3</tmp/data>, "b"') -and
            $right.Contains('No corresponding call')
    }
    $missing = Find-Element 'Open failing evidence' $button
    if (!$missing -or $missing.Current.IsEnabled) {
        throw 'The missing counterpart offered a source jump'
    }
    Click 'Open working evidence'
    $workingReadTime = Format-ClientTime 1700000000005
    $workingReadHeader = [regex]::Escape("working diag.strace${dot}Line 6${dot}$workingReadTime")
    $null = Wait-Until 'working source marks the excess read next to the earlier read' {
        $raw = Raw-Text
        (Find-TraceGroup '*PID 21*read*/tmp/data*') -and
            $raw -and $raw.Contains('read(3</tmp/data>, "a"') -and
            ($raw -match "Comparison evidence\s+${workingReadHeader}\s+[^\r\n]+read\(3</tmp/data>, ") -and
            $raw.Contains('read(3</tmp/data>, "b"') -and !(Raw-Text $workingId)
    }
    Press-Key 0x79 # F10 closes the source tab.
    $null = Wait-Until 'comparison restores the selected excess sample' {
        (Find-Element 'Evidence 2 of 2') -and (Raw-Text $workingId) -and (Raw-Text $failingId)
    }
    Click 'Previous comparison evidence'
    $null = Wait-Until 'the aligned reads show each original descriptor number' {
        $left = Raw-Text $workingId
        $right = Raw-Text $failingId
        $left -and $right -and $left.Contains('read(3</tmp/data>, "a"') -and
            $right.Contains('read(8</tmp/data>, "a"') -and
            $left.Contains('+3.000 ms from timing reference') -and
            $right.Contains('+3.000 ms from timing reference')
    }
    Click 'Open failing evidence'
    $null = Wait-Until 'failing source opens at the corresponding read' {
        $raw = Raw-Text
        (Find-TraceGroup '*PID 77*read*/tmp/data*') -and
            $raw -and ($raw -match "Comparison evidence\s+failing diag.strace${dot}Line 4\s+") -and
            $raw.Contains('read(8</tmp/data>, "a"') -and !(Raw-Text $failingId)
    }
    Press-Key 0x79
    $null = Wait-Until 'comparison retains the prior selection and timing reference' {
        $left = Raw-Text $workingId
        (Find-Element 'Evidence 1 of 2') -and (Find-Element "1 matching change row${dot}Page 1 of 1") -and
            $left -and $left.Contains('+3.000 ms from timing reference')
    }
    $anchorButton = Find-Element 'Use selected pair as time zero' $button
    if (!$anchorButton -or $anchorButton.Current.IsEnabled) {
        throw 'A repeat count mismatch was offered as a timing reference'
    }
    Set-TraceField 'Filter syscall changes' '/unapplied/draft'
    $report = Join-Path $State 'comparison report.txt'
    Save-Comparison $report
    $null = Wait-Until 'text report is atomically published' { [IO.File]::Exists($report) }
    $saved = [IO.File]::ReadAllText($report)
    if (!$saved.Contains("Applied filter${dot}read /TMP/DATA") -or
        !$saved.Contains("Change type${dot}Changed count") -or
        !$saved.Contains("Reported changes${dot}1 of 4") -or
        !$saved.Contains("Count delta -1") -or
        !$saved.Contains("Timing reference${dot}openat${dot}Working working diag.strace line 2") -or
        !$saved.Contains('+3.000 ms from timing reference') -or
        !$saved.Contains('working diag.strace line 6') -or
        !$saved.Contains('read(3</tmp/data>, "a"') -or
        !$saved.Contains('read(8</tmp/data>, "a"') -or
        $saved.Contains('/tmp/settings') -or $saved.Contains('/unapplied/draft')) {
        throw "Comparison export did not capture the applied filter and selected evidence: $saved"
    }
    Save-Comparison $report
    $null = Wait-Until 'export refuses an existing destination' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        foreach ($control in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
                [System.Windows.Automation.Condition]::TrueCondition)) {
            if ($control.Current.Name.StartsWith('Could not save syscall comparison.')) { return $true }
        }
    }
    if ([IO.File]::ReadAllText($report) -cne $saved) { throw 'Export replaced an existing comparison file' }
    $jsonBase = Join-Path $State 'comparison structured report'
    Save-Comparison $jsonBase -Json
    try {
        $null = Wait-Until 'JSON report is published with the selected extension' {
            [IO.File]::Exists("$jsonBase.json")
        }
    } catch {
        $status = @(Get-NativeTextLabels) -match '^(Saved|Could not save) syscall comparison'
        $outputs = @(Get-ChildItem -LiteralPath $State -Filter 'comparison structured report*' -Name)
        throw "$_ Export status=[$status] Matching files=[$outputs]"
    }
    $structured = [IO.File]::ReadAllText("$jsonBase.json") | ConvertFrom-Json
    $change = $structured.changes[0]
    if ($structured.schema_version -ne 1 -or $structured.filter -cne 'read /TMP/DATA' -or
        $structured.change_kind -cne 'count' -or
        $structured.include_timing -or $structured.changes.Count -ne 1 -or $change.syscall -cne 'read' -or
        $change.count_delta -ne -1 -or $change.evidence_pair -ne 1 -or $change.evidence_pairs -ne 2 -or
        $structured.timing_anchor.syscall -cne 'openat' -or
        $structured.timing_anchor.working.file_number -ne 1 -or $structured.timing_anchor.failing.line -ne 2 -or
        $change.working_evidence.offset_from_anchor_ns -ne 3000000 -or
        $change.failing_evidence.offset_from_anchor_ns -ne 3000000 -or
        $change.working_evidence.sources[0].file_name -cne 'working diag.strace' -or
        $change.working_evidence.sources[0].line -ne 5 -or
        $change.failing_evidence.sources[0].file_name -cne 'failing diag.strace' -or
        $change.failing_evidence.sources[0].line -ne 4) {
        throw 'JSON export did not capture the applied filter and selected evidence pair'
    }
    Click $swapLabel
    $null = Wait-Until 'swap reverses the count and keeps the filter, draft, and anchor' {
        $draft = Find-Element 'Filter syscall changes' $edit
        (Find-Element "Working${dot}failing diag.strace") -and
            (Find-Element "Failing${dot}working diag.strace") -and
            (Find-Element "Working 1${dot}Failing 2${dot}Count delta +1") -and
            (Find-Element "1 matching change row${dot}Page 1 of 1") -and
            (Find-Element "Timing reference${dot}openat${dot}Working failing diag.strace line 2${dot}Failing working diag.strace line 2") -and
            $draft -and $draft.GetCurrentPattern($value).Current.Value -ceq '/unapplied/draft'
    }
    Click $swapLabel
    $null = Wait-Until 'swapping again restores the original roles and signs' {
        (Find-Element "Working${dot}working diag.strace") -and
            (Find-Element "Working 2${dot}Failing 1${dot}Count delta -1") -and
            (Find-Element "Timing reference${dot}openat${dot}Working working diag.strace line 2${dot}Failing failing diag.strace line 2")
    }
    Apply-ChangeFilter '/missing/filter/fixture'
    $null = Wait-Until 'a nonmatching filter clears stale comparison evidence' {
        (Find-Element 'No changes match the filter.') -and
            !(Find-TraceGroup 'Changed count*read*')
    }
    Click 'Use run starts'
    Select-NativeComboItem 'Change type' 'All change types' -Close
    Apply-ChangeFilter ''
    $null = Wait-Until 'clearing the filter restores the first divergence and all changes' {
        $right = Raw-Text $failingId
        (Find-TraceGroup 'First divergence*Changed result*openat*') -and
            (Find-TraceGroup 'Changed count*read*') -and $right -and $right.Contains('ENOENT') -and
            $right.Contains('+1.000 ms from run start')
    }
    Apply-ChangeFilter 'changed timing close /tmp/data'
    $null = Wait-Until 'timing-only changes stay hidden by default while filtering' {
        Find-Element 'No changes match the filter.'
    }
    $timing = Wait-Until 'timing-only change toggle' {
        Find-Element 'Include timing-only changes' ([System.Windows.Automation.ControlType]::CheckBox)
    }
    $timing.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $null = Wait-Until 'the timing toggle reveals only the timing change matching the filter' {
        (Find-TraceGroup 'Changed timing*close*/tmp/data*') -and
            (Find-Element 'Selected call duration delta +4.000 ms') -and
            !(Find-TraceGroup 'Changed count*read*')
    }
    Click 'Use selected pair as time zero'
    Apply-TimingThresholds '5' ''
    $null = Wait-Until 'the higher threshold hides the close change and retains its timing anchor' {
        (Find-Element "Applied timing thresholds${dot}5 ms and 25% of the slower call") -and
            (Find-Element 'No changes match the filter.') -and
            (Find-Element "Timing reference${dot}close${dot}Working working diag.strace line 7${dot}Failing failing diag.strace line 5")
    }
    Apply-TimingThresholds '4' '100'
    $null = Wait-Until 'the relative threshold can hide an otherwise qualifying duration' {
        (Find-Element "Applied timing thresholds${dot}4 ms and 100% of the slower call") -and
            (Find-Element 'No changes match the filter.')
    }
    Apply-TimingThresholds '4' '75'
    $null = Wait-Until 'an exactly matching minimum restores the timing change' {
        (Find-Element "Applied timing thresholds${dot}4 ms and 75% of the slower call") -and
            (Find-Element 'Selected call duration delta +4.000 ms') -and
            (Find-Element "1 matching change row${dot}Page 1 of 1")
    }
    Click $swapLabel
    $null = Wait-Until 'swap retains timing-only visibility and reverses the duration delta' {
        (Find-TraceGroup 'Changed timing*close*/tmp/data*') -and
            (Find-Element 'Selected call duration delta -4.000 ms') -and
            (Find-Element "1 matching change row${dot}Page 1 of 1") -and
            (Find-Element "Applied timing thresholds${dot}4 ms and 75% of the slower call") -and
            (Find-Element "Timing reference${dot}close${dot}Working failing diag.strace line 5${dot}Failing working diag.strace line 7")
    }
    $thresholdOutput = Join-Path $State 'custom timing thresholds.json'
    Save-Comparison $thresholdOutput -Json
    $exportStatus = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'text-export-status')
    $null = Wait-Until 'custom timing report saved' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $exportStatus)
        $element -and $element.Current.Name.StartsWith('Saved syscall comparison to ') -and
            [IO.File]::Exists($thresholdOutput)
    }
    $nativeTiming = [IO.File]::ReadAllText($thresholdOutput) | ConvertFrom-Json
    $offlineTiming = & $Cli compare-syscall-traces --working $failing --failing $working --include-timing `
        --min-timing-ms 4 --min-timing-percent 75 --filter 'changed timing close /tmp/data' --anchor '1:5,1:7' |
        ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $nativeTiming.timing_thresholds.minimum_delta_ns -ne 4000000 -or
        $nativeTiming.timing_thresholds.minimum_slower_percent -ne 75 -or
        $nativeTiming.changes[0].duration_delta_ms -ne -4 -or
        ($nativeTiming | ConvertTo-Json -Depth 10 -Compress) -cne ($offlineTiming | ConvertTo-Json -Depth 10 -Compress)) {
        throw 'Custom timing comparisons differ between the native export and CLI'
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($trace)) -cne $before) { throw 'The viewer changed the original trace' }
    Open-DiagnosticFromPalette 'Diagnostics overview'
    $recent = Wait-Until 'split trace remembered as a recent file set' {
        $item = Find-Element 'Reopen clock trace.601' $button
        if (!$item) { $item = Find-Element 'Reopen clock trace.602' $button }
        if ($item -and $item.Current.IsEnabled) { $item }
    }
    $openRecentLabel = $recent.Current.Name
    Choose-DiagnosticFileAction ($openRecentLabel.Substring('Reopen '.Length)) 'Copy paths'
    $paths = Wait-Until 'clipboard has the split trace paths' { Read-ClipboardFixture }
    $paths = $paths -split '\r\n'
    $catalog = [IO.File]::ReadAllText((Join-Path $env:W11TERM_DATA_DIR 'recent-diagnostics.json')) | ConvertFrom-Json
    $recorded = $catalog.entries | Where-Object {
        $_.paths.Count -eq 2 -and ('Reopen ' + [IO.Path]::GetFileName($_.paths[0])) -ceq $openRecentLabel
    }
    if ($paths.Count -ne 2 -or !$recorded -or
        ![FixtureDialog]::SameFile($paths[0], $recorded.paths[0]) -or
        ![FixtureDialog]::SameFile($paths[1], $recorded.paths[1])) {
        throw 'Copy paths did not preserve the split trace selection order'
    }
    Click $openRecentLabel
    $null = Wait-Until 'recent split trace retains both sources and their order' {
        $raw = Raw-Text
        (Find-Element 'Files merged by time of day') -and (Find-TraceGroup '*PID 602*close*+30.000 ms*') -and
        $raw -and $raw.Contains('clock trace.601')
    }
    Open-DiagnosticFromPalette 'Diagnostics overview'
    Choose-DiagnosticFileAction 'working diag.strace' 'Use as baseline'
    $null = Wait-Until 'saved syscall baseline selected' { Find-Element "Baseline${dot}working diag.strace" }
    Choose-DiagnosticFileAction 'failing diag.strace' 'Compare with baseline'
    $null = Wait-Until 'saved syscall comparison restores both original traces in order' {
        $left = Raw-Text $workingId
        $right = Raw-Text $failingId
        (Find-TraceGroup 'First divergence*Changed result*openat*"/tmp/settings"*') -and
        $left -and $right -and $left.Contains('working diag.strace') -and
        $right.Contains('failing diag.strace') -and $right.Contains('ENOENT')
    }
    Click $swapLabel
    $null = Wait-Until 'saved comparison reverses the failed open and its duration' {
        $left = Raw-Text $workingId
        $right = Raw-Text $failingId
        (Find-Element 'Selected call duration delta -10.000 ms') -and
            $left -and $right -and $left.Contains('ENOENT') -and $right.Contains('3</tmp/settings>')
    }
    Open-Trace $working ('Choose another failing trace' + [char]0x2026)
    $null = Wait-Until 'replacing the failing trace retains the swapped working trace' {
        $left = Raw-Text $workingId
        $right = Raw-Text $failingId
        (Find-Element 'Selected call duration delta -10.000 ms') -and
            $left -and $right -and $left.Contains('failing diag.strace') -and
            $right.Contains('working diag.strace')
    }
    Click 'Back to working trace'
    $null = Wait-Until 'syscall viewer returns to the swapped working trace' {
        (Find-TraceGroup '*PID 77*openat*"/tmp/settings"*ENOENT*') -and !(Raw-Text $workingId)
    }

    $manyBefore = Join-Path $State 'many timings before.strace'
    $manyAfter = Join-Path $State 'many timings after.strace'
    $enter = '5 execve("/bin/diag", ["diag"], NULL) = 0'
    $earlier = [Text.StringBuilder]::new()
    $later = [Text.StringBuilder]::new()
    $null = $earlier.AppendLine($enter)
    $null = $later.AppendLine($enter)
    for ($index = 0; $index -le 20000; $index++) {
        $call = '5 access("/jitter/' + $index + '", F_OK) = 0'
        $null = $earlier.AppendLine("$call <0.001000>")
        $null = $later.AppendLine("$call <0.005000>")
    }
    $null = $earlier.AppendLine('5 access("/late/settings", F_OK) = 0')
    $null = $later.AppendLine('5 access("/late/settings", F_OK) = -1 EACCES (Permission denied)')
    [IO.File]::WriteAllText($manyBefore, $earlier.ToString())
    [IO.File]::WriteAllText($manyAfter, $later.ToString())
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','syscall-trace',
        '--file',$manyBefore,'--compare-with',$manyAfter)
    $notice = 'Comparison reached its timing-only change limit. Some timing evidence is omitted.'
    $null = Wait-Until 'a late result remains visible without a timing limit warning' {
        (Find-TraceGroup 'First divergence*Changed result*access*"/late/settings"*') -and
            (Find-Element "1 change row${dot}Page 1 of 1") -and !(Find-Element $notice)
    }
    $timing = Wait-Until 'timing toggle for the large comparison' {
        Find-Element 'Include timing-only changes' ([System.Windows.Automation.ControlType]::CheckBox)
    }
    $timing.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $null = Wait-Until 'showing timing explains its limit and keeps the behavioral result selected' {
        $raw = Raw-Text $failingId
        (Find-Element $notice) -and $raw -and $raw.Contains('EACCES')
    }

    $summaryBefore = Join-Path $State 'summary working.strace'
    $summaryAfter = Join-Path $State 'summary failing.strace'
    [IO.File]::WriteAllText($summaryBefore, @'
21 execve("/bin/summary", ["summary"], NULL) = 0 <0.001000>
21 read(3, "ordinary", 8) = 8 <0.002000>
21 read(3, "working slowest", 15) = 15 <0.004000>
21 write(3, "failed", 6) = -1 EIO (Input/output error) <0.001000>
21 poll([], 0, 9) = 0 <0.009000>
21 openat(AT_FDCWD, "/appeared", O_RDONLY) = -1 ENOENT (No such file or directory) <0.003000>
21 openat(AT_FDCWD, "/appeared", O_RDONLY) = 4 <0.003000>
21 openat(AT_FDCWD, "/absent", O_RDONLY) = -1 ENOENT (No such file or directory) <0.003000>
22 read(8, "other working PID", 17) = 17 <0.050000>
'@ + [char]10)
    [IO.File]::WriteAllText($summaryAfter, @'
77 execve("/bin/summary", ["summary"], NULL) = 0 <0.001000>
77 read(17, "ordinary", 8) = 8 <0.004000>
77 read(17, "middle", 6) = 6 <0.006000>
77 read(17, "failing slowest", 15) = 15 <0.008000>
77 write(17, "sent", 4) = 4
77 openat(AT_FDCWD, "/existing", O_RDONLY) = 4 <0.003000>
77 openat(AT_FDCWD, "/blocked", O_RDONLY) = -1 EACCES (Permission denied) <0.003000>
77 openat(AT_FDCWD, "/absent", O_RDONLY) = -1 EACCES (Permission denied) <0.003000>
78 read(2, "other failing PID", 17) = 17 <0.100000>
'@ + [char]10)
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','syscall-trace',
        '--file',$summaryBefore,'--compare-with',$summaryAfter)
    Click 'Compare summaries'
    foreach ($scope in @(@('Working summary PID','21'), @('Failing summary PID','77'),
                         @('Filter syscall summary comparison',' READ '))) {
        Set-TraceField $scope[0] $scope[1]
    }
    Click 'Apply summary filters'
    $null = Wait-Until 'the aggregate view applies both PIDs and the syscall filter' {
        (Find-Element "1 syscall${dot}Page 1 of 1") -and
            (Find-Element "Working${dot}summary working.strace${dot}PID 21${dot}8 calls${dot}8 timed") -and
            (Find-Element "Failing${dot}summary failing.strace${dot}PID 77${dot}8 calls${dot}7 timed") -and
            (Find-Element "read${dot}Total duration +12.000 ms" $listItem) -and
            (Find-Element "Call delta +1${dot}Error delta +0${dot}Incomplete call delta +0") -and
            (Find-Element 'Slowest call delta +4.000 ms')
    }
    Select-NativeComboItem 'Syscall summary comparison sort' 'Change in slowest call'
    $null = Wait-Until 'changing rank keeps the selected syscall and scopes' {
        $row = Find-Element "read${dot}Slowest call +4.000 ms" $listItem
        $row -and $row.GetCurrentPattern($select).Current.IsSelected -and
            (Find-Element 'Total duration delta +12.000 ms')
    }
    foreach ($label in @('Working','Failing')) {
        Click "Open $($label.ToLowerInvariant()) slowest call"
        $line = if ($label -eq 'Working') { 3 } else { 4 }
        $null = Wait-Until "the $label slowest call opens at its original line" {
            $raw = Raw-Text
            $side = $label.ToLowerInvariant()
            $raw -and $raw.Contains('Comparison evidence') -and
                $raw.Contains("summary $side.strace${dot}Line $line") -and
                $raw.Contains("$side slowest")
        }
        Press-Key 0x79 # F10 closes the evidence tab.
        $null = Wait-Until 'closing evidence restores the aggregate selection' {
            Find-Element 'Total duration delta +12.000 ms'
        }
    }
    Set-TraceField 'Filter syscall summary comparison' 'openat'
    Click 'Apply summary filters'
    $null = Wait-Until 'errno counts change without changing the total error count' {
        (Find-Element "Call delta +0${dot}Error delta +0${dot}Incomplete call delta +0") -and
            (Find-Element "EACCES${dot}Working 0${dot}Failing 2")
    }
    Click 'Open first failing error'
    $null = Wait-Until 'the failing EACCES opens at its first original line' {
        $raw = Raw-Text
        $raw -and $raw.Contains("summary failing.strace${dot}Line 7") -and
            $raw.Contains('"/blocked"') -and $raw.Contains('EACCES')
    }
    Press-Key 0x79
    $null = Wait-Until 'closing failing evidence returns to the errno breakdown' {
        Find-Element "EACCES${dot}Working 0${dot}Failing 2"
    }
    Select-NativeComboItem 'Syscall error code' "ENOENT${dot}-2"
    $null = Wait-Until 'the working ENOENT has a matching later success' {
        (Find-Element "ENOENT${dot}Working 2${dot}Failing 0") -and
            (Find-Element "With a later matching success${dot}Working 1${dot}Failing 0")
    }
    Click 'Open first working error'
    $null = Wait-Until 'the working ENOENT opens at its first original line' {
        $raw = Raw-Text
        $raw -and $raw.Contains("summary working.strace${dot}Line 6") -and
            $raw.Contains('"/appeared"') -and $raw.Contains('ENOENT')
    }
    Press-Key 0x79
    $null = Wait-Until 'closing working evidence keeps the selected errno' {
        Find-Element "ENOENT${dot}Working 2${dot}Failing 0"
    }
    $summaryExport = Join-Path $State 'native summary comparison.json'
    Click ('Export summary comparison' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save syscall summary comparison'
    $null = Wait-Until 'choose the summary comparison destination' {
        [FixtureDialog]::SetFilename($dialog, $summaryExport, 'syscall-summary-comparison.json')
    }
    $null = Wait-Until 'confirm summary comparison export' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'summary comparison export completed' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $exportStatus)
        $element -and $element.Current.Name.StartsWith('Saved syscall summary comparison to ') -and
            [IO.File]::Exists($summaryExport)
    }
    $summaryCli = Join-Path $State 'offline summary comparison.json'
    $scope = @('--working',$summaryBefore,'--failing',$summaryAfter,'--working-pid','21',
        '--failing-pid','77','--filter','openat','--sort','slowest','--output-file',$summaryCli)
    $null = & $Cli compare-syscall-summaries @scope
    if ($LASTEXITCODE -ne 0 -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($summaryCli)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($summaryExport))) {
        throw 'Native and CLI aggregate syscall comparisons differ'
    }
    Set-TraceField 'Filter syscall summary comparison' 'write'
    Click 'Apply summary filters'
    $null = Wait-Until 'incomplete timing coverage leaves the delta unavailable' {
        (Find-Element 'Total duration delta unavailable') -and
            (Find-Element "Call delta +0${dot}Error delta -1${dot}Incomplete call delta +0")
    }
    Click 'Back to call comparison'
    $null = Wait-Until 'the detailed call comparison returns to the same traces' {
        (Find-Element "Working${dot}summary working.strace") -and
            (Find-Element "Failing${dot}summary failing.strace") -and
            (Find-Element 'Filter syscall changes' $edit)
    }

    $trustBefore = Join-Path $State 'alignment working.strace'
    $trustAfter = Join-Path $State 'alignment failing.strace'
    [IO.File]::WriteAllText($trustBefore, @'
21 execve("/bin/diag", ["diag"], NULL) = 0
21 access("/tmp/known", R_OK) = 0
21 read(90</tmp/recovered>, "a", 1) = 1
'@ + [char]10)
    [IO.File]::WriteAllText($trustAfter, @'
77 execve("/bin/diag", ["diag"], NULL) = 0
77 access("/tmp/known", R_OK) = -1 EACCES (Permission denied)
77 read(4</tmp/recovered>, "a", 1) = -1 EBADF (Bad file descriptor)
'@ + [char]10)
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','syscall-trace',
        '--file',$trustBefore,'--compare-with',$trustAfter)
    $null = Wait-Until 'both result changes remain visible before alignment filtering' {
        (Find-TraceGroup '*Changed result*access*/tmp/known*') -and
            (Find-TraceGroup '*Changed result*read*/tmp/recovered*Match uncertain*')
    }
    Select-NativeComboItem 'Change type' 'Changed result' -Close
    Select-NativeComboItem 'Alignment confidence' 'Uncertain only' -Close
    $null = Wait-Until 'uncertain-only keeps the result row with unresolved descriptor history' {
        $right = Raw-Text $failingId
        (Find-Element "1 matching change row${dot}Page 1 of 1") -and $right -and
            $right.Contains('EBADF') -and !(Find-TraceGroup '*Changed result*access*/tmp/known*')
    }
    $alignmentReport = Join-Path $State 'alignment comparison.json'
    Save-Comparison $alignmentReport -Json
    $null = Wait-Until 'alignment comparison export' { [IO.File]::Exists($alignmentReport) }
    $report = [IO.File]::ReadAllText($alignmentReport) | ConvertFrom-Json
    if ($report.alignment_filter -cne 'uncertain' -or $report.change_kind -cne 'result' -or
        $report.changes.Count -ne 1 -or !$report.changes[0].uncertain -or
        $report.changes[0].failing_evidence.errno -cne 'EBADF') {
        throw 'The viewer exported a change outside the selected alignment and type'
    }
    Select-NativeComboItem 'Alignment confidence' 'Reliable only' -Close
    $null = Wait-Until 'reliable-only selects the access result and hides the uncertain read' {
        $right = Raw-Text $failingId
        (Find-Element "1 matching change row${dot}Page 1 of 1") -and $right -and
            $right.Contains('EACCES') -and !(Find-TraceGroup '*Changed result*read*/tmp/recovered*')
    }
    Click $swapLabel
    $null = Wait-Until 'alignment scope survives a run swap' {
        $left = Raw-Text $workingId
        (Find-Element "Working${dot}alignment failing.strace") -and $left -and
            $left.Contains('EACCES') -and !(Find-TraceGroup '*Changed result*read*/tmp/recovered*')
    }

    $windowBefore = Join-Path $State 'time window working.strace'
    $windowAfter = Join-Path $State 'time window failing.strace'
    [IO.File]::WriteAllText($windowBefore, @'
21 1700000000.000000 execve("/bin/diag", ["diag"], NULL) = 0
21 1700000000.001000 access("/tmp/settings", R_OK) = 0
21 1700000000.003000 access("/tmp/settings", R_OK) = 0
21 1700000000.005000 access("/tmp/settings", R_OK) = 0
21 1700000000.006000 access("/tmp/phase-ready", R_OK) = 0
21 1700000000.007000 access("/tmp/untimed", R_OK) = 0
'@ + [char]10)
    [IO.File]::WriteAllText($windowAfter, @'
77 1800000000.000000 execve("/bin/diag", ["diag"], NULL) = 0
77 1800000000.001500 access("/tmp/settings", R_OK) = -1 ENOENT (Missing)
77 1800000000.003000 access("/tmp/settings", R_OK) = -1 EACCES (Denied)
77 1800000000.005000 access("/tmp/settings", R_OK) = -1 EPERM (Forbidden)
77 1800000000.006500 access("/tmp/phase-ready", R_OK) = 0
77 access("/tmp/untimed", R_OK) = -1 EROFS (Read-only)
'@ + [char]10)
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','syscall-trace',
        '--file',$windowBefore,'--compare-with',$windowAfter)
    $null = Wait-Until 'time window comparison with two changed groups' {
        (Find-TraceGroup '*Changed result*access*/tmp/settings*') -and
            (Find-TraceGroup '*Changed result*access*/tmp/untimed*')
    }
    Set-TraceField 'Filter syscall changes' 'ENOENT'
    Apply-TimeWindow '3' '3'
    $null = Wait-Until 'time window selects the second pair with the query still in draft' {
        $right = Raw-Text $failingId
        (Find-Element "1 matching change row${dot}Page 1 of 1") -and
            (Find-Element 'Evidence 2 of 3') -and $right -and $right.Contains('EACCES')
    }
    Click 'Previous comparison evidence'
    $null = Wait-Until 'evidence navigation identifies a pair outside the filter' {
        (Find-Element 'Evidence 1 of 3') -and
            (Find-Element 'This pair falls outside the applied change filters.')
    }
    $windowReport = Join-Path $State 'time window comparison.json'
    Save-Comparison $windowReport -Json
    $null = Wait-Until 'time window JSON export' { [IO.File]::Exists($windowReport) }
    $report = [IO.File]::ReadAllText($windowReport) | ConvertFrom-Json
    if ($report.filter -cne '' -or $report.time_window.from_ns -ne 3000000 -or
        $report.time_window.through_ns -ne 3000000 -or $report.unplaced_time_changes -ne 1 -or
        $report.changes.Count -ne 1 -or $report.changes[0].evidence_pair -ne 2 -or
        $report.changes[0].failing_evidence.errno -cne 'EACCES') {
        throw 'The viewer exported evidence outside the applied time window'
    }
    $replayed = & $Cli compare-syscall-traces --working $windowBefore --failing $windowAfter --options-from-report $windowReport |
        ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $replayed.time_window.from_ns -ne 3000000 -or
        $replayed.unplaced_time_changes -ne 1 -or $replayed.changes.Count -ne 1 -or
        $replayed.changes[0].failing_evidence.errno -cne 'EACCES') {
        throw 'Replaying a viewer export did not restore its applied time window'
    }
    $windowText = Join-Path $State 'time window comparison.txt'
    Save-Comparison $windowText
    $null = Wait-Until 'time window text export' { [IO.File]::Exists($windowText) }
    $text = [IO.File]::ReadAllText($windowText)
    if (!$text.Contains("Time window${dot}From 3 ms through 3 ms") -or
        !$text.Contains('1 change has no confirmed placement in this time window.') -or
        !$text.Contains("Evidence for change 1${dot}pair 2 of 3")) {
        throw 'The text export omitted applied time bounds, unknown placement, or matching evidence'
    }
    Click 'Next comparison evidence'
    Click 'Use selected pair as time zero'
    $null = Wait-Until 'changing time zero recomputes the active window' {
        (Find-Element 'No changes match the filter.') -and
            (Find-Element "Timing reference${dot}access${dot}Working time window working.strace line 3${dot}Failing time window failing.strace line 3")
    }
    Apply-TimeWindow '0' '0'
    $null = Wait-Until 'zero-width range includes the active timing anchor' {
        $right = Raw-Text $failingId
        (Find-Element 'Evidence 2 of 3') -and $right -and
            $right.Contains('EACCES') -and $right.Contains('+0.000 ms from timing reference')
    }
    Click $swapLabel
    $null = Wait-Until 'the zero-width range and anchor survive a run swap' {
        $left = Raw-Text $workingId
        (Find-Element "Working${dot}time window failing.strace") -and $left -and
            $left.Contains('EACCES') -and $left.Contains('+0.000 ms from timing reference')
    }
    Click 'Use run starts'
    $null = Wait-Until 'the window returns to run-relative timing after the anchor is cleared' {
        Find-Element 'No changes match the filter.'
    }
    Apply-ChangeFilter 'ENOENT'
    Apply-TimeWindow '' ''
    $null = Wait-Until 'clearing the bounds retains the applied errno filter' {
        $left = Raw-Text $workingId
        (Find-Element 'Evidence 1 of 3') -and $left -and $left.Contains('ENOENT')
    }
    Apply-ChangeFilter ''
    Apply-TimeWindow '-3' '-3'
    $null = Wait-Until 'a negative run-relative window has no matching calls' {
        Find-Element 'No changes match the filter.'
    }
    $findReference = 'Find timing reference' + [char]0x2026
    Click $findReference
    Set-TraceField 'Find aligned syscall pairs' 'access /tmp/untimed'
    Click 'Search timing references'
    $null = Wait-Until 'a pair without usable time cannot be a timing reference' {
        (Find-Element 'No reliably aligned pairs with usable times match.') -and
            !(Find-Element 'Use timing reference' $button).Current.IsEnabled
    }
    Click 'Back to syscall comparison'
    $null = Wait-Until 'closing the picker preserves the comparison window' {
        Find-Element 'No changes match the filter.'
    }
    Click $findReference
    Set-TraceField 'Find aligned syscall pairs' 'ACCESS /tmp/'
    Click 'Search timing references'
    $phase = Wait-Until 'an unchanged phase marker is available in the picker' {
        Find-TraceGroup "*access*/tmp/phase-ready*Working 1:5${dot}Failing 1:5"
    }
    $phase.GetCurrentPattern($select).Select()
    $null = Wait-Until 'the unchanged phase marker is selected' {
        $item = Find-TraceGroup '*access*/tmp/phase-ready*'
        $item -and $item.GetCurrentPattern($select).Current.IsSelected
    }
    Click 'Use timing reference'
    $null = Wait-Until 'the unchanged phase marker reanchors the active time window' {
        $right = Raw-Text $failingId
        (Find-Element "Timing reference${dot}access${dot}Working time window failing.strace line 5${dot}Failing time window working.strace line 5") -and
            (Find-Element 'Evidence 2 of 3') -and $right -and
            $right.Contains('-3.000 ms from timing reference') -and
            !(Find-TraceGroup '*Changed result*access*/tmp/phase-ready*')
    }

    $savedSettings = Join-Path $State 'recorded comparison settings.json'
    $settingsArgs = @('compare-syscall-traces','--working',$windowAfter,'--failing',$windowBefore,
        '--filter','EACCES','--change-kind','result','--alignment','reliable','--working-pid','77','--failing-pid','21',
        '--include-timing','--min-timing-ms','0.200001','--min-timing-percent','19','--anchor','1:5,1:5',
        '--time-from-ms','-3.000001','--time-through-ms','-3','--output-file',$savedSettings)
    $null = & $Cli @settingsArgs
    if ($LASTEXITCODE -ne 0 -or ![IO.File]::Exists($savedSettings)) {
        throw 'Could not create the comparison report for the settings import'
    }
    Click 'Use run starts'
    Set-TraceField 'Filter syscall changes' 'ENOENT'
    Load-ComparisonSettings $savedSettings
    $null = Wait-Until 'settings import restores the filter, exact timing, and reanchored evidence' {
        $left = Raw-Text $workingId
        $query = Find-Element 'Filter syscall changes' $edit
        $minimum = Find-Element 'Minimum timing change (ms)' $edit
        (Find-Element 'Loaded comparison settings') -and $left -and $left.Contains('EACCES') -and
            (Find-Element 'Evidence 2 of 3') -and
            (Find-Element "Applied timing thresholds${dot}0.200001 ms and 19% of the slower call") -and
            $query -and $query.GetCurrentPattern($value).Current.Value -ceq 'EACCES' -and
            $minimum -and $minimum.GetCurrentPattern($value).Current.Value -ceq '0.200001'
    }
    $restoredSettings = Join-Path $State 'restored comparison settings.json'
    Save-Comparison $restoredSettings -Json
    $null = Wait-Until 'restored settings JSON export' { [IO.File]::Exists($restoredSettings) }
    $restored = [IO.File]::ReadAllText($restoredSettings) | ConvertFrom-Json
    if ($restored.filter -cne 'EACCES' -or $restored.change_kind -cne 'result' -or
        $restored.alignment_filter -cne 'reliable' -or $restored.working_pid_filter -ne 77 -or
        $restored.failing_pid_filter -ne 21 -or !$restored.include_timing -or
        $restored.timing_thresholds.minimum_delta_ns -ne 200001 -or
        $restored.timing_thresholds.minimum_slower_percent -ne 19 -or
        $restored.time_window.from_ns -ne -3000001 -or $restored.time_window.through_ns -ne -3000000 -or
        $restored.timing_anchor.working.line -ne 5 -or $restored.timing_anchor.failing.line -ne 5 -or
        $restored.changes.Count -ne 1 -or $restored.changes[0].working_evidence.errno -cne 'EACCES') {
        throw 'The viewer did not round-trip the applied report options'
    }
    Click 'Use run starts'
    Load-ComparisonSettings $restoredSettings
    $null = Wait-Until 'a settings report exported by the viewer also restores the anchor' {
        (Find-Element 'Loaded comparison settings') -and (Find-Element 'Evidence 2 of 3')
    }
    $badSettings = Join-Path $State 'unresolvable comparison settings.json'
    $restored.timing_anchor.working.line = 999
    $restored.filter = 'ENOENT'
    [IO.File]::WriteAllText($badSettings, ($restored | ConvertTo-Json -Depth 16))
    Load-ComparisonSettings $badSettings
    $null = Wait-Until 'unresolvable report keeps the previous working settings' {
        $left = Raw-Text $workingId
        $query = Find-Element 'Filter syscall changes' $edit
        (Find-Element "Could not load comparison settings${dot}The report's timing reference must identify a reliably aligned call with a usable time in each trace") -and
            $left -and $left.Contains('EACCES') -and
            $query -and $query.GetCurrentPattern($value).Current.Value -ceq 'EACCES'
    }

    $oversizedSettings = Join-Path $State 'oversized comparison settings.json'
    try {
        $oversized = [IO.File]::Open($oversizedSettings, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
        try { $oversized.SetLength(256MB + 1) } finally { $oversized.Dispose() }
        Load-ComparisonSettings $oversizedSettings
        $null = Wait-Until 'oversized report keeps the previous comparison visible' {
            $left = Raw-Text $workingId
            $query = Find-Element 'Filter syscall changes' $edit
            (@(Get-NativeTextLabels) -like 'Could not load comparison settings*Syscall comparison report exceeds 256 MiB*') -and
                (Find-Element 'Evidence 2 of 3') -and $left -and $left.Contains('EACCES') -and
                $query -and $query.GetCurrentPattern($value).Current.Value -ceq 'EACCES'
        }
    } finally {
        [IO.File]::Delete($oversizedSettings)
    }

    $processBefore = Join-Path $State 'process working.strace'
    $processAfter = Join-Path $State 'process failing.strace'
    [IO.File]::WriteAllText($processBefore, @'
21 execve("/bin/launcher-a", ["a"], NULL) = 0
21 clone(flags=SIGCHLD) = 22
22 execve("/bin/worker", ["worker"], NULL) = 0
22 access("/tmp/settings", R_OK) = 0
31 execve("/bin/launcher-b", ["b"], NULL) = 0
31 clone(flags=SIGCHLD) = 32
32 execve("/bin/worker", ["worker"], NULL) = 0
32 access("/tmp/settings", R_OK) = 0
'@ + [char]10)
    [IO.File]::WriteAllText($processAfter, @'
81 execve("/bin/launcher-a", ["a"], NULL) = 0
81 clone(flags=SIGCHLD) = 82
82 execve("/bin/worker", ["worker"], NULL) = 0
82 access("/tmp/settings", R_OK) = -1 EACCES (Denied)
82 access("/tmp/added", R_OK) = 0
91 execve("/bin/launcher-b", ["b"], NULL) = 0
91 clone(flags=SIGCHLD) = 92
92 execve("/bin/worker", ["worker"], NULL) = 0
92 access("/tmp/settings", R_OK) = -1 ENOENT (Missing)
'@ + [char]10)
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','syscall-trace',
        '--file',$processBefore,'--compare-with',$processAfter)
    $scope = Wait-Until 'both workers and their process filter' {
        if ((Find-TraceGroup '*Changed result*/tmp/settings*Working PID 22*Failing PID 82*') -and
            (Find-TraceGroup '*Changed result*/tmp/settings*Working PID 32*Failing PID 92*')) {
            Find-Element 'Syscall comparison process filter'
        }
    }
    $scope.GetCurrentPattern($expand).Expand()
    Set-TraceField 'Working PID filter' '22'
    Set-TraceField 'Failing PID filter' '92'
    Click 'Apply process filter'
    $null = Wait-Until 'different workers cannot be used as a single process pair' {
        (Find-Element 'Working PID 22 and failing PID 92 do not form a process pair') -and
            (Find-TraceGroup '*Changed result*Working PID 32*Failing PID 92*')
    }
    Set-TraceField 'Failing PID filter' '82'
    Click 'Apply process filter'
    $null = Wait-Until 'the process filter retains the added call in the selected worker' {
        (Find-Element "2 matching change rows${dot}Page 1 of 1") -and
            (Find-TraceGroup '*Added call*/tmp/added*Working PID 22*Failing PID 82*') -and
            !(Find-TraceGroup '*Changed result*Working PID 32*Failing PID 92*')
    }
    (Find-Element 'Syscall comparison process filter').GetCurrentPattern($expand).Collapse()
    $processReport = Join-Path $State 'process comparison.json'
    Save-Comparison $processReport -Json
    $null = Wait-Until 'process filter JSON export' { [IO.File]::Exists($processReport) }
    $report = [IO.File]::ReadAllText($processReport) | ConvertFrom-Json
    if ($report.working_pid_filter -ne 22 -or $report.failing_pid_filter -ne 82 -or
        $report.changes.Count -ne 2 -or @($report.changes | Where-Object { $_.working_pid -ne 22 -or $_.failing_pid -ne 82 }).Count -ne 0) {
        throw 'The viewer exported a different process pair'
    }
    Click $swapLabel
    $null = Wait-Until 'the process filter follows its runs after a swap' {
        (Find-Element "Filter by process${dot}Working PID 82${dot}Failing PID 22") -and
            (Find-TraceGroup '*Missing call*/tmp/added*Working PID 82*Failing PID 22*') -and
            !(Find-TraceGroup '*Changed result*Working PID 92*Failing PID 32*')
    }
} finally {
    Close-FixtureApp $app
}
