param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$servicesTrace = Join-Path $fixture 'services-trace'

function Click-Health([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Invoke-Button (Get-NativeMenuAction 'Record SSH Health history' 'Record for 5 seconds' -VisibleItem)
    $null = Wait-Until 'the in-window Health recording is complete' {
        (Find-Element 'SSH Health recording ready') -and (Find-Element '2 of 2 samples collected')
    }

    Click-Health 'Systemd services'
    $null = Wait-Until 'the service inventory is waiting for the held SSH reply' {
        Read-LiveLogTrace $servicesTrace | Where-Object { $_ -like 'services *' } | Select-Object -First 1
    }
    Click-Health 'Inspect SSH Health recording'
    $null = Wait-Until 'the recording overlays the pending live inventory' {
        (Find-Element 'Timed recording') -and (Find-Element 'Return to SSH Health' $button) -and
            !(Find-Element 'Filter systemd services')
    }

    [IO.File]::WriteAllText((Join-Path $fixture 'services-release'), '')
    # The snapshot uses the same connection's Health lock, behind the held read.
    $null = Control @('ssh-health-snapshot','--pane',"$pane")
    Set-NativeExpansion 'Inspect interval' $true
    $dot = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'the saved view still displays its interval reading after the reply' {
        (Find-Element "RAM used${dot}25%") -and !(Find-Element 'Inspect service overlay-worker.service' $button)
    }

    Click-Health 'Return to SSH Health'
    $null = Wait-Until 'returning to Health shows the completed service read without refreshing' {
        (Find-Element '4 of 4 services') -and (Find-Element 'Inspect service overlay-worker.service' $button)
    }
    Select-NativeComboItem 'Service status' 'Running' -Close
    $null = Wait-Until 'running skips failed and active exited services' {
        (Find-Element '2 of 4 services') -and !(Find-Element 'Inspect service a-once.service' $button)
    }
    Select-NativeComboItem 'Service order' 'Recent starts' -Close
    $null = Wait-Until 'newer worker sorts above the older worker' {
        $recent = Find-Element 'Inspect service z-restarted.service' $button
        $older = Find-Element 'Inspect service overlay-worker.service' $button
        $recent -and $older -and $recent.Current.BoundingRectangle.Top -lt $older.Current.BoundingRectangle.Top
    }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $filter = Find-Element 'Filter systemd services'
    $filter.GetCurrentPattern($value).SetValue('broken')
    $null = Wait-Until 'the failed worker is hidden by running status' { Find-Element '0 of 4 services' }
    (Find-Element 'Filter systemd services').GetCurrentPattern($value).SetValue('worker')
    $null = Wait-Until 'both running workers match the search' { Find-Element '2 of 4 services' }
    if (@(Read-LiveLogTrace $servicesTrace).Count -ne 1) {
        throw 'Returning from the recording or filtering repeated the held inventory request'
    }
    Click-Health 'Back to Health'
    $null = Wait-Until 'the overview replaces the services listing' { Find-Element 'Health overview' $button }

    # A new running unit tests the query, and the failed worker tests the status.
    $output = Join-Path $fixture 'services-output'
    $fresh = [IO.File]::ReadAllText($output).Replace("`nstarts`n", "`nother.service loaded active running Other daemon`nstarts`n")
    [IO.File]::WriteAllText($output, $fresh)
    Click-Health 'Systemd services'
    $null = Wait-Until 'a fresh SSH read keeps the search, running filter and recent order' {
        $recent = Find-Element 'Inspect service z-restarted.service' $button
        $older = Find-Element 'Inspect service overlay-worker.service' $button
        $field = Find-Element 'Filter systemd services'
        $recent -and $older -and $recent.Current.BoundingRectangle.Top -lt $older.Current.BoundingRectangle.Top -and
            (Find-Element '2 of 5 services') -and $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'worker'
    }
    Click-Health 'Close SSH Health'
    $null = Wait-Until 'Health has closed' { !(Find-Element 'Close SSH Health' $button) }
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click-Health 'Systemd services'
    $null = Wait-Until 'closing Health resets the service search, status and order' {
        $failed = Find-Element 'Inspect service bad.service' $button
        $older = Find-Element 'Inspect service overlay-worker.service' $button
        $field = Find-Element 'Filter systemd services'
        $failed -and $older -and $failed.Current.BoundingRectangle.Top -lt $older.Current.BoundingRectangle.Top -and
            (Find-Element '5 of 5 services') -and $field -and $field.GetCurrentPattern($value).Current.Value -ceq ''
    }
} finally {
    Close-FixtureApp $app
}
