param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/tab-context.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"ssh_health_width":1100,"shortcuts":{"focus_mode":"F14","select_tab_1":"F8","command_palette":"F7","toggle_tab_sidebar":"F15","narrow_tab_sidebar":"F16","widen_tab_sidebar":"F17","reset_tab_sidebar_width":"F18"}}')
$profiles = Join-Path $State 'profiles.json'
$config = Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json
$profile = $config.profiles.'palette-ssh'
$remoteName = 'admin-conclav.io'
$localName = 'admin-conclav.dev'
$config.profiles | Add-Member -NotePropertyName $remoteName -NotePropertyValue $profile
$config.profiles | Add-Member -NotePropertyName $localName -NotePropertyValue $config.profiles.'Palette PowerShell'
[IO.File]::WriteAllText($profiles, ($config | ConvertTo-Json -Depth 8))

$button = [System.Windows.Automation.ControlType]::Button
$tab = [System.Windows.Automation.ControlType]::TabItem
$selection = [System.Windows.Automation.SelectionItemPattern]::Pattern
$remoteRow = "Sidebar tab 1 $([char]0xb7) $remoteName"
$localRow = "Sidebar tab 2 $([char]0xb7) $localName"

function Wait-SidebarWidth([int]$Preferred) {
    $delta = if ($Preferred) { $Preferred - 240 } else { 0 }
    $null = Wait-Until "sidebar width change $delta logical pixels, preference $Preferred" {
        $entry = Find-Element $remoteRow $button -Visible
        $saved = (Get-Content $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json).tab_sidebar_width
        $entry -and [Math]::Abs(($entry.Current.BoundingRectangle.Width - $defaultWidth) / $scale - $delta) -lt 3 -and
            [int]$saved -eq $Preferred
    }
}

