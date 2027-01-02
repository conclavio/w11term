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
    Join-Path ([IO.File]::ReadAllText((Join-Path $State $name))) 'docker-trace'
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
    $draft = 'docker ps --all'
    (Field 'Group command').SetValue($draft)
    (Field 'Host filter').SetValue('Fleet')
    $hidden = '1 selected host is hidden by the filter.'
    $null = Wait-Until 'Witness is selected but hidden' { Find-Element $hidden }
    Invoke-NativeMenuAction 'Roster actions' "Check unhealthy containers$ellipsis"
    $inspect = "Inspect web on $($targets['Fleet West'])"
    $null = Wait-Until 'only the restarting container needs attention and missing Docker is not empty' {
        $rows = (Get-NativeTextLabels) -join '|'
        (Find-Element 'Unhealthy containers') -and (Find-Element $inspect $link) -and
            $rows -match 'Fleet West [^|]+\|1 container needs attention' -and
            $rows -match 'Fleet East [^|]+\|Unavailable ' -and
            $rows -match 'Fleet South [^|]+\|No containers need attention'
    }

    [IO.File]::WriteAllText((Join-Path $west 'docker-mode'), 'hold')
    Click 'Check again'
    $held = Wait-Until 'each visible host received the refresh and West is still pending' {
        foreach ($file in $traces) {
            if (@((Read-AtomicFixtureText $file) -split '\r?\n' -like '*docker container ls *').Count -ne 2) { return }
        }
        if (Find-Element "Checking containers$ellipsis") {
            ((Read-AtomicFixtureText $traces[0]).Trim() -split '\r?\n')[-1].Split(' ')[0]
        }
    }
    Click 'Cancel check'
    $null = Wait-Until 'cancel closes the held West channel' {
        (Find-Element 'Check canceled') -and
            ((Read-AtomicFixtureText (Join-Path $west 'session-channel-trace')) -split '\r?\n' -contains "close $held")
    }

    [IO.File]::WriteAllText((Join-Path $west 'docker-mode'), 'ok')
    Click 'Check again'
    Invoke-Button (Wait-Until 'inspect the new West result' { Find-Element $inspect $link -Visible })
    $id = [IO.File]::ReadAllText((Join-Path $west 'docker-id'))
    $null = Wait-Until 'Health returned the inspected container details' {
        (Find-Element "ID $id") -and ((Get-NativeTextLabels) -like "*Restarts $dot 7*")
    }
    $active = (Control @('list')).sessions | Where-Object id -eq $westSession.id
    if (!$active.active -or $active.connection_generation -ne $westSession.connection_generation) {
        throw 'Inspect did not use the original West pane and login'
    }
    Click 'Close SSH Health'
    Run-Palette 'SSH host group'
    $null = Wait-Until 'return to the same result' { Find-Element $inspect $link }

    Click 'Select hosts with unhealthy containers'
    $null = Wait-CheckBox $targets['Fleet West'] On
    $null = Wait-CheckBox $targets['Fleet East'] Off
    $null = Wait-CheckBox $targets['Fleet South'] Off
    if ((Field 'Group command').Current.Value -cne $draft) { throw 'Selecting affected hosts changed the draft' }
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
} finally {
    Close-FixtureApp $app
}
