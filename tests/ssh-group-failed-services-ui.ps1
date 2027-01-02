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
$link = [System.Windows.Automation.ControlType]::Hyperlink
$ellipsis = [char]0x2026

function Field([string]$Name) {
    Wait-Until "editable '$Name'" {
        $element = Find-Element $Name ([System.Windows.Automation.ControlType]::Edit)
        $value = $null
        if ($element -and $element.TryGetCurrentPattern(
                [System.Windows.Automation.ValuePattern]::Pattern, [ref]$value)) { $value }
    }
}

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
    $targets = @{}
    $dot = [char]0xb7
    $catalog = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
    foreach ($session in (Control @('list')).sessions) {
        $profile = $catalog.($session.label)
        $endpoint = "$($profile.user)@$($profile.host):$($profile.port)"
        $targets[$session.label] = "$($session.label) $dot $endpoint $dot Pane $($session.id)"
        $null = Control @('wait-ssh-connected','--pane',"$($session.id)",'--timeout','15')
    }
    $sessions = (Control @('list')).sessions
    $westSession = $sessions | Where-Object label -eq 'Fleet West'
    $witness = $sessions | Where-Object label -eq 'Witness'
    $null = Control @('focus-pane','--pane',"$($witness.id)")
    Run-Palette 'SSH host group'
    Click 'Select shown'
    $draft = 'systemctl status worker@demo.service'
    (Field 'Group command').SetValue($draft)
    (Field 'Host filter').SetValue('Fleet')
    $hidden = '1 selected host is hidden by the filter.'
    $null = Wait-Until 'Witness is selected but hidden' { Find-Element $hidden }
    Invoke-NativeMenuAction 'Roster actions' "Check failed services$ellipsis"
    $null = Wait-Until 'failed, unavailable and healthy results on the correct hosts' {
        $rows = (Get-NativeTextLabels) -join '|'
        (Find-Element 'Failed services') -and
            $rows -match 'Fleet West [^|]+\|1 failed service' -and
            $rows -match 'Fleet East [^|]+\|Unavailable ' -and
            $rows -match 'Fleet South [^|]+\|No failed services'
    }

    $inspect = "Inspect worker@demo.service on $($targets['Fleet West'])"
    Invoke-Button (Wait-Until 'inspect the failed unit on West' { Find-Element $inspect $link -Visible })
    $null = Wait-Until 'the alias opens on the original West connection' {
        $active = (Control @('list')).sessions | Where-Object id -eq $westSession.id
        $active.active -and $active.connection_generation -eq $westSession.connection_generation -and
            (Find-Element 'Close SSH Health' $button) -and
            (Find-Element "Canonical unit $dot worker@canonical.service")
    }
    Click 'Close SSH Health'
    Run-Palette 'SSH host group'
    $null = Wait-Until 'return to the same failed service without a new check' { Find-Element $inspect $link }

    Click 'Select hosts with failures'
    $null = Wait-CheckBox $targets['Fleet West'] On
    $null = Wait-CheckBox $targets['Fleet East'] Off
    $null = Wait-CheckBox $targets['Fleet South'] Off
    if ((Field 'Group command').Current.Value -cne $draft) { throw 'Selecting failed hosts changed the draft' }
    (Field 'Host filter').SetValue('')
    $null = Wait-CheckBox $targets['Witness'] Off
    Click 'Restore draft'
    $null = Wait-Until 'the Fleet filter hides the checked Witness again' { Find-Element $hidden }
    if ((Field 'Host filter').Current.Value -cne 'Fleet' -or (Field 'Group command').Current.Value -cne $draft) {
        throw 'Restore draft lost the original filter or command'
    }
    foreach ($hostName in 'Fleet West','Fleet East','Fleet South') {
        $null = Wait-CheckBox $targets[$hostName] On
    }
    Invoke-NativeMenuAction 'Roster actions' "Check failed services$ellipsis"
    $null = Wait-Until 'recheck with the restored roster' { Find-Element $inspect $link }

    [IO.File]::WriteAllText((Join-Path $west 'services-mode'), 'hold')
    Click 'Check again'
    $null = Wait-Until 'all three checks started with West still pending' {
        foreach ($file in $traces) {
            if (@((Read-AtomicFixtureText $file) -split '\r?\n' -like 'failed-services *').Count -ne 3) { return }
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
    $south = [IO.File]::ReadAllText((Join-Path $State 'Fleet South'))
    [IO.File]::WriteAllText((Join-Path $south 'failed-services-output'), "w11term-group-failed-services-v1`nqueue.service loaded failed failed Jobs`nend`n")
    [IO.File]::WriteAllText((Join-Path $west 'failed-services-output'), "w11term-group-failed-services-v1`nend`n")
    Click 'Check again'
    $null = Wait-Until 'new check shows West recovered and East still unavailable' {
        $rows = (Get-NativeTextLabels) -join '|'
        $rows -match 'Fleet West [^|]+\|No failed services' -and
            $rows -match 'Fleet East [^|]+\|Unavailable ' -and
            $rows -match 'Fleet South [^|]+\|1 failed service' -and !(Find-Element $inspect $link)
    }
    $southId = ($sessions | Where-Object label -eq 'Fleet South').id
    $null = Control @('close-pane','--pane',"$southId")
    Invoke-Button (Wait-Until 'previously collected unit after its pane closes' {
        Find-Element "Inspect queue.service on $($targets['Fleet South'])" $link -Visible
    })
    $null = Wait-Until 'stay in the group and require a new reading' {
        (Find-Element 'Failed services') -and
            (Find-Element "Pane $southId closed or its SSH connection changed. Check again before inspecting this service.")
    }
    Click 'Select hosts with failures'
    $null = Wait-Until 'a closed failed host cannot replace the roster' {
        (Find-Element 'Failed services') -and
            (Find-Element 'The affected hosts or their SSH logins changed. Review the roster and check again.')
    }
    Click 'Back to host group'
    $null = Wait-Until 'filter and selection are preserved' { Find-Element $hidden }
} finally {
    Close-FixtureApp $app
}
