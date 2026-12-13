param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/window-bounds.cs')

function Focus-Fixture([IntPtr]$Target) {
    if ([FixtureMessages]::GetForegroundWindow() -ne $Target -and
        ![FixtureMessages]::SetForegroundWindow($Target)) {
        # Restore on the fixture's UI thread if Windows declines activation.
        $null = [FixtureMessages]::ShowWindowAsync($Target, 7)
        $null = Wait-Until 'fixture minimized' { [FixtureMessages]::IsIconic($Target) }
        $null = [FixtureMessages]::ShowWindowAsync($Target, 9)
    }
    $null = Wait-Until 'foreground fixture' {
        [FixtureMessages]::GetForegroundWindow() -eq $Target -and ![FixtureMessages]::IsIconic($Target)
    }
}

function Assert-StaysOpen {
    Focus-Fixture $other
    Start-Sleep -Milliseconds 400
    if ([FixtureMessages]::IsIconic($window)) { throw 'Unexpected auto-hide' }
    if ([FixtureMessages]::GetForegroundWindow() -ne $other) { throw 'Lost foreground window' }
    Focus-Fixture $window
}

# The second process provides a real switch away without sending input to the desktop.
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--demo') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'other.log')
$peer = $app
try {
    $other = Wait-InputWindow
    $argsList = @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh',
        '--drop-down-auto-hide','--summon-key','Ctrl+Alt+Shift+F18')
    $app = Start-Process -FilePath $Gui -ArgumentList $argsList -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    try {
        $window = Wait-InputWindow
        $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
        Wait-Text $pane 'ready'
        Focus-Fixture $window
        Focus-Fixture $other
        $null = Wait-Until 'auto-hidden terminal' { [FixtureMessages]::IsIconic($window) }
        $listed = (Control @('list-windows')).windows | Where-Object mode -eq 'drop_down'
        if (!$listed.minimized -or !$listed.auto_hide) { throw 'Missing auto-hidden window in the control listing' }
        if ([FixtureMessages]::GetForegroundWindow() -ne $other) { throw 'Minimizing stole focus' }

        if (![FixtureMessages]::PostMessage($window, 0x0312, [UIntPtr]::new([uint32]0x57a0), [IntPtr]0x810007)) {
            throw 'Could not post the summon message'
        }
        $null = Wait-Until 'summoned terminal' { ![FixtureMessages]::IsIconic($window) }
        Focus-Fixture $window
        Run-Palette 'Disable drop-down auto-hide'
        $null = Wait-Until 'listing reflects the new auto-hide preference' {
            (Control @('list-windows')).windows | Where-Object {
                $_.mode -eq 'drop_down' -and $_.auto_hide -eq $false -and !$_.minimized
            }
        }
        Assert-StaysOpen
        Run-Palette 'Enable drop-down auto-hide'
        Press-Key 0x7a
        $null = Wait-Until 'fullscreen' { [WindowBounds]::Read($window) -eq [WindowBounds]::Target($window, 100) }
        Assert-StaysOpen
        Press-Key 0x7a
        $null = Wait-Until 'restored drop-down' { [WindowBounds]::Read($window) -eq [WindowBounds]::Target($window, 50) }
        Wait-Text $pane 'ready'
    } finally {
        Close-FixtureApp $app
    }
} finally {
    Close-FixtureApp $peer
}
