param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern

function Wait-FilteredTimers {
    $null = Wait-Until 'the activated service filter and only its timer' {
        $field = Find-Element 'Filter systemd timers' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'cache.service' -and
            (Find-Element '1 of 2 timers') -and (Find-Element 'Inspect timer cache-refresh.timer' $button)
    }
}

function Wait-CalendarRule([string]$Rule, [string]$Utc) {
    $localTime = [DateTimeOffset]::Parse($Utc).ToLocalTime().ToString(
        'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    $null = Wait-Until "calendar rule '$Rule' with occurrence $localTime" {
        $combo = Find-Element 'Calendar rule' ([System.Windows.Automation.ControlType]::ComboBox)
        if (!$combo -or !$combo.Current.IsEnabled) { return }
        $pattern = $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern)
        $selected = $pattern.Current.GetSelection()
        $selected.Count -eq 1 -and $selected[0].Current.Name -ceq $Rule -and (Find-Element $localTime)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Run-Palette 'SSH Health'
    Click 'Systemd services'
    $null = Wait-Until 'the service inventory' { Find-Element '2 of 2 services' }
    Click 'Timers'
    $null = Wait-Until 'both timers loaded' { Find-Element '2 of 2 timers' }
    Set-Field 'Filter systemd timers' 'cache.service'
    Wait-FilteredTimers
    Click 'Inspect timer cache-refresh.timer'
    Click 'Preview calendar'
    Wait-CalendarRule 'Mon *-*-* 02:00:00 America/Los_Angeles' '2026-03-02T10:00:00Z'
    Select-NativeComboItem 'Calendar rule' 'Sat *-*-* 04:00:00' -Close
    Wait-CalendarRule 'Sat *-*-* 04:00:00' '2026-03-07T04:00:00Z'

    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    Wait-CalendarRule 'Sat *-*-* 04:00:00' '2026-03-07T04:00:00Z'
    Click 'Back to timer details'
    $null = Wait-Until 'the inspected schedule' { Find-Element 'Fixture cache schedule' }
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    $null = Wait-Until 'the original shell retains the schedule' { Find-Element 'Fixture cache schedule' }
    Click 'Back to timers'
    Wait-FilteredTimers
    $null = Control @('focus-pane','--pane',"$peer")
    Wait-Focus $peer
    Wait-FilteredTimers

    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    Wait-Focus $other
    $null = Wait-Until 'a separate login has its own service list' {
        (Find-Element '2 of 2 services') -and !(Find-Element 'Filter systemd timers' $edit)
    }
} finally {
    Close-FixtureApp $app
}
