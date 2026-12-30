[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'

function Search-Command($Field, [string]$Query, [string]$Expected) {
    $Field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
    return Wait-Until "command result $Expected" {
        Find-Element $Expected ([System.Windows.Automation.ControlType]::Button)
    }
}

function Get-CommandPageEnd([int]$First) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $text = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Text)
    $range = '^' + $First + [char]0x2013 + '(\d+) of \d+$'
    foreach ($label in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $text)) {
        if ($label.Current.Name -match $range) { return [int]$Matches[1] }
    }
}

function Wait-Availability([System.Windows.Automation.ToggleState]$Expected) {
    return Wait-Until "available-actions filter is $Expected" {
        $check = Find-Element 'Available actions only' ([System.Windows.Automation.ControlType]::CheckBox)
        if ($check) {
            $toggle = $check.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
            if ($toggle.Current.ToggleState -eq $Expected) { $toggle }
        }
    }
}

function Wait-PowerShellTerminal([uint64]$Pane) {
    $null = Wait-Until "PowerShell terminal document for pane $Pane" {
        $doc = Find-Element ('Terminal ' + [char]0xb7 + ' Palette PowerShell') ([System.Windows.Automation.ControlType]::Document)
        $doc -and $doc.Current.AutomationId -ceq "w11term-pane-$Pane"
    }
}

