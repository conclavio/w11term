[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$west = [IO.File]::ReadAllText((Join-Path $State 'Fleet West'))
$south = [IO.File]::ReadAllText((Join-Path $State 'Fleet South'))
$sample = Join-Path $west 'health-sample'
$mode = Join-Path $west 'health-mode'
$trace = Join-Path $west 'health-trace'
$southTrace = Join-Path $south 'health-trace'
$release = Join-Path $west 'health-release'
$ready = Join-Path $west 'health-ready'
$button = [System.Windows.Automation.ControlType]::Button
$link = [System.Windows.Automation.ControlType]::Hyperlink
$text = [System.Windows.Automation.ControlType]::Text
$edit = [System.Windows.Automation.ControlType]::Edit
$ellipsis = [char]0x2026
$dot = [char]0xb7

function Write-Sample([bool]$Second) {
    $uptime = if ($Second) { 12 } else { 10 }
    $user = if ($Second) { 125 } else { 100 }
    $idle = if ($Second) { 275 } else { 200 }
    $lines = @('w11term-health-v1', "uptime`t$uptime", "load`t0.50`t0.25`t0.10",
        "cpu`tcpu`t$user`t0`t0`t$idle", "memory`tMemTotal`t8388608", "memory`tMemAvailable`t5242880",
        "memory`tMemFree`t2097152", 'end')
    [IO.File]::WriteAllText($sample, ($lines -join "`n") + "`n")
}

function Click([string]$Name) {
    Invoke-Button (Wait-Until "'$Name' is available" { Find-Element $Name $button -Visible })
}

function Wait-HealthOrder([string]$First, [string]$Second) {
    $null = Wait-Until "SSH Health for '$First' sorts above '$Second'" {
        $top = Find-Element $healthLinks[$First] $link -Visible
        $bottom = Find-Element $healthLinks[$Second] $link -Visible
        $top -and $bottom -and ($top.Current.BoundingRectangle.Top -lt $bottom.Current.BoundingRectangle.Top)
    }
}

$launch = @('--profiles', ('"' + $profiles + '"'), '--profile','"Fleet West"',
    '--tab','"Fleet East"','--tab','"Fleet South"','--tab','Witness','--cols','110','--rows','32')
Write-Sample $false
$southSample = @('w11term-health-v1', "uptime`t60", "load`t0.20`t0.15`t0.10",
    "cpu`tcpu`t50`t0`t0`t60", "memory`tMemTotal`t2097152", "memory`tMemAvailable`t262144",
    "memory`tMemFree`t131072", 'end')
[IO.File]::WriteAllText((Join-Path $south 'health-sample'), ($southSample -join "`n") + "`n")
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru `
    -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $sessions = @((Control @('list')).sessions)
    if ($sessions.Count -ne 4) { throw 'Expected four SSH panes' }
    $catalog = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
    $healthLinks = @{}
    $endpoints = @{}
    foreach ($session in $sessions) {
        $null = Control @('wait-ssh-connected','--pane',"$($session.id)",'--timeout','15')
        $profile = $catalog.($session.label)
        $endpoint = "$($profile.user)@$($profile.host):$($profile.port)"
        $endpoints[$session.label] = $endpoint
        $healthLinks[$session.label] = "Open SSH Health for $($session.label) $dot $endpoint $dot Pane $($session.id)"
    }
    $westPane = ($sessions | Where-Object label -eq 'Fleet West').id
    $southSession = (Control @('list')).sessions | Where-Object label -eq 'Fleet South'
    $southEndpoint = $endpoints['Fleet South']
    Run-Palette 'SSH host group'
    Click 'Select shown'
    $field = Wait-Until 'host filter' { Find-Element 'Host filter' $edit -Visible }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Fleet')
    $null = Wait-Until 'Witness is outside the group check' { Find-Element '1 selected host is hidden by the filter.' }
    Invoke-NativeMenuAction 'Roster actions' "Check SSH Health$ellipsis"
    $null = Wait-Until 'the first West sample is held' { Test-Path -LiteralPath $ready }

    $null = Control @('send-text','--pane',"$westPane",'--no-paste','shell-kept-working')
    $null = Control @('wait-for-text','--pane',"$westPane",'--timeout','3','shell-kept-working')
    if (Test-Path -LiteralPath $release) { throw 'The shell check should finish before releasing the health channel' }
    Write-Sample $true
    [IO.File]::WriteAllText($mode, 'normal')
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'the mixed health check has two readings and one error' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains '2 of 3 hosts sampled') -and
            ($labels | Where-Object { $_ -like "CPU 25% $dot RAM 3.0 GiB / 8.0 GiB*" }) -and
            ($labels | Where-Object { $_ -like '*RAM 1.8 GiB / 2.0 GiB (87.5%)*' }) -and
            ($labels | Where-Object { $_ -like '*server rejected the SSH exec request for SSH Health*' })
    }

    Select-NativeComboItem 'Sort Health readings' 'Highest CPU' -Close
    Wait-HealthOrder 'Fleet West' 'Fleet South'
    Wait-HealthOrder 'Fleet West' 'Fleet East'
    Select-NativeComboItem 'Sort Health readings' 'Highest one-minute load' -Close
    Wait-HealthOrder 'Fleet West' 'Fleet South'
    Wait-HealthOrder 'Fleet South' 'Fleet East'
    Select-NativeComboItem 'Sort Health readings' 'Highest RAM utilization' -Close
    Wait-HealthOrder 'Fleet South' 'Fleet West'
    Wait-HealthOrder 'Fleet West' 'Fleet East'

    Invoke-Button (Wait-Until 'Fleet South health link' { Find-Element $healthLinks['Fleet South'] $link -Visible })
    $null = Wait-Until 'Fleet South is active with its own SSH Health sidebar' {
        $active = (Control @('list')).sessions | Where-Object id -eq $southSession.id
        $active.active -and $active.connection_generation -eq $southSession.connection_generation -and
            (Find-Element 'Close SSH Health' $button) -and (Find-Element $southEndpoint $text) -and
            @(Get-Content -LiteralPath $southTrace | Where-Object { $_ -like 'probe *' }).Count -gt 2
    }
    Click 'Close SSH Health'
    Run-Palette 'SSH host group'
    $null = Wait-Until 'the same group report remains open' { Find-Element '2 of 3 hosts sampled' $text }
    Wait-HealthOrder 'Fleet South' 'Fleet West'

    [IO.File]::Delete($ready)
    [IO.File]::Delete($release)
    [IO.File]::WriteAllText($mode, 'hold')
    Click 'Refresh readings'
    $null = Wait-Until 'the refreshed West probe is held' { Test-Path -LiteralPath $ready }
    $probe = (Get-Content -LiteralPath $trace | Where-Object { $_ -like 'probe *' } | Select-Object -Last 1)
    $closeLine = $probe -replace '^probe ', 'close '
    Click 'Cancel health check'
    $null = Wait-Until 'the check reports cancellation' { Find-Element 'Health check canceled' $text }
    $null = Wait-Until "cancel closes $probe" {
        (Get-Content -LiteralPath $trace) -contains $closeLine
    }
    Click 'Back to host group'
    $null = Wait-Until 'the checked roster retains its filter' { Find-Element '1 selected host is hidden by the filter.' }
} catch {
    throw "$_ at $($_.ScriptStackTrace)`nHealth trace: $((Get-Content -LiteralPath $trace) -join ' | ')`nUI: $((Get-NativeTextLabels) -join ' | ')"
} finally {
    [IO.File]::WriteAllText($release, '')
    Close-FixtureApp $app
}
