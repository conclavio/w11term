param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/launch-windows.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/window-bounds.cs')
$settings = [IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH)
$dot = ' ' + [char]0xb7 + ' '
foreach ($conflict in $true,$false) {
    $name = 'Build console'
    $key = if ($conflict) { 'Ctrl+Alt+Up' } else { 'Ctrl+Alt+Shift+F19' }
    $profile = if ($conflict) { '"Palette PowerShell"' } else { 'palette-ssh' }
    $arguments = @('--profiles',('"' + $profiles + '"'),'--profile',$profile,
        '--window-name',('"' + $name + '"'),'--summon-key',$key)
    if (!$conflict) { $arguments += @('--fullscreen','--focus-mode','--always-on-top') }
    $app = Start-Process -FilePath $Gui -ArgumentList $arguments -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    try {
        $window = Wait-InputWindow
        $null = Wait-Until 'caption with the requested name' {
            $app.Refresh()
            $app.MainWindowTitle.StartsWith("w11term$dot$name$dot")
        }
        $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        $owner = Wait-Until 'named window in list-windows' {
            (Control @('list-windows')).windows | Where-Object name -ceq $name
        }
        $pane = (Wait-Until 'original pane' { Sessions | Where-Object window_id -eq $owner.window_id }).id
        if ($conflict) {
            Wait-Text $pane 'PS '
            if ($owner.summon_shortcut) { throw 'A conflicting key was claimed' }
            $warning = "Window shortcut unavailable. Ctrl+Alt+Up is already assigned to Focus above. Clear or change that shortcut first. $dot Dismiss"
            Invoke-Button (Wait-Until 'a visible, dismissible conflict warning' { Find-Element $warning $button -Visible })
            $null = Wait-Until 'dismissed warning' { !(Find-Element $warning $button) }
        } else {
            Wait-Text $pane 'ready'
            if ($owner.summon_shortcut -cne $key) { throw 'The first published window did not have its requested shortcut' }
            if ($owner.mode -cne 'fullscreen') { throw 'Window did not start in fullscreen' }
            if (!$owner.focus_mode -or !$owner.always_on_top) { throw 'The initial launch flags were not published together' }
            $null = Wait-Until 'fullscreen covers the monitor and remains topmost' {
                [WindowBounds]::Read($window) -eq [WindowBounds]::Target($window, 100) -and [WindowBounds]::IsTopmost($window)
            }
            $child = Control @('open','--profile','Palette PowerShell','--new-window')
            Wait-Text $child.pane 'PS '
            $windows = (Control @('list-windows')).windows
            $next = $windows | Where-Object window_id -ne $owner.window_id
            $original = $windows | Where-Object window_id -eq $owner.window_id
            if ($windows.Count -ne 2 -or !$next -or $next.name -or $next.summon_shortcut -or
                $next.focus_mode -ne $false -or $next.always_on_top -ne $false -or
                !$original.focus_mode -or !$original.always_on_top -or
                $next.mode -cne 'normal' -or $original.mode -cne 'fullscreen' -or
                $original.name -cne $name -or $original.summon_shortcut -cne $key) {
                throw 'Opening a sibling copied or changed the initial window identity'
            }
            Press-Key 0x7a
            $null = Wait-Until 'F11 restores the compact topmost window' {
                [WindowBounds]::Read($window) -ne [WindowBounds]::Target($window, 100) -and
                    [WindowBounds]::IsTopmost($window) -and (Find-Element 'Exit focus mode' $button -Visible)
            }
            Invoke-Button (Find-Element 'Exit focus mode' $button -Visible)
            $null = Wait-Until 'normal title bar after leaving focus mode' {
                !(Find-Element 'Exit focus mode' $button -Visible) -and (Find-Element 'Tab menu' $button -Visible)
            }
            $null = Wait-Until 'leaving fullscreen and focus mode preserves the topmost setting' {
                $current = Control @('find-window','--name',$name)
                $current.mode -ceq 'normal' -and $current.focus_mode -eq $false -and $current.always_on_top
            }
            Wait-Text $pane 'ready'
        }
        if ([IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH) -cne $settings) { throw 'Launch options changed the saved shortcuts' }
        if (!$conflict) {
            Close-LaunchSibling $window $owner.window_id $pane
            Close-LastLaunchWindow $window
        }
    } finally {
        Close-FixtureApp $app
    }
}
