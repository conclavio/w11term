param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:RUST_LOG = 'w11term::app::pane_view=debug'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
[IO.Directory]::CreateDirectory($env:W11TERM_DATA_DIR) | Out-Null
$placement = Join-Path $env:W11TERM_DATA_DIR 'windows.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"select_tab_1":"F8","select_tab_2":"F9"},"interaction":{"restoreWindowOnTabSwitch":true}}')

function Wait-Grid([string]$Name, [int]$Cols, [int]$Rows) {
    try {
        Wait-Until "$Name active with $Cols columns and $Rows rows" {
            (Control @('list')).sessions | Where-Object {
                $_.active -and $_.label -eq $Name -and $_.cols -eq $Cols -and $_.rows -eq $Rows
            }
        }
    } catch {
        $observed = (Control @('list')).sessions | Select-Object id, label, active, cols, rows
        throw "At line $($MyInvocation.ScriptLineNumber), $_. Actual: $($observed | ConvertTo-Json -Compress). Placement: $(Get-Content -Raw -LiteralPath $placement)"
    }
}

function Start-PlacementFixture([string]$Log) {
    [IO.File]::WriteAllText($placement, '{
        "palette-ssh":{"x":30,"y":40,"width":800,"height":530,"maximized":false,"cols":79,"rows":21},
        "Palette PowerShell":{"x":80,"y":65,"width":900,"height":580,"maximized":false,"cols":92,"rows":24}
    }')
    Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State $Log)
}

$app = Start-PlacementFixture 'gui.log'
try {
    $window = Wait-InputWindow
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = Wait-Grid 'palette-ssh' 79 21
    # A settled control resize protects this tab against late startup work.
    # It must not suppress a different profile's stored window placement.
    $null = Control @('resize','--pane',"$($ssh.id)",'--cols','86','--rows','22')
    $null = Wait-Grid 'palette-ssh' 86 22
    $small = $root.Current.BoundingRectangle
    $null = Control @('open','--profile','Palette PowerShell','--activate')
    $null = Wait-Grid 'Palette PowerShell' 92 24
    $large = $root.Current.BoundingRectangle
    Press-Key 0x77 # F8
    $null = Wait-Grid 'palette-ssh' 86 22
    # Explicit dimensions take precedence and only affect the new profile.
    $opened = Control @('open','--profile','Palette PowerShell','--activate','--cols','89','--rows','23')
    $explicit = Wait-Grid 'Palette PowerShell' 89 23
    if ($explicit.id -ne $opened.pane) { throw 'Explicit grid applied to the wrong PowerShell tab' }
    Press-Key 0x77
    $null = Wait-Grid 'palette-ssh' 86 22
    Press-Key 0x78 # F9
    $null = Wait-Grid 'Palette PowerShell' 89 23
    $saved = Read-AtomicFixtureJson $placement
    if ($saved.'palette-ssh'.cols -ne 86 -or $saved.'palette-ssh'.rows -ne 22 -or
        $saved.'Palette PowerShell'.cols -ne 89 -or $saved.'Palette PowerShell'.rows -ne 23) {
        throw "A rapid switch saved the other profile's grid: $($saved | ConvertTo-Json -Compress)"
    }
    $null = Wait-Until 'restored window bounds between the 86x22 and 92x24 grids' {
        $actual = $root.Current.BoundingRectangle
        $actual.Width -gt $small.Width -and $actual.Width -lt $large.Width -and
            $actual.Height -gt $small.Height -and $actual.Height -lt $large.Height
    }
    Invoke-NativeMenuAction 'Tab menu' 'Settings'
    $search = Wait-Until 'search settings' { Find-Element 'Search settings' ([System.Windows.Automation.ControlType]::Edit) -Visible }
    $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('window size')
    $setting = Wait-Until 'profile placement can be explicitly enabled' {
        $name = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty,'Restore window size and position on tab switch')
        $toggle = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::IsTogglePatternAvailableProperty,$true)
        $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.AndCondition]::new($name,$toggle))
        if ($item) {
            $pattern = $item.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
            if ($pattern.Current.ToggleState -eq 'On') { $pattern }
        }
    }
    $setting.Toggle()
    $null = Wait-Until 'placement preference is saved' {
        (Read-AtomicFixtureJson $env:W11TERM_SETTINGS_PATH).interaction.restoreWindowOnTabSwitch -eq $false
    }
    $bounds = $root.Current.BoundingRectangle
    Press-Key 0x77 # F8
    $null = Wait-Grid 'palette-ssh' 89 23
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'Returning to SSH moved the window' }
    $null = Control @('resize','--pane',"$($ssh.id)",'--cols','86','--rows','22')
    $null = Wait-Grid 'palette-ssh' 86 22
    $bounds = $root.Current.BoundingRectangle
    Press-Key 0x78 # F9
    $null = Wait-Grid 'Palette PowerShell' 86 22
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'Returning to PowerShell moved the window' }
} finally {
    Close-FixtureApp $app
}

