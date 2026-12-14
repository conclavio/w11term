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
} finally {
    Close-FixtureApp $app
}
