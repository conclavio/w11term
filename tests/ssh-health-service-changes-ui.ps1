param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'service-table.tsv'

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$mode = Join-Path $fixture 'services-mode'
$output = Join-Path $fixture 'services-output'
$initial = [IO.File]::ReadAllText($output)
$dot = ' ' + [char]0xb7 + ' '
$summary = '3 changed', '1 new', '1 no longer listed' -join $dot
$rejected = 'Previous result' + $dot + 'The server rejected the SSH exec request for SSH systemd services'

function Click-Health([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Set-ServiceFilter([string]$Query, [string]$Count) {
    $field = Wait-Until 'service filter' { Find-Element 'Filter systemd services' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
    $null = Wait-Until "filter '$Query' shows $Count" { Find-Element $Count }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    $firstStart = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    Click-Health 'Systemd services'
    $null = Wait-Until 'initial service list' { Find-Element '5 of 5 services' }
    $firstEnd = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()

    # Only the unchanged row is visible when we pin the complete inventory.
    Set-ServiceFilter 'unit:overlay-worker.service' '1 of 5 services'
    Click-Health 'Copy service table'
    $null = Wait-Until 'the filtered service table contains just the selected unit' {
        if (!(Find-Element 'Copied 1 service row')) { return }
        $rows = @(Read-ClipboardFixture | ConvertFrom-Csv -Delimiter ([char]9))
        $rows.Count -eq 1 -and $rows[0].Unit -ceq 'overlay-worker.service' -and
            $rows[0].'Unit file' -ceq 'enabled' -and $rows[0].Description -ceq 'Overlay worker' -and
            $rows[0].'Checked at' -match '[+-][0-9]{2}:[0-9]{2}$' -and
            !($rows[0].PSObject.Properties.Name -contains 'Pinned at')
    }
    Click-Health 'Use service list as baseline'
    $null = Wait-CheckBox 'Changes only' ([System.Windows.Automation.ToggleState]::Off)
    [IO.File]::Copy((Join-Path $State 'refreshed-services'), $output, $true)
    $secondStart = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    Click-Health 'Refresh systemd services'
    $null = Wait-Until 'full counts despite the active filter' {
        (Find-Element '1 of 6 services') -and ((Get-NativeTextLabels) -like "*$summary*")
    }
    $secondEnd = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    # Invoking through UI Automation alone would also work on a covered button.
    $null = Wait-Until 'comparison tools have separate columns' {
        $count = (Find-Element '1 of 6 services').Current.BoundingRectangle
        $toggle = (Find-Element 'Changes only').Current.BoundingRectangle
        $pin = (Find-Element 'Clear service list baseline' $button).Current.BoundingRectangle
        $copy = (Find-Element 'Copy service table' $button).Current.BoundingRectangle
        $count.Width -gt 0 -and $toggle.Width -gt 0 -and $pin.Width -gt 0 -and $copy.Width -gt 0 -and
            $count.Right -le $toggle.Left -and $toggle.Right -le $pin.Left -and $pin.Right -le $copy.Left
    }
    $null = Wait-Until 'the journal shortcut sits beside inspection' {
        $inspect = (Find-Element 'Inspect service overlay-worker.service' $button).Current.BoundingRectangle
        $clock = (Find-Element 'Journal between service lists for overlay-worker.service' $button).Current.BoundingRectangle
        $inspect.Width -gt 0 -and $clock.Width -gt 0 -and $inspect.Right -le $clock.Left
    }
    (Wait-CheckBox 'Changes only' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-Until 'the unchanged service is hidden and cannot be copied' {
        $copy = Find-Element 'Copy service table' $button
        (Find-Element '0 of 6 services') -and $copy -and !$copy.Current.IsEnabled
    }
    Set-ServiceFilter '' '5 of 6 services'
    $null = Wait-Until 'the changed rows explain every difference' {
        $labels = Get-NativeTextLabels
        ($labels -like '*Start time changed*') -and ($labels -like '*Previously enabled*') -and
            ($labels -like "*Previously failed$($dot)failed (loaded)*") -and
            ($labels -like '*Newly listed*') -and ($labels -clike '*No longer listed*') -and
            !(Find-Element 'Inspect service overlay-worker.service' $button)
    }
    Click-Health 'Copy service table'
    $null = Wait-Until 'the comparison separates missing, new, changed and restarted services' {
        if (!(Find-Element 'Copied 5 service rows')) { return }
        $rows = @(Read-ClipboardFixture | ConvertFrom-Csv -Delimiter ([char]9))
        $removed = $rows | Where-Object Unit -CEQ 'worker@demo.service'
        $new = $rows | Where-Object Unit -CEQ 'new.service'
        $changed = $rows | Where-Object Unit -CEQ 'steady.service'
        $restarted = $rows | Where-Object Unit -CEQ 'z-restarted.service'
        $rows.Count -eq 5 -and $rows.Unit -cnotcontains 'overlay-worker.service' -and
            $removed.Change -ceq 'No longer listed' -and $removed.'Before active' -ceq 'active' -and
            $removed.'Before description' -ceq 'One shot' -and !$removed.Active -and !$removed.Description -and
            $new.Change -ceq 'Newly listed' -and !$new.'Before unit file' -and $new.'Unit file' -ceq 'enabled' -and
            $changed.'Before unit file' -ceq 'enabled' -and $changed.'Unit file' -ceq 'disabled' -and
            $restarted.Change -ceq 'Start time changed' -and $restarted.'Pinned at' -match '[+-][0-9]{2}:[0-9]{2}$'
    }
    $interval = 'Journal between service lists for worker@demo.service'
    Set-ServiceFilter 'unit:worker@demo.service' '1 of 6 services'
    $null = Wait-Until 'the removed service is visible without live actions' {
        ((Get-NativeTextLabels) -clike '*No longer listed*') -and
            !(Find-Element 'Inspect service worker@demo.service' $button) -and
            !(Find-Element 'Journal for worker@demo.service' $button)
    }
    Click-Health $interval
    $null = Wait-Until 'bounded journal for the removed service' {
        (Read-DisplayedHealthLog $window) -like '*preset journal result*'
    }
    if (Find-Element 'Inspect service worker@demo.service' $button) {
        throw 'The historical journal exposed live inspection for a removed unit'
    }
    $journal = @(Read-LiveLogTrace (Join-Path $fixture 'log-history-trace'))
    if ($journal.Count -ne 1 -or
        $journal[0] -notmatch " --since=@(\d+) --until=@(\d+)\.999999 --unit='worker@demo.service'\z") {
        throw "Unexpected interval journal request: $journal"
    }
    $since = [long]$Matches[1]
    $until = [long]$Matches[2]
    if ($since -lt $firstStart -or $since -gt $firstEnd -or $until -lt $secondStart -or $until -gt $secondEnd) {
        throw "Journal bounds $since through $until did not match the two inventory reads"
    }
    Click-Health 'Back to services'
    $null = Wait-Until 'Back restores the removed unit and filtered comparison' {
        $field = Find-Element 'Filter systemd services'
        $field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'unit:worker@demo.service' -and
            (Find-Element '1 of 6 services') -and (Find-Element $interval $button) -and
            ((Get-NativeTextLabels) -like "*$summary*")
    }
    $null = Wait-CheckBox 'Changes only' ([System.Windows.Automation.ToggleState]::On)
    Set-ServiceFilter '' '5 of 6 services'
    Select-NativeComboItem 'Service status' 'Running' -Close
    $null = Wait-Until 'only the recovered and restarted workers are running and changed' {
        (Find-Element '2 of 6 services') -and (Find-Element 'Inspect service bad.service' $button) -and
            (Find-Element 'Inspect service z-restarted.service' $button)
    }
    Select-NativeComboItem 'Service order' 'Recent starts' -Close
    $null = Wait-Until 'the restarted service is listed first' {
        $first = Find-Element 'Inspect service z-restarted.service' $button
        $second = Find-Element 'Inspect service bad.service' $button
        $first -and $second -and $first.Current.BoundingRectangle.Top -lt $second.Current.BoundingRectangle.Top
    }
    Click-Health 'Copy service table'
    $null = Wait-Until 'the copied comparison follows status and recent-start order' {
        if (!(Find-Element 'Copied 2 service rows')) { return }
        $rows = @(Read-ClipboardFixture | ConvertFrom-Csv -Delimiter ([char]9))
        ($rows.Unit -join ',') -ceq 'z-restarted.service,bad.service' -and
            $rows[1].'Before active' -ceq 'failed' -and $rows[1].Active -ceq 'active'
    }
    Select-NativeComboItem 'Service status' 'All states' -Close
    $null = Wait-Until 'restore all changes' { Find-Element '5 of 6 services' }

    [IO.File]::WriteAllText($mode, 'reject')
    Click-Health 'Refresh systemd services'
    $null = Wait-Until 'failed refresh preserves the previous comparison' {
        $copy = Find-Element 'Copy service table' $button
        (Find-Element $rejected) -and (Find-Element '5 of 6 services') -and $copy -and !$copy.Current.IsEnabled -and
            ((Get-NativeTextLabels) -like "*$summary*")
    }
    [IO.File]::WriteAllText($output, $initial)
    [IO.File]::WriteAllText($mode, 'ok')
    Click-Health 'Refresh systemd services'
    $null = Wait-Until 'restoring the pinned inventory clears every difference' {
        (Find-Element '0 of 5 services') -and !(Find-Element $rejected) -and
            !((Get-NativeTextLabels) -like "*$summary*")
    }
    $null = Wait-CheckBox 'Changes only' ([System.Windows.Automation.ToggleState]::On)
    Click-Health 'Clear service list baseline'
    $null = Wait-Until 'clearing the baseline restores the live list' {
        (Find-Element '5 of 5 services') -and (Find-Element 'Use service list as baseline' $button) -and
        (Find-Element 'Inspect service worker@demo.service' $button) -and
            !(Find-Element $interval $button) -and !(Find-Element 'Changes only')
    }
} finally {
    Close-FixtureApp $app
}
