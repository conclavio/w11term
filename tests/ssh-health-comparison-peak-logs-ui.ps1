[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$separator = ' ' + [char]0xb7 + ' '
$invariant = [Globalization.CultureInfo]::InvariantCulture
$edit = [System.Windows.Automation.ControlType]::Edit
$listItem = [System.Windows.Automation.ControlType]::ListItem
$select = [System.Windows.Automation.SelectionItemPattern]::Pattern
$selection = [System.Windows.Automation.SelectionPattern]::Pattern
$combo = [System.Windows.Automation.ControlType]::ComboBox
$value = [System.Windows.Automation.ValuePattern]::Pattern
$beforePeak = 'Journal around Before peak'
$afterPeak = 'Journal around After peak'
$comparePeaks = 'Compare peak journals'
$back = 'Back to history comparison'
$limit = 'Max read wait increase (ms)'
$filter = "nvme0n1${separator}Read wait"
$measurement = "$filter${separator}Device 259:0${separator}Seq 7"

function Click-Comparison([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll -HalfPage }
        else { $item }
    })
}

function Open-Comparison([string]$After) {
    $receipt = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history',
        '--file',(Join-Path $State 'before.json'),'--compare-with',(Join-Path $State $After))
    if (!$receipt.comparison) { throw "The comparison could not open $After" }
    $null = Wait-Until 'the requested comparison is visible' { Find-Element "After${separator}$After" }
}

function Save-LogComparison([string]$Archive) {
    Invoke-NativeMenuAction 'Export log comparison' ('Save reopenable log comparison' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH log comparison'
    $null = Wait-Until 'enter the peak journal archive path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $Archive) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $Archive, 'ssh-log-comparison.w11log')
    }
    $null = Wait-Until 'save the peak journal archive' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'both journal snapshots were archived' { [IO.File]::Exists($Archive) }
}

function Get-PeakSeverity {
    $control = Find-Element 'Peak journal severity' $combo
    if ($control) {
        $control.GetCurrentPattern($selection).Current.GetSelection() | ForEach-Object { $_.Current.Name }
    }
}

function Test-ComparisonSeverity([string]$Severity) {
    $label = "Journal severity${separator}$Severity"
    @(Get-NativeTextLabels | Where-Object { $_ -ceq $label }).Count -eq 2
}

function Choose-Disk {
    Select-NativeComboItem 'History resource group' 'Disk I/O' -Close
    $field = Wait-Until 'the history measurement filter' { Find-Element 'Filter history measurements' $edit }
    $field.GetCurrentPattern($value).SetValue($filter)
}

function Select-Measurement([string]$Name) {
    $row = Wait-Until "the '$Name' measurement" { Find-Element $Name $listItem }
    $row.GetCurrentPattern($select).Select()
}

function Local-TimeLabel([string]$Time) {
    [DateTimeOffset]::Parse($Time, $invariant).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
}

function Open-Peak([string]$Button, [string]$Source = 'System journal') {
    Invoke-Button (Get-ScrollableMenuAction $Button $Source -VisibleItem -HalfPage)
}

