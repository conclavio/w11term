[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class TitlePixels {
    [StructLayout(LayoutKind.Sequential)] public struct Rect {
        public int Left, Top, Right, Bottom;
    }
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr target, uint flags);
}
'@
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$settings = Get-Content -LiteralPath $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json
$settings.shortcuts | Add-Member -NotePropertyName sftp_files -NotePropertyValue 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($settings | ConvertTo-Json -Depth 8))
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$menu = [System.Windows.Automation.ControlType]::MenuItem
$tab = [System.Windows.Automation.ControlType]::TabItem
$toggle = [System.Windows.Automation.TogglePattern]::Pattern

function Click([string]$Name, [System.Windows.Automation.ControlType]$Type = $button) {
    try {
        Invoke-Button (Wait-Until "enabled '$Name'" {
            $element = Find-Element $Name $Type -Visible
            if ($element -and $element.Current.IsEnabled) { $element }
        })
    } catch {
        $element = Find-Element $Name $Type
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        throw "$_ Element=$($element.Current.BoundingRectangle) Offscreen=$($element.Current.IsOffscreen) Enabled=$($element.Current.IsEnabled) Window=$($root.Current.BoundingRectangle)"
    }
}

function Get-TitleInk($Element) {
    $bounds = $Element.Current.BoundingRectangle
    $origin = New-Object TitlePixels+Rect
    $previous = [TitlePixels]::SetThreadDpiAwarenessContext([IntPtr](-4))
    try {
        if (![TitlePixels]::GetWindowRect($window, [ref]$origin)) { throw 'Could not read physical window bounds' }
        $bitmap = [Drawing.Bitmap]::new(($origin.Right-$origin.Left), ($origin.Bottom-$origin.Top))
        try {
            $graphics = [Drawing.Graphics]::FromImage($bitmap)
            try {
                $hdc = $graphics.GetHdc()
                try {
                    if (![TitlePixels]::PrintWindow($window, $hdc, 2)) { throw 'Could not capture the title bar' }
                } finally { $graphics.ReleaseHdc($hdc) }
            } finally { $graphics.Dispose() }
            $left = [int][Math]::Floor($bounds.Left - $origin.Left + $bounds.Width * 0.12)
            $right = [int][Math]::Ceiling($bounds.Right - $origin.Left - $bounds.Width * 0.12)
            $top = [int][Math]::Floor($bounds.Top - $origin.Top + $bounds.Height * 0.12)
            $bottom = [int][Math]::Ceiling($bounds.Bottom - $origin.Top - $bounds.Height * 0.12)
            $minX = $right
            $minY = $bottom
            $maxX = $left-1
            $maxY = $top-1
            for ($x = $left; $x -lt $right; $x++) {
                for ($y = $top; $y -lt $bottom; $y++) {
                    $pixel = $bitmap.GetPixel($x, $y)
                    if ($pixel.R -lt 160 -or $pixel.G -lt 160 -or $pixel.B -lt 160) { continue }
                    $minX = [Math]::Min($minX, $x)
                    $maxX = [Math]::Max($maxX, $x)
                    $minY = [Math]::Min($minY, $y)
                    $maxY = [Math]::Max($maxY, $y)
                }
            }
            return @{ Width = $maxX-$minX+1; Height = $maxY-$minY+1; ButtonWidth = $bounds.Width }
        } finally { $bitmap.Dispose() }
    } finally { $null = [TitlePixels]::SetThreadDpiAwarenessContext($previous) }
}
function Title-Files {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'w11term-title-files')
    return $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
}

function Wait-FilesToggle([string]$Expected) {
    return Wait-Until "title Files toggle in state $Expected" {
        $item = Title-Files
        if ($item -and $item.Current.IsEnabled -and !$item.Current.IsOffscreen) {
            $state = $item.GetCurrentPattern($toggle)
            if ($state.Current.ToggleState -eq $Expected) { $state }
        }
    }
}

