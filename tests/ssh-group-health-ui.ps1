[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$west = [IO.File]::ReadAllText((Join-Path $State 'Fleet West'))
$sample = Join-Path $west 'health-sample'
$mode = Join-Path $west 'health-mode'
$trace = Join-Path $west 'health-trace'
$release = Join-Path $west 'health-release'
$ready = Join-Path $west 'health-ready'
$button = [System.Windows.Automation.ControlType]::Button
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

$launch = @('--profiles', ('"' + $profiles + '"'), '--profile','"Fleet West"',
    '--tab','"Fleet East"','--tab','Witness','--cols','110','--rows','32')
Write-Sample $false
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru `
    -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $sessions = @((Control @('list')).sessions)
    if ($sessions.Count -ne 3) { throw 'Expected three SSH panes' }
    foreach ($session in $sessions) {
        $null = Control @('wait-ssh-connected','--pane',"$($session.id)",'--timeout','15')
    }
    $westPane = ($sessions | Where-Object label -eq 'Fleet West').id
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
    $null = Wait-Until 'the mixed health check has one reading and one error' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains '1 of 2 hosts sampled') -and
            ($labels | Where-Object { $_ -like "CPU 25% $dot RAM 3.0 GiB / 8.0 GiB*" }) -and
            ($labels | Where-Object { $_ -like '*server rejected the SSH exec request for SSH Health*' })
    }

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
