[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/sidebar-divider.ps1')

function Start-HealthFixture([string]$LogName) {
    Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','86','--rows','20') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State $LogName)
}
function Get-HealthWidth {
    $heading = Find-Element 'SSH Health panel'
    $close = Find-Element 'Close SSH Health' $button
    if ($heading -and $close) {
        ($close.Current.BoundingRectangle.Right - $heading.Current.BoundingRectangle.Left) / $scale + 20
    }
}
function Find-Divider {
    $heading = Find-Element 'SSH Health panel'
    if (!$heading) { return }
    $bounds = $heading.Current.BoundingRectangle
    $y = [int][Math]::Round($bounds.Bottom + 40 * $scale)
    $x = [int][Math]::Round($bounds.Left - 26 * $scale)
    Find-SidebarDivider $x $y
}
function Get-SavedWidth {
    (Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json).ssh_health_width
}
function Open-Health {
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Wait-Until 'measurable SSH Health sidebar' { Get-HealthWidth }
}

$original = [SidebarInput]::Position()
$pressed = $false
$app = $null
$settings = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
$settings | Add-Member -NotePropertyName font_family -NotePropertyValue Consolas
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($settings | ConvertTo-Json))
try {
    $app = Start-HealthFixture 'first-gui.log'
    $window = Wait-InputWindow
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Show-CursorWindow
    Resize-SidebarFixture 860
    $initial = Open-Health

    # Change the on-disk settings after this window has loaded them.
    $external = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
    $external | Add-Member -NotePropertyName interaction -NotePropertyValue ([pscustomobject]@{
        copyOnSelect = $false
        futureSetting = 'keep this value'
    }) -Force
    [IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($external | ConvertTo-Json -Depth 8))

    $divider = Wait-Until 'visible native sidebar divider' { Find-Divider }
    $left = $divider.X + [int][Math]::Round(2 * $scale)
    $y = $divider.Y
    $target = $left - [int][Math]::Round(120 * $scale)
    $null = Wait-Until "horizontal resize cursor at ($left, $y)" {
        [SidebarInput]::MoveInWindow($window, $left, $y) -and [SidebarInput]::ResizeCursor()
    }
    if (![SidebarInput]::Left($true)) { throw 'Unable to press the sidebar divider' }
    $pressed = $true
    Start-Sleep -Milliseconds 120
    if (![SidebarInput]::MoveInWindow($window, $target, $y)) { throw 'Unable to drag within the fixture window' }
    try {
        $null = Wait-Until "sidebar grows by about 120 DIPs at scale $scale" {
            $width = Get-HealthWidth
            $width -and [Math]::Abs($width - $initial - 120) -lt 5
        }
    } catch {
        $point = [SidebarInput]::Position()
        throw "$_ Initial width $initial, current $(Get-HealthWidth), cursor at ($($point.X), $($point.Y))."
    }
    if (Get-SavedWidth) { throw 'Live drag persisted the preference before release' }
    if (![SidebarInput]::Left($false)) { throw 'Unable to release the sidebar divider' }
    $pressed = $false
    $saved = Wait-Until 'completed drag saves its width' { Get-SavedWidth }
    if ([Math]::Abs($saved - $initial - 120) -gt 5) { throw "Unexpected saved width $saved after dragging from $initial" }
    $afterDrag = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
    if ($afterDrag.interaction.copyOnSelect -ne $false -or
        $afterDrag.interaction.futureSetting -cne 'keep this value') {
        throw 'Resizing discarded settings written by another window'
    }

    $marker = 'shell-still-usable-with-wide-health/'
    $crlf = [string][char]13 + [char]10
    $payload = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$crlf$marker$crlf"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$payload)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','4',$marker)

    Resize-SidebarFixture 660
    $null = Wait-Until 'sidebar temporarily shrinks in a narrow window' {
        $width = Get-HealthWidth
        $width -and $width -lt ($saved - 30)
    }
    if ((Get-SavedWidth) -ne $saved) { throw 'Window resize overwrote the preferred sidebar width' }

    Resize-SidebarFixture 860
    $null = Wait-Until 'expanding the window restores the preferred width' {
        [Math]::Abs((Get-HealthWidth) - $saved) -lt 4
    }
    Close-FixtureApp $app
    $app = $null

    $app = Start-HealthFixture 'second-gui.log'
    $window = Wait-InputWindow
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $null = Wait-Until 'restarted control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Show-CursorWindow
    Resize-SidebarFixture 860
    Run-Palette 'SSH Health' -Enter
    $null = Wait-Until 'next launch restores the preferred width' {
        [Math]::Abs((Get-HealthWidth) - $saved) -lt 4
    }
    $menu = Find-Element 'SSH Health sidebar width' $button
    if (!$menu -or !$menu.Current.IsKeyboardFocusable) { throw 'The width menu is not keyboard focusable' }
    Invoke-NativeMenuAction 'SSH Health sidebar width' 'Widen sidebar'
    try {
        $wider = Wait-Until 'width menu changes the preference' {
            $width = Get-SavedWidth
            if ($width -gt $saved) { $width }
        }
    } catch {
        throw "$_ Last width $saved, displayed $(Get-HealthWidth), saved $(Get-SavedWidth)."
    }
    if ([Math]::Abs($wider - $saved - 64) -gt 1) { throw "Width menu moved from $saved to $wider" }
    $menuItems = [System.Windows.Automation.ControlType]::MenuItem
    $null = Wait-Until 'the widening menu has closed' { !(Find-Element 'Widen sidebar' $menuItems -Visible) }
    Invoke-Button (Get-NativeMenuAction 'SSH Health sidebar width' 'Reset sidebar width' -VisibleItem)
    $null = Wait-Until 'reset clears the saved override' { !(Get-SavedWidth) }
    try {
        $null = Wait-Until 'reset restores automatic sizing' {
            $clientDips = [SidebarInput]::ClientWidth($window) / $scale
            $automatic = [Math]::Min(420.0, [Math]::Max(272.0, $clientDips * 0.34))
            [Math]::Abs((Get-HealthWidth) - $automatic) -lt 4
        }
    } catch {
        $clientDips = [SidebarInput]::ClientWidth($window) / $scale
        throw "$_ Client width $clientDips DIPs, displayed $(Get-HealthWidth)."
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    if ($pressed) { $null = [SidebarInput]::Left($false) }
    $null = [SidebarInput]::SetPhysicalCursorPos($original.X, $original.Y)
    if ($app) { Close-FixtureApp $app }
}
