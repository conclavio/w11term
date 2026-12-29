param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
$dot = ' ' + [char]0xb7 + ' '
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'ranking-copy.txt'

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',(Join-Path $State 'sample.json'))
    Click 'Show evidence for Peak busy time'
    Set-NativeExpansion 'Peaks by CPU' $true
    $last = "Inspect CPU 10${dot}Peak 90.0%${dot}Interval 1${dot}2 of 2 observed"
    $null = Wait-Until 'only the first eight CPU peaks are mounted' {
        (Find-Element "Inspect CPU 0${dot}Peak 100.0%${dot}Interval 1${dot}2 of 2 observed" $button) -and
            !(Find-Element $last $button)
    }
    Click 'Next peaks'
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Opening or paging copied without a click' }
    Click 'Copy resource peaks'
    $null = Wait-Until 'all CPU peaks copy from page two with line numbers' {
        $text = Read-ClipboardFixture
        $text -and (Find-Element 'Copied 12 rows') -and
            $text.Contains('| CPU | Peak | Interval | Observed intervals | Line |') -and
            $text.Contains('| 0 | 100.0% | 1 | 2 of 2 | 2 |') -and $text.EndsWith('| 11 | 89.0% | 1 | 2 of 2 | 13 |')
    }
    $localOne = [DateTimeOffset]::FromUnixTimeSeconds(1).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', [cultureinfo]::InvariantCulture)
    $localTwo = [DateTimeOffset]::FromUnixTimeSeconds(2).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', [cultureinfo]::InvariantCulture)
    Click $last
    $null = Wait-Until 'CPU 10 opens its own peak with the original headers' {
        (Find-Element "Interval 1${dot}mpstat${dot}stdout line 12") -and
            (Find-Element "mpstat interval 1${dot}90.0%${dot}Selected" $button) -and
            (Test-TriageReading 'CPU %idle %iowait %steal' '10 10 0 0' $localOne) -and
            (Find-Element '12: 00:00:01 10 10 0 0')
    }
    Click 'Pin interval as baseline'
    Click 'Next reading'
    $null = Wait-Until 'only CPU 10 contributes to the pinned change' {
        (Find-Element "Interval 2${dot}mpstat${dot}stdout line 24") -and
            (Find-Element "%idle${dot}Pinned 10${dot}Current 80${dot}Change +70 pp")
    }
    Set-NativeExpansion 'CPUs at this interval' $true
    $largestDrop = "Inspect CPU 11${dot}Interval 2${dot}0.0%${dot}Pinned 89.0%${dot}Change -89.0 pp"
    Click 'Next resources'
    $null = Wait-Until 'the now idle CPU appears on the second page by current use' { Find-Element $largestDrop $button }
    (Wait-CheckBox 'Largest changes first' Off).Toggle()
    $null = Wait-Until 'the largest drop moves to the first page with the next largest drop' {
        (Find-Element $largestDrop $button) -and
            (Find-Element "Inspect CPU 0${dot}Interval 2${dot}20.0%${dot}Pinned 100.0%${dot}Change -80.0 pp" $button)
    }
    Click 'Copy interval resources'
    $null = Wait-Until 'ranked rows include the pin and the drop to measured zero' {
        $text = Read-ClipboardFixture
        $text -and $text.Contains("Pinned interval 1${dot}Current interval 2") -and
            $text.Contains("| 11 | 89.0% | 0.0% | -89.0 pp | 13 | 25 |`r`n| 0 | 100.0% | 20.0% | -80.0 pp | 2 | 14 |") -and
            $text.Contains('pp = percentage points')
    }
    Click $largestDrop
    $null = Wait-Until 'sorted click opens CPU 11 with the original baseline' {
        (Find-Element "Interval 2${dot}mpstat${dot}stdout line 25") -and
            (Find-Element "%idle${dot}Pinned 11${dot}Current 100${dot}Change +89 pp")
    }
    $null = Wait-CheckBox 'Largest changes first' On
    Set-Field 'Filter CPUs at this interval' '1'
    $null = Wait-Until 'this interval has one exact CPU match' {
        (Find-Element '1 of 12 match') -and !(Find-Element 'Next resources' $button)
    }
    Click 'Copy interval resources'
    $null = Wait-Until 'copy honors the exact CPU filter' {
        $text = Read-ClipboardFixture
        $text -and (Find-Element 'Copied 1 row') -and $text.Contains('| 1 | 99.0% | 20.0% | -79.0 pp | 3 | 15 |') -and
            !$text.Contains('| 11 |') -and !$text.Contains('mpstat output')
    }
    Click "Inspect CPU 1${dot}Interval 2${dot}20.0%${dot}Pinned 99.0%${dot}Change -79.0 pp"
    $null = Wait-Until 'CPU 1 keeps interval 2 and uses its own interval 1 baseline' {
        (Find-Element "Interval 2${dot}mpstat${dot}stdout line 15") -and
            (Find-Element "%idle${dot}Pinned 1${dot}Current 80${dot}Change +79 pp") -and
            (Find-Element "mpstat interval 1${dot}99.0%${dot}Pinned" $button)
    }
    if ((Read-AnalysisField 'Filter CPUs at this interval') -ne '1') { throw 'Changing CPU lost the interval filter' }
    Set-NativeExpansion 'Processes at this second' $true
    $worker = "Inspect sync worker${dot}PID 56${dot}25.0% CPU${dot}pidstat line 2"
    $null = Wait-Until 'processes match the selected second and exclude unrelated peaks' {
        (Find-Element $worker $button) -and
            (Find-Element "Inspect compile${dot}PID 20${dot}95.0% CPU${dot}pidstat line 3" $button) -and
            !(Find-Element "Inspect late${dot}PID 24${dot}150.0% CPU${dot}pidstat line 8" $button)
    }
    Click $worker
    $null = Wait-Until 'the selected process opens at its first observation, with its own clock and fields' {
        (Find-Element "Interval 1${dot}pidstat${dot}stdout line 2") -and
            (Find-Element 'PID 56 process CPU chart') -and
            (Test-TriageReading 'UID PID %CPU Command' '1000 56 25 sync worker' $localTwo) -and
            (Find-Element '2: 12:00:02 AM 1000 56 25 sync worker')
    }
    Click 'Jump to peak'
    $null = Wait-Until 'the process peak is distinct from the selected CPU second' {
        Find-Element "Interval 2${dot}pidstat${dot}stdout line 4"
    }
    Click 'Back to CPU reading'
    $null = Wait-Until 'the original CPU, filter, pin and matching task list return' {
        (Find-Element $worker $button) -and
            (Find-Element "Interval 2${dot}mpstat${dot}stdout line 15") -and
            (Find-Element "mpstat interval 1${dot}99.0%${dot}Pinned" $button) -and
            ((Read-AnalysisField 'Filter CPUs at this interval') -eq '1')
    }
    Click 'Previous reading'
    $null = Wait-Until 'the previous second has no task sample and does not reuse the next one' {
        (Find-Element 'No pidstat rows were recorded at this second.') -and !(Find-Element $worker $button)
    }
    (Wait-CheckBox 'Windows local timestamps' On).Toggle()
    $null = Wait-Until 'using the captured clock on CPU 1' {
        Test-TriageReading 'CPU %idle %iowait %steal' '1 1 0 0' '00:00:01'
    }
    Click 'Next reading'
    $null = Wait-Until 'the process list follows the chart' {
        (Find-Element $worker $button) -and
            (Test-TriageReading 'CPU %idle %iowait %steal' '1 80 0 0' '00:00:02')
    }
    (Wait-CheckBox 'Windows local timestamps' Off).Toggle()
    $null = Wait-Until 'switching to local time leaves the selected second and list intact' {
        (Find-Element $worker $button) -and
            (Test-TriageReading 'CPU %idle %iowait %steal' '1 80 0 0' $localTwo)
    }
    Set-NativeExpansion 'Processes at this second' $false
    Set-Field 'Filter CPUs at this interval' ''
    (Wait-CheckBox 'Largest changes first' On).Toggle()
    $null = Wait-Until 'current order again puts CPU 11 on the next page' {
        (Find-Element 'Next resources' $button) -and !(Find-Element $largestDrop $button)
    }
    Click 'Next resources'
    Click "Inspect CPU 10${dot}Interval 2${dot}20.0%${dot}Pinned 90.0%${dot}Change -70.0 pp"
    $null = Wait-Until 'switching back also keeps the original interval and pin' {
        Find-Element "Interval 2${dot}mpstat${dot}stdout line 24"
    }
    Click 'Jump to peak'
    $null = Wait-Until 'peak still means CPU 10' { Find-Element "Interval 1${dot}mpstat${dot}stdout line 12" }
    Click 'Back to triage finding'
    $null = Wait-Until 'back keeps the page and original overall finding' {
        (Find-Element $last $button) -and (Find-Element "Evidence${dot}mpstat output line 2")
    }
    Click 'Previous peaks'
    Set-Field 'Filter CPU peaks' '99'
    $null = Wait-Until 'a missing CPU has an explicit empty state' {
        $copy = Find-Element 'Copy resource peaks' $button
        $copy -and !$copy.Current.IsEnabled -and
            (Find-Element 'No matching readings. Edit or clear the filter.') -and !(Find-Element $last $button)
    }
    Set-Field 'Filter CPU peaks' '2, 9-11'
    $null = Wait-Until 'CPU ranges apply across the entire ranking' {
        (Find-Element '4 of 12 match') -and (Find-Element $last $button) -and !(Find-Element 'Next peaks' $button)
    }
    Click 'Copy resource peaks'
    $null = Wait-Until 'only matching peaks copy even across original pages' {
        $text = Read-ClipboardFixture
        $text -and $text.Contains('4 of 12 resources') -and !$text.Contains('| 0 |') -and
            $text.Contains('| 2 | 98.0% | 1 | 2 of 2 | 4 |') -and $text.EndsWith('| 11 | 89.0% | 1 | 2 of 2 | 13 |')
    }
    Click $last
    $null = Wait-Until 'the filtered row still opens CPU 10' { Find-Element "Interval 1${dot}mpstat${dot}stdout line 12" }
    Click 'Back to triage finding'
    $null = Wait-Until 'back keeps the filtered ranking' {
        (Find-Element '4 of 12 match') -and (Find-Element $last $button)
    }
    Set-Field 'Filter CPU peaks' ''
    $null = Wait-Until 'clearing the filter restores the first page' {
        (Find-Element 'Next peaks' $button) -and !(Find-Element $last $button)
    }
    $null = Select-NativeComboItem 'Triage resources' 'Disk' -Close
    Click 'Show evidence for Peak device busy time'
    Set-NativeExpansion 'Peaks by device' $true
    Click "Inspect Device sdb${dot}Peak 75.0%${dot}Interval 1${dot}2 of 3 observed"
    Click 'Next reading'
    $null = Wait-Until 'the device chart keeps its own gaps and measurements' {
        (Find-Element "Interval 2${dot}iostat${dot}stdout line 6") -and
            (Find-Element "iostat interval 3${dot}No valid reading") -and
            (Test-TriageReading 'Device %util wMB/s rMB/s w/s r/s' 'sdb 60 0.75 0.25 12 8')
    }
    Set-NativeExpansion 'Devices at this interval' $true
    $null = Wait-Until 'the unobserved device is absent from interval 2' {
        (Find-Element "Devices at interval 2${dot}1 of 2 observed") -and
            !(Find-Element "Inspect Device sda${dot}Interval 2${dot}0.0%${dot}Peak 80.0%" $button)
    }
    Click 'Pin interval as baseline'
    Click 'Previous reading'
    (Wait-CheckBox 'Largest changes first' Off).Toggle()
    $null = Wait-CheckBox 'Largest changes first' On
    Click "Inspect Device sda${dot}Interval 1${dot}0.0%${dot}No reading at interval 2${dot}Selecting clears the pin"
    $null = Wait-Until 'no baseline is invented when the new resource has a gap' {
        (Find-Element "Devices at interval 1${dot}2 of 2 observed${dot}Pin cleared, no reading at interval 2") -and
            (Find-Element "Interval 1${dot}iostat${dot}stdout line 2") -and
            (Find-Element 'Pin interval as baseline' $button) -and
            !(Find-Element 'Largest changes first' ([System.Windows.Automation.ControlType]::CheckBox)) -and
            !(Find-Element 'Copy column comparison' $button)
    }
    Click 'Back to triage finding'
    Click 'Show evidence for Peak disk throughput'
    Set-NativeExpansion 'Peaks by device' $true
    Click "Inspect Device sdb${dot}Peak 1024.00 KiB/s${dot}Interval 2${dot}2 of 3 observed"
    $null = Wait-Until 'throughput exposes the contributing row in original units' {
        (Find-Element "Interval 2${dot}iostat${dot}stdout line 6") -and
            (Find-Element "iostat interval 3${dot}No valid reading") -and
            (Test-TriageReading 'Device %util wMB/s rMB/s w/s r/s' 'sdb 60 0.75 0.25 12 8')
    }
    Click 'Previous reading'
    $null = Wait-Until 'earlier interval retains its own header and unit order' {
        Test-TriageReading 'Device %util rkB/s wkB/s r/s w/s' 'sdb 75 800 2 100 2'
    }
    Click 'Back to triage finding'
    Click 'Show evidence for Peak disk IOPS'
    Set-NativeExpansion 'Peaks by device' $true
    Click "Inspect Device sdb${dot}Peak 102.00 IOPS${dot}Interval 1${dot}2 of 3 observed"
    $null = Wait-Until 'the operation peak opens a different row than the throughput peak' {
        (Find-Element "Interval 1${dot}iostat${dot}stdout line 3") -and
            (Test-TriageReading 'Device %util rkB/s wkB/s r/s w/s' 'sdb 75 800 2 100 2')
    }
    Click 'Back to triage finding'
    $null = Select-NativeComboItem 'Triage resources' 'Network' -Close
    Click 'Show evidence for Peak interface traffic'
    Set-NativeExpansion 'Peaks by interface' $true
    Click "Inspect Interface eth1${dot}Peak 0.00 KiB/s${dot}Interval 1${dot}1 of 1 observed"
    $null = Wait-Until 'a single observed zero still opens the labeled reading' {
        (Find-Element "Interval 1${dot}sar-dev${dot}stdout line 4") -and
            !(Find-Element 'Pin interval as baseline' $button) -and
            !(Find-Element 'sar-dev measurement chart') -and
            (Test-TriageReading 'IFACE rxkB/s txkB/s' 'eth1 0 0' '00:00:01')
    }
    Set-NativeExpansion 'Interfaces at this interval' $true
    Click 'Copy interval resources'
    $null = Wait-Until 'without a pin copy includes the current and peak readings' {
        $text = Read-ClipboardFixture
        $text -and $text.Contains('| Interface | Current | Peak | Peak interval | Line |') -and
            $text.Contains('| eth1 | 0.00 KiB/s | 0.00 KiB/s | 1 | 4 |')
    }
    Click "Inspect Interface tap0${dot}Interval 1${dot}39.00 KiB/s${dot}Peak 39.00 KiB/s"
    $null = Wait-Until 'a different interface can be inspected with just one interval' {
        Find-Element "Interval 1${dot}sar-dev${dot}stdout line 3"
    }
} finally { Close-FixtureApp $app }
