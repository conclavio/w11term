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
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
