[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$peer = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
[IO.File]::WriteAllText((Join-Path $peer 'log-history-trace'), '')
[IO.File]::WriteAllText((Join-Path $peer 'health-mode'), 'sample')
[IO.File]::WriteAllText((Join-Path $peer 'health-trace'), '')
$health = @(
    'w11term-health-v1', "uptime`t100", "load`t0.1`t0.2`t0.3", "cpu`tcpu`t100`t0`t0`t400",
    "memory`tMemTotal`t8192", "memory`tMemFree`t2048", "memory`tMemAvailable`t2048", 'end'
)
[IO.File]::WriteAllText((Join-Path $peer 'health-sample'), ($health -join "`n") + "`n")
[IO.File]::WriteAllText((Join-Path $peer 'health-process-sample'), "process-units`t100`t100`t4096`nprocess-end`tcomplete`n")
$button = [System.Windows.Automation.ControlType]::Button
$menu = 'Logs for triage reading'
$dot = " $([char]0xb7) "

function Click([string]$Label) {
    Invoke-Button (Wait-Until $Label {
        $action = Find-Element $Label $button
        if ($action -and $action.Current.IsEnabled) { return $action }
    })
}

function Test-Log([string]$Scope, [string]$When, [string]$Marker) {
    $null = Wait-Until 'reading offers journals' { Find-Element $menu $button }
    Invoke-Button (Get-ScrollableMenuAction $menu "$Scope $When" -VisibleItem -HalfPage)
    $null = Wait-Until "exact journal query for $Marker" {
        $log = Find-Element $Scope
        $log -and (Find-Element 'Back to Linux triage' $button) -and
            $log.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains($Marker)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','118','--rows','38') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$pane",'--timeout','20')
    Run-Palette 'SSH Health'
    $null = Wait-Until 'SSH Health ready' { Find-Element '2.0 MiB available of 8.0 MiB' }
    Set-NativeExpansion 'Memory' $true
    Invoke-NativeMenuAction 'SSH Health options' ('Review Linux performance triage' + [char]0x2026)
    Click 'Run triage'
    Click 'Show evidence for Peak CPU busy'
    Test-Log 'System journal' 'during check' 'check-window'
    Click 'Go back in active view'
    $null = Wait-Until 'same untimed finding' { Find-Element "Evidence${dot}vmstat output line 3" }

    [IO.File]::Copy((Join-Path $State 'repeat'), (Join-Path $peer 'triage-response'), $true)
    Click 'Repeat and compare'
    Click 'Run and compare'
    $null = Wait-Until 'repeat comparison' { Find-Element 'Triage comparison view' }
    $null = Select-NativeComboItem 'Triage comparison view' 'Logical CPUs' -Close
    $row = Wait-Until 'paired CPU peak' {
        Find-Element "CPU 2${dot}Peak busy time${dot}+30.0 pp" ([System.Windows.Automation.ControlType]::ListItem)
    }
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $headings = 'CPU %usr %nice %sys %iowait %irq %soft %steal %guest %idle %gnice'
    $beforeTime = [DateTimeOffset]::FromUnixTimeSeconds(1793523599).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', [cultureinfo]::InvariantCulture)
    $afterTime = [DateTimeOffset]::FromUnixTimeSeconds(1793523601).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', [cultureinfo]::InvariantCulture)
    $null = Wait-Until 'new and reordered mpstat fields share headings without substituting a zero' {
        (Test-PairedTriageHeaders) -and
            (Test-TriageReading $headings "2 20 0 20 3 0 0 2 0 55 $([char]0x2014)" $beforeTime) -and
            (Test-TriageReading $headings '2 40 0 30 4 0 0 5 0 21 0' $afterTime)
    }
    Set-NativeExpansion 'Compare columns' $true
    $paired = 'Compare triage journals'
    $null = Wait-Until 'paired CPU readings offer journals' { Find-Element $paired $button }
    Invoke-Button (Get-ScrollableMenuAction $paired 'Compare system journals around readings' -VisibleItem -HalfPage)
    $null = Wait-Until 'two disjoint two-second journals in reading order' {
        (Find-Element 'SSH log comparison') -and
            (Find-Element "Before${dot}Before triage journal.txt") -and
            (Find-Element "After${dot}After triage journal.txt") -and
            (Find-Element "1 new${dot}1 missing${dot}0 frequency changes${dot}0 unchanged") -and
            (Find-Element 'fixture: later cpu message')
    }
    Click 'Swap Before and After logs'
    $null = Wait-Until 'earlier reading becomes After without another SSH query' {
        (Find-Element "After${dot}Before triage journal.txt") -and (Find-Element 'fixture: earlier cpu message')
    }
    Click 'Go back in active view'
    $null = Wait-Until 'same expanded comparison' { Find-Element $paired $button }
    Set-NativeExpansion 'Compare columns' $false
    Click 'Inspect After mpstat stdout line 2'
    $null = Wait-Until 'source inspection keeps the recorded order' {
        Test-TriageReading 'CPU %usr %nice %sys %iowait %irq %soft %guest %gnice %steal %idle' '2 40 0 30 4 0 0 0 0 5 21' $afterTime
    }
    Test-Log 'Kernel journal' 'at reading' 'selected-second'
    $null = Wait-Until 'selected second, not the first line' { Find-Element 'Showing line 2' }
    Click 'Back to Linux triage'
    $null = Wait-Until 'same side and source row' { Find-Element "After${dot}mpstat${dot}stdout line 2" }
    Click 'Back to triage comparison'
    $null = Wait-Until 'same logical CPU comparison' { Find-Element 'Inspect After mpstat stdout line 2' $button }
    Click 'Go back in active view'
    $null = Wait-Until 'original report' { Find-Element 'Repeat and compare' $button }
    Click 'Go back in active view'
    $null = Wait-Until 'expanded Health panel behind the report' {
        $memory = Get-NativeExpander 'Memory'
        $memory -and $memory.Current.ExpandCollapseState -eq 'Expanded'
    }
} catch {
    Write-Host $_.ScriptStackTrace
    throw
} finally {
    Close-FixtureApp $app
}
