param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/cursor-cell.ps1')
. (Join-Path $PSScriptRoot 'support/tab-context.ps1')
$keymap.interaction = @{tabSidebar=$true; restoreWindowOnTabSwitch=$false}
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))

function Restart-Background([int]$Pane, [string]$Label, [int]$Active, [switch]$Sidebar) {
    $before = Sessions | Where-Object id -eq $Pane
    $ended = Control @('wait-pane-exit','--pane',"$Pane",'--timeout','15')
    if (!$ended.restart_token) { throw "Pane $Pane cannot restart" }
    Wait-Focus $Active
    Invoke-Button (Open-Context $Label 'Restart exited pane' -SidebarButton:$Sidebar)
    $null = Wait-Until "new connection for pane $Pane" {
        $next = Sessions | Where-Object id -eq $Pane
        $next.connection_generation -gt $before.connection_generation -and !$next.restart_token
    }
    Wait-Focus $Active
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
    $other = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $other
    Wait-Text $other 'PS '
    Show-CursorWindow
    $original = Identity $other 'Before' '$global:DupValue="alive"; '
    Send-Remote $remote 'history/'
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64','BA==')
    Restart-Background $remote 'palette-ssh' $other
    Send-Remote $remote 'second/'

    $localPane = (Control @('split-pane','--pane',"$remote",'--profile','Palette PowerShell','--axis','columns','--activate')).pane
    Wait-Text $localPane 'PS '
    $null = Control @('zoom-pane','--pane',"$localPane",'--on')
    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    Invoke-Button (Wait-Until 'expand background tab' { Find-Element 'Show 2 panes in tab 1' $button -Visible })
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64','BA==')
    Restart-Background $remote "Sidebar pane $remote $([char]0xb7) palette-ssh" $other -Sidebar
    Send-Remote $remote 'third/'
    Check-History $remote 'history/' 'Before='
    $layout = Control @('get-tab-layout','--pane',"$remote")
    if (!$layout.zoomed -or $layout.focused_pane -ne $localPane) { throw 'Restart changed zoom or focus in the background tab' }

    $null = Control @('send-text','--pane',"$localPane",'--no-paste',"exit 37`r")
    Restart-Background $localPane "Sidebar pane $localPane $([char]0xb7) Palette PowerShell" $other -Sidebar
    Wait-Text $localPane 'PS '
    $after = Identity $other 'After' ''
    if ($after[1].Value -ne $original[1].Value -or $after[2].Value -cne 'alive') { throw 'Active PowerShell process changed' }
    if (@(Sessions).Count -ne 3) { throw 'Restart created another pane' }
} finally {
    Close-FixtureApp $app
}