function Assert-Journal([string]$From, [string]$Before, [string]$Source = 'System journal',
        [string]$Event = 'command window journal event') {
    $range = "From $(Local-TimeLabel $From)${separator}Before $(Local-TimeLabel $Before)"
    $null = Wait-Until "$Source and range '$range'" {
        (Find-Element "$Source${separator}historical range") -and (Find-Element $range) -and
            (Read-DisplayedHealthLog $window) -like "*$Event*"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),
    '--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $login = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id

    Open-Comparison 'other-port.json'
    $null = Wait-Until 'only the matching endpoint offers its captured CPU peak' {
        (Find-Element $beforePeak $button) -and !(Find-Element $afterPeak $button) -and
            !(Find-Element $comparePeaks $button)
    }

    Open-Comparison 'after.json'
    Choose-Disk
    Select-Measurement "$measurement${separator}Before boot"
    $null = Wait-Until 'a boot-scoped disk measurement offers only its own peak' {
        (Find-Element $beforePeak $button) -and !(Find-Element $afterPeak $button) -and
            !(Find-Element $comparePeaks $button)
    }
    Set-NativeExpansion 'Disk timing budgets' $true
    $field = Wait-Until 'the disk timing budget limit' { Find-Element $limit $edit }
    $field.GetCurrentPattern($value).SetValue('0.5')
    $null = Wait-Until 'the budget draft is applied' { Find-Element 'Budget check inconclusive' }

    Click-Comparison 'Swap Before and After histories'
    $null = Wait-Until 'swapping also swaps the selected peak action' {
        (Find-Element "Before${separator}after.json") -and (Find-Element $afterPeak $button) -and
            !(Find-Element $beforePeak $button)
    }
    Open-Peak $afterPeak
    Assert-Journal '2026-07-01T00:05:00Z' '2026-07-01T00:10:00Z'
    Click-Comparison $back
    $null = Wait-Until 'return restores the selection, swapped order, filter and budget draft' {
        $draft = Find-Element $limit $edit
        $query = Find-Element 'Filter history measurements' $edit
        (Find-Element "Before${separator}after.json") -and (Find-Element $afterPeak $button) -and
            !(Find-Element $beforePeak $button) -and $draft -and $query -and
            $draft.GetCurrentPattern($value).Current.Value -ceq '0.5' -and
            $query.GetCurrentPattern($value).Current.Value -ceq $filter
    }
    Select-Measurement "$measurement${separator}Before boot"
    Open-Peak $beforePeak 'Kernel journal'
    Assert-Journal '2026-07-01T00:05:10Z' '2026-07-01T00:10:10Z' 'Kernel journal' 'NVMe controller reset'
    Click-Comparison $back

    Open-Comparison 'after.json'
    $query = Wait-Until 'the CPU comparison filter' { Find-Element 'Filter history measurements' $edit }
    $query.GetCurrentPattern($value).SetValue('Total CPU')
    Click-Comparison 'Swap Before and After histories'
    $null = Wait-Until 'the two CPU peaks are comparable in the swapped order' {
        (Find-Element "Before${separator}after.json") -and (Find-Element $comparePeaks $button)
    }
    Click-Comparison $comparePeaks
    $summary = "1 new${separator}1 missing${separator}0 frequency changes${separator}1 unchanged"
    $null = Wait-Until 'the two journals open as a log comparison in the selected order' {
        (Find-Element 'SSH log comparison') -and (Find-Element $summary) -and
            (Find-Element "Before${separator}Before peak journal.txt") -and
            (Find-Element "After${separator}After peak journal.txt") -and
            (Find-Element 'baseline-only peak event')
    }
    Set-NativeExpansion 'baseline-only peak event' $true
    Click-Comparison 'Open After log entry'
    $null = Wait-Until 'entry inspection opens the original boot-scoped log' {
        (Find-Element "Journal boot${separator}0b95c6a7b86942c89a3c061d23ac6001") -and
            (Read-DisplayedHealthLog $window) -like '*baseline-only peak event*'
    }
    Click-Comparison 'Return to SSH log comparison'
    $archive = Join-Path $State 'peak journals.w11log'
    Save-LogComparison $archive
    Click-Comparison $back
    $null = Wait-Until 'return restores the health comparison order and selected measurement' {
        $query = Find-Element 'Filter history measurements' $edit
        (Find-Element "Before${separator}after.json") -and (Find-Element $comparePeaks $button) -and
            $query -and $query.GetCurrentPattern($value).Current.Value -ceq 'Total CPU'
    }

    Open-Comparison 'legacy.json'
    Choose-Disk
    $null = Wait-Until 'a paired measurement has a peak for each capture' {
        (Find-Element $beforePeak $button) -and (Find-Element $afterPeak $button)
    }
    Open-Peak $afterPeak
    Assert-Journal '2026-07-01T00:05:20Z' '2026-07-01T00:10:20Z'
    $current = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','3')
    if ($current.connection_generation -ne $login.connection_generation) { throw 'Journal navigation replaced the SSH connection' }
    $null = Control @('open','--profile','Palette PowerShell','--activate')
    $null = Wait-Until 'switching panes returns to the comparison without journal actions' {
        (Find-Element 'SSH Health history comparison') -and (Find-Element "After${separator}legacy.json") -and
            !(Find-Element $beforePeak $button) -and !(Find-Element $afterPeak $button)
    }
    $receipt = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log-comparison','--file',$archive)
    if (!$receipt.comparison) { throw 'The archived journal pair did not reopen' }
    $null = Wait-Until 'the saved pair reopens with both logs while a local pane is active' {
        (Find-Element $summary) -and (Find-Element 'baseline-only peak event')
    }

    $localPane = ((Control @('list')).sessions | Where-Object active).id
    $peer = (Control @('open','--profile','peer-ssh','--activate')).pane
    $peerLogin = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    $null = Control @('focus-pane','--pane',"$localPane")
    Open-Comparison 'other-port.json'
    $null = Wait-Until 'both background endpoints offer the paired journal action' {
        (Find-Element $comparePeaks $button) -and !(Find-Element $beforePeak $button) -and
            !(Find-Element $afterPeak $button)
    }
    Select-NativeComboItem 'Peak journal severity' 'Warnings and above' -Close
    $null = Wait-Until 'the peak journal cutoff is selected' {
        (Get-PeakSeverity) -ceq 'Warnings and above'
    }
    Click-Comparison $comparePeaks
    $crossSummary = "1 new${separator}1 missing${separator}0 frequency changes${separator}0 unchanged"
    $null = Wait-Until 'the comparison includes warnings from both host journals' {
        (Find-Element $crossSummary) -and (Find-Element 'cross-host warning') -and
            (Find-Element "Journal boot${separator}0b95c6a7b86942c89a3c061d23ac6003") -and
            (Test-ComparisonSeverity 'Warnings and above')
    }
    if (((Control @('list')).sessions | Where-Object active).id -ne $localPane -or
        (Control @('wait-ssh-connected','--pane',"$peer",'--timeout','3')).connection_generation -ne $peerLogin.connection_generation) {
        throw 'The cross-host comparison changed the active pane or replaced the peer connection'
    }
    Click-Comparison $back
    $null = Wait-Until 'the two-host Health comparison retains the warning cutoff' {
        (Find-Element "After${separator}other-port.json") -and (Find-Element $comparePeaks $button) -and
            (Get-PeakSeverity) -ceq 'Warnings and above'
    }
    Select-NativeComboItem 'Peak journal source' 'Kernel journal' -Close
    Click-Comparison $comparePeaks
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    $null = Wait-Until 'the paired kernel windows retain both boots and the warning threshold' {
        (Find-Element $crossSummary) -and (Find-Element 'Kernel journal') -and
            (Find-Element 'before kernel warning') -and (Find-Element 'after kernel warning') -and
            (Find-Element "Journal boot${separator}0b95c6a7b86942c89a3c061d23ac6001") -and
            (Find-Element "Journal boot${separator}0b95c6a7b86942c89a3c061d23ac6003") -and
            (Test-ComparisonSeverity 'Warnings and above')
    }
    if (((Control @('list')).sessions | Where-Object active).id -ne $localPane -or
        (Control @('wait-ssh-connected','--pane',"$peer",'--timeout','3')).connection_generation -ne $peerLogin.connection_generation) {
        throw 'The paired kernel comparison changed the active pane or the peer connection'
    }
    $kernelArchive = Join-Path $State 'kernel peaks.w11log'
    Save-LogComparison $kernelArchive
    Click-Comparison $back
    $null = Wait-Until 'return preserves the selected kernel source' {
        $control = Find-Element 'Peak journal source' $combo
        $control -and $control.GetCurrentPattern($selection).Current.GetSelection()[0].Current.Name -ceq 'Kernel journal'
    }

    Select-NativeComboItem 'Peak journal source' 'Service journal' -Close
    $service = Wait-Until 'the service unit field is available' {
        Find-Element 'Peak journal service unit' $edit
    }
    $service.GetCurrentPattern($value).SetValue('worker*.service')
    $null = Wait-Until 'wildcards cannot start journal capture' {
        $compare = Find-Element $comparePeaks $button
        $compare -and !$compare.Current.IsEnabled -and
            (Find-Element 'Enter an exact systemd service instance.')
    }
    $service.GetCurrentPattern($value).SetValue('')
    Click-Comparison 'Find services in peak windows'
    Invoke-Button (Get-ScrollableMenuAction 'Services found in peak windows' "peer-only.service${separator}Seen in After" -VisibleItem -HalfPage)
    $null = Wait-Until 'the After-only suggestion fills the exact unit field' {
        $picked = Find-Element 'Peak journal service unit' $edit
        $picked -and $picked.GetCurrentPattern($value).Current.Value -ceq 'peer-only.service'
    }
    $service = Find-Element 'Peak journal service unit' $edit
    $service.GetCurrentPattern($value).SetValue('worker@')
    Invoke-Button (Get-ScrollableMenuAction 'Services found in peak windows' "worker@demo.service${separator}Seen in both" -VisibleItem -HalfPage)
    $null = Wait-Until 'the shared suggestion fills the exact unit field' {
        $picked = Find-Element 'Peak journal service unit' $edit
        $picked -and $picked.GetCurrentPattern($value).Current.Value -ceq 'worker@demo.service'
    }
    Select-NativeComboItem 'Peak journal severity' 'Errors and above' -Close
    $null = Wait-Until 'the service journal uses the error cutoff' {
        (Get-PeakSeverity) -ceq 'Errors and above'
    }
    Click-Comparison $comparePeaks
    $serviceSummary = "1 new${separator}1 missing${separator}0 frequency changes${separator}0 unchanged"
    $null = Wait-Until 'both scoped service journals are compared' {
        (Find-Element $serviceSummary) -and (Find-Element 'Systemd journal for worker@demo.service') -and
            (Find-Element 'cross-host service event') -and
            (Test-ComparisonSeverity 'Errors and above')
    }
    $serviceArchive = Join-Path $State 'filtered service journals.w11log'
    Save-LogComparison $serviceArchive
    Click-Comparison $back
    $null = Wait-Until 'the service, cutoff, and measurement are retained after returning' {
        $service = Find-Element 'Peak journal service unit' $edit
        (Find-Element "After${separator}other-port.json") -and $service -and
            (Find-Element 'Services found in peak windows') -and
            $service.GetCurrentPattern($value).Current.Value -ceq 'worker@demo.service' -and
            (Get-PeakSeverity) -ceq 'Errors and above'
    }
    $receipt = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log-comparison','--file',$serviceArchive)
    if (!$receipt.comparison) { throw 'The filtered service journal pair did not reopen' }
    $null = Wait-Until 'the archived comparison retains the service cutoff' {
        (Find-Element $serviceSummary) -and (Find-Element 'cross-host service event') -and
            (Test-ComparisonSeverity 'Errors and above')
    }
    $receipt = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log-comparison','--file',$kernelArchive)
    if (!$receipt.comparison) { throw 'The kernel journal archive did not reopen' }
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    $null = Wait-Until 'the kernel archive still shows both messages and the saved severity' {
        (Find-Element $crossSummary) -and (Find-Element 'Kernel journal') -and
            (Find-Element 'before kernel warning') -and (Find-Element 'after kernel warning') -and
            (Test-ComparisonSeverity 'Warnings and above')
    }
} catch {
    $labels = (Get-NativeTextLabels) -join ' | '
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)$([char]10)Visible text: $labels"
} finally {
    Close-FixtureApp $app
}
