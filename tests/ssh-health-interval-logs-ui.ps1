[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'log-history-trace'
$invariant = [Globalization.CultureInfo]::InvariantCulture
$dot = ' ' + [char]0xb7 + ' '
$menu = 'Logs around sample' + [char]0x2026
$selector = 'SSH Health history interval'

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

function Open-LogMenu([string]$Name) {
    $scroll = @{ scroll = $null }
    $triggerName = $menu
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
    $null = Wait-Until 'the selected container returns the historical Docker stream' {
        (Read-DisplayedHealthLog $window) -like '*historical docker stderr*'
    }
    Click-Interval 'Back to containers'
    Click-Interval 'Back to interval'
    $null = Wait-Until 'return restores the chosen interval and baseline' {
        (Find-Element 'Clear interval baseline' $button) -and
            (Get-NativeTextLabels | Where-Object { $_ -and $_.StartsWith($low) })
    }

    Open-History 'summer.json'
    Open-LogMenu 'System journal'
    Check-Scope '2026-07-01T00:05:00Z' '2026-07-01T00:10:00Z'
    $null = Wait-Until 'the sample opens the entire system journal directly' {
        (Find-Element "System journal${dot}historical range") -and
            (Read-DisplayedHealthLog $window) -like '*historical system event*'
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
    Click-Interval 'Journal for worker@demo.service'
    $null = Wait-Until 'the selected unit returns the historical journal' {
        (Read-DisplayedHealthLog $window) -like '*historical journal record*'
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
