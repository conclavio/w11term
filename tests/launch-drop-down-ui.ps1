param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/launch-windows.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/window-bounds.cs')
$keymap.shortcuts.drop_down = 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$null = [IO.Directory]::CreateDirectory($env:W11TERM_DATA_DIR)
$placements = Join-Path $env:W11TERM_DATA_DIR 'windows.json'

function Wait-Docked([int]$Percent) {
    $expected = [WindowBounds]::Target($window, $Percent)
    try {
        $null = Wait-Until "drop-down at $Percent percent" { [WindowBounds]::Read($window) -eq $expected }
    } catch {
        throw "Expected $expected, saw $([WindowBounds]::Read($window)). $_"
    }
}

foreach ($percent in 50,25) {
    $layout = if ($percent -eq 50) { '--drop-down' } else { '--drop-down=25' }
    $app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--demo',$layout) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'demo.log')
    try {
        $window = Wait-InputWindow
        Wait-Docked $percent
        # Use a normal client size above WinUI's 640 x 360 DIP minimum at this DPI.
        $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
        $width = [int](700 * $scale)
        $height = [int](400 * $scale)
    } finally {
        Close-FixtureApp $app
    }
}

$saved = @{ 'palette-ssh' = @{ x = 40; y = 55; width = $width; height = $height; maximized = $false } } | ConvertTo-Json
[IO.File]::WriteAllText($placements, $saved)
$argsList = @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--window-name','Operations',
    '--drop-down=60','--summon-key','Ctrl+Alt+Shift+F21')
$app = Start-Process -FilePath $Gui -ArgumentList $argsList -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Text $pane 'ready'
    Wait-Docked 60
    $owner = (Control @('list-windows')).windows | Where-Object name -eq 'Operations'
    if ($owner.summon_shortcut -cne 'Ctrl+Alt+Shift+F21') { throw 'Missing launch shortcut' }
    if ($owner.mode -cne 'drop_down' -or $owner.height_percent -ne 60 -or
        $owner.auto_hide -ne $false -or $owner.minimized -ne $false) { throw 'Incorrect initial drop-down details' }

    Run-Palette ('Find window' + [char]0x2026)
    $search = Wait-PickerEditor 'Search windows' 'search by drop-down height'
    $value = $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $value.SetValue('^drop-down$ ^50%$')
    $null = Wait-Until 'exclude the wrong height' { Find-Element 'No matching windows' }
    $value.SetValue('^operations$ ^drop-down$ ^60%$ !minimized')
    $dot = ' ' + [char]0xb7 + ' '
    $row = "Window $($owner.window_id)$($dot)Operations    Ctrl+Alt+Shift+F21$($dot)Drop-down 60%$dot$($owner.active_tab_title)$($dot)Current"
    $null = Wait-Until 'find the launch window by layout' { Find-Element $row $button -Visible }
    Press-Key 27
    $null = Wait-Until 'return from window search' { !(Find-Element 'Search windows') }

    $null = [FixtureMessages]::ShowWindowAsync($window, 7)
    $null = Wait-Until 'minimized drop-down' { [FixtureMessages]::IsIconic($window) }
    $hidden = (Control @('list-windows')).windows | Where-Object name -eq 'Operations'
    if (!$hidden.minimized -or $hidden.mode -cne 'drop_down' -or $hidden.height_percent -ne 60) {
        throw 'Minimizing lost the drop-down layout'
    }
    if (![FixtureMessages]::PostMessage($window, 0x0312, [UIntPtr]::new([uint32]0x57a0), [IntPtr]0x840007)) {
        throw 'Could not post the summon message'
    }
    $null = Wait-Until 'summoned drop-down' { ![FixtureMessages]::IsIconic($window) }
    Wait-Docked 60
    Press-Key 0x7a
    Wait-Docked 100
    $null = Wait-Until 'fullscreen replaces drop-down details' {
        (Control @('list-windows')).windows | Where-Object {
            $_.mode -eq 'fullscreen' -and !$_.minimized -and !$_.PSObject.Properties['height_percent']
        }
    }
    Press-Key 0x7a
    Wait-Docked 60
    if ([IO.File]::ReadAllText($placements) -cne $saved) { throw 'Launch replaced the saved profile size' }

    Press-Key 0x7c
    try {
        $null = Wait-Until 'the saved normal profile dimensions are restored' {
            $rect = [int[]]([WindowBounds]::Read($window).Split(','))
            ($rect[2] - $rect[0]) -eq $width -and ($rect[3] - $rect[1]) -eq $height
        }
    } catch {
        throw "Expected $width x $height after exiting drop-down. Actual bounds $([WindowBounds]::Read($window)), saved $([IO.File]::ReadAllText($placements)). $_"
    }
    Press-Key 0x7c
    Wait-Docked 60
    $child = Control @('open','--new-window','--profile','Palette PowerShell')
    Wait-Text $child.pane 'PS '
    $normal = (Control @('list-windows')).windows | Where-Object mode -eq 'normal'
    if (!$normal -or $normal.PSObject.Properties['height_percent']) { throw 'Sibling inherited the layout' }
    $null = Control @('resize','--pane',"$($child.pane)",'--cols','81','--rows','23')
    Wait-Docked 60
    Wait-Text $pane 'ready'
    Close-LaunchSibling $window $owner.window_id $pane
    Wait-Docked 60
    Close-LastLaunchWindow $window
} finally {
    Close-FixtureApp $app
}
