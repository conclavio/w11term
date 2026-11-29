[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$mode = Join-Path $fixture 'health-mode'
$dot = ' ' + [char]0xb7 + ' '
$save = 'Save SSH Health snapshot' + [char]0x2026
$title = 'Save SSH Health snapshot'
$selectedPath = Join-Path $State 'selected-health.json'
$stalePath = Join-Path $State 'stale-health.json'

function Click-HealthSnapshot([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Set-Reading([string]$Name) {
    foreach ($file in 'health-sample', 'health-process-sample') {
        [IO.File]::Copy((Join-Path $fixture "$file-$Name"), (Join-Path $fixture $file), $true)
    }
}

function Save-Json([IntPtr]$Dialog, [string]$Name) {
    $path = Join-Path $State $Name
    $null = Wait-Until 'select JSON snapshot location' { [FixtureDialog]::SetFilename($Dialog, $path, 'ssh-health.json') }
    $null = Wait-Until 'accept JSON snapshot location' { [FixtureDialog]::ClickButton($Dialog, 1) }
    $null = Wait-Until 'JSON snapshot was saved' { [IO.File]::Exists($path) }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click-HealthSnapshot 'Processes'
    $null = Wait-Until 'baseline process reading' { Find-Element 'CPU for PID 42 unavailable' }

    Set-Reading 'selected'
    Click-HealthSnapshot 'Refresh processes'
    $null = Wait-Until 'the second reading has computed interval values' { Find-Element "CPU for PID 42${dot}160.0%" }
    Click-HealthSnapshot $save
    $dialog = Wait-OwnedDialog $title
    Set-Reading 'next'
    $null = Wait-Until 'Health receives another sample while the file dialog is open' {
        Find-Element 'replacement worker'
    }
    Save-Json $dialog 'selected-health.json'

    [IO.File]::WriteAllText($mode, 'reject')
    Click-HealthSnapshot 'Refresh processes'
    $null = Wait-Until 'a rejected refresh leaves the last reading available' {
        (Find-Element 'The server rejected the SSH exec request for SSH Health') -and
            (Find-Element 'replacement worker')
    }
    Click-HealthSnapshot $save
    Save-Json (Wait-OwnedDialog $title) 'stale-health.json'

    Run-Palette 'Diagnostics overview'
    Click-HealthSnapshot ('Open saved diagnostic' + [char]0x2026)
    $open = Wait-OwnedDialog 'Open saved diagnostic'
    $null = Wait-Until 'enter the exported Health snapshot' { [FixtureDialog]::SetFilename($open, $selectedPath, '') }
    $null = Wait-Until 'accept the Health snapshot' { [FixtureDialog]::ClickButton($open, 1) }
    $null = Wait-Until 'the generic file picker reopens Health data' {
        (Find-Element 'Saved SSH Health snapshot') -and (Find-Element '6.0 MiB available of 8.0 MiB')
    }
    Set-NativeExpansion 'CPU' $true
    $null = Wait-Until 'loaded per-core values are accessible' { Find-Element 'CPU 0' }
    Set-NativeExpansion 'CPU' $false
    Set-NativeExpansion 'Processes' $true
    $null = Wait-Until 'the saved process CPU reading and partial coverage are visible' {
        (Find-Element 'worker (PID 42)') -and
            (Find-Element "1 process${dot}Partial") -and
            (Find-Element "160.0% CPU${dot}2.0 MiB resident")
    }

    Close-FixtureApp $app
    $app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--open-health-snapshot',('"' + $selectedPath + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'snapshot-launch.log')
    $window = Wait-InputWindow
    $null = Wait-Until 'offline snapshot has a control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $null = Wait-Until 'offline launch opens the snapshot' { Find-Element '6.0 MiB available of 8.0 MiB' }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening a saved snapshot started a terminal session' }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-snapshot','--file',$stalePath)
    if ($opened.kind -cne 'health-snapshot' -or $opened.comparison) { throw 'The control receipt did not identify the saved snapshot' }
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $snapshot = [IO.File]::ReadAllText($stalePath) | ConvertFrom-Json
    $stamp = [DateTimeOffset]::Parse($snapshot.sampled_at, $culture).ToString('yyyy-MM-dd HH:mm:ss zzz', $culture)
    $null = Wait-Until 'the stale snapshot displays its saved offset without an SSH session' {
        (Find-Element "Stale${dot}Sampled $stamp") -and (Find-Element '8.0 MiB available of 16.0 MiB')
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Reopening through the control pipe started a terminal session' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
