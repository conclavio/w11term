param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$config = Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json
$config.profiles | Add-Member -NotePropertyName 'Last shell' -NotePropertyValue $config.profiles.'Palette PowerShell'
[IO.File]::WriteAllText($profiles, ($config | ConvertTo-Json -Depth 8))
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"find_tab":"F10","select_tab_1":"F8","next_tab":"F13","previous_tab":"F14","toggle_tab_sidebar":"F15","select_tab_2":"F6","select_tab_9":"F9"}}')
$tab = [System.Windows.Automation.ControlType]::TabItem
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$selection = [System.Windows.Automation.SelectionItemPattern]::Pattern

function Wait-SwitchChoice([int]$Number, [string]$Title, [string]$Detail, [switch]$Typed) {
    $name = "Tab $Number $([char]0xb7) $Title"
    $status = if ($Typed) { "Tab $Number" } else { "$Number of 10" }
    $null = Wait-Until "visible switcher selection '$name' with detail '$Detail'" {
        $row = Find-Element $name $button -Visible
        if (!$row -or $row.Current.ItemStatus -cne 'Selected') { return }
        if ($Detail -and $row.Current.HelpText -cne $Detail) { return }
        $rect = $row.Current.BoundingRectangle
        $rect.Height -gt 0 -and $root.Current.BoundingRectangle.Contains($rect) -and
            (Find-Element $status ([System.Windows.Automation.ControlType]::Text) -Visible)
    }
}

