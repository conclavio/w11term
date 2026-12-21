param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
$cpuColumns = 'CPU user nice system idle iowait irq softirq steal guest guest_nice'
$diskColumns = 'Major Minor Device Reads Read_merged Read_sectors Read_ms Writes Write_merged Write_sectors Write_ms In_flight IO_ms Weighted_ms'
$dot = ' ' + [char]0xb7 + ' '
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$filter = 'Filter triage comparisons'
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',(Join-Path $State 'before.json'),'--compare-with',(Join-Path $State 'after.json'))
    Set-Field $filter '/proc/stat'
    $null = Wait-Until 'the two CPU tables are narrowed to the measured rows' {
        $labels = Get-NativeTextLabels
        ($labels -contains "Reading 1${dot}mpstat output line 1") -and
            ($labels -contains "Reading 2${dot}mpstat output line 4") -and
            ($labels -contains "Reading 1${dot}mpstat output line 2") -and
            ($labels -contains "Reading 2${dot}mpstat output line 5") -and
            (Test-TriageReading $cpuColumns 'cpu0 100 0 0 100 0 0 0 0 0 0' -Wrapped) -and
            (Test-TriageReading $cpuColumns 'cpu0 150 0 0 50 0 0 0 0 0 0' -Wrapped) -and
            !(Test-TriageReading $cpuColumns 'cpu1 40 0 0 60 0 0 0 0 0 0' -Wrapped) -and !($labels -match 'cpu1 ')
    }
    Set-Field $filter '/proc/diskstats'
    $null = Wait-Until 'disk evidence follows sda through the row reorder' {
        $labels = Get-NativeTextLabels
        ($labels -contains "Reading 1${dot}iostat output line 1") -and
            ($labels -contains "Reading 2${dot}iostat output line 4") -and
            (Test-TriageReading $diskColumns '8 0 sda 2 0 40 0 1 0 2 0 0 0 0' -Wrapped) -and
            (Test-TriageReading $diskColumns '8 0 sda 2 0 90 0 1 0 2 0 0 0 0' -Wrapped) -and
            !(Test-TriageReading $diskColumns '8 16 quiet 1 0 2 0 1 0 2 0 0 0 0' -Wrapped) -and !($labels -match 'quiet')
    }
    Click 'Swap reports'
    $null = Wait-Until 'the selected pair remains after swapping reports' {
        (Find-Element "Before${dot}after.json") -and (Find-Element "Reading 2${dot}iostat output line 4")
    }
    Click 'Inspect Before iostat stdout line 4'
    $null = Wait-Until 'line 4 belongs to the swapped Before report' {
        (Find-Element "Before${dot}iostat${dot}stdout line 4${dot}/proc/diskstats fallback") -and
            (Find-Element '4: 8 0 sda 2 0 90 0 1 0 2 0 0 0 0') -and
            (Test-TriageReading $diskColumns '8 0 sda 2 0 90 0 1 0 2 0 0 0 0' -Wrapped) -and
            !(Find-Element 'Next source line' $button).Current.IsEnabled -and
            !(Find-Element 'Filter triage comparisons' $edit)
    }
    Click 'Previous source line'
    $null = Wait-Until 'an adjacent line is available locally' {
        (Find-Element "Before${dot}iostat${dot}stdout line 3${dot}/proc/diskstats fallback") -and
            (Find-Element '3: 8 16 quiet 1 0 2 0 1 0 2 0 0 0 0') -and
            (Test-TriageReading $diskColumns '8 16 quiet 1 0 2 0 1 0 2 0 0 0 0' -Wrapped)
    }
    Click 'Go back in active view'
    $null = Wait-Until 'toolbar Back restores the selected disk, filter and report order' {
        $query = Find-Element $filter $edit
        $query -and $query.GetCurrentPattern($value).Current.Value -ceq '/proc/diskstats' -and
            (Find-Element "Before${dot}after.json") -and (Find-Element 'Inspect After iostat stdout line 4' $button)
    }
    Click 'Inspect After iostat stdout line 4'
    $null = Wait-Until 'After opens the other file at the same source line' {
        (Find-Element "After${dot}iostat${dot}stdout line 4${dot}/proc/diskstats fallback") -and
            (Find-Element '4: 8 0 sda 2 0 40 0 1 0 2 0 0 0 0')
    }
    Click 'Back to triage comparison'
    Click ('Review comparison with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'the draft follows report order without unrelated counters' {
        $field = Find-Element 'OpenRouter request preview' $edit
        if (!$field) { return }
        $draft = $field.GetCurrentPattern($value).Current.Value
        $draft.Contains('Before iostat reading 1, stdout line 1: 8 0 sda 1 0 2 ') -and
            $draft.Contains('Before iostat reading 2, stdout line 4: 8 0 sda 2 0 90 ') -and
            $draft.Contains('After iostat reading 1, stdout line 1: 8 0 sda 1 0 2 ') -and
            $draft.Contains('After iostat reading 2, stdout line 4: 8 0 sda 2 0 40 ') -and
            $draft.Contains('[triage:1] iostat') -and $draft -notmatch 'quiet|cpu0 |cpu1 |private-host'
    }
    if (Find-Element 'Send reviewed request' $button) { throw 'The draft skipped review' }
} finally {
    Close-FixtureApp $app
}
