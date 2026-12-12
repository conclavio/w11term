param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/cursor-cell.ps1')
. (Join-Path $PSScriptRoot 'support/tab-context.ps1')
$keymap.interaction = @{tabSidebar=$true; restoreWindowOnTabSwitch=$false}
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

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
    'palette-ssh','--cols','110','--rows','26') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Wait-Until 'initial SSH shell' { Sessions | Where-Object label -eq 'palette-ssh' }).id
    Wait-Text $remote 'ready'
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
    $row = Wait-SidebarPane $remote 'Production' ''
    if ($row.Current.HelpText -notlike '*127.0.0.1*') { throw 'Missing SSH destination on renamed pane' }
    Wait-Focus $other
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