# With no preference saved, restore once on launch and keep subsequent manual resizes.
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","select_tab_1":"F8","select_tab_2":"F9"}}')
$app = Start-PlacementFixture 'reopen.log'
try {
    $window = Wait-InputWindow
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $null = Wait-Until 'second control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = Wait-Grid 'palette-ssh' 79 21
    $null = Control @('wait-ssh-connected','--pane',"$($ssh.id)",'--timeout','15')
    $original = $root.Current.BoundingRectangle
    $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern).Resize(($original.Width + 100), ($original.Height + 60))
    $manual = Wait-Until 'manual resize reaches the active terminal' {
        (Control @('list')).sessions | Where-Object { $_.active -and $_.cols -gt 79 -and $_.rows -gt 21 }
    }
    $bounds = $root.Current.BoundingRectangle
    $null = Control @('open','--profile','Palette PowerShell','--activate')
    $null = Wait-Grid 'Palette PowerShell' $manual.cols $manual.rows
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'Opening another profile moved the window' }
    Press-Key 0x77
    $null = Wait-Grid 'palette-ssh' $manual.cols $manual.rows
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'Switching profiles lost the manual resize' }
    Run-Palette 'Syscall trace viewer'
    $null = Wait-Until 'syscall viewer tab' { Find-Element ('Capture over SSH' + [char]0x2026) ([System.Windows.Automation.ControlType]::Button) }
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'Opening the syscall viewer changed the window' }
    Press-Key 0x77
    $null = Wait-Grid 'palette-ssh' $manual.cols $manual.rows
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'Returning from the syscall viewer changed the window' }
    # Opening a pane seeds its frame with the requested grid before WinUI
    # finishes measuring. Switch to our existing PowerShell and use resize,
    # whose acknowledgement checks both the canvas and the running session.
    # The first fixture above covers explicit geometry at open.
    Press-Key 0x78
    $local = Wait-Grid 'Palette PowerShell' $manual.cols $manual.rows
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'Switching to the existing PowerShell moved the window' }
    $null = Control @('resize','--pane',"$($local.id)",'--cols','89','--rows','23')
    $null = Wait-Grid 'Palette PowerShell' 89 23
    $bounds = $root.Current.BoundingRectangle
    Press-Key 0x77
    $null = Wait-Grid 'palette-ssh' 89 23
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'Switching tabs undid an explicit resize' }
    Run-Palette 'SSH Health'
    $null = Wait-Until 'Health narrows the SSH viewport' {
        (Control @('list')).sessions | Where-Object { $_.active -and $_.label -eq 'palette-ssh' -and $_.cols -lt 89 }
    }
    Press-Key 0x78 # F9 saves the SSH profile while Health is open.
    # The shortcut is asynchronous. Do not race the outgoing profile's only
    # save with a reader that prevents Windows from replacing the file.
    Wait-Focus $local.id
    $saved = (Read-AtomicFixtureJson $placement).'palette-ssh'
    if (!$saved -or $saved.width -le 0 -or $null -ne $saved.cols -or $null -ne $saved.rows) {
        throw "Expected the full window without a temporary Health grid. Saved $($saved | ConvertTo-Json -Compress)"
    }
} finally {
    Close-FixtureApp $app
}

# Reuse the actual saved placement. Start-PlacementFixture would replace it.
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'after-health.log')
try {
    $window = Wait-InputWindow
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $null = Wait-Until 'control pipe after Health' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = Wait-Grid 'palette-ssh' 89 23
    $null = Control @('wait-ssh-connected','--pane',"$($ssh.id)",'--timeout','15')
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'Health changed the next launch placement' }
} finally {
    Close-FixtureApp $app
}
