param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
$dot = ' ' + [char]0xb7 + ' '
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern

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
    Click $last
    $null = Wait-Until 'CPU 10 opens its own peak with the original headers' {
        (Find-Element "Interval 1${dot}mpstat${dot}stdout line 12") -and
            (Find-Element "mpstat interval 1${dot}90.0%${dot}Selected" $button) -and
            (Test-TriageReading 'CPU %idle %iowait %steal' '10 10 0 0' '00:00:01')
    }
    Click 'Pin interval as baseline'
    Click 'Next reading'
    $null = Wait-Until 'only CPU 10 contributes to the pinned change' {
        (Find-Element "Interval 2${dot}mpstat${dot}stdout line 24") -and
            (Find-Element "%idle${dot}Pinned 10${dot}Current 80${dot}Change +70 pp")
    }
    Set-NativeExpansion 'CPUs at this interval' $true
    Set-Field 'Filter CPUs at this interval' '1'
    $null = Wait-Until 'this interval has one exact CPU match' {
        (Find-Element '1 of 12 match') -and !(Find-Element 'Next resources' $button)
    }
    Click "Inspect CPU 1${dot}Interval 2${dot}20.0%${dot}Pinned 99.0%${dot}Change -79.0 pp"
    $null = Wait-Until 'CPU 1 keeps interval 2 and uses its own interval 1 baseline' {
        (Find-Element "Interval 2${dot}mpstat${dot}stdout line 15") -and
            (Find-Element "%idle${dot}Pinned 1${dot}Current 80${dot}Change +79 pp") -and
            (Find-Element "mpstat interval 1${dot}99.0%${dot}Pinned" $button)
    }
    if ((Read-AnalysisField 'Filter CPUs at this interval') -ne '1') { throw 'Changing CPU lost the interval filter' }
    Set-Field 'Filter CPUs at this interval' ''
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
        (Find-Element 'No matching readings. Edit or clear the filter.') -and !(Find-Element $last $button)
    }
    Set-Field 'Filter CPU peaks' '2, 9-11'
    $null = Wait-Until 'CPU ranges apply across the entire ranking' {
        (Find-Element '4 of 12 match') -and (Find-Element $last $button) -and !(Find-Element 'Next peaks' $button)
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
            (Test-TriageReading 'Device %util' 'sdb 60')
    }
    Set-NativeExpansion 'Devices at this interval' $true
    $null = Wait-Until 'the unobserved device is absent from interval 2' {
        (Find-Element "Devices at interval 2${dot}1 of 2 observed") -and
            !(Find-Element "Inspect Device sda${dot}Interval 2${dot}0.0%${dot}Peak 80.0%" $button)
    }
    Click 'Pin interval as baseline'
    Click 'Previous reading'
    Click "Inspect Device sda${dot}Interval 1${dot}0.0%${dot}No reading at interval 2${dot}Selecting clears the pin"
    $null = Wait-Until 'no baseline is invented when the new resource has a gap' {
        (Find-Element "Devices at interval 1${dot}2 of 2 observed${dot}Pin cleared, no reading at interval 2") -and
            (Find-Element "Interval 1${dot}iostat${dot}stdout line 2") -and
            (Find-Element 'Pin interval as baseline' $button) -and
            !(Find-Element 'Copy column comparison' $button)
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
    Click "Inspect Interface tap0${dot}Interval 1${dot}39.00 KiB/s${dot}Peak 39.00 KiB/s"
    $null = Wait-Until 'a different interface can be inspected with just one interval' {
        Find-Element "Interval 1${dot}sar-dev${dot}stdout line 3"
    }
} finally { Close-FixtureApp $app }
