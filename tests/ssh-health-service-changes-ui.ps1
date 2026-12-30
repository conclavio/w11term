param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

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
    Click-Health 'Systemd services'
    $null = Wait-Until 'initial service list' { Find-Element '5 of 5 services' }

    # Only the unchanged row is visible when we pin the complete inventory.
    Set-ServiceFilter 'unit:overlay-worker.service' '1 of 5 services'
    Click-Health 'Use service list as baseline'
    $null = Wait-CheckBox 'Changes only' ([System.Windows.Automation.ToggleState]::Off)
    [IO.File]::Copy((Join-Path $State 'refreshed-services'), $output, $true)
    Click-Health 'Refresh systemd services'
    $null = Wait-Until 'full counts despite the active filter' {
        (Find-Element '1 of 6 services') -and ((Get-NativeTextLabels) -like "*$summary*")
    }
    (Wait-CheckBox 'Changes only' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-Until 'the unchanged service is hidden' { Find-Element '0 of 6 services' }
    Set-ServiceFilter '' '5 of 6 services'
    $null = Wait-Until 'the changed rows explain every difference' {
        $labels = Get-NativeTextLabels
        ($labels -like '*Start time changed*') -and ($labels -like '*Previously enabled*') -and
            ($labels -like "*Previously failed$($dot)failed (loaded)*") -and
            ($labels -like '*Newly listed*') -and ($labels -clike '*No longer listed*') -and
            !(Find-Element 'Inspect service overlay-worker.service' $button)
    }
    Set-ServiceFilter 'unit:a-once.service' '1 of 6 services'
    $null = Wait-Until 'the removed service is visible without live actions' {
        ((Get-NativeTextLabels) -clike '*No longer listed*') -and
            !(Find-Element 'Inspect service a-once.service' $button) -and
            !(Find-Element 'Journal for a-once.service' $button)
    }
    Set-ServiceFilter '' '5 of 6 services'
    Select-NativeComboItem 'Service status' 'Running' -Close
    $null = Wait-Until 'only the recovered and restarted workers are running and changed' {
        (Find-Element '2 of 6 services') -and (Find-Element 'Inspect service bad.service' $button) -and
            (Find-Element 'Inspect service z-restarted.service' $button)
    }
    Select-NativeComboItem 'Service status' 'All states' -Close
    $null = Wait-Until 'restore all changes' { Find-Element '5 of 6 services' }

    [IO.File]::WriteAllText($mode, 'reject')
    Click-Health 'Refresh systemd services'
    $null = Wait-Until 'failed refresh preserves the previous comparison' {
        (Find-Element $rejected) -and (Find-Element '5 of 6 services') -and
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
            (Find-Element 'Inspect service a-once.service' $button) -and !(Find-Element 'Changes only')
    }
} finally {
    Close-FixtureApp $app
}