function Wait-CaptionGap([string]$LastTool = 'Attention inbox, 0 unread') {
    $null = Wait-Until 'a small clear gap between the toolbar and the system buttons' {
        $last = Find-Element $LastTool $button -Visible
        $minimize = Find-Element 'Minimize' $button -Visible
        if (!$last -or !$minimize) { return }
        $gap = ($minimize.Current.BoundingRectangle.Left - $last.Current.BoundingRectangle.Right) / $scale
        $gap -ge 8 -and $gap -le 24
    }
}

function Wait-CompactTitle([string]$Description) {
    $null = Wait-Until $Description {
        (Find-Element 'New tab' $button -Visible) -and
            (Find-Element 'Tab menu' $button -Visible) -and
            (Find-Element 'Go back in active view' $button -Visible) -and
            (Find-Element 'Terminal tools' $button -Visible) -and
            (Find-Element 'Attention inbox, 0 unread' $button -Visible) -and
            !(Find-Element 'Pane layout' $button -Visible)
    }
}

function Check-TabCaption([int]$Pane, [string]$Title, [string]$Ending) {
    $session = (Control @('list')).sessions | Where-Object id -eq $Pane
    $target = @('rename-tab','--window',"$($session.window_id)",'--tab',"$($session.tab_id)")
    $null = Control ($target + @('--name',$Title))
    $null = Wait-Until "full accessible tab name '$Title' with visible ending '$Ending'" {
        $label = Get-VisibleCaption $Title
        if (!$label) { return }
        if ($Ending) {
            $label.StartsWith('a') -and $label.Contains([char]0x2026) -and $label.EndsWith($Ending)
        } else {
            $label -ceq $Title
        }
    }
    $saved = (Control @('list-tabs','--window',"$($session.window_id)")).tabs | Where-Object tab_id -eq $session.tab_id
    if ($saved.title -cne $Title) { throw 'Fitting the visible header modified the underlying tab title' }
    if ($Pane -eq $remote) {
        $null = Wait-Until 'accessible help keeps the real profile and SSH destination under a custom name' {
            (Find-Element $Title $tab -Visible).Current.HelpText -ceq "palette-ssh $([char]0xb7) $endpoint"
        }
    }
    $null = Control ($target + @('--reset'))
    if ($Pane -eq $remote) {
        $null = Wait-Until 'resetting the caption removes the repeated profile from accessible help' {
            (Find-Element 'palette-ssh' $tab -Visible).Current.HelpText -ceq $endpoint
        }
    }
}

function Check-SimilarCaptions {
    $sessions = (Control @('list')).sessions
    $first = 'root@prod-db-01.conclav.dev'
    $second = 'root@prod-db-02.conclav.dev'
    $target = @('rename-tab','--window',"$($sessions[0].window_id)",'--tab')
    $one = $target + @("$($sessions[0].tab_id)")
    $two = $target + @("$($sessions[1].tab_id)")
    $null = Control ($one + @('--name',$first))
    $null = Wait-Until 'a single long host shows the domain ending' { (Get-VisibleCaption $first) -like '*.dev' }
    $null = Control ($two + @('--name',$second))
    $null = Wait-Until 'both similar hostnames show the distinct server number' {
        (Get-VisibleCaption $first) -like '*01*' -and (Get-VisibleCaption $second) -like '*02*'
    }
    $null = Control ($two + @('--reset'))
    $null = Wait-Until 'the first title returns to its regular form after the other is renamed' {
        (Get-VisibleCaption $first) -like '*.dev'
    }
    $null = Control ($one + @('--reset'))
}

