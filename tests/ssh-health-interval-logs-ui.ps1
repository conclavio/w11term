[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'log-history-trace'
$invariant = [Globalization.CultureInfo]::InvariantCulture
$dot = ' ' + [char]0xb7 + ' '
$menu = 'Logs around sample' + [char]0x2026
$between = 'Logs between samples' + [char]0x2026
$selector = 'SSH Health history interval'
$bootId = '9bad41f738254cc5b7e928eba53a1615'
$bootLabel = 'Boot ' + $bootId.Substring(0, 8)

function Click-Interval([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll }
        else { $item }
    })
}

function Open-History([string]$Name) {
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',(Join-Path $State $Name))
    Set-NativeExpansion 'Inspect interval' $true
}

function Local-Bound([string]$Time) {
    [DateTimeOffset]::Parse($Time, $invariant).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
}

function Check-Scope([string]$From, [string]$Before) {
    $label = "From $(Local-Bound $From)${dot}Before $(Local-Bound $Before)"
    try {
        $null = Wait-Until "inventory scope '$label'" { Find-Element $label }
    } catch {
        $labels = (Get-NativeTextLabels) -join ' | '
        throw "$_ Visible text: $labels"
    }
}

function Open-LogMenu([string]$Name, [string]$triggerName = $menu) {
    $scroll = @{ scroll = $null }
    $triggerType = $button
    $reveal = {
        $trigger = Find-Element $triggerName $triggerType
        if ($trigger) { Move-NativeControlIntoView $trigger $scroll }
    }.GetNewClosure()
    Invoke-Button (Get-NativeMenuAction $triggerName $Name -VisibleItem -Reveal $reveal)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $login = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id

    Open-History 'other-port.json'
    $null = Wait-Until 'the unmatched history still opens' { Find-Element "RAM used${dot}25%" }
    if (Find-Element $menu $button) { throw 'A history for another SSH port offered live logs' }

    Open-History 'winter.json'
    $null = Wait-Until 'the matching history offers log navigation' { Find-Element $menu $button }
    Select-NativeComboItem $selector "5 s before latest${dot}No sample" -Close
    $null = Wait-Until 'a gap cannot open logs' {
        (Find-Element 'No readings were recorded in this interval.') -and !(Find-Element $menu $button)
    }
    $latest = Local-Bound '2026-01-01T00:07:40Z'
    Select-NativeComboItem $selector "Latest${dot}$latest" -Close
    Click-Interval 'Use interval as baseline'
    $older = Local-Bound '2026-01-01T00:07:30Z'
    Select-NativeComboItem $selector "10 s before latest${dot}$older" -Close
    $low = "RAM used${dot}Before 25%${dot}After 47%"
    $null = Wait-Until 'the interval has the historical sample and its pinned baseline' {
        Get-NativeTextLabels | Where-Object { $_ -and $_.StartsWith($low) }
    }
    Open-LogMenu 'Docker logs'
    Check-Scope '2026-01-01T00:05:00Z' '2026-01-01T00:10:00Z'
    if (([IO.File]::ReadAllLines($trace)).Count -ne 0) { throw 'The source list started a log query' }
    Click-Interval 'Logs for web'
    $null = Wait-Until 'the selected container opens on the closer of the two Docker entries' {
        (Read-DisplayedHealthLog $window) -like '*historical docker stderr*' -and (Find-Element 'Showing line 2')
    }
    Click-Interval 'Back to containers'
    Click-Interval 'Back to interval'
    $null = Wait-Until 'return restores the chosen interval and baseline' {
        (Find-Element 'Clear interval baseline' $button) -and
            (Get-NativeTextLabels | Where-Object { $_ -and $_.StartsWith($low) })
    }

    (Wait-CheckBox 'Full range' Off).Toggle()
    $null = Wait-Until 'the reverse range offers logs between both recorded observations' {
        (Find-Element $between $button) -and !(Find-Element $menu $button)
    }
    Open-LogMenu 'System journal' $between
    Check-Scope '2026-01-01T00:07:30Z' '2026-01-01T00:07:41Z'
    $null = Wait-Until 'the exact interval query uses the recorded boot and includes the last second' {
        (Find-Element $bootLabel) -and (Read-DisplayedHealthLog $window) -like '*range endpoint event*'
    }
    $nearest = 'Find nearest log entry' + [char]0x2026
    $selectedTime = [DateTimeOffset]::Parse('2026-01-01T00:07:30.700Z').ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss.fff zzz', $invariant)
    $baselineTime = [DateTimeOffset]::Parse('2026-01-01T00:07:40.700Z').ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss.fff zzz', $invariant)
    $null = Wait-Until 'opening the reverse range lands on the selected sample without a manual jump' {
        (Find-Element 'Showing line 3') -and (Find-Element "100 ms before sample${dot}10.1 s before baseline")
    }
    Open-LogMenu "Pinned baseline${dot}$baselineTime" $nearest
    $null = Wait-Until 'the pinned baseline uses the nearest event across the whole document' {
        (Find-Element 'Showing line 1') -and (Find-Element "9.3 s after sample${dot}700 ms before baseline")
    }
    Open-LogMenu "Selected sample${dot}$selectedTime" $nearest
    $null = Wait-Until 'the selected sample can still be revisited' { Find-Element 'Showing line 3' }
    Click-Interval 'Back in log'
    $null = Wait-Until 'local history restores the pinned baseline' { Find-Element 'Showing line 1' }
    Click-Interval 'Back in log'
    $null = Wait-Until 'local history restores the initial sample' { Find-Element 'Showing line 3' }
    Click-Interval 'Back to interval'
    $null = Wait-CheckBox 'Full range' On
    $null = Wait-Until 'returning keeps the reverse order, pin and gaps' {
        (Find-Element "Plotted range${dot}2 of 3 sampled") -and
            (Get-NativeTextLabels | Where-Object { $_ -and $_.StartsWith($low) })
    }
    Open-LogMenu 'Docker logs' $between
    Check-Scope '2026-01-01T00:07:30Z' '2026-01-01T00:07:41Z'
    Click-Interval 'Back to interval'
    (Wait-CheckBox 'Full range' On).Toggle()
    $null = Wait-Until 'switching off full range restores the five-minute action' {
        (Find-Element $menu $button) -and !(Find-Element $between $button)
    }
    Open-History 'summer.json'
    Open-LogMenu 'System journal'
    Check-Scope '2026-07-01T00:05:00Z' '2026-07-01T00:10:00Z'
    $null = Wait-Until 'the sample opens its boot in the system journal directly' {
        (Find-Element "System journal${dot}historical range") -and (Find-Element $bootLabel) -and
            (Read-DisplayedHealthLog $window) -like '*command window journal event*'
    }
    if (([IO.File]::ReadAllLines((Join-Path $fixture 'services-trace'))).Count -ne 0) {
        throw 'Opening the system journal from an interval loaded the service list'
    }
    Click-Interval 'Back to interval'
    $null = Wait-Until 'the system journal returns directly to inspection' {
        (Find-Element 'Saved SSH Health history') -and (Find-Element $menu $button)
    }
    Open-LogMenu 'Service journal'
    Check-Scope '2026-07-01T00:05:00Z' '2026-07-01T00:10:00Z'
    $retired = 'Journal for retired@west.service'
    $currentService = 'Journal for worker@demo.service'
    $null = Wait-Until 'the capped historical list includes removed units and manager messages' {
        (Find-Element $retired $button) -and (Find-Element 'Journal for manager-only.service' $button) -and
            (Find-Element 'Services found in the newest 2048 journal entries') -and
            !(Find-Element 'Journal for outside-limit.service' $button)
    }
    if (([IO.File]::ReadAllLines((Join-Path $fixture 'services-trace'))).Count -ne 0) {
        throw 'Finding historical services loaded the live inventory'
    }
    Select-NativeComboItem 'Service list' 'Current services' -Close
    $null = Wait-Until 'the current service inventory is available explicitly' {
        (Find-Element $currentService $button) -and !(Find-Element $retired $button)
    }
    Select-NativeComboItem 'Service list' 'Services in interval' -Close
    $null = Wait-Until 'returning to the historical list restores its journal services' {
        (Find-Element $retired $button) -and !(Find-Element $currentService $button)
    }
    Click-Interval 'System journal'
    $null = Wait-Until 'the system journal opened from the service picker keeps the captured boot' {
        (Find-Element $bootLabel) -and (Read-DisplayedHealthLog $window) -like '*command window journal event*'
    }
    Click-Interval 'Back to services'
    Click-Interval $retired
    $null = Wait-Until 'the removed service journal shows the captured boot' {
        (Find-Element $bootLabel) -and (Read-DisplayedHealthLog $window) -like '*command window journal event*'
    }
    $snapshot = Join-Path $State 'captured-boot-service.txt'
    Click-Interval ('Save log snapshot' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH log snapshot'
    $null = Wait-Until 'enter the service journal export path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $snapshot) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $snapshot, 'ssh-log-snapshot.txt')
    }
    $null = Wait-Until 'save the service journal' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the service log snapshot retains its captured boot' {
        if (![IO.File]::Exists($snapshot)) { return }
        $text = [IO.File]::ReadAllText($snapshot)
        $text.Contains('Systemd journal for retired@west.service') -and
            $text.Contains("Journal boot${dot}$bootId") -and $text.Contains('command window journal event')
    }

    Click-Interval 'Back to services'
    Click-Interval 'Back to interval'
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$snapshot)
    $null = Wait-Until 'the offline service snapshot shows its boot and contents' {
        (Find-Element 'Saved SSH log snapshot') -and (Find-Element "Journal boot${dot}$bootId") -and
            (Read-DisplayedHealthLog $window) -like '*command window journal event*'
    }
    Open-History 'legacy.json'
    Open-LogMenu 'System journal'
    $null = Wait-Until 'a legacy capture queries the time window across boots' {
        (Find-Element 'Journal boots') -and (Read-DisplayedHealthLog $window) -like '*historical system event*'
    }
    $current = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','3')
    if ($current.connection_generation -ne $login.connection_generation) { throw 'Log navigation changed the SSH connection' }
    $null = Control @('open','--profile','Palette PowerShell','--activate')
    $null = Wait-Until 'changing panes restores the interval without moving the request to the local pane' {
        (Find-Element 'Saved SSH Health history') -and !(Find-Element $menu $button)
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
