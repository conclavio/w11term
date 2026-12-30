param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
. (Join-Path $PSScriptRoot 'support/sidebar-divider.ps1')
$cpuColumns = 'CPU user nice system idle iowait irq softirq steal guest guest_nice'
$diskColumns = 'Major Minor Device Reads Read_merged Read_sectors Read_ms Writes Write_merged Write_sectors Write_ms In_flight IO_ms Weighted_ms'
$dot = ' ' + [char]0xb7 + ' '
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$filter = 'Filter triage comparisons'

function Test-ComparisonLayout([bool]$Wide) {
    $scope = Find-Element 'Triage comparison view' ([System.Windows.Automation.ControlType]::ComboBox) -Visible
    $search = Find-Element $filter $edit -Visible
    $changes = Find-Element 'Changes only' ([System.Windows.Automation.ControlType]::CheckBox) -Visible
    if (!$scope -or !$search -or !$changes) { return $false }
    $selector = $scope.Current.BoundingRectangle
    $field = $search.Current.BoundingRectangle
    $box = $changes.Current.BoundingRectangle
    $bounds.last = "Scope $selector, search $field, checkbox $box, value $($search.GetCurrentPattern($value).Current.Value)"
    # The ComboBox has a taller hit area than the TextBox. Compare center lines.
    $center = $field.Top + $field.Height / 2
    if ($field.Right -gt $box.Left -or $field.Width -lt 90 * $scale -or
        [Math]::Abs($box.Top + $box.Height / 2 - $center) -gt 2) { return $false }
    if ($Wide) {
        return $selector.Right -le $field.Left -and [Math]::Abs($selector.Top + $selector.Height / 2 - $center) -le 2
    }
    $selector.Bottom -le $field.Top -and [Math]::Abs($selector.Left - $field.Left) -le 2
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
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
    $shared = "private-user@private-host:22${dot}Host key SHA256:fixture"
    $null = Wait-Until 'matching reports share one target and no repeated key' {
        $labels = Get-NativeTextLabels
        ($labels -contains $shared) -and @($labels -match 'Host key SHA256:fixture').Count -eq 1
    }
    $bounds = @{ last = 'controls not visible' }
    try {
        Resize-SidebarFixture 720
        $null = Wait-Until 'narrow comparison wraps the search and switch under the view picker' {
            (Test-ComparisonLayout $false) -and (Find-Element "Reading 1${dot}mpstat output line 1")
        }
        Resize-SidebarFixture 1100
        $null = Wait-Until 'wide comparison restores one filter row without clearing the search' {
            (Test-ComparisonLayout $true) -and
                (Find-Element $filter $edit).GetCurrentPattern($value).Current.Value -ceq '/proc/stat'
        }
    } catch { throw "$_ ($($bounds.last))" }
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