function Check-TabNumbers {
    $sessions = (Control @('list')).sessions
    $target = @('rename-tab','--window',"$($sessions[0].window_id)",'--tab')
    $one = $target + @("$(($sessions | Where-Object id -eq $remote).tab_id)")
    $two = $target + @("$(($sessions | Where-Object id -eq $local).tab_id)")
    $null = Control ($one + @('--name','Twin'))
    $null = Control ($two + @('--name','Twin'))
    $byTab = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $tab)
    $dot = [char]0xb7
    $null = Wait-Until 'matching headers show their positions with unchanged accessible names' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $twins = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $byTab) |
            Where-Object { $_.Current.Name -ceq 'Twin' } | Sort-Object { $_.Current.BoundingRectangle.Left })
        $twins.Count -eq 2 -and
            (Get-VisibleCaption 'Twin' $twins[0]) -ceq "1 $dot Twin" -and
            (Get-VisibleCaption 'Twin' $twins[1]) -ceq "2 $dot Twin" -and
            $twins[0].Current.HelpText.EndsWith('Tab 1') -and $twins[1].Current.HelpText.EndsWith('Tab 2') -and
            (Get-VisibleCaption 'Settings') -ceq 'Settings'
    }
    $tabs = (Control @('list-tabs','--window',"$($sessions[0].window_id)")).tabs
    if (@($tabs | Where-Object title -ceq 'Twin').Count -ne 2) { throw 'Strip numbers changed the underlying titles' }
    Select-NativeComboItem 'Tab numbers' 'Never' -Close
    $null = Wait-Until 'numbering turns off for matching titles' { (Get-VisibleCaption 'Twin') -ceq 'Twin' }
    Select-NativeComboItem 'Tab numbers' 'Always' -Close
    $null = Wait-Until 'all positions are shown and persisted' {
        if ((Get-VisibleCaption 'Settings') -cne "3 $dot Settings") { return }
        (Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json).interaction.tabNumbers -ceq 'always'
    }
    Select-NativeComboItem 'Tab numbers' 'Matching titles only' -Close
    $null = Wait-Until 'only the twins are numbered again' {
        (Get-VisibleCaption 'Twin') -like "* $dot Twin" -and (Get-VisibleCaption 'Settings') -ceq 'Settings'
    }
    $null = Control ($two + @('--reset'))
    $null = Wait-Until 'a unique title loses its number' { (Get-VisibleCaption 'Twin') -ceq 'Twin' }
    $null = Control ($one + @('--reset'))
}

function Set-TabWidth([string]$Name, [int]$Min, [int]$Max) {
    Select-NativeComboItem 'Tab width' $Name -Close
    Wait-TabWidth $Name $Min $Max
}