function Cancel-TabRename([uint64]$Pane) {
    $null = Wait-Until 'tab name dialog' { Find-Element 'Tab name' }
    Invoke-Button (Wait-Until 'cancel rename' { Find-Element 'Cancel' ([System.Windows.Automation.ControlType]::Button) })
    $null = Wait-Until 'tab name dialog to close' { !(Find-Element 'Tab name') }
    # The edit disappears before the dialog finishes returning input to the terminal.
    Wait-PowerShellTerminal $Pane
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready')
    $field = Open-Palette 'Move pane to existing tab'
    if (Find-Element 'Recent actions') { throw 'A new window should have no recent palette actions' }
    $firstPageEnd = Wait-Until 'initial command page' { Get-CommandPageEnd 1 }
    Press-Key 0x22 # Page Down
    $null = Wait-Until 'Page Down advances by the visible page size' {
        Get-CommandPageEnd ($firstPageEnd + 1)
    }
    Press-Key 0x21 # Page Up
    $null = Wait-Until 'Page Up returns to the original page' { (Get-CommandPageEnd 1) -eq $firstPageEnd }
    $field = Wait-PickerEditor 'Search commands' 'paging through search results'
    $moveAction = 'Move pane to existing tab' + [char]0x2026
    $disabled = Search-Command $field 'move existing' $moveAction
    if ($disabled.Current.IsEnabled) { throw 'Move needs a second terminal tab' }
    Press-Key 0x70 # F1 while the palette is open
    $null = Wait-Until 'command search syntax and the current result remain visible together' {
        (Find-Element 'rnmtb matches Rename tab by letters in order.' -Visible) -and
            (Find-Element $moveAction ([System.Windows.Automation.ControlType]::Button) -Visible)
    }
    $hideHelp = Wait-Until 'the search syntax close button is available' {
        Find-Element 'Hide command search syntax' ([System.Windows.Automation.ControlType]::Button)
    }
    Invoke-Button $hideHelp
    $field = Wait-PickerEditor 'Search commands' 'closing command search syntax'
    $null = Wait-Until 'closing search syntax removes the guide' { !(Find-Element 'Command search syntax' ([System.Windows.Automation.ControlType]::Text)) }
    if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne 'move existing') {
        throw 'The command search guide changed the current query'
    }
    Press-Key 13
    if (!(Find-Element 'Search commands')) { throw 'Enter executed a disabled command' }
    $moveQuery = '^move\ pane\ to\ existing\ tab'
    $null = Search-Command $field $moveQuery $moveAction
    $null = Wait-Availability Off
    Press-Key 0x75 # F6
    $null = Wait-Availability On
    $null = Wait-Until 'the scope hides the unavailable exact match' {
        (Find-Element 'No available commands match') -and !(Find-Element $moveAction)
    }
    $field = Wait-PickerEditor 'Search commands' 'changing the availability filter'
    if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $moveQuery) {
        throw 'The availability filter changed the command query'
    }
    if (!(Search-Command $field "^sett 'settings'" 'Settings').Current.IsEnabled) {
        throw 'The availability filter removed an enabled command'
    }
    Press-Key 0x1b
    $null = Wait-Until 'filtered palette to close' { !(Find-Element 'Search commands') }
    Wait-Focus $remote
    $field = Open-Palette $moveAction
    (Wait-Availability On).Toggle()
    $null = Wait-Availability Off
    $field = Wait-PickerEditor 'Search commands' 'clearing the availability filter'
    $disabled = Search-Command $field $moveQuery $moveAction
    if ($disabled.Current.IsEnabled) { throw 'Clearing the filter must restore the disabled command' }
    # These are addressed to the fixture HWND. They must never reach the SSH channel.
    Post-Key 0x102 ([uint32][char]'z')
    Press-Key 0x28
    Press-Key 0x1b
    $null = Wait-Until 'palette to close' { !(Find-Element 'Search commands') }
    Wait-Focus $remote
    foreach ($c in 'af'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','af')

    # Use the caret entry, then invoke a profile result as a mouse or assistive client would.
    Invoke-Button (Get-NativeMenuAction 'Tab menu' ('Command palette' + [char]0x2026 + '    F7') -VisibleItem)
    $field = Wait-PickerEditor 'Search commands' 'the tab menu command palette action'
    $powerShellAction = 'New tab with Palette PowerShell ' + [char]0xb7 + ' Local'
    $null = Search-Command $field 'new palette powershell' $powerShellAction
    Invoke-PaletteResult $powerShellAction
    $local = Wait-Until 'new PowerShell pane' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    Wait-PowerShellTerminal $local
    foreach ($c in "'palette-local-' + (40+2)".ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    Press-Key 13
    try {
        $null = Control @('wait-for-text','--pane',"$local",'--timeout','10','palette-local-42')
    } catch {
        throw "$_ PowerShell screen: $((Control @('get-text','--pane',"$local")).text)"
    }

    $button = [System.Windows.Automation.ControlType]::Button
    $inspectorOff = 'Terminal inspector: Off'
    $inspectorOn = 'Terminal inspector: On'
    $field = Open-Palette $inspectorOff
    $null = Search-Command $field '^terminal\ inspector' $inspectorOff
    Invoke-Button (Wait-Until 'pin the selected inspector toggle' {
        Find-Element 'Pin selected action' $button
    })
    $null = Wait-PickerEditor 'Search commands' 'pinning the inspector toggle'
    $null = Wait-Until 'the inspector is pinned while off' {
        Find-Element 'Unpin selected action' $button
    }
    Invoke-PaletteResult $inspectorOff
    $null = Wait-Until 'the inspector opens' { Find-Element 'Close terminal inspector' $button }

    $field = Open-Palette 'Pinned terminal inspector after turning it on'
    $null = Wait-Until 'the pinned action now shows the running inspector' {
        (Find-Element 'Pinned actions') -and (Find-Element $inspectorOn $button) -and
            (Find-Element 'Unpin selected action' $button) -and !(Find-Element $inspectorOff $button)
    }
    Invoke-PaletteResult $inspectorOn -Enter
    $null = Wait-Until 'rerunning the pin closes the inspector' { !(Find-Element 'Close terminal inspector') }

    $field = Open-Palette 'Pinned terminal inspector after turning it off'
    $unpin = Wait-Until 'the original name returns and the same action can be unpinned' {
        if ((Find-Element 'Pinned actions') -and (Find-Element $inspectorOff $button)) {
            Find-Element 'Unpin selected action' $button
        }
    }
    Invoke-Button $unpin
    $null = Wait-PickerEditor 'Search commands' 'unpinning the inspector toggle'
    $null = Wait-Until 'the temporary inspector pin is gone' { !(Find-Element 'Pinned actions') }
    Press-Key 0x1b
    $null = Wait-Until 'the palette closes before testing tab rename' { !(Find-Element 'Search commands') }
    Wait-PowerShellTerminal $local

    $field = Open-Palette 'Rename tab'
    $renameAction = 'Rename tab' + [char]0x2026
    $rename = Search-Command $field 'rnmtb' $renameAction
    $labelId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'palette-matched-label')
    $null = Wait-Until 'fuzzy result has a styled native label' {
        $rename.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $labelId)
    }
    Invoke-Button (Wait-Until 'pin the selected action' {
        Find-Element 'Pin selected action' ([System.Windows.Automation.ControlType]::Button)
    })
    $null = Wait-PickerEditor 'Search commands' 'pinning the action'
    $null = Wait-Until 'selected result becomes pinned' { Find-Element 'Unpin selected action' }
    Press-Key 13
    Cancel-TabRename $local

    $field = Open-Palette 'Pinned actions'
    $null = Wait-Until 'unfiltered palette shows the pin and the remaining recent invocation' {
        (Find-Element 'Pinned actions') -and (Find-Element 'Recent actions') -and (Find-Element 'Other actions') -and
            (Find-Element $renameAction) -and (Find-Element $powerShellAction)
    }
    $null = Search-Command $field 'is:recent !is:pinned powershell' $powerShellAction
    $null = Wait-Until 'recent search excludes the pinned action' {
        !(Find-Element $renameAction) -and !(Find-Element 'Recent actions')
    }
    $null = Search-Command $field 'is:pinned is:recent is:available rnmtb' $renameAction
    $null = Wait-Until 'search can find a recently used pin' { Find-Element 'Unpin selected action' }
    Press-Key 13
    Cancel-TabRename $local

    $field = Open-Palette 'Settings'
    $null = Search-Command $field "^sett 'settings' !keyboard" 'Settings'
    $null = Wait-Until 'typing removes the recent section' { !(Find-Element 'Recent actions') }
    Press-Key 13
    $null = Wait-Until 'settings utility tab' { Find-Element 'Keyboard' }
    $field = Open-Palette 'Copy selection'
    $disabled = Search-Command $field 'is:unavailable ^copy\ selection$' 'Copy selection    Ctrl+Shift+C'
    if ($disabled.Current.IsEnabled) { throw 'Settings has no terminal selection' }
    $null = Wait-Until 'fixed copy shortcut has no pencil' { !(Find-Element 'Edit shortcut') }
    Press-Key 0x73 # F4 cannot edit a fixed command.
    $field = Wait-PickerEditor 'Search commands' 'attempting to edit a fixed key'
    $oneLine = Search-Command $field 'is:unassigned ^copy\ selection\ as\ one\ line$' 'Copy selection as one line'
    if ($oneLine.Current.IsEnabled) { throw 'One-line copy requires a selection' }
    Invoke-Button (Wait-Until 'edit disabled action without running it' { Find-Element 'Edit shortcut' })
    $null = Wait-Until 'one-line copy editor' { Find-Element 'Shortcut for Copy selection as one line' }
    Invoke-Button (Wait-Until 'cancel without assigning a key' { Find-Element 'Cancel' })
    $field = Wait-PickerEditor 'Search commands' 'canceling a palette shortcut'
    if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne 'is:unassigned ^copy\ selection\ as\ one\ line$') {
        throw 'Cancel lost the disabled action search'
    }
    $null = Wait-Until 'cancel restores the same disabled command' {
        (Find-Element 'Copy selection as one line') -and (Find-Element 'Edit shortcut')
    }
    $tab = Search-Command $field "is:customized ^select 'tab' F8$ | F10$ !paste" 'Select tab 1    F8'
    $shortcutId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'palette-matched-shortcut')
    $null = Wait-Until 'shortcut query highlights the native chord label' {
        $tab.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $shortcutId)
    }
    Press-Key 13
    Wait-Focus $remote
    $null = Wait-Until 'keyboard routing returns to the SSH pane' {
        $name = 'Terminal ' + [char]0xb7 + ' palette-ssh'
        $doc = Find-Element $name ([System.Windows.Automation.ControlType]::Document)
        $doc -and $doc.Current.AutomationId -ceq "w11term-pane-$remote" -and !(Find-Element 'Search commands')
    }
    foreach ($c in 'ter'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','after')

    $field = Open-Palette 'Edit the pinned tab action'
    $beforeEdit = 'is:unassigned rnmtb'
    $null = Search-Command $field $beforeEdit $renameAction
    $null = Wait-Until 'only filtered actions remain' { !(Find-Element 'Pinned actions') }
    $null = Wait-Until 'pinned action can be remapped' {
        (Find-Element $renameAction) -and (Find-Element 'Edit shortcut')
    }
    Press-Key 0x73 # F4 opens the editor, not the rename dialog.
    $shortcut = Wait-Until 'rename shortcut editor' { Find-Element ("Shortcut for " + $renameAction) }
    if ((Find-Element 'Tab name') -or (Find-Element 'Search commands')) { throw 'Editing ran the command or kept the palette open' }
    $shortcut.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('F13')
    Invoke-Button (Wait-Until 'save palette binding' {
        $save = Find-Element 'Save shortcut'
        if ($save -and $save.Current.IsEnabled) { $save }
    })
    $field = Wait-PickerEditor 'Search commands' 'saving a shortcut from SSH'
    if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $beforeEdit) {
        throw 'Changing the binding also changed the search'
    }
    $renameAction += '    F13'
    $null = Wait-Until 'the pinned shortcut updated and stayed selected outside the search' {
        (Find-Element $renameAction) -and (Find-Element 'Unpin selected action') -and
            (Find-Element 'The edited shortcut is outside this search. Change the search to hide it.')
    }
    Wait-Focus $remote
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('is:unassigned ^rename\ tab')
    $null = Wait-Until 'renamed binding left the unassigned results' {
        (Find-Element 'No matching commands') -and !(Find-Element $renameAction)
    }
    $null = Search-Command $field 'is:assigned is:customized rnmtb F13$' $renameAction
    $null = Wait-Until 'customized result highlights the matching shortcut' {
        $found = Find-Element $renameAction ([System.Windows.Automation.ControlType]::Button)
        if ($found) { $found.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $shortcutId) }
    }
    $null = Search-Command $field '^terminal\ inspector' $inspectorOff
    Invoke-Button (Wait-Until 'add another pin' { Find-Element 'Pin selected action' $button })
    $field = Wait-PickerEditor 'Search commands' 'pinning the second action'
    $null = Wait-Until 'a ranked search cannot reorder the pinned section' {
        (Find-Element 'Unpin selected action') -and !(Find-Element 'Move pin up')
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('')
    $move = Wait-Until 'first pin can move down but not up' {
        $up = Find-Element 'Move pin up' $button
        $down = Find-Element 'Move pin down' $button
        if ($up -and $down -and !$up.Current.IsEnabled -and $down.Current.IsEnabled) { $down }
    }
    Invoke-Button $move
    $field = Wait-PickerEditor 'Search commands' 'moving the selected pin down'
    $null = Wait-Until 'the same pin is selected at the end of the section' {
        $up = Find-Element 'Move pin up' $button
        $down = Find-Element 'Move pin down' $button
        $first = Find-Element $inspectorOff $button
        $last = Find-Element $renameAction $button
        $up -and $down -and $up.Current.IsEnabled -and !$down.Current.IsEnabled -and
            $first -and $last -and $first.Current.BoundingRectangle.Top -lt $last.Current.BoundingRectangle.Top
    }
    Press-Key 0x1b
    $null = Wait-Until 'close palette after rebinding' { !(Find-Element 'Search commands') }

    $null = $app.CloseMainWindow()
    if (!$app.WaitForExit(5000)) { throw 'Palette fixture did not close for restart' }
    $app.Dispose()
    $app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', '"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'restart-gui.log')
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe after restart' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $restarted = ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id
    $null = Control @('wait-for-text','--pane',"$restarted",'--timeout','15','PS ')
    Wait-PowerShellTerminal $restarted
    $field = Open-Palette 'Pinned actions after restart'
    $null = Wait-Until 'the reordered pins survive restart' {
        $first = Find-Element $inspectorOff $button
        $last = Find-Element $renameAction $button
        (Find-Element 'Pinned actions') -and (Find-Element 'Unpin selected action') -and
            $first -and $last -and $first.Current.BoundingRectangle.Top -lt $last.Current.BoundingRectangle.Top
    }
    Invoke-Button (Wait-Until 'remove the first pin in its new position' { Find-Element 'Unpin selected action' $button })
    $field = Wait-PickerEditor 'Search commands' 'removing the reordered inspector pin'
    # Unpinning follows the inspector to its ordinary results page.
    $null = Wait-Until 'selection follows the inspector out of the pinned section' {
        (Find-Element $inspectorOff $button) -and (Find-Element 'Pin selected action' $button)
    }
    Press-Key 0x1b
    Wait-PowerShellTerminal $restarted
    $field = Open-Palette 'Check the remaining pin'
    $null = Wait-Until 'the remaining pin has no reorder controls' {
        (Find-Element 'Pinned actions') -and (Find-Element 'Unpin selected action' $button) -and
            !(Find-Element 'Move pin up') -and !(Find-Element 'Move pin down') -and (Find-Element $renameAction $button)
    }
    $null = Search-Command $field 'is:pinned !is:recent is:customized F13$' $renameAction
    $null = Wait-Until 'pin persists but recency does not' { !(Find-Element 'Pinned actions') }
    Press-Key 0x73
    $null = Wait-Until 'temporary shortcut settings tab' {
        (Find-Element 'Settings' ([System.Windows.Automation.ControlType]::TabItem)) -and (Find-Element 'Back to commands')
    }
    Invoke-Button (Find-Element 'Back to commands' $button)
    $field = Wait-PickerEditor 'Search commands' 'leaving a temporary Settings tab'
    $null = Wait-Until 'temporary Settings closed and the pin is still selected' {
        !(Find-Element 'Settings' ([System.Windows.Automation.ControlType]::TabItem)) -and (Find-Element 'Unpin selected action')
    }
    Wait-Focus $restarted
    Invoke-Button (Find-Element 'Unpin selected action' ([System.Windows.Automation.ControlType]::Button))
    $null = Wait-PickerEditor 'Search commands' 'unpinning the action'
    $null = Wait-Until 'the unpinned action leaves the filtered results' {
        (Find-Element 'No matching commands') -and !(Find-Element $renameAction) -and (Find-Element 'Search commands')
    }
    Press-Key 0x1b
    Wait-PowerShellTerminal $restarted
    Press-Key 0x7c # F13, restored on restart.
    Cancel-TabRename $restarted
} catch {
    throw ($_.Exception.Message + [Environment]::NewLine + $_.ScriptStackTrace)
} finally {
    Close-FixtureApp $app
}
