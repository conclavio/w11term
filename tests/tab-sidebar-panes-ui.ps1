param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/cursor-cell.ps1')
. (Join-Path $PSScriptRoot 'support/tab-context.ps1')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'sidebar-copy.txt'
$keymap.interaction = @{tabSidebar=$true; restoreWindowOnTabSwitch=$false}
$keymap.shortcuts.fit_tab_sidebar = 'F19'
$keymap.shortcuts.expand_sidebar_tabs = 'F20'
$keymap.shortcuts.collapse_sidebar_tabs = 'F21'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))

function Click-Sidebar([string]$Label) {
    Invoke-Button (Wait-Until "sidebar button '$Label'" { Find-Element $Label $button -Visible })
}
function Wait-SidebarPane([int]$Id, [string]$Label, [string]$Status) {
    $name = "Sidebar pane $Id $([char]0xb7) $Label"
    Wait-Until "pane $name with status '$Status'" {
        $row = Find-Element $name $button -Visible
        if ($row -and $row.Current.ItemStatus -ceq $Status) { $row }
    }
}
function Rename-SidebarPane([string]$Row, [string]$Expected, [string]$Name) {
    Invoke-Button (Open-Context $Row ('Rename pane' + [char]0x2026) -SidebarButton)
    $edit = [System.Windows.Automation.ControlType]::Edit
    $field = Wait-Until 'pane name editor' { Find-Element 'Pane name' $edit }
    $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($value.Current.Value -cne $Expected) { throw "Wrong initial pane name for $Row" }
    $action = 'Use default'
    if ($Name) {
        $value.SetValue($Name)
        $action = 'Save'
    }
    Invoke-Button (Wait-Until $action {
        $submit = Find-Element $action $button
        if ($submit -and $submit.Current.IsEnabled) { $submit }
    })
    $null = Wait-Until 'pane name editor closed' { !(Find-Element 'Pane name' $edit) }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
    'palette-ssh','--cols','110','--rows','26') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Wait-Until 'initial SSH shell' { Sessions | Where-Object label -eq 'palette-ssh' }).id
    Wait-Text $remote 'ready'
    Report-TabFolder $remote 'file://127.0.0.1/srv/Build%20Logs' 'folder-ready'
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern).Resize(1130 * $scale, 520 * $scale)
    $localPane = (Control @('split-pane','--pane',"$remote",'--profile','Palette PowerShell','--axis','columns','--activate')).pane
    Wait-Focus $localPane
    Wait-Text $localPane 'PS '
    $null = Control @('rename-pane','--pane',"$remote",'--name','Production')
    $other = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $other
    Click-Sidebar 'Show 2 panes in tab 1'
    $longName = 'Production database maintenance console'
    $null = Control @('rename-pane','--pane',"$remote",'--name',$longName)
    $before = (Wait-SidebarPane $remote $longName '').Current.BoundingRectangle.Width
    Press-Key 0x82 # F19 fits the disclosed pane, keeping the other tab active.
    $null = Wait-Until 'long background pane name contributes to fit' {
        $row = Find-Element "Sidebar pane $remote $([char]0xb7) $longName" $button -Visible
        $row -and $row.Current.BoundingRectangle.Width -gt ($before + 20 * $scale)
    }
    Wait-Focus $other
    $null = Control @('rename-pane','--pane',"$remote",'--name','Production')
    $null = Wait-SidebarPane $remote 'Production' ''
    $console = Wait-SidebarPane $localPane 'Palette PowerShell' 'Last focused'
    Wait-Focus $other
    Show-CursorWindow
    Invoke-Button (Open-Context $console.Current.Name 'Zoom pane' -SidebarButton)
    Wait-Focus $localPane
    $null = Wait-SidebarPane $localPane 'Palette PowerShell' 'Selected, zoomed'
    $layout = Control @('get-tab-layout','--pane',"$localPane")
    if (!$layout.zoomed -or $layout.focused_pane -ne $localPane) { throw 'Wrong pane zoomed from background tab' }
    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    $null = Wait-SidebarPane $localPane 'Palette PowerShell' 'Last focused, zoomed'
    $bottom = (Control @('split-pane','--pane',"$other",'--profile','Palette PowerShell','--axis','rows')).pane
    Wait-Text $bottom 'PS '
    Wait-Focus $other
    Invoke-NativeMenuAction 'Tab sidebar options' 'Expand all split tabs'
    $null = Wait-SidebarPane $bottom 'Palette PowerShell' ''
    $null = Wait-SidebarPane $localPane 'Palette PowerShell' 'Last focused, zoomed'
    Press-Key 0x84 # F21
    $null = Wait-Until 'both split tabs are collapsed' {
        (Find-Element 'Show 2 panes in tab 1' $button) -and (Find-Element 'Show 2 panes in tab 2' $button)
    }
    Press-Key 0x83 # F20
    $null = Wait-SidebarPane $remote 'Production' ''
    $null = Wait-SidebarPane $bottom 'Palette PowerShell' ''
    Run-Palette 'Collapse all split tabs    F21' -Enter
    $null = Wait-Until 'the palette collapses both tabs' {
        (Find-Element 'Show 2 panes in tab 1' $button) -and (Find-Element 'Show 2 panes in tab 2' $button)
    }
    Wait-Focus $other
    $layout = Control @('get-tab-layout','--pane',"$localPane")
    if (!$layout.zoomed -or $layout.focused_pane -ne $localPane) { throw 'Disclosure changed background zoom or focus' }
    $null = Control @('close-pane','--pane',"$bottom")
    Click-Sidebar 'Show 2 panes in tab 1'
    $row = Wait-SidebarPane $remote 'Production' ''
    Rename-SidebarPane $row.Current.Name 'Production' ''
    $row = Wait-SidebarPane $remote 'palette-ssh' ''
    Wait-Focus $other
    Rename-SidebarPane $row.Current.Name '' 'Production'
    $row = Wait-SidebarPane $remote 'Production' ''
    $null = Wait-SidebarPane $localPane 'Palette PowerShell' 'Last focused, zoomed'
    if ($row.Current.HelpText -notlike '*127.0.0.1*') { throw 'Missing SSH destination on renamed pane' }
    $peer = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'
    $address = "$($peer.user)@$($peer.host):$($peer.port)"
    Invoke-Button (Open-Context $row.Current.Name 'Copy SSH address' -SidebarButton)
    $null = Wait-Until 'copy the hidden SSH destination from its renamed row' {
        (Read-ClipboardFixture) -ceq $address
    }
    Invoke-Button (Open-Context $row.Current.Name 'Copy current directory' -SidebarButton)
    $null = Wait-Until 'copy the hidden SSH folder without unzooming PowerShell' {
        (Read-ClipboardFixture) -ceq '/srv/Build Logs'
    }
    Wait-Focus $other
    $null = Wait-SidebarPane $localPane 'Palette PowerShell' 'Last focused, zoomed'
    $row = Wait-SidebarPane $remote 'Production' ''
    Invoke-Button (Open-Context $row.Current.Name 'Open files here' -SidebarButton)
    Wait-Focus $remote
    $null = Wait-Until 'Files opens the hidden SSH folder on the original connection' {
        (Find-Element '/srv/Build Logs') -and (Find-Element 'folder-witness.txt' $button)
    }
    Click-Sidebar 'Close files'
    $null = Wait-Until 'close Files and return to the reporting pane' { !(Find-Element 'Close files' $button) }
    $null = Wait-SidebarPane $remote 'Production' 'Selected, zoomed'
    $layout = Control @('get-tab-layout','--pane',"$remote")
    if (!$layout.zoomed -or $layout.focused_pane -ne $remote) { throw 'Opening a hidden folder lost zoom' }
    Invoke-Button (Wait-SidebarPane $localPane 'Palette PowerShell' '')
    Wait-Focus $localPane
    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    $row = Wait-SidebarPane $remote 'Production' ''
    Invoke-Button $row
    Wait-Focus $remote
    $null = Wait-SidebarPane $remote 'Production' 'Selected, zoomed'
    $layout = Control @('get-tab-layout','--pane',"$remote")
    if (!$layout.zoomed -or $layout.focused_pane -ne $remote) { throw 'Selecting a hidden pane lost zoom' }
    Type-Text 'sidebar-ssh/'
    Wait-Text $remote 'sidebar-ssh/'
    $null = Control @('rename-pane','--pane',"$localPane",'--name','Console')
    Invoke-Button (Wait-SidebarPane $localPane 'Console' '')
    Wait-Focus $localPane
    Type-Line "Write-Output ('sidebar' + '-local/')"
    Wait-Text $localPane 'sidebar-local/'
    $console = Wait-SidebarPane $localPane 'Console' 'Selected, zoomed'
    Invoke-Button (Open-Context $console.Current.Name 'Restore panes' -SidebarButton)
    $null = Wait-SidebarPane $localPane 'Console' 'Selected'
    $layout = Control @('get-tab-layout','--pane',"$localPane")
    if ($layout.zoomed -or $layout.focused_pane -ne $localPane) { throw 'Restore did not retain the focused pane' }
    Click-Sidebar 'Hide 2 panes in tab 1'
    $null = Wait-Until 'collapsing the split hides both child rows' {
        (Find-Element 'Show 2 panes in tab 1' $button) -and
            !(Find-Element "Sidebar pane $remote $([char]0xb7) Production" $button)
    }
    Wait-Focus $localPane
    Click-Sidebar 'Show 2 panes in tab 1'
    $null = Wait-SidebarPane $remote 'Production' ''
    $null = Control @('close-pane','--pane',"$remote")
    $null = Wait-Until 'a single remaining pane has no disclosure or stale child' {
        !(Find-Element 'Hide 2 panes in tab 1' $button) -and
            !(Find-Element "Sidebar pane $remote $([char]0xb7) Production" $button)
    }
    Wait-Focus $localPane
} finally {
    Close-FixtureApp $app
}