function Wait-Header([string]$Name, [string]$Stage) {
    $null = Wait-Until "visible and selected header '$Name' $Stage" {
        $header = Find-Element $Name $tab -Visible
        $plus = Find-Element 'New tab' $button -Visible
        if (!$header -or !$plus) { return }
        $rect = $header.Current.BoundingRectangle
        $rect.Width -gt 0 -and $rect.Left -ge $root.Current.BoundingRectangle.Left -and
            $rect.Right -le $plus.Current.BoundingRectangle.Left -and
            $header.GetCurrentPattern($selection).Current.IsSelected
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
    'palette-ssh', '--cols', '72', '--rows', '24') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = (Wait-Until 'SSH session' { (Control @('list')).sessions | Where-Object label -eq 'palette-ssh' }).id
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','ready')
    foreach ($index in 1..8) { $null = Control @('open','--profile','Palette PowerShell') }
    $null = Control @('open','--profile','Last shell')
    Press-Key 0x77 # F8 selects the first tab.
    Wait-Focus $ssh
    Wait-Header 'palette-ssh' 'after opening background tabs'
    $null = Wait-Until 'the far end of the tab strip is offscreen' { !(Find-Element 'Last shell' $tab -Visible) }

    Press-Key 0x79 # F10 opens Find tab.
    $field = Wait-PickerEditor 'Search tabs' 'F10 for the last tab'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Tab 1')
    $null = Wait-Until 'Tab 1 excludes the similarly numbered tenth tab' {
        (Find-Element "palette-ssh    Tab 1 $([char]0xb7) Current" $button) -and
            !(Find-Element 'Last shell    Tab 10' $button)
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Tab 10')
    $null = Wait-Until 'the last tab matches the search' { Find-Element 'Last shell    Tab 10' $button }
    Press-Key 13
    $last = ((Control @('list')).sessions | Where-Object label -eq 'Last shell').id
    Wait-Focus $last
    Wait-Header 'Last shell' 'after selecting it from Find tab'
    $null = Wait-Until 'the first header scrolled out of view' { !(Find-Element 'palette-ssh' $tab -Visible) }

    $transform = $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern)
    $initial = $root.Current.BoundingRectangle
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $narrow = [Math]::Round(480 * $scale)
    $transform.Resize($narrow, $initial.Height)
    $null = Wait-Until 'the window narrows around the last tab' {
        $root.Current.BoundingRectangle.Width -lt $initial.Width - 40 * $scale
    }
    try { Wait-Header 'Last shell' 'after narrowing the window' } catch {
        $header = Find-Element 'Last shell' $tab
        throw "$_ after resizing from $($initial.Width) to $($root.Current.BoundingRectangle.Width) pixels. Header bounds: $($header.Current.BoundingRectangle)"
    }

    Press-Key 0x77
    Wait-Focus $ssh
    Wait-Header 'palette-ssh' 'after switching back with F8'

    # Hold the remapped trigger to inspect duplicate names without moving focus.
    Post-Key 0x100 0x7c
    Wait-SwitchChoice 2 'Palette PowerShell' 'powershell.exe'
    Press-Key 0x28
    Wait-SwitchChoice 3 'Palette PowerShell' 'powershell.exe'
    Press-Key 0x23 # End
    Wait-SwitchChoice 10 'Last shell' 'powershell.exe'
    Press-Key 0x24 # Home
    $profile = $config.profiles.'palette-ssh'
    $endpoint = "$($profile.user)@$($profile.host):$($profile.port)"
    Wait-SwitchChoice 1 'palette-ssh' $endpoint
    # Use the rendered page size so the check also covers different text scales.
    $page = 1
    while ($page -lt 9 -and (Find-Element "Tab $($page + 1) $([char]0xb7) Palette PowerShell" $button -Visible)) {
        $page++
    }
    if ($page -gt 8) { throw 'The switcher exceeded its page limit' }
    Press-Key 0x22 # Page Down
    Wait-SwitchChoice ($page + 1) 'Palette PowerShell' 'powershell.exe'
    Press-Key 0x21 # Page Up
    Wait-SwitchChoice 1 'palette-ssh' $endpoint
    Wait-Focus $ssh
    Press-Key 0x23
    Wait-SwitchChoice 10 'Last shell' 'powershell.exe'
    Press-Key 27
    Post-Key 0x101 0x7c
    $null = Wait-Until 'switcher closes on Escape' { !(Find-Element 'Switch tab' ([System.Windows.Automation.ControlType]::Text)) }
    Wait-Focus $ssh

    Post-Key 0x100 0x7d
    Wait-SwitchChoice 10 'Last shell' 'powershell.exe'
    Wait-Focus $ssh
    Post-Key 0x101 0x7d
    Wait-Focus $last
    Wait-Header 'Last shell' 'after releasing the reverse switcher'
    Post-Key 0x100 0x7c
    Wait-SwitchChoice 1 'palette-ssh' $endpoint
    Post-Key 0x101 0x7c
    Wait-Focus $ssh
    Wait-Header 'palette-ssh' 'after wrapping to the SSH tab'

    Post-Key 0x100 0x7c
    Wait-SwitchChoice 2 'Palette PowerShell' 'powershell.exe'
    Press-Key 0x31
    Press-Key 0x39
    $null = Wait-Until 'invalid tab number' {
        Find-Element 'No tab 19' ([System.Windows.Automation.ControlType]::Text) -Visible
    }
    Post-Key 0x101 0x7c
    $null = Wait-Until 'switcher closes without accepting a partial match' {
        !(Find-Element 'Switch tab' ([System.Windows.Automation.ControlType]::Text))
    }
    Wait-Focus $ssh

    Post-Key 0x100 0x7c
    Wait-SwitchChoice 2 'Palette PowerShell' 'powershell.exe'
    Press-Key 0x31
    Press-Key 0x30
    Wait-SwitchChoice 10 'Last shell' 'powershell.exe' -Typed
    Wait-Focus $ssh
    Press-Key 0x08 # Backspace
    Wait-SwitchChoice 1 'palette-ssh' $endpoint -Typed
    Press-Key 0x60 # Keypad zero
    Wait-SwitchChoice 10 'Last shell' 'powershell.exe' -Typed
    Post-Key 0x101 0x7c
    Wait-Focus $last
    Wait-Header 'Last shell' 'after typing its two-digit position'
    # Use two tabs of the same profile so switching doesn't restore a different
    # window size and hide the sidebar as part of the narrow-window fallback.
    Press-Key 0x78 # F9 selects tab 9.
    $null = Wait-Until 'PowerShell profile restored' {
        (Control @('list')).sessions | Where-Object { $_.active -and $_.label -eq 'Palette PowerShell' }
    }
    $transform.Resize(1140 * $scale, 410 * $scale)
    $null = Wait-Until 'wide enough for the sidebar' { $root.Current.BoundingRectangle.Width -gt 1080 * $scale }
    Press-Key 0x7e
    $lastRow = "Sidebar tab 9 $([char]0xb7) Palette PowerShell"
    $firstRow = "Sidebar tab 2 $([char]0xb7) Palette PowerShell"
    $null = Wait-Until 'sidebar scrolls the ninth tab into view' {
        $row = Find-Element $lastRow $button -Visible
        $row -and $row.Current.ItemStatus -eq 'Selected' -and
            $root.Current.BoundingRectangle.Contains($row.Current.BoundingRectangle) -and
            !(Find-Element $firstRow $button -Visible)
    }
    Press-Key 0x75 # F6 selects tab 2.
    $null = Wait-Until 'sidebar follows the keyboard back to the second tab' {
        $row = Find-Element $firstRow $button -Visible
        $row -and $row.Current.ItemStatus -eq 'Selected' -and !(Find-Element $lastRow $button -Visible)
    }
    Press-Key 0x77
    Wait-Focus $ssh
    foreach ($ch in 'still-focused'.ToCharArray()) { Post-Key 0x102 ([uint32]$ch) }
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','12','still-focused')
} finally {
    Close-FixtureApp $app
}
