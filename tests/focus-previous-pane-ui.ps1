param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","focus_previous_pane":"F6","focus_last_used_split":"F13","close_pane":"F9","pane_picker":"F14","find_recent_panes":"F8"}}')
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$menu = [System.Windows.Automation.ControlType]::MenuItem
$label = 'Focus previous pane    F6'

function Type-Text([string]$Text) {
    foreach ($ch in $Text.ToCharArray()) { Post-Key 0x102 ([uint32]$ch) }
}
function Shell-Witness([int]$Pane, [string]$Role, [string]$Stage, [switch]$Initialize) {
    Wait-Focus $Pane
    # The output marker includes the variable and PID from that live shell.
    $command = if ($Initialize) { '$global:PaneRole="' + $Role + '"; ' } else { '' }
    Type-Text ($command + "'" + $Stage + "-' + " + '$global:PaneRole + "-" + $PID')
    Press-Key 13
    $pattern = "$Stage-$Role-([0-9]+)"
    $frame = Control @('wait-for-text','--pane',"$Pane",'--timeout','15','--regex',$pattern)
    return [regex]::Match($frame.text, $pattern).Groups[1].Value
}
function Previous([int]$Expected) {
    Press-Key 0x75 # F6
    Wait-Focus $Expected
}
function Wait-ZoomedSplit([int]$Pane) {
    Wait-Focus $Pane
    $view = Control @('get-tab-layout','--pane',"$Pane")
    if (!$view.selected -or !$view.zoomed -or $view.tab_id -ne $origin.tab_id -or $view.focused_pane -ne $Pane) {
        throw "Last-used split did not keep pane $Pane zoomed in the original SSH tab"
    }
}
function Get-RecentQuery {
    $editor = Wait-PickerEditor 'Find pane' 'recent panes'
    $field = $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($field.Current.Value.Trim() -cne 'is:recent') { throw 'Recent pane search was not prefilled' }
    return $field
}
function Wait-RecentPanes([string[]]$Expected) {
    $null = Wait-Until "recent panes in order $($Expected -join ', ')" {
        $positions = @(Get-PickerRows | ForEach-Object { [regex]::Match($_, 'Tab \d+ / pane \d+$').Value })
        ($positions -join '|') -ceq ($Expected -join '|')
    }
}
function Preview-SshSplit {
    Press-Key 40 # Down to the older visit
    $null = Wait-Until 'preview showing the live SSH output' {
        (Get-NativeTextLabels) -like 'Preview of *Tab 1 / pane 1.*ssh-split;*'
    }
}
function No-Previous {
    $field = Open-Palette 'Focus previous pane'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Focus previous pane')
    $null = Wait-Until 'previous pane disabled before visiting another terminal' {
        $row = Find-Element $label $button
        $row -and !$row.Current.IsEnabled
    }
    Press-Key 27
    $null = Wait-Until 'command palette closed' { !(Find-Element 'Search commands') }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','110','--rows','24') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','ready')
    $origin = ((Control @('list')).sessions | Where-Object id -eq $ssh)
    No-Previous

    Run-Palette 'Split right with Palette PowerShell'
    $split = Wait-Until 'PowerShell sharing the SSH tab' {
        $p = (Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell'
        if ($p.active -and $p.tab_id -eq $origin.tab_id) { $p.id }
    }
    $null = Control @('wait-for-text','--pane',"$split",'--timeout','15','PS ')
    Previous $ssh
    Type-Text 'ssh-split;'
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','10','ssh-split;')
    Run-Palette $label
    $splitProcess = Shell-Witness $split 'split' 'initial' -Initialize

    $tab = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$tab",'--timeout','15','PS ')
    $tabProcess = Shell-Witness $tab 'tab' 'initial' -Initialize
    $other = ((Control @('list')).sessions | Where-Object id -eq $tab)
    if ($other.tab_id -eq $origin.tab_id -or $tabProcess -eq $splitProcess) { throw 'Expected two distinct PowerShell processes in different tabs' }

    # The new tab is current. Its two predecessors are in reverse split order.
    Press-Key 0x7d # F14 opens ordinary Find pane
    $editor = Wait-PickerEditor 'Find pane' 'F14'
    $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('is:recent')
    Wait-RecentPanes @('Tab 1 / pane 2', 'Tab 1 / pane 1')
    Preview-SshSplit
    Wait-Focus $tab
    Press-Key 27
    $null = Wait-Until 'recent pane preview dismissed' { !(Find-Element 'Find pane') }
    Wait-Focus $tab
    # Preview and Escape must not change which pane F6 returns to.
    Previous $split
    if ((Shell-Witness $split 'split' 'again') -ne $splitProcess) { throw 'Split PowerShell process changed' }
    Previous $tab
    if ((Shell-Witness $tab 'tab' 'again') -ne $tabProcess) { throw 'Separate PowerShell process changed' }

    Invoke-Button (Wait-Until 'Tab menu' { Find-Element 'Tab menu' $button })
    Invoke-Button (Wait-Until 'Settings menu item' { Find-Element 'Settings' $menu })
    $null = Wait-Until 'Settings outside the terminal tabs' { Find-Element 'Edit profile palette-ssh' $button }
    Previous $tab
    Previous $split

    # Settings leaves terminal visits unchanged. Choose the older SSH shell.
    Press-Key 0x77 # F8
    $null = Get-RecentQuery
    Wait-RecentPanes @('Tab 2 / pane 1', 'Tab 1 / pane 1')
    Preview-SshSplit
    Wait-Focus $split
    Press-Key 13
    Wait-Focus $ssh

    Run-Palette ('Recently used panes' + [char]0x2026 + '    F8') -Enter
    $field = Get-RecentQuery
    Wait-RecentPanes @('Tab 1 / pane 2', 'Tab 2 / pane 1')
    $field.SetValue("is:recent Window $($origin.window_id) Tab 1")
    Wait-RecentPanes @('Tab 1 / pane 2')
    Press-Key 13
    Wait-Focus $split

    # A (SSH), B and C share the first tab. D is the PowerShell in its own tab.
    Run-Palette 'Split right with Palette PowerShell'
    $third = Wait-Until 'third split beside the first PowerShell' {
        $p = (Control @('list')).sessions | Where-Object {
            $_.active -and $_.tab_id -eq $origin.tab_id -and $_.id -notin @($ssh,$split)
        }
        if ($p) { $p.id }
    }
    $null = Control @('wait-for-text','--pane',"$third",'--timeout','15','PS ')
    $tree = Control @('get-tab-layout','--pane',"$third")
    $order = @($tree.layout | Where-Object kind -eq 'pane' | ForEach-Object { $_.pane })
    if (($order -join ',') -ne "$ssh,$split,$third") { throw "Unexpected split order: $order" }

    # Visit A, C, D and return to C with the window-wide previous-pane action.
    # At C, layout order points back to B, window history to D, and tab history to A.
    foreach ($target in @($ssh,$third,$tab)) {
        $null = Control @('focus-pane','--pane',"$target")
        Wait-Focus $target
    }
    Previous $third
    $null = Control @('zoom-pane','--pane',"$third",'--on')
    Wait-ZoomedSplit $third
    Run-Palette 'Focus last-used split    F13'
    Wait-ZoomedSplit $ssh
    Press-Key 0x7c # F13 toggles back to C without sending input to SSH.
    Wait-ZoomedSplit $third
    $null = Control @('zoom-pane','--pane',"$third",'--off')
    $null = Control @('close-pane','--pane',"$third")
    Wait-Focus $split

    # Closing the active split promotes its SSH neighbor. Its previous live
    # terminal was the PowerShell in the other tab after removing this split.
    Press-Key 0x78 # F9
    $null = Wait-Until 'closed split removed from the process registry' {
        $panes = @((Control @('list')).sessions)
        $panes.Count -eq 2 -and !($panes | Where-Object id -eq $split)
    }
    Wait-Focus $ssh
    Press-Key 0x77 # F8
    $null = Get-RecentQuery
    Wait-RecentPanes @('Tab 2 / pane 1')
    Press-Key 27
    $null = Wait-Until 'recent pane search dismissed after closing the split' { !(Find-Element 'Find pane') }
    Previous $tab
    if ((Shell-Witness $tab 'tab' 'survived') -ne $tabProcess) { throw 'Remaining PowerShell process changed' }
    Previous $ssh
    Type-Text 'ssh-restored'
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','10','ssh-restored')
    $current = ((Control @('list')).sessions | Where-Object id -eq $ssh)
    if ($current.tab_id -ne $origin.tab_id -or $current.connection_generation -ne $origin.connection_generation) {
        throw 'Returning to SSH replaced the original tab or connection'
    }

    # Record left SSH, right SSH, then the surviving PowerShell tab.
    $back = 'Go back to previous pane'
    $forward = 'Go forward to next pane'
    Run-Palette 'Split right with palette-ssh'
    $right = Wait-Until 'second SSH shell on the original tab' {
        $p = (Control @('list')).sessions | Where-Object {
            $_.active -and $_.label -eq 'palette-ssh' -and $_.id -ne $ssh -and $_.tab_id -eq $origin.tab_id
        }
        if ($p) { $p.id }
    }
    $null = Control @('wait-for-text','--pane',"$right",'--timeout','15','ready')
    $null = Control @('zoom-pane','--pane',"$right",'--on')
    Wait-ZoomedSplit $right
    $null = Control @('focus-pane','--pane',"$tab")
    Wait-Focus $tab
    Run-Palette $back
    Wait-ZoomedSplit $right
    Send-NavigationButton Back
    Wait-ZoomedSplit $ssh
    Run-Palette $forward
    Wait-ZoomedSplit $right
    Send-NavigationButton Forward
    Wait-Focus $tab

    # Back to the right shell, then choose the left one instead of going forward.
    Send-NavigationButton Back
    Wait-ZoomedSplit $right
    $null = Control @('zoom-pane','--pane',"$right",'--off')
    $null = Control @('focus-pane','--pane',"$ssh")
    Wait-Focus $ssh
    $field = Open-Palette $forward
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($forward)
    $null = Wait-Until 'a fresh visit discards the old forward path' {
        $row = Find-Element $forward $button
        $row -and !$row.Current.IsEnabled
    }
    Press-Key 27
    $null = Wait-Until 'command palette closed' { !(Find-Element 'Search commands') }

    # Close the middle visit in the background. Both directions must skip it.
    foreach ($target in @($right,$tab)) {
        $null = Control @('focus-pane','--pane',"$target")
        Wait-Focus $target
    }
    $null = Control @('close-pane','--pane',"$right")
    $null = Wait-Until 'right SSH pane removed' {
        !((Control @('list')).sessions | Where-Object id -eq $right)
    }
    Wait-Focus $tab
    Send-NavigationButton Back
    Wait-Focus $ssh
    Send-NavigationButton Forward
    if ((Shell-Witness $tab 'tab' 'retraced') -ne $tabProcess) { throw 'Forward replaced the PowerShell process' }
} finally {
    Close-FixtureApp $app
}
