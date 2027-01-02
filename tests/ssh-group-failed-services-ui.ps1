[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$west = [IO.File]::ReadAllText((Join-Path $State 'Fleet West'))
$traces = foreach ($name in 'Fleet West','Fleet East','Fleet South') {
    Join-Path ([IO.File]::ReadAllText((Join-Path $State $name))) 'services-trace'
}
$button = [System.Windows.Automation.ControlType]::Button
$ellipsis = [char]0x2026

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

$launch = @('--profiles', ('"' + $profiles + '"'), '--profile','"Fleet West"',
    '--tab','"Fleet East"','--tab','"Fleet South"','--tab','Witness','--cols','110','--rows','32')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru `
    -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    foreach ($session in (Control @('list')).sessions) {
        $null = Control @('wait-ssh-connected','--pane',"$($session.id)",'--timeout','15')
    }
    Run-Palette 'SSH host group'
    Click 'Select shown'
    $field = Wait-Until 'host filter' { Find-Element 'Host filter' ([System.Windows.Automation.ControlType]::Edit) -Visible }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Fleet')
    $hidden = '1 selected host is hidden by the filter.'
    $null = Wait-Until 'Witness is selected but hidden' { Find-Element $hidden }
    Invoke-NativeMenuAction 'Roster actions' "Check failed services$ellipsis"
    $null = Wait-Until 'failed, unavailable and healthy results on the correct hosts' {
        $rows = (Get-NativeTextLabels) -join '|'
        (Find-Element 'Failed services') -and
            $rows -match 'Fleet West [^|]+\|1 failed service\|worker@demo\.service' -and
            $rows -match 'Fleet East [^|]+\|Unavailable ' -and
            $rows -match 'Fleet South [^|]+\|No failed services'
    }

    [IO.File]::WriteAllText((Join-Path $west 'services-mode'), 'hold')
    Click 'Check again'
    $null = Wait-Until 'all three checks started with West still pending' {
        foreach ($file in $traces) {
            if (@((Read-AtomicFixtureText $file) -split '\r?\n' -like 'failed-services *').Count -ne 2) { return }
        }
        Find-Element "Checking services$ellipsis"
    }
    $probe = ((Read-AtomicFixtureText (Join-Path $west 'services-trace')).Trim() -split '\r?\n')[-1]
    $close = $probe -replace '^failed-services ', 'close '
    Click 'Cancel check'
    $null = Wait-Until 'cancel closes the held West channel' {
        (Find-Element 'Check canceled') -and
            ((Read-AtomicFixtureText (Join-Path $west 'session-channel-trace')) -split '\r?\n' -contains $close)
    }

    [IO.File]::WriteAllText((Join-Path $west 'services-mode'), 'ok')
    [IO.File]::WriteAllText((Join-Path $west 'failed-services-output'), "w11term-group-failed-services-v1`nend`n")
    Click 'Check again'
    $null = Wait-Until 'new check shows West recovered and East still unavailable' {
        $rows = (Get-NativeTextLabels) -join '|'
        $rows -match 'Fleet West [^|]+\|No failed services' -and
            $rows -match 'Fleet East [^|]+\|Unavailable ' -and
            $rows -match 'Fleet South [^|]+\|No failed services' -and $rows -notlike '*worker@demo.service*'
    }
    Click 'Back to host group'
    $null = Wait-Until 'filter and selection are preserved' { Find-Element $hidden }
} finally {
    Close-FixtureApp $app
}
