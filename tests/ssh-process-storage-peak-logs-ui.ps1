[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$script:peakMenu = 'Journal around storage peak' + [char]0x2026
$dot = ' ' + [char]0xb7 + ' '
$latestMenu = "Journal around storage interval${dot}0 s before latest bucket"
$gapMenu = "Journal around storage interval${dot}10 s before latest bucket"
$menuItem = [System.Windows.Automation.ControlType]::MenuItem

function Open-StorageHistory([string]$Name, [string]$After) {
    $request = @('open-diagnostic','--window',"$windowId",'--kind','health-process-storage-history',
        '--file',(Join-Path $State $Name))
    if ($After) { $request += @('--compare-with',(Join-Path $State $After)) }
    $null = Control $request
}

function Set-Budget([string]$Name, [string]$Value) {
    $edit = [System.Windows.Automation.ControlType]::Edit
    $field = Wait-Until "available budget '$Name'" { Find-Element $Name $edit }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Value)
}

function Open-Peak([string]$Name, [string[]]$Unavailable, [string]$Source = 'System journal', [string]$Menu = $script:peakMenu) {
    $scroll = @{ scroll = $null }
    $triggerName = $Menu
    $triggerType = $button
    $latest = $Menu -eq $latestMenu
    $reveal = {
        $trigger = Find-Element $triggerName $triggerType
        if (!$trigger -or !$trigger.Current.IsEnabled -or !$trigger.Current.IsOffscreen) { return }
        if ($latest) {
            # The latest interval is the final row. Its journal button is
            # on the left, while the comparison can also scroll horizontally
            # to bring a focused budget field into view.
            $viewport = Find-NativeVerticalScroll $trigger
            if ($viewport) {
                $left = if ($viewport.Current.HorizontallyScrollable) { 0 } else { -1 }
                $viewport.SetScrollPercent($left, 100)
            }
            return
        }
        Move-NativeControlIntoView $trigger $scroll -HalfPage
    }.GetNewClosure()
    $choice = Get-NativeMenuAction $triggerName "$Name${dot}$Source" -VisibleItem -Reveal $reveal
    foreach ($peak in $Unavailable) {
        foreach ($scope in 'System journal','Kernel journal','Service journal') {
            $label = "$peak${dot}$scope"
            if (Find-Element $label $menuItem -Visible) { throw "The peak menu offered '$label' unexpectedly" }
        }
    }
    Invoke-Button $choice
}

function Assert-Journal([string]$From, [string]$Before, [string]$Event = 'historical system event',
        [string]$Source = 'System journal') {
    $format = 'yyyy-MM-dd HH:mm:ss zzz'
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    $start = [DateTimeOffset]::Parse($From, $invariant).ToLocalTime().ToString($format, $invariant)
    $end = [DateTimeOffset]::Parse($Before, $invariant).ToLocalTime().ToString($format, $invariant)
    $range = "From $start${dot}Before $end"
    try {
        $null = Wait-Until "$Source with '$range' and '$Event'" {
            (Find-Element $range) -and
                (Find-Element "$Source${dot}historical range") -and
                ((Read-DisplayedHealthLog $window) -like "*$Event*")
        }
    } catch {
        throw "$_ Visible text: $((Get-NativeTextLabels) -join ' | ')"
    }
}

function Back-ToStorage {
    Invoke-Button (Wait-Until 'back to storage history' { Find-Element 'Back to storage history' $button })
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $login = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id

    Open-StorageHistory 'other-port.json'
    $null = Wait-Until 'the file for a different port opens' {
        Get-NativeTextLabels | Where-Object { $_ -like '*other-port.json' }
    }
    if (Find-Element $script:peakMenu $button) { throw 'A history for another SSH port offered a journal' }
    if (Find-Element $latestMenu $button) { throw 'Another SSH port offered an interval journal' }

    Open-StorageHistory 'before.json'
    Open-Peak 'Read peak' @('Write peak')
    Assert-Journal '2026-07-01T00:05:00Z' '2026-07-01T00:10:00Z'
    Back-ToStorage
    $null = Wait-Until 'the saved history returns with peak navigation' { Find-Element $script:peakMenu $button }
    if (Find-Element $gapMenu $button) { throw 'An unmeasured interval offered a journal' }
    Open-Peak 'Interval' @() 'System journal' $latestMenu
    Assert-Journal '2026-07-01T00:05:05Z' '2026-07-01T00:10:05Z' 'summer nonpeak interval'
    Back-ToStorage
    $null = Wait-Until 'the storage history returns with interval navigation' { Find-Element $latestMenu $button }

    Open-StorageHistory 'other-port.json' 'after.json'
    Set-NativeExpansion 'Peak budgets' $true
    Set-Budget 'Minimum measured buckets per capture' '1'
    Set-Budget 'Max write peak increase (B/s)' '0'
    $null = Wait-Until 'the comparison shows the exceeded budget' { Find-Element 'Budget exceeded' }
    Open-Peak 'After interval' @('Before interval') 'System journal' $latestMenu
    Assert-Journal '2026-01-01T00:05:05Z' '2026-01-01T00:10:05Z' 'winter nonpeak interval'
    Back-ToStorage
    $null = Wait-Until 'the interval returns to the comparison and its budget' {
        (Find-Element 'Budget exceeded') -and (Find-Element $latestMenu $button)
    }
    $unavailable = @('Before read peak','Before write peak','After read peak')
    Open-Peak 'After write peak' $unavailable 'Kernel journal'
    Assert-Journal '2026-01-01T00:05:00Z' '2026-01-01T00:10:00Z' 'kernel: block device timeout' 'Kernel journal'
    Back-ToStorage
    $null = Wait-Until 'the comparison remembers the expanded budget and its inputs' {
        (Find-Element 'Budget exceeded') -and (Find-Element $script:peakMenu $button)
    }

    Open-Peak 'After write peak' $unavailable 'Service journal'
    $retired = 'Journal for retired@disk.service'
    $live = 'Journal for worker@demo.service'
    $null = Wait-Until 'the selected peak window finds a retired service' {
        (Find-Element $retired $button) -and !(Find-Element $live $button)
    }
    Select-NativeComboItem 'Service list' 'Current services' -Close
    $null = Wait-Until 'the current inventory remains available on request' {
        (Find-Element $live $button) -and !(Find-Element $retired $button)
    }
    Select-NativeComboItem 'Service list' 'Services in interval' -Close
    Invoke-Button (Wait-Until 'return to the services at the peak' { Find-Element $retired $button })
    Assert-Journal '2026-01-01T00:05:00Z' '2026-01-01T00:10:00Z' 'retired worker flushed writes' 'Service journal'
    Invoke-Button (Wait-Until 'return to the service picker' { Find-Element 'Back to services' $button })
    Back-ToStorage
    $null = Wait-Until 'the service round trip keeps the peak budget comparison' {
        (Find-Element 'Budget exceeded') -and (Find-Element $script:peakMenu $button)
    }

    Open-Peak 'After write peak' $unavailable
    Assert-Journal '2026-01-01T00:05:00Z' '2026-01-01T00:10:00Z' 'command window journal event'
    $current = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','3')
    if ($current.connection_generation -ne $login.connection_generation) { throw 'Journal navigation replaced the SSH connection' }
    $null = Control @('open','--profile','Palette PowerShell','--activate')
    $null = Wait-Until 'switching panes restores the comparison without exposing logs on the local pane' {
        (Find-Element 'Process storage I/O history comparison') -and
            (Find-Element 'Budget exceeded') -and !(Find-Element $script:peakMenu $button) -and
            !(Find-Element $latestMenu $button)
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
