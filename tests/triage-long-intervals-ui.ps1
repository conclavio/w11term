param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
$dot = ' ' + [char]0xb7 + ' '
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'pinned-comparison.txt'
$group = "After intervals 297$([char]0x2013)300"
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern

function Count-Readings {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'triage-reading')
    $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $id).Count
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',(Join-Path $State 'after.json'))
    Click "Inspect render worker${dot}PID 42${dot}90.0% peak CPU"
    $null = Wait-Until 'the saved CPU ranking opens the exact process and its recorded peak' {
        (Find-Element "Interval 299${dot}pidstat${dot}stdout line 300") -and
            (Find-Element 'PID 42 process CPU chart') -and
            (Test-TriageReading 'UID PID %CPU Command' '1000 42 90.0 render worker' '00:04:59') -and
            !(Find-Element 'Show recorded CPU for PID 42' $button)
    }
    Click 'Pin interval as baseline'
    $null = Wait-Until 'pin the peak without copying data' {
        (Find-Element "Pinned interval 299${dot}Choose another reading to compare.") -and
        !(Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE)
    }
    Click "PID 42 intervals 257$([char]0x2013)264${dot}Peak 75.0% CPU${dot}8 of 8 reported intervals observed"
    $null = Wait-Until 'an earlier group follows the same PID with the correct line and clock' {
        (Find-Element "Interval 262${dot}pidstat${dot}stdout line 263") -and
            (Find-Element "%CPU${dot}Pinned 90.0${dot}Current 75.0${dot}Change -15 pp") -and
            (Test-TriageReading 'UID PID %CPU Command' '1000 42 75.0 render worker' '00:04:22')
    }
    Click 'Previous reading'
    $null = Wait-Until 'a lower process reading still shows the calculation' {
        (Find-Element "Interval 261${dot}pidstat${dot}stdout line 262") -and
            (Find-Element "%CPU${dot}Pinned 90.0${dot}Current 40.0${dot}Change -50 pp") -and
            (Find-Element '%CPU = process CPU usage (100% is one logical CPU)') -and
            (Test-TriageReading 'UID PID %CPU Command' '1000 42 40.0 render worker' '00:04:21')
    }
    Click 'Jump to peak'
    $null = Wait-Until 'the recorded process peak stays the original first maximum' {
        (Find-Element "Interval 299${dot}pidstat${dot}stdout line 300") -and
        !(Find-Element 'Copy column comparison' $button)
    }
    Click 'Back to triage report'
    Click 'Show evidence for Peak CPU busy'
    $reportGroup = "vmstat intervals 297$([char]0x2013)300${dot}Peak 90.0%${dot}4 of 4 reported intervals observed${dot}Report peak"
    $null = Wait-Until 'a single report has an interactive chart and just the measured peak row' {
        (Find-Element 'CPU busy by interval') -and (Find-Element $reportGroup $button) -and
            (Find-Element "Evidence${dot}vmstat output line 301") -and (Count-Readings) -eq 1
    }
    Click $reportGroup
    $null = Wait-Until 'the last group opens its original peak, with the fields and nearby rows' {
        (Find-Element "Interval 299${dot}vmstat${dot}stdout line 301") -and
            (Find-Element 'Pin interval as baseline' $button) -and
            (Find-Element '301: 1 0 90 0 10') -and (Test-TriageReading 'r b us sy id' '1 0 90 0 10')
    }
    Click 'Pin interval as baseline'
    Click 'Next reading'
    $null = Wait-Until 'next reading stops at the final observed row' {
        (Find-Element "Interval 300${dot}vmstat${dot}stdout line 302") -and
            (Find-Element "vmstat intervals 297$([char]0x2013)300${dot}Peak 90.0%${dot}4 of 4 reported intervals observed${dot}Selected interval 300${dot}Pinned interval 299" $button) -and
            !(Find-Element 'Next reading' $button).Current.IsEnabled
    }
    $readings = (Find-Element 'Go to report reading').GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern)
    $readings.SetValue(258)
    $null = Wait-Until 'a numbered jump reaches an interior reading below its group peak' {
        (Find-Element "Interval 258${dot}vmstat${dot}stdout line 260") -and
            (Find-Element "us${dot}Pinned 90${dot}Current 10${dot}Change -80 pp") -and
            (Test-TriageReading 'r b us sy id' '1 0 10 0 90')
    }
    Click 'Copy column comparison'
    $null = Wait-Until 'copy keeps the pinned interval first with both original line numbers' {
        if (!(Find-Element 'Copied column comparison')) { return }
        $copy = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE)
        $copy.StartsWith("vmstat${dot}Pinned interval 299 (line 301)${dot}Current interval 258 (line 260)") -and
            $copy.Contains('| us | 90 | 10 | -80 pp |') -and !$copy.Contains('pidstat')
    }
    Click 'Clear pinned interval'
    $null = Wait-Until 'unpin removes the marker without changing groups' {
        (Find-Element "vmstat intervals 297$([char]0x2013)300${dot}Peak 90.0%${dot}4 of 4 reported intervals observed" $button) -and
            (Find-Element "vmstat intervals 257$([char]0x2013)264${dot}Peak 75.0%${dot}8 of 8 reported intervals observed${dot}Selected interval 258" $button)
    }
    $null = Wait-Until 'clearing the baseline leaves the current interval in place' {
        (Find-Element 'Pin interval as baseline' $button) -and
        (Find-Element "Interval 258${dot}vmstat${dot}stdout line 260") -and
        !(Find-Element 'Copy column comparison' $button)
    }
    Click 'Jump to peak'
    $null = Wait-Until 'return to the measured peak and its guide' {
        (Find-Element "Interval 299${dot}vmstat${dot}stdout line 301") -and
            !(Find-Element 'Jump to peak' $button).Current.IsEnabled -and
            (Find-Element 'CPU busy = us (user) + sy (system)')
    }
    Click 'Previous source line'
    $null = Wait-Until 'a neighboring source row loses the interval and the peak guide' {
        (Find-Element "vmstat${dot}stdout line 300") -and !(Find-Element 'CPU busy = us (user) + sy (system)') -and
            !(Find-Element 'Previous reading' $button)
    }
    Click 'Back to triage finding'
    $null = Wait-Until 'return from the source restores the same selected finding' {
        (Find-Element "Selected finding${dot}Peak CPU busy") -and (Find-Element $reportGroup $button)
    }
    Click "vmstat intervals 257$([char]0x2013)264${dot}Peak 75.0%${dot}8 of 8 reported intervals observed"
    $null = Wait-Until 'a different group opens its own measured row with headers' {
        (Find-Element "Interval 262${dot}vmstat${dot}stdout line 264") -and
            (Find-Element '264: 1 0 75 0 25') -and (Test-TriageReading 'r b us sy id' '1 0 75 0 25')
    }
    Click 'Go back in active view'
    $null = Select-NativeComboItem 'Triage resources' 'Disk' -Close
    Click 'Show evidence for Peak device busy time'
    Click "iostat interval 3${dot}80.0%${dot}Peak"
    Click 'Previous reading'
    $null = Wait-Until 'previous device reading skips a missing interval, preserving zero and the device' {
        (Find-Element "Interval 1${dot}iostat${dot}stdout line 2") -and
            !(Find-Element 'Previous reading' $button).Current.IsEnabled -and
            (Test-TriageReading 'Device %util' 'sda 0')
    }
    Click 'Pin interval as baseline'
    $null = Select-NativeComboItem 'Report interval' "Interval 3${dot}80.0%" -Close
    $null = Wait-Until 'picker keeps the original ordinal and peak disk' {
        (Find-Element "Interval 3${dot}iostat${dot}stdout line 9") -and
            (Find-Element "iostat interval 1${dot}0.0%${dot}Pinned" $button) -and
            (Find-Element "iostat interval 2${dot}No valid reading") -and
            !(Find-Element "iostat interval 2${dot}No valid reading" $button) -and
            (Find-Element "iostat interval 3${dot}80.0%${dot}Selected" $button) -and
            (Find-Element "iostat${dot}Pinned interval 1 (line 2)${dot}Current interval 3 (line 9)") -and
            (Find-Element "%util${dot}Pinned 0${dot}Current 80${dot}Change +80 pp") -and
            (Test-TriageReading 'Device %util' 'sda 80')
    }
    Click 'Previous reading'
    Click 'Next source line'
    $null = Wait-Until 'line movement still permits inspecting another device without the peak label' {
        (Find-Element "iostat${dot}stdout line 3") -and (Find-Element '3: sdb 75') -and
            !(Find-Element 'iostat measurement chart') -and
            !(Find-Element 'Clear pinned interval' $button) -and !(Find-Element 'Copy column comparison' $button) -and
            !(Find-Element 'Jump to peak' $button)
    }
    Click 'Back to triage finding'
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',(Join-Path $State 'before.json'),'--compare-with',(Join-Path $State 'after.json'))
    Set-Field 'Filter triage comparisons' 'vmstat busy'
    Set-NativeExpansion 'CPU busy by interval' $true
    $null = Wait-Until 'overview keeps both peaks and does not build hundreds of readings' {
        (Find-Element 'of 300') -and (Find-Element 'Go to interval') -and
        !(Find-Element 'Previous interval' $button).Current.IsEnabled -and
        (Count-Readings) -eq 2
    }
    Click "Largest increase${dot}Interval 261${dot}+30.0 pp"
    $null = Wait-Until 'the paired rise is inside the group, away from its peak' {
        (Find-Element 'Inspect After vmstat interval 261 stdout line 263' $button) -and
        (Find-Element "Interval 261${dot}10.0% $([char]0x2192) 40.0%${dot}+30.0 pp")
    }
    Click "Largest decrease${dot}Interval 260${dot}-40.0 pp"
    $null = Wait-Until 'the paired decrease is in the same group' {
        (Find-Element 'Inspect Before vmstat interval 260 stdout line 262' $button) -and
        (Find-Element "Interval 260${dot}50.0% $([char]0x2192) 10.0%${dot}-40.0 pp")
    }
    Click "$group${dot}Peak 90.0%${dot}4 of 4 reported intervals observed"
    $null = Wait-Until 'group opens its peak on the correct side, including the gap' {
        (Find-Element "Before${dot}Interval 299${dot}Outside reported intervals") -and
        (Find-Element "Interval 299${dot}No paired reading") -and
        (Find-Element 'Inspect After vmstat interval 299 stdout line 301' $button) -and
        (Test-TriageReading 'r b us sy id' '1 0 90 0 10') -and (Count-Readings) -eq 3
    }
    Click 'Next interval'
    $null = Wait-Until 'the last interval stops navigation at 300' {
        (Find-Element 'Inspect After vmstat interval 300 stdout line 302' $button) -and
        !(Find-Element 'Next interval' $button).Current.IsEnabled
    }
    Click 'Previous interval'
    $null = Wait-Until 'the previous interval returns to 299' {
        Find-Element 'Inspect After vmstat interval 299 stdout line 301' $button
    }
    $range = (Find-Element 'Go to interval').GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern)
    $range.SetValue(257)
    $null = Wait-Until 'entering a number outside the first 256 jumps both sides' {
        (Find-Element 'Inspect Before vmstat interval 257 stdout line 259' $button) -and
        (Find-Element 'Inspect After vmstat interval 257 stdout line 259' $button) -and
        (Find-Element "Interval 257${dot}10.0% $([char]0x2192) 10.0%${dot}Unchanged") -and
        (Count-Readings) -eq 4
    }
    Click 'Clear interval selection'
    $null = Wait-Until 'clear returns to overview with no extra controls' {
        (Count-Readings) -eq 2 -and !(Find-Element 'Clear interval selection' $button).Current.IsEnabled
    }
    Set-Field 'Filter triage comparisons' ''
    $null = Select-NativeComboItem 'Triage comparison view' 'Processes' -Close
    Set-NativeExpansion 'Process CPU by interval' $true
    $null = Wait-Until 'the process overview also bounds its reading controls' {
        (Find-Element 'of 300') -and (Count-Readings) -eq 2
    }
    Click "$group${dot}Peak 90.0% CPU${dot}4 of 4 reported intervals observed"
    $null = Wait-Until 'process grouping keeps the original PID and line' {
        (Find-Element 'Inspect After pidstat interval 299 stdout line 300' $button) -and
        (Test-TriageReading 'UID PID %CPU Command' '1000 42 90.0 render worker' '00:04:59')
    }
    Click ('Review comparison with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'local draft includes only the chosen interval' {
        $field = Find-Element 'OpenRouter request preview' $edit
        if (!$field) { return }
        $draft = $field.GetCurrentPattern($value).Current.Value
        $draft.Contains('Only interval 299 selected') -and $draft.Contains('pidstat interval 299') -and
            !$draft.Contains('pidstat interval 298') -and !$draft.Contains('pidstat interval 300')
    }

    # A single reading can be much farther from the header than the
    # five-line window. Inspect a non-peak inside a dense group.
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',(Join-Path $State 'after.json'))
    Click 'Show evidence for Peak CPU busy'
    Click $reportGroup
    Click 'Previous reading'
    $null = Wait-Until 'a non-peak reading with no header in the raw excerpt' {
        (Find-Element "Interval 298${dot}vmstat${dot}stdout line 300") -and
            (Test-TriageReading 'r b us sy id' '1 0 10 0 90')
    }
    Click 'Review visible triage lines'
    $null = Wait-Until 'the local draft identifies just the selected inputs and preserves the source window' {
        $draft = Read-AnalysisField 'OpenRouter request preview'
        if (!$draft) { return }
        $numbers = ($draft -split '\r\n?|\n' | Where-Object { $_ -match '^\d+: ' } | ForEach-Object { ($_ -split ':')[0] }) -join ','
        $draft.Contains("Interval 298${dot}CPU busy = us (user) + sy (system)${dot}us=10${dot}sy=0") -and
            $draft.Contains('300: 1 0 10 0 90') -and $numbers -eq '298,299,300,301,302' -and
            $draft -notmatch 'us=90|private-host|pidstat|iostat|r b us sy id|missing counter' -and
            !(Find-Element 'Send reviewed request' $button)
    }
} finally {
    Close-FixtureApp $app
}
