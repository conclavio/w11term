[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/sidebar-divider.ps1')

[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"interaction":{"tabSidebar":true,"restoreWindowOnTabSwitch":false},"ssh_health_width":400}')
function Start-TabFixture([string]$Profile, [string]$Log) {
    Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile',('"' + $Profile + '"'),'--cols','86','--rows','20') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State $Log)
}
function Get-RowWidth([string]$Name) {
    $row = Find-Element "Sidebar tab 1 $([char]0xb7) $Name" $button -Visible
    if ($row) { $row.Current.BoundingRectangle.Width / $scale }
}
function Saved-TabWidth {
    (Get-Content $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json).tab_sidebar_width
}

$original = [SidebarInput]::Position()
$pressed = $false
$app = $null
try {
    $app = Start-TabFixture 'palette-ssh' 'gui.log'
    $window = Wait-InputWindow
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready')
    Show-CursorWindow
    Resize-SidebarFixture 1160
    $initial = Wait-Until 'visible tab sidebar' { Get-RowWidth 'palette-ssh' }
    $divider = Wait-Until 'right edge of the tab list' {
        $collapse = Find-Element 'Collapse tab sidebar' $button -Visible
        if ($collapse) {
            $bounds = $collapse.Current.BoundingRectangle
            Find-SidebarDivider ($bounds.Right - 4 * $scale) ($bounds.Bottom + 40 * $scale)
        }
    }
    $x = $divider.X + [int][Math]::Round(2 * $scale)
    $y = $divider.Y
    $target = $x + [int][Math]::Round(76 * $scale)
    $null = Wait-Until 'resize pointer beside the tab list' {
        [SidebarInput]::MoveInWindow($window, $x, $y) -and [SidebarInput]::ResizeCursor()
    }
    if (![SidebarInput]::Left($true)) { throw 'Unable to press the tab divider' }
    $pressed = $true
    Start-Sleep -Milliseconds 120
    if (![SidebarInput]::MoveInWindow($window, $target, $y)) { throw 'Drag target outside the fixture' }
    $null = Wait-Until 'tab list previews the new width' {
        $actual = Get-RowWidth 'palette-ssh'
        $actual -and [Math]::Abs($actual - $initial - 76) -lt 4
    }
    if (Saved-TabWidth) { throw 'A drag preview wrote settings before release' }
    if (![SidebarInput]::Left($false)) { throw 'Unable to release the tab divider' }
    $pressed = $false
    $saved = Wait-Until 'tab list width saved on release' { Saved-TabWidth }
    if ([Math]::Abs($saved - 316) -gt 4) { throw "Unexpected saved width $saved" }
    if ((Get-Content $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json).ssh_health_width -ne 400) {
        throw 'Tab list resize changed the Health width'
    }
    Wait-Focus $remote
    foreach ($c in 'after-drag'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','after-drag')
    Close-FixtureApp $app
    $app = $null

    $app = Start-TabFixture 'Palette PowerShell' 'relaunch.log'
    $window = Wait-InputWindow
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    Resize-SidebarFixture 1160
    $null = Wait-Until 'PowerShell launch restores the saved tab list width' {
        $actual = Get-RowWidth 'Palette PowerShell'
        $actual -and [Math]::Abs($actual - $initial - ($saved - 240)) -lt 4
    }
} finally {
    if ($pressed) { $null = [SidebarInput]::Left($false) }
    $null = [SidebarInput]::SetPhysicalCursorPos($original.X, $original.Y)
    if ($app) { Close-FixtureApp $app }
}