function Wait-Selected([string]$Row, [string]$Name) {
    $null = Wait-Until "sidebar and title strip both select $Name" {
        $entry = Find-Element $Row $button -Visible
        $header = Find-Element $Name $tab -Visible
        $entry -and $entry.Current.ItemStatus -eq 'Selected' -and $header -and
            $header.GetCurrentPattern($selection).Current.IsSelected
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
    $remoteName, '--cols', '110', '--rows', '26') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = (Wait-Until 'SSH session' { (Control @('list')).sessions | Where-Object label -eq $remoteName }).id
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','ready')
    $transform = $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern)
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $height = $root.Current.BoundingRectangle.Height
    $transform.Resize(1130 * $scale, $height)
    $null = Wait-Until 'wide title bar' { $root.Current.BoundingRectangle.Width -gt 1080 * $scale }
    if (Find-Element $remoteRow $button) { throw 'The sidebar must start off' }
    $null = Control @('open','--profile',$localName)
    $localPane = (Wait-Until 'local terminal' { (Control @('list')).sessions | Where-Object label -eq $localName }).id
    Invoke-NativeMenuAction 'Tab menu' 'Settings'
    $search = Wait-Until 'search settings' { Find-Element 'Search settings' ([System.Windows.Automation.ControlType]::Edit) -Visible }
    $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('tab sidebar')
    Select-NativeComboItem 'Tab placement' 'Top and left (when space allows)' -Close
    $endpoint = "$($profile.user)@$($profile.host):$($profile.port)"
    $row = Wait-Until 'a full SSH destination in the newly enabled sidebar' {
        $item = Find-Element $remoteRow $button -Visible
        if ($item -and $item.Current.HelpText -ceq $endpoint -and
            $item.Current.BoundingRectangle.Width -gt 190 * $scale -and
            (Get-Content $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json).interaction.tabSidebar) { $item }
    }
    Invoke-Button $row
    Wait-Focus $ssh
    Wait-Selected $remoteRow $remoteName
    $narrowGrid = (Control @('list')).sessions | Where-Object id -eq $ssh
    $defaultWidth = (Find-Element $remoteRow $button -Visible).Current.BoundingRectangle.Width
    Run-Palette 'Widen tab sidebar    F17' -Enter
    Wait-SidebarWidth 288
    $null = Wait-Until 'the SSH viewport gives space to the wider tab list' {
        ((Control @('list')).sessions | Where-Object id -eq $ssh).cols -lt $narrowGrid.cols
    }
    $transform.Resize(1068 * $scale, $height)
    $null = Wait-Until 'the sidebar yields space without overwriting its preferred width' {
        $entry = Find-Element $remoteRow $button -Visible
        $entry -and ($entry.Current.BoundingRectangle.Width - $defaultWidth) -lt 35 * $scale -and
            (Get-Content $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json).tab_sidebar_width -eq 288
    }
    $transform.Resize(1130 * $scale, $height)
    Wait-SidebarWidth 288
    Wait-Focus $ssh
    Invoke-Button (Find-Element $localRow $button -Visible)
    Wait-Focus $localPane
    Wait-Selected $localRow $localName
    Press-Key 0x77 # F8 selects tab 1
    Wait-Focus $ssh
    Wait-Selected $remoteRow $remoteName
    Wait-SidebarWidth 288
    $beforeFocus = (Control @('list')).sessions | Where-Object id -eq $ssh
    Press-Key 0x7d # F14 toggles focus mode
    try {
        $null = Wait-Until 'focus mode returns the sidebar space to the terminal' {
            (Find-Element 'Exit focus mode' $button) -and !(Find-Element $remoteRow $button) -and
                ((Control @('list')).sessions | Where-Object id -eq $ssh).cols -gt $beforeFocus.cols
        }
    } catch {
        $actual = (Control @('list')).sessions | Where-Object id -eq $ssh
        throw "$_ Initial $($narrowGrid.cols), before $($beforeFocus.cols), after $($actual.cols), focus mode $([bool](Find-Element 'Exit focus mode' $button)), sidebar $([bool](Find-Element $remoteRow $button))"
    }
    Press-Key 0x7d
    Wait-Selected $remoteRow $remoteName
    $transform.Resize(820 * $scale, $height)
    $null = Wait-Until 'a narrow window keeps only the native tab strip' {
        (Find-Element $remoteName $tab -Visible) -and !(Find-Element $remoteRow $button)
    }
    $transform.Resize(1130 * $scale, $height)
    Wait-Selected $remoteRow $remoteName
    Run-Palette 'Hide tab sidebar    F15'
    $null = Wait-Until 'palette hides and persists the sidebar choice' {
        !(Find-Element $remoteRow $button) -and
            (Get-Content $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json).interaction.tabSidebar -eq $false
    }
    Press-Key 0x7e # F15 restores the sidebar
    Wait-Selected $remoteRow $remoteName
    Wait-SidebarWidth 288
    Press-Key 0x7f # F16 narrows by one step
    Wait-SidebarWidth 0
    Press-Key 0x7f
    Wait-SidebarWidth 192
    Press-Key 0x80 # F17
    Wait-SidebarWidth 0
    Press-Key 0x80
    Wait-SidebarWidth 288
    Press-Key 0x81 # F18 resets the width
    Wait-SidebarWidth 0
    Wait-Focus $ssh
    Invoke-NativeMenuAction 'Tab sidebar options' 'Widen tab sidebar'
    Wait-SidebarWidth 288
    Invoke-NativeMenuAction 'Tab sidebar options' 'Reset tab sidebar width'
    Wait-SidebarWidth 0
    Wait-Focus $ssh
    $target = @('rename-tab','--window',"$($narrowGrid.window_id)",'--tab',"$($narrowGrid.tab_id)")
    $title = 'production-database-west.conclav.dev'
    $null = Control ($target + @('--name',$title))
    $longRow = "Sidebar tab 1 $([char]0xb7) $title"
    $null = Wait-Until 'long tab title before fitting' { Find-Element $longRow $button -Visible }
    Run-Palette 'Fit tab sidebar to titles' -Enter
    $fit = Wait-Until 'fit measures the full tab title' {
        $item = Find-Element $longRow $button -Visible
        $width = (Get-Content $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json).tab_sidebar_width
        if ($item -and $width -gt 240 -and $item.Current.BoundingRectangle.Width -gt ($defaultWidth + 10 * $scale)) { $width }
    }
    $null = Control ($target + @('--reset'))
    Wait-Selected $remoteRow $remoteName
    if ((Get-Content $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json).tab_sidebar_width -ne $fit) {
        throw 'A title change resized the sidebar without another fit command'
    }
    Press-Key 0x81
    Wait-SidebarWidth 0
    Wait-Focus $ssh
    Invoke-Button (Find-Element 'Collapse tab sidebar' $button -Visible)
    $null = Wait-Until 'collapse button hides the sidebar' { !(Find-Element $remoteRow $button) }
    Run-Palette 'Show tab sidebar    F15'
    Wait-Selected $remoteRow $remoteName
    Wait-Focus $ssh
    # An oversized saved Health panel should leave the shell its normal minimum
    # width even when the list of tabs occupies the other side of the window.
    Run-Palette 'SSH Health' -Enter
    $close = Wait-Until 'both sidebars are open' { Find-Element 'Close SSH Health' $button -Visible }
    $heading = Wait-Until 'measurable Health sidebar' { Find-Element 'SSH Health panel' -Visible }
    $edge = (Find-Element $remoteRow $button -Visible).Current.BoundingRectangle.Right
    $space = ($heading.Current.BoundingRectangle.Left - $edge) / $scale
    if ($space -lt 280) { throw "Only $space logical pixels between the sidebar row and the Health heading" }
    if ((Get-Content $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json).ssh_health_width -ne 1100) {
        throw 'Fitting Health beside the tab list overwrote its saved width'
    }
    Invoke-Button $close
    $null = Wait-Until 'SSH Health closes' { !(Find-Element 'Close SSH Health' $button) }
    $titlePicker = 'Tab width and title bar'
    Run-Palette ($titlePicker + [char]0x2026) -Enter
    $query = Wait-PickerEditor $titlePicker 'choose left tabs'
    $query.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('placement left !top')
    $choice = 'Tab placement ' + [char]0xb7 + ' Left (when space allows)'
    $null = Wait-Until 'the left-only option' { Find-Element $choice $button -Visible }
    Press-Key 13
    $null = Wait-Until 'the sidebar replaces the strip and keeps the title bar tools' {
        $options = (Get-Content $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json).interaction
        $options.tabSidebar -and $options.hideTopTabsWithSidebar -and
            !(Find-Element $remoteName $tab) -and (Find-Element $remoteRow $button -Visible) -and
            (Find-Element 'New tab' $button -Visible) -and (Find-Element 'Tab menu' $button -Visible)
    }
    Wait-Focus $ssh
    $moveLabel = 'Move tab to position' + [char]0x2026
    $firstLocal = "Sidebar tab 1 $([char]0xb7) $localName"
    foreach ($move in @(@($localRow,1,'Before',$firstLocal),@($firstLocal,2,'After',$localRow))) {
        Invoke-Button (Open-Context $move[0] $moveLabel -SidebarButton)
        $null = Wait-PickerEditor 'Move tab to position' 'reorder the background PowerShell tab'
        $label = "Tab $($move[1]) $([char]0xb7) $($move[2]) $remoteName"
        Invoke-Button (Wait-Until "choose $label" { Find-Element $label $button })
        $null = Wait-Until 'the background tab moved without selecting it' {
            $row = Find-Element $move[3] $button -Visible
            $row -and $row.Current.ItemStatus -ne 'Selected' -and !(Find-Element $localName $tab)
        }
        Wait-Focus $ssh
    }
    Invoke-Button (Find-Element $localRow $button -Visible)
    Wait-Focus $localPane
    $null = Wait-Until 'the title bar follows the selected PowerShell tab' {
        (Find-Element $localName ([System.Windows.Automation.ControlType]::Text) -Visible) -and
            (Find-Element $localRow $button -Visible).Current.ItemStatus -ceq 'Selected'
    }
    foreach ($pass in 1..3) {
        $transform.Resize(820 * $scale, $height)
        try {
            $null = Wait-Until "the narrow fallback restores the second tab as selected (pass $pass)" {
                $header = Find-Element $localName $tab -Visible
                $header -and $header.GetCurrentPattern($selection).Current.IsSelected -and !(Find-Element $localRow $button)
            }
        } catch {
            $active = @((Control @('list')).sessions | Where-Object active)
            $header = Find-Element $localName $tab
            $selected = $header -and $header.GetCurrentPattern($selection).Current.IsSelected
            throw "$_ Width $($root.Current.BoundingRectangle.Width), scale $scale, active pane $($active.id), expected $localPane, header present $([bool]$header), selected $selected"
        }
        Wait-Focus $localPane
        $transform.Resize(1130 * $scale, $height)
        $null = Wait-Until "widening restores vertical tabs without a second strip (pass $pass)" {
            $row = Find-Element $localRow $button -Visible
            $row -and $row.Current.ItemStatus -ceq 'Selected' -and !(Find-Element $localName $tab)
        }
        Wait-Focus $localPane
    }
    Press-Key 0x7e
    $null = Wait-Until 'hiding the sidebar returns the active tab to the top' {
        $header = Find-Element $localName $tab -Visible
        $header -and $header.GetCurrentPattern($selection).Current.IsSelected
    }
    Press-Key 0x7e
    $null = Wait-Until 'the shortcut remembers the preferred sidebar layout' {
        (Find-Element $localRow $button -Visible) -and !(Find-Element $localName $tab)
    }
    Wait-Focus $localPane
    Press-Key 0x77
    Wait-Focus $ssh
    foreach ($ch in 'sidebar-focus'.ToCharArray()) { Post-Key 0x102 ([uint32]$ch) }
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','12','sidebar-focus')
} finally {
    Close-FixtureApp $app
}
