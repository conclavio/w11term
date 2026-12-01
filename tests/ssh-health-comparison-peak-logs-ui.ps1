[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$separator = ' ' + [char]0xb7 + ' '
$invariant = [Globalization.CultureInfo]::InvariantCulture
$edit = [System.Windows.Automation.ControlType]::Edit
$listItem = [System.Windows.Automation.ControlType]::ListItem
$select = [System.Windows.Automation.SelectionItemPattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$beforePeak = 'Journal around Before peak'
$afterPeak = 'Journal around After peak'
$back = 'Back to history comparison'
$limit = 'Max read wait increase (ms)'
$filter = "nvme0n1${separator}Read wait"
$measurement = "$filter${separator}Device 259:0${separator}Seq 7"

function Click-Comparison([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll }
        else { $item }
    })
}

function Open-Comparison([string]$After) {
    $receipt = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history',
        '--file',(Join-Path $State 'before.json'),'--compare-with',(Join-Path $State $After))
    if (!$receipt.comparison) { throw "The comparison could not open $After" }
    $null = Wait-Until 'the requested comparison is visible' { Find-Element "After${separator}$After" }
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

function Assert-Journal([string]$From, [string]$Before) {
    $range = "From $(Local-TimeLabel $From)${separator}Before $(Local-TimeLabel $Before)"
    $null = Wait-Until "system journal and range '$range'" {
        (Find-Element "System journal${separator}historical range") -and (Find-Element $range) -and
            (Read-DisplayedHealthLog $window) -like '*command window journal event*'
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
        (Find-Element $beforePeak $button) -and !(Find-Element $afterPeak $button)
    }

    Open-Comparison 'after.json'
    Choose-Disk
    Select-Measurement "$measurement${separator}Before boot"
    $null = Wait-Until 'a boot-scoped disk measurement offers only its own peak' {
        (Find-Element $beforePeak $button) -and !(Find-Element $afterPeak $button)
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
    Click-Comparison $afterPeak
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
    Click-Comparison $beforePeak
    Assert-Journal '2026-07-01T00:05:10Z' '2026-07-01T00:10:10Z'
    Click-Comparison $back

    Open-Comparison 'legacy.json'
    Choose-Disk
    $null = Wait-Until 'a paired measurement has a peak for each capture' {
        (Find-Element $beforePeak $button) -and (Find-Element $afterPeak $button)
    }
    Click-Comparison $afterPeak
    Assert-Journal '2026-07-01T00:05:20Z' '2026-07-01T00:10:20Z'
    $current = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','3')
    if ($current.connection_generation -ne $login.connection_generation) { throw 'Journal navigation replaced the SSH connection' }
    $null = Control @('open','--profile','Palette PowerShell','--activate')
    $null = Wait-Until 'switching panes returns to the comparison without journal actions' {
        (Find-Element 'SSH Health history comparison') -and (Find-Element "After${separator}legacy.json") -and
            !(Find-Element $beforePeak $button) -and !(Find-Element $afterPeak $button)
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