function Wait-TabWidth([string]$Name, [int]$Min, [int]$Max) {
    try {
        $null = Wait-Until "$Name tab width applies and persists" {
            $sshTab = Find-Element 'palette-ssh' $tab -Visible
            if (!$sshTab) { return }
            $width = $sshTab.Current.BoundingRectangle.Width / $scale
            if ($width -lt $Min -or $width -gt $Max) { return }
            $settings = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
            $settings.interaction.tabWidth -ceq $Name.ToLowerInvariant() -and
                $settings.shortcuts.command_palette -ceq 'F7'
        }
    } catch {
        $settings = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
        $sshTab = Find-Element 'palette-ssh' $tab
        throw "$_, saved $($settings.interaction.tabWidth), shortcut $($settings.shortcuts.command_palette), scale $scale, SSH bounds $($sshTab.Current.BoundingRectangle)"
    }
    Wait-CaptionGap
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '110', '--rows', '28') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $profile = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'
    $endpoint = "$($profile.user)@$($profile.host):$($profile.port)"
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready')
    $newTab = Wait-Until 'visible New tab toolbar button' { Find-Element 'New tab' $button -Visible }
    $ink = Get-TitleInk $newTab
    # The plus uses equally long strokes. Native button padding used to cut off
    # one arm, leaving a narrow, visibly asymmetric glyph at 150% scaling.
    if ($ink.Height -lt $ink.ButtonWidth * 0.30 -or
        $ink.Width -lt $ink.Height * 0.80 -or $ink.Width -gt $ink.Height * 1.20) {
        throw "The title-bar plus is clipped. Ink=$($ink.Width)x$($ink.Height) button=$($ink.ButtonWidth)"
    }
    Press-Key 0x7c # F13 toggles the drawer without sending bytes to SSH.
    $null = Wait-FilesToggle 'On'
    $null = Wait-Until 'remote listing opened by keyboard' { Find-Element 'title-tools.txt' }
    Run-Palette 'SFTP files    F13' -Enter
    $null = Wait-FilesToggle 'Off'
    $null = Wait-Until 'command palette closed the drawer' { !(Find-Element 'title-tools.txt') }
    (Wait-FilesToggle 'Off').Toggle()
    $null = Wait-FilesToggle 'On'
    $null = Wait-Until 'remote folder listing from title bar' { Find-Element 'title-tools.txt' }
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'SFTP files    F13' -Submenu 'Panes')
    $null = Wait-FilesToggle 'Off'
    $null = Wait-Until 'remote file drawer closed' { !(Find-Element 'title-tools.txt') }

    Click 'Find in terminal scrollback'
    $null = Wait-Until 'terminal Find opened from title bar' { Find-Element 'Find in scrollback' $edit }
    Press-Key 0x1b
    $null = Wait-Until 'terminal Find closed' { !(Find-Element 'Find in scrollback' $edit) }
    Click 'Command palette'
    $null = Wait-Until 'command palette opened from title bar' { Find-Element 'Search commands' $edit }
    Press-Key 0x1b
    $null = Wait-Until 'command palette closed' { !(Find-Element 'Search commands' $edit) }

    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $bounds = $root.Current.BoundingRectangle
    $resize = $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern)
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    Wait-CaptionGap
    $compactWidth = [Math]::Round(680 * $scale)
    $wideSsh = Control @('inspect','--pane',"$remote")
    $resize.Resize($compactWidth, $bounds.Height)
    # Check this compact grid again after switching back and manually resizing.
    $compactSsh = Wait-Until 'the compact SSH grid has been measured' {
        $measured = Control @('inspect','--pane',"$remote")
        if ($measured.pixel_width -gt 0 -and $measured.cols -lt $wideSsh.cols) { $measured }
    }

    Click 'New tab'
    Click ('Palette PowerShell ' + [char]0xb7 + ' Local') $menu
    $local = Wait-Until 'PowerShell tab' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    Wait-Focus $local
    $resize.Resize($bounds.Width, $bounds.Height)
    $null = Wait-Until 'SFTP toggle disabled for PowerShell' {
        $item = Title-Files
        $item -and !$item.Current.IsEnabled -and $item.GetCurrentPattern($toggle).Current.ToggleState -eq 'Off'
    }
    Check-TabCaption $remote 'admin@west.conclav.dev' '.dev'
    Check-TabCaption $local 'admin@west.conclav.io' '.io'
    Check-TabCaption $remote 'admin@west.conclav.io:6792' ':6792'
    Check-TabCaption $local 'dev' ''
    Check-SimilarCaptions
    Wait-Focus $local
    Click 'Pane layout'
    Click 'Split right    Ctrl+Alt+Shift+Right' $menu
    $split = Wait-Until 'second PowerShell pane from the layout menu' {
        ((Control @('list')).sessions | Where-Object { $_.label -eq 'Palette PowerShell' -and $_.id -ne $local }).id
    }
    Wait-Focus $split
    $null = Control @('wait-for-text','--pane',"$split",'--timeout','15','PS ')
    $null = Wait-Until 'split tab help identifies the focused pane before its neighbor' {
        $help = (Find-Element 'Palette PowerShell' $tab -Visible).Current.HelpText
        $help -and $help.StartsWith("Focused pane $split ") -and $help.Contains("`nPane $local ")
    }

    $zoom = 'Zoom pane    Ctrl+Alt+Shift+Z'
    Invoke-NativeMenuAction 'Pane layout' $zoom
    $null = Wait-Until 'the toolbar zooms the focused local pane' {
        $visible = @((Control @('list')).sessions | Where-Object visible)
        $visible.Count -eq 1 -and $visible[0].id -eq $split -and $visible[0].active
    }
    Invoke-NativeMenuAction 'Pane layout' 'Restore panes    Ctrl+Alt+Shift+Z'
    $null = Wait-Until 'the toolbar restores both original local panes' {
        $visible = @((Control @('list')).sessions | Where-Object visible)
        $visible.Count -eq 2 -and $local -in $visible.id -and $split -in $visible.id
    }

    $rename = 'Rename focused pane' + [char]0x2026
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    Invoke-NativeMenuAction 'Pane layout' $rename
    $name = Wait-Until 'pane name editor from the toolbar' { Find-Element 'Pane name' $edit -Visible }
    $name.GetCurrentPattern($value).SetValue('Discard this name')
    Click 'Cancel'
    $null = Wait-Until 'canceled pane name editor closes' { !(Find-Element 'Pane name' $edit -Visible) }

    Invoke-NativeMenuAction 'Pane layout' $rename
    $name = Wait-Until 'pane name editor reopens after cancel' { Find-Element 'Pane name' $edit -Visible }
    $field = $name.GetCurrentPattern($value)
    if ($field.Current.Value) { throw 'The discarded pane name appeared in the reopened editor' }
    $field.SetValue('Build output')
    Click 'Save'
    $null = Wait-Until 'only the focused PowerShell pane is named by the toolbar' {
        $sessions = (Control @('list')).sessions
        $named = @($sessions | Where-Object pane_name -ceq 'Build output')
        $named.Count -eq 1 -and $named[0].id -eq $split -and $named[0].active -and
            @($sessions).Count -eq 3
    }

    $resize.Resize($compactWidth, $bounds.Height)
    Wait-CompactTitle 'Terminal tools and Attention remain visible in the compact title bar'
    Wait-CaptionGap
    $localFiles = Get-NativeMenuAction 'Terminal tools' 'Show SFTP files    F13' -AllowDisabled
    if ($localFiles.Current.IsEnabled) { throw 'The compact menu offered SFTP for PowerShell' }
    Click 'Find in scrollback    Ctrl+Shift+F' $menu
    $null = Wait-PickerEditor 'Find in scrollback' 'Find from Terminal tools'
    Press-Key 0x1b
    $null = Wait-Until 'compact Find closes' { !(Find-Element 'Find in scrollback' $edit) }
    Invoke-Button (Get-NativeMenuAction 'Terminal tools' $zoom -Submenu 'Pane layout')
    $null = Wait-Until 'zoom from the compact Pane layout submenu' {
        $visible = @((Control @('list')).sessions | Where-Object visible)
        $visible.Count -eq 1 -and $visible[0].id -eq $split
    }
    Invoke-Button (Get-NativeMenuAction 'Terminal tools' 'Restore panes    Ctrl+Alt+Shift+Z' -Submenu 'Pane layout')
    $null = Wait-Until 'both local panes restored from compact tools' {
        @((Control @('list')).sessions | Where-Object visible).Count -eq 2
    }
    Invoke-NativeMenuAction 'Terminal tools' ('Command palette' + [char]0x2026 + '    F7')
    $null = Wait-PickerEditor 'Search commands' 'Command palette from Terminal tools'
    Press-Key 0x1b
    $null = Wait-Until 'compact command palette closes' { !(Find-Element 'Search commands' $edit) }

    $resize.Resize($bounds.Width, $bounds.Height)
    $null = Wait-Until 'PowerShell shows the full toolbar before switching to SSH' {
        (Find-Element 'Pane layout' $button -Visible) -and !(Find-Element 'Terminal tools' $button -Visible)
    }
    $wideBounds = $root.Current.BoundingRectangle
    $remoteTab = Wait-Until 'the original SSH tab remains visible' { Find-Element 'palette-ssh' $tab -Visible }
    $remoteTab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Wait-Focus $remote
    $null = Wait-Until 'clicking the SSH tab keeps the full toolbar and the wider grid' {
        $measured = Control @('inspect','--pane',"$remote")
        $measured.cols -gt $compactSsh.cols -and (Find-Element 'Pane layout' $button -Visible)
    }
    if (!$wideBounds.Equals($root.Current.BoundingRectangle)) { throw 'Selecting the SSH tab moved the window' }
    $resize.Resize($compactWidth, $bounds.Height)
    Wait-CompactTitle 'manual resize restores the compact toolbar'
    $null = Wait-Until 'manual resize restores the compact SSH grid' {
        $restored = Control @('inspect','--pane',"$remote")
        $restored.cols -eq $compactSsh.cols -and $restored.rows -eq $compactSsh.rows
    }
    Invoke-NativeMenuAction 'Terminal tools' 'Show SFTP files    F13'
    $null = Wait-Until 'compact SSH files open the original drawer' { Find-Element 'title-tools.txt' }
    Invoke-NativeMenuAction 'Terminal tools' 'Hide SFTP files    F13'
    $null = Wait-Until 'compact SSH files close the same drawer' { !(Find-Element 'title-tools.txt') }
    Invoke-NativeMenuAction 'Tab menu' 'Find in scrollback    Ctrl+Shift+F' -Submenu 'Find'
    $null = Wait-PickerEditor 'Find in scrollback' 'Find from More'
    Press-Key 0x1b
    $null = Wait-Until 'Find from More closes' { !(Find-Element 'Find in scrollback' $edit) }
    $resize.Resize($bounds.Width, $bounds.Height)
    $null = Wait-FilesToggle 'Off'
    $null = Wait-Until 'a wider title bar restores the individual tools' {
        (Find-Element 'Pane layout' $button -Visible) -and !(Find-Element 'Terminal tools' $button -Visible)
    }
    $titleLabel = 'Tab width and title bar'
    $titleCommand = $titleLabel + [char]0x2026
    $widthPrefix = 'Tab width ' + [char]0xb7 + ' '
    Run-Palette $titleCommand -Enter
    $picker = Wait-PickerEditor $titleLabel 'choose a tab width while using SSH'
    $null = Wait-Until 'the current width is identified' {
        Find-Element ($widthPrefix + 'Standard    Current') $button
    }
    $picker.GetCurrentPattern($value).SetValue('wdth wide')
    $null = Wait-Until 'Wide appears for the abbreviated width query' {
        (Find-Element ($widthPrefix + 'Wide') $button) -and !(Find-Element ($widthPrefix + 'Standard    Current') $button)
    }
    Press-Key 13
    $null = Wait-Until 'applying Wide closes the picker' { !(Find-Element $titleLabel $edit) }
    Wait-Focus $remote
    # The two terminal tabs share the strip padding until Settings adds a third.
    Wait-TabWidth 'Wide' 190 206
    Run-Palette $titleCommand
    $picker = Wait-PickerEditor $titleLabel 'review the saved width'
    $null = Wait-Until 'the selected width changed to Wide' {
        Find-Element ($widthPrefix + 'Wide    Current') $button
    }
    $picker.GetCurrentPattern($value).SetValue('compact !tools')
    $null = Wait-Until 'the Compact width appears' { Find-Element ($widthPrefix + 'Compact') $button }
    Press-Key 27
    $null = Wait-Until 'Escape closes the picker' { !(Find-Element $titleLabel $edit) }
    Wait-Focus $remote
    Wait-TabWidth 'Wide' 190 206
    # Adaptive needs room for a 400 DIP strip plus the full 500 DIP chrome
    # budget, including Back. The initial SSH grid width depends on the font.
    $resize.Resize([Math]::Round(930 * $scale), $bounds.Height)
    $null = Wait-Until 'the full toolbar includes Back' {
        (Find-Element 'Go back in active view' $button -Visible) -and (Find-Element 'Pane layout' $button -Visible)
    }
    Run-Palette $titleCommand -Enter
    $picker = Wait-PickerEditor $titleLabel 'choose adaptive tabs'
    $picker.GetCurrentPattern($value).SetValue('width adaptive')
    $null = Wait-Until 'Adaptive is a tab width choice' { Find-Element ($widthPrefix + 'Adaptive') $button }
    Press-Key 13
    $null = Wait-Until 'applying Adaptive closes the picker' { !(Find-Element $titleLabel $edit) }
    Wait-Focus $remote
    Wait-TabWidth 'Adaptive' 190 206
    $null = Control @('record','--pane',"$remote",(Join-Path $State 'adaptive.vt'))
    Wait-TabWidth 'Adaptive' 138 155
    $null = Control @('record','--pane',"$remote",'--stop')
    Wait-TabWidth 'Adaptive' 190 206
    Click 'Tab menu'
    Click 'Settings' $menu
    $null = Wait-Until 'Settings opened from More' {
        (Find-Element 'Settings' $tab) -and (Find-Element 'Profiles')
    }
    $null = Wait-Until 'wide SSH tab label alongside PowerShell and Settings' {
        $sshTab = Find-Element 'palette-ssh' $tab -Visible
        $sshTab -and $sshTab.Current.BoundingRectangle.Width -ge 138 * $scale
    }
    Wait-CaptionGap
    $resize.Resize([Math]::Max($bounds.Width, 1100 * $scale), $bounds.Height)
    $search = Wait-Until 'Settings search' { Find-Element 'Search settings' $edit -Visible }
    $search.GetCurrentPattern($value).SetValue('tab width')
    Set-TabWidth 'Compact' 104 119
    Set-TabWidth 'Wide' 182 201
    Set-TabWidth 'Adaptive' 182 201
    # Leave about 480 DIPs for the three tabs after chrome and window borders.
    $resize.Resize([Math]::Round(1000 * $scale), $bounds.Height)
    Wait-TabWidth 'Adaptive' 151 177
    $null = Wait-Until 'adaptive tabs keep the full toolbar at an intermediate width' {
        (Find-Element 'Pane layout' $button -Visible) -and !(Find-Element 'Terminal tools' $button -Visible)
    }
    $sessions = (Control @('list')).sessions
    $renameTab = @('rename-tab','--window',"$($sessions[0].window_id)",'--tab')
    $firstTab = $renameTab + @("$(($sessions | Where-Object id -eq $remote).tab_id)")
    $secondTab = $renameTab + @("$(($sessions | Where-Object id -eq $local).tab_id)")
    $null = Control ($firstTab + @('--name','conclav.io'))
    $null = Control ($secondTab + @('--name','conclav.dev'))
    $null = Wait-Until 'both domain endings are visible at the same time' {
        (Get-VisibleCaption 'conclav.io') -ceq 'conclav.io' -and (Get-VisibleCaption 'conclav.dev') -ceq 'conclav.dev'
    }
    $null = Control ($firstTab + @('--reset'))
    $null = Control ($secondTab + @('--reset'))
    $resize.Resize([Math]::Max($bounds.Width, 1100 * $scale), $bounds.Height)
    Wait-TabWidth 'Adaptive' 182 201
    Set-TabWidth 'Standard' 138 152
    $search = Wait-Until 'Settings search after tab width' { Find-Element 'Search settings' $edit -Visible }
    $search.GetCurrentPattern($value).SetValue('tab numbers')
    $null = Wait-Until 'number preference in filtered settings' { Find-Element 'Tab numbers' ([System.Windows.Automation.ControlType]::ComboBox) }
    Check-TabNumbers
    $search = Wait-Until 'Settings search after tab numbering' { Find-Element 'Search settings' $edit -Visible }
    $search.GetCurrentPattern($value).SetValue('toolbar')
    Select-NativeComboItem 'Title bar tools' 'Compact (tools menu and inbox)' -Close
    Wait-CompactTitle 'compact preference groups tools even in a wide window'
    Wait-CaptionGap
    Select-NativeComboItem 'Title bar tools' 'Minimal (New tab and More only)' -Close
    $null = Wait-Until 'minimal preference keeps New tab and More and preserves tab settings' {
        $settings = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
        $settings.interaction.toolbarMode -ceq 'minimal' -and $settings.interaction.tabWidth -ceq 'standard' -and
            $settings.interaction.tabNumbers -ceq 'duplicates' -and
            $settings.shortcuts.command_palette -ceq 'F7' -and
            (Find-Element 'New tab' $button -Visible) -and (Find-Element 'Tab menu' $button -Visible) -and
            !(Find-Element 'Terminal tools' $button -Visible) -and !(Find-Element 'Pane layout' $button -Visible) -and
            !(Find-Element 'Go back in active view' $button -Visible) -and
            !(Find-Element 'Attention inbox, 0 unread' $button -Visible)
    }
    Wait-CaptionGap 'Tab menu'
    Select-NativeComboItem 'Title bar tools' 'Automatic' -Close
    $null = Wait-Until 'automatic preference restores individual tools' { Find-Element 'Pane layout' $button -Visible }
    Wait-CaptionGap
} catch {
    $observed = if ($window) { [System.Windows.Automation.AutomationElement]::FromHandle($window) }
    $geometry = if ($observed) { $observed.Current.BoundingRectangle }
    throw "$_ at $($_.ScriptStackTrace). Window bounds=$geometry"
} finally {
    Close-FixtureApp $app
}
