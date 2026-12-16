[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_EXPORT_SMOKE_DIR = Join-Path $State 'exports'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_EXPORT_SMOKE_DIR)
$profiles = Join-Path $State 'profiles.json'
$dot = ' ' + [char]0xb7 + ' '
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit

function Catalog {
    # Read after the app acknowledges saves so this handle cannot block replacement.
    $share = [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
    $stream = [IO.File]::Open($profiles, [IO.FileMode]::Open, [IO.FileAccess]::Read, $share)
    $reader = [IO.StreamReader]::new($stream)
    try { $reader.ReadToEnd() | ConvertFrom-Json } finally { $reader.Dispose() }
}
function Click([string]$Name) {
    $action = Wait-Until "enabled '$Name'" {
        $entry = Find-Element $Name $button
        $provider = $null
        if ($entry -and $entry.Current.IsEnabled -and $entry.TryGetCurrentPattern(
                [System.Windows.Automation.InvokePattern]::Pattern, [ref]$provider)) { $provider }
    }
    $action.Invoke()
}
function Name-Group([string]$Name) {
    $value = Wait-Until 'group name editor' {
        $field = Find-Element 'SSH group name' $edit
        $provider = $null
        if ($field -and $field.TryGetCurrentPattern(
                [System.Windows.Automation.ValuePattern]::Pattern, [ref]$provider)) { $provider }
    }
    $value.SetValue($Name)
}
function Filter-Roster([string]$Query) {
    $value = Wait-Until 'host filter editor' {
        $field = Find-Element 'Host filter' $edit
        $provider = $null
        if ($field -and $field.TryGetCurrentPattern(
                [System.Windows.Automation.ValuePattern]::Pattern, [ref]$provider)) { $provider }
    }
    $value.SetValue($Query)
}
function Filter-GroupProfiles([string]$Query) {
    $field = Wait-Until 'saved group profile search' { Find-Element 'Find group profiles' $edit }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
}
function Roster-Choice([string]$Name, [switch]$Choose, [string]$ControlName = 'Sort SSH roster') {
    $comboType = [System.Windows.Automation.ControlType]::ComboBox
    $listItem = [System.Windows.Automation.ControlType]::ListItem
    $expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
    $selection = [System.Windows.Automation.SelectionPattern]::Pattern
    if ($Choose) {
        $option = Wait-Until "the '$Name' option for $ControlName" {
            $combo = Find-Element $ControlName $comboType
            if (!$combo) { return }
            $popup = $combo.GetCurrentPattern($expand)
            if ($popup.Current.ExpandCollapseState -eq 'Collapsed') { $popup.Expand() }
            $choice = Find-Element $Name $listItem
            if ($choice -and !$choice.Current.IsOffscreen) { $choice }
        }
        $option.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    }
    $combo = Wait-Until "$ControlName is '$Name'" {
        $item = Find-Element $ControlName $comboType
        if (!$item) { return }
        $items = $item.GetCurrentPattern($selection).Current.GetSelection()
        if ($items.Count -eq 1 -and $items[0].Current.Name -ceq $Name) { $item }
    }
    $popup = $combo.GetCurrentPattern($expand)
    if ($popup.Current.ExpandCollapseState -eq 'Expanded') { $popup.Collapse() }
}
function Launch-Window {
    $launchArgs = @('--profiles',('"' + $profiles + '"'),'--demo','--cols','95','--rows','32')
    $script:app = Start-Process -FilePath $Gui -ArgumentList $launchArgs -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    $script:window = Wait-InputWindow
    $menu = Wait-Until 'tab menu button' { Find-Element 'Tab menu' $button }
    $menu.SetFocus()
}
function Open-GroupPage {
    Click 'Tab menu'
    Expand-TabCategory 'SSH & profiles'
    Invoke-Button (Wait-Until 'SSH host group menu item' {
        Find-Element 'SSH host group' ([System.Windows.Automation.ControlType]::MenuItem)
    })
}
function Open-FleetPalette {
    $command = "Open SSH group${dot}Fleet"
    $field = Open-Palette $command
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('FLEET')
    $null = Wait-Until 'saved group found in the palette' { Find-Element $command $button }
}
function Dismiss-PaletteError([string]$Message, [int]$Count = 1) {
    Click ($Message + '  ' + [char]0xb7 + '  Dismiss')
    if (@((Control @('list')).sessions).Count -ne $Count -or (Find-Element 'Group command' $edit)) {
        throw 'A failed palette launch changed the active surface or opened SSH sessions'
    }
}
function Close-GroupWindow {
    if (!$app) { return }
    Close-FixtureApp $app
    $script:app = $null
}

try {
    Launch-Window
    Open-GroupPage
    $null = Wait-Until 'first group uses the New group button and keeps imports accessible' {
        (Find-Element 'New group' $button -Visible) -and
            (Find-Element 'Saved group actions' $button -Visible) -and
            !(Find-Element 'Open group' $button)
    }
    Click 'New group'
    Name-Group 'Fleet'
    $null = Wait-Until 'the first catalog page is bounded' { Find-Element "0 selected${dot}32 matches${dot}Page 1 of 2" }
    if (Find-Element 'Group member West') { throw 'The full catalog was mounted on the first page' }
    Click 'Check matches'
    $null = Wait-Until 'checking matches reaches the second page' { Find-Element "32 selected${dot}32 matches${dot}Page 1 of 2" }
    Click 'Uncheck matches'
    $null = Wait-Until 'clearing matches reaches the second page' { Find-Element "0 selected${dot}32 matches${dot}Page 1 of 2" }
    Click 'Next profiles'
    if (Find-Element 'Group member Local witness') { throw 'Local shell was offered as a group member' }
    $null = Wait-CheckBox 'Group member West' Off
    Filter-GroupProfiles 'missing fixture host'
    $null = Wait-Until 'an empty search shows its own status' { Find-Element 'No SSH profiles match this search.' }
    Filter-GroupProfiles 'EAST'
    $null = Wait-Until 'search returns East from the earlier page' {
        (Find-Element 'Group member East') -and !(Find-Element 'Group member West')
    }
    Click 'Check matches'
    $null = Wait-CheckBox 'Group member East' On
    $westernPort = (Catalog).profiles.West.port
    Filter-GroupProfiles "TEST 127.0.0.1:$westernPort"
    $null = Wait-Until 'address search finds West alone' {
        (Find-Element 'Group member West') -and !(Find-Element 'Group member East')
    }
    Click 'Check matches'
    $null = Wait-CheckBox 'Group member West' On
    Click 'Uncheck matches'
    $null = Wait-CheckBox 'Group member West' Off
    $null = Wait-Until 'the hidden member remains checked' { Find-Element "1 selected${dot}1 matches${dot}Page 1 of 1" }
    Click 'Check matches'
    $null = Wait-CheckBox 'Group member West' On
    Click 'Move West up'
    $null = Wait-Until 'West moves to the first position above hidden East' {
        $move = Find-Element 'Move West up' $button
        $move -and !$move.Current.IsEnabled -and (Find-Element 'Position 1')
    }
    Click 'Move West down'
    $null = Wait-Until 'West can move back down' { Find-Element 'Position 2' }
    Click 'Move West up'
    $null = Wait-Until 'West returns to the first position' { Find-Element 'Position 1' }
    Click 'Save group'
    $null = Wait-Until 'both members appear in the saved order' { Find-Element 'West, East' }
    if (((Catalog).ssh_host_groups.Fleet -join ',') -cne 'West,East') { throw 'Both members were not saved in the reviewed order' }
    if (@((Control @('list')).sessions).Count -ne 1) { throw 'Saving opened terminal sessions' }
    $null = Wait-Until 'the saved group selector and Open group stay on the toolbar' {
        (Find-Element 'Saved SSH groups' ([System.Windows.Automation.ControlType]::ComboBox) -Visible) -and
            (Find-Element 'Open group' $button -Visible) -and (Find-Element 'Saved group actions' $button -Visible)
    }
    Invoke-NativeMenuAction 'Saved group actions' 'New group'
    $null = Wait-Until 'another group can be created without replacing the saved group' {
        $name = Find-Element 'SSH group name' $edit
        $name -and $name.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq ''
    }
    Click 'Cancel'
    $null = Wait-Until 'cancelling returns to the existing group' { Find-Element 'West, East' }
    $original = [IO.File]::ReadAllBytes($profiles)
    $catalog = Catalog
    $hostList = "test@127.0.0.1:$($catalog.profiles.West.port)`ntest@127.0.0.1:$($catalog.profiles.East.port)`n"
    $hostFile = Join-Path $env:W11TERM_EXPORT_SMOKE_DIR 'ssh-hosts.txt'
    Invoke-NativeMenuAction 'Saved group actions' ('Export saved group hosts' + [char]0x2026)
    $null = Wait-Until 'saved host list preview' { Find-Element 'SSH host list preview' }
    Click ('Save host list' + [char]0x2026)
    $dialog = Wait-Until 'saved-group host list save dialog' { Find-OwnedDialog 'Save SSH host list' }
    $changed = Catalog
    $changed.profiles.West.port = 1
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Set-ExportFixtureName $dialog 'ssh-hosts.txt'
    $null = Wait-Until 'save the reviewed addresses' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'export keeps the reviewed saved order through a catalog edit' {
        [IO.File]::Exists($hostFile) -and [IO.File]::ReadAllText($hostFile, [Text.UTF8Encoding]::new($false, $true)) -ceq $hostList
    }
    [IO.File]::WriteAllBytes($profiles, $original)
    Click 'Back to SSH group'
    $null = Wait-Until 'the saved group toolbar is visible again' { Find-Element 'West, East' }
    if (@((Control @('list')).sessions).Count -ne 1) { throw 'Exporting the saved group opened SSH sessions' }
    $changed = Catalog
    $changed.profiles.PSObject.Properties.Remove('West')
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Click 'Open group'
    $null = Wait-Until 'the missing profile is reported' {
        Find-Element 'SSH profile West is unavailable for groups'
    }
    if (@((Control @('list')).sessions).Count -ne 1) { throw 'A group with a missing member opened a partial set of sessions' }
    [IO.File]::WriteAllBytes($profiles, $original)
    Close-GroupWindow

    Launch-Window
    Open-FleetPalette
    $changed = Catalog
    $changed.ssh_host_groups.Fleet = @('East')
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Click "Open SSH group${dot}Fleet"
    Dismiss-PaletteError 'The SSH group changed on disk. Select it again.'
    [IO.File]::WriteAllBytes($profiles, $original)
    Open-FleetPalette
    $changed = Catalog
    $changed.profiles.PSObject.Properties.Remove('West')
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Click "Open SSH group${dot}Fleet"
    Dismiss-PaletteError 'SSH profile West is unavailable for groups'
    [IO.File]::WriteAllBytes($profiles, $original)
    Open-FleetPalette
    Click "Open SSH group${dot}Fleet"
    $null = Wait-Until 'the saved group opened in the group tab' { Find-Element 'Opened 2 SSH panes for Fleet' }
    $sessions = Wait-Until 'two group sessions in separate tabs' {
        $current = @((Control @('list')).sessions)
        if ($current.Count -eq 3 -and @($current.tab_id | Sort-Object -Unique).Count -eq 3) { ,$current }
    }
    $tabItem = [System.Windows.Automation.ControlType]::TabItem
    $null = Wait-Until 'reopened sessions follow the saved tab order' {
        $left = Find-Element 'West' $tabItem
        $right = Find-Element 'East' $tabItem
        $left -and $right -and $left.Current.BoundingRectangle.X -lt $right.Current.BoundingRectangle.X
    }
    foreach ($name in 'East','West') {
        $pane = ($sessions | Where-Object label -ceq $name).id
        if (!$pane) { throw "Missing group pane $name" }
        $port = (Catalog).profiles.$name.port
        $null = Wait-CheckBox "$name${dot}test@127.0.0.1:${port}${dot}Pane $pane" On
        $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','ready')
    }

    $saveDefaults = 'Save roster defaults'
    $hideOutput = 'Hide last command output'
    $allReady = 'Require all recipients ready'
    $scope = 'Group panes'
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $originalBounds = $root.Current.BoundingRectangle
    $resize = $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern)
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $resize.Resize([Math]::Round(640 * $scale), $originalBounds.Height)
    $null = Wait-Until 'named roster scope fits on the compact roster toolbar' {
        $scopeButton = Find-Element $scope $button -Visible
        $selectButton = Find-Element 'Deselect shown' $button -Visible
        $displayButton = Find-Element 'Roster display' $button -Visible
        if (!$scopeButton -or !$selectButton -or !$displayButton) { return }
        $bounds = $root.Current.BoundingRectangle
        $current = $scopeButton.Current.BoundingRectangle
        $select = $selectButton.Current.BoundingRectangle
        $display = $displayButton.Current.BoundingRectangle
        $bounds.Width -lt $originalBounds.Width -and
            $current.Top -lt $select.Bottom -and $current.Bottom -gt $select.Top -and
            $select.Right -le $current.Left -and $current.Right -le $display.Left
    }
    $resize.Resize($originalBounds.Width, $originalBounds.Height)
    Roster-Choice 'Tab order'
    Roster-Choice 'Host label' -Choose
    Set-NativeExpansion 'Dispatch settings' $true
    Roster-Choice 'Unlimited' -ControlName 'Parallel SSH commands'
    Roster-Choice '2 at a time' -ControlName 'Parallel SSH commands' -Choose
    Roster-Choice 'No delay' -ControlName 'Time between sends'
    Roster-Choice '2 seconds' -ControlName 'Time between sends' -Choose
    Roster-Choice 'Never' -ControlName 'Expire unsent commands'
    Roster-Choice '15 seconds' -ControlName 'Expire unsent commands' -Choose
    (Wait-CheckBox 'Stop queue on failure' Off).Toggle()
    $null = Wait-CheckBox 'Stop queue on failure' On
    (Wait-CheckBox $allReady Off).Toggle()
    $null = Wait-CheckBox $allReady On
    Set-NativeExpansion 'Dispatch settings' $false
    Invoke-NativeMenuAction 'Roster display' 'Show last command output'
    Invoke-NativeMenuAction $scope $saveDefaults
    $null = Wait-Until 'the defaults are saved for Fleet' {
        if (!(Find-Element 'Saved roster defaults')) { return }
        $savedDefaults = (Catalog).ssh_host_group_defaults.Fleet
        $savedDefaults.order -ceq 'label' -and $savedDefaults.command_limit -ceq 'two' -and
            $savedDefaults.command_interval -ceq '2s' -and $savedDefaults.command_queue_expiry -ceq '15s' -and
            $savedDefaults.show_last_output -and $savedDefaults.require_all_ready -and
            $savedDefaults.stop_command_queue_on_failure
    }
    Invoke-NativeMenuAction 'Roster display' $hideOutput
    Set-NativeExpansion 'Dispatch settings' $true
    Roster-Choice '10 seconds' -ControlName 'Time between sends' -Choose
    Close-GroupWindow
    Launch-Window
    Open-FleetPalette
    Click "Open SSH group${dot}Fleet"
    $null = Wait-Until 'reopened Fleet with its own roster defaults' { Find-Element 'Opened 2 SSH panes for Fleet' }
    Roster-Choice 'Host label'
    $null = Wait-Until 'the closed dispatch panel shows all saved non-default policies' {
        Find-Element "2 at a time${dot}2s between sends${dot}Expires after 15s${dot}Stop on failure${dot}All recipients must be ready" -Visible
    }
    Set-NativeExpansion 'Dispatch settings' $true
    Roster-Choice '2 at a time' -ControlName 'Parallel SSH commands'
    Roster-Choice '2 seconds' -ControlName 'Time between sends'
    Roster-Choice '15 seconds' -ControlName 'Expire unsent commands'
    $null = Wait-CheckBox 'Stop queue on failure' On
    $null = Wait-CheckBox $allReady On
    Set-NativeExpansion 'Dispatch settings' $false
    $null = Get-NativeMenuAction 'Roster display' $hideOutput
    Close-NativeMenu $hideOutput
    $save = Get-NativeMenuAction $scope $saveDefaults -AllowDisabled
    if ($save.Current.IsEnabled) {
        throw 'The loaded preferences did not match the saved defaults'
    }
    Close-NativeMenu $saveDefaults
    $sessions = Wait-Until 'the restarted window has the group panes' {
        $current = @((Control @('list')).sessions)
        if ($current.Count -eq 3) { ,$current }
    }

    $duplicate = 'Duplicate group' + [char]0x2026
    Invoke-NativeMenuAction 'Saved group actions' $duplicate
    $null = Wait-Until 'the copy review names the source' { Find-Element 'Copy from Fleet' }
    Click 'Cancel'
    $null = Wait-Until 'the copy review closes on cancel' { Find-Element 'Saved group actions' $button }
    if ((Catalog).ssh_host_groups.PSObject.Properties.Name.Count -ne 1) { throw 'Cancel changed the groups' }
    Invoke-NativeMenuAction 'Saved group actions' $duplicate
    $nameField = Wait-Until 'new group name field' { Find-Element 'New SSH group name' $edit }
    $nameField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Fleet')
    Click 'Save copy'
    $null = Wait-Until 'the existing group name is refused' { Find-Element 'An SSH group named Fleet already exists' }
    $nameField = Wait-Until 'the copy name can be corrected' { Find-Element 'New SSH group name' $edit }
    $nameField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Fleet copy')
    Click 'Save copy'
    $null = Wait-Until 'the group copy is saved' {
        if (!(Find-Element 'SSH group copied')) { return }
        $saved = Catalog
        ($saved.ssh_host_groups.'Fleet copy' -join ',') -ceq 'West,East' -and
            $saved.ssh_host_group_defaults.'Fleet copy'.order -ceq 'label' -and
            $saved.ssh_host_group_defaults.'Fleet copy'.show_last_output -and
            $saved.ssh_host_group_defaults.'Fleet copy'.command_limit -ceq 'two' -and
            $saved.ssh_host_group_defaults.'Fleet copy'.command_interval -ceq '2s'
    }
    if (@((Control @('list')).sessions).Count -ne $sessions.Count) { throw 'Copying the group opened SSH panes' }
    Invoke-NativeMenuAction 'Saved group actions' 'Edit group'
    Click 'Delete group'
    Click 'Confirm delete group'
    $null = Wait-Until 'the copy is deleted and the original remains' {
        (Find-Element 'Open group' $button) -and ((Catalog).ssh_host_groups.Fleet -join ',') -ceq 'West,East' -and
            -not ((Catalog).ssh_host_groups.'Fleet copy')
    }

    $definitionCatalog = Catalog
    $definitionCatalog | Add-Member -NotePropertyName ssh_recipient_sets -NotePropertyValue @{ Fleet = @{ Canary = @('East','West') } }
    [IO.File]::WriteAllText($profiles, ($definitionCatalog | ConvertTo-Json -Depth 30))
    $definitionFile = Join-Path $env:W11TERM_EXPORT_SMOKE_DIR 'ssh-group.json'
    Invoke-NativeMenuAction 'Saved group actions' ('Export group definition' + [char]0x2026)
    $dialog = Wait-Until 'group definition save dialog' { Find-OwnedDialog 'Save SSH group definition' }
    Set-ExportFixtureName $dialog 'ssh-group.json'
    $null = Wait-Until 'save the group definition' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the versioned group definition is exported' { Test-Path -LiteralPath $definitionFile }
    $exported = [IO.File]::ReadAllText($definitionFile) | ConvertFrom-Json
    if ($exported.format -cne 'w11term-ssh-group' -or $exported.version -ne 1 -or
        ($exported.group.members -join ',') -cne 'West,East' -or
        ($exported.group.recipient_sets.Canary -join ',') -cne 'East,West' -or
        !$exported.group.roster_defaults.show_last_output -or
        $exported.group.roster_defaults.command_interval -cne '2s' -or $exported.profiles) {
        throw 'The group file did not preserve its portable definition'
    }

    Invoke-NativeMenuAction 'Saved group actions' ('Import group definition' + [char]0x2026)
    $dialog = Wait-Until 'group definition open dialog' { Find-OwnedDialog 'Open SSH group definition' }
    $null = Wait-Until 'the group definition path is entered' {
        [FixtureDialog]::SetFilename($dialog, $definitionFile, '')
    }
    $null = Wait-Until 'open the definition for review' { [FixtureDialog]::ClickButton($dialog, 1) }
    $westAddr = "West${dot}test@127.0.0.1:$($definitionCatalog.profiles.West.port)"
    $null = Wait-Until 'the import resolves the current local West profile' { Find-Element $westAddr }
    $nameField = Wait-Until 'imported group name field' { Find-Element 'Imported SSH group name' $edit }
    $nameField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Portable Fleet')
    $changed = Catalog
    $changed.profiles.West.port = 1
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Click 'Save imported group'
    $null = Wait-Until 'the changed profile requires another review' {
        Find-Element 'The SSH profiles changed on disk. Review the group definition again.'
    }
    if ((Catalog).ssh_host_groups.'Portable Fleet') { throw 'A stale profile review saved the group' }
    $missing = Catalog
    $missing.profiles.PSObject.Properties.Remove('West')
    [IO.File]::WriteAllText($profiles, ($missing | ConvertTo-Json -Depth 30))
    Click 'Refresh local profiles'
    $null = Wait-Until 'the unavailable profile blocks saving' {
        $save = Find-Element 'Save imported group' $button
        ($save -and !$save.Current.IsEnabled) -and (Find-Element "West${dot}Local SSH profile unavailable")
    }
    $missing.profiles | Add-Member -NotePropertyName 'West Local' -NotePropertyValue $changed.profiles.West
    [IO.File]::WriteAllText($profiles, ($missing | ConvertTo-Json -Depth 30))
    Click 'Choose local profile for West'
    $null = Wait-Until 'profile search is shown' { Find-Element 'Find local SSH profiles' $edit }
    Click 'Back to import review'
    $null = Wait-Until 'going back kept the current mapping' { Find-Element "West${dot}Local SSH profile unavailable" }
    Click 'Choose local profile for West'
    Click 'Next profiles'
    Click 'Use local profile East'
    $null = Wait-Until 'two file entries cannot use the same local profile' {
        $save = Find-Element 'Save imported group' $button
        ($save -and !$save.Current.IsEnabled) -and
            (Find-Element 'Choose a different local profile for each imported member.')
    }
    Click 'Choose local profile for West'
    $search = Wait-Until 'the new picker exposes local profile search' { Find-Element 'Find local SSH profiles' $edit }
    $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('wEsT local 127.0.0.1')
    $null = Wait-Until 'local profile search matches the name and host' {
        (Find-Element 'Use local profile West Local' $button) -and !(Find-Element 'Use local profile East' $button)
    }
    Click 'Use local profile West Local'
    $null = Wait-Until 'the remapped profile and address are shown' {
        Find-Element "West${dot}West Local${dot}test@127.0.0.1:1"
    }
    Click 'Save imported group'
    $null = Wait-Until 'the reviewed group is saved with its settings' {
        if (!(Find-Element 'SSH group imported')) { return }
        $saved = Catalog
        ($saved.ssh_host_groups.'Portable Fleet' -join ',') -ceq 'West Local,East' -and
            ($saved.ssh_recipient_sets.'Portable Fleet'.Canary -join ',') -ceq 'East,West Local' -and
            $saved.ssh_host_group_defaults.'Portable Fleet'.show_last_output -and
            $saved.ssh_host_group_defaults.'Portable Fleet'.command_limit -ceq 'two' -and
            $saved.ssh_host_group_defaults.'Portable Fleet'.command_interval -ceq '2s'
    }
    if (@((Control @('list')).sessions).Count -ne $sessions.Count) { throw 'Importing the definition opened SSH panes' }
    $restored = Catalog
    $restored.profiles.PSObject.Properties.Remove('West Local')
    $restored.profiles | Add-Member -NotePropertyName 'West' -NotePropertyValue $definitionCatalog.profiles.West
    [IO.File]::WriteAllText($profiles, ($restored | ConvertTo-Json -Depth 30))
    Invoke-NativeMenuAction 'Saved group actions' 'Edit group'
    Click 'Delete group'
    Click 'Confirm delete group'
    $null = Wait-Until 'the imported group is removed while the source remains' {
        (Find-Element 'Open group' $button) -and -not ((Catalog).ssh_host_groups.'Portable Fleet')
    }

    Invoke-NativeMenuAction 'Saved group actions' 'Edit group'
    $null = Wait-CheckBox 'Group member East' On
    Filter-GroupProfiles 'west'
    (Wait-CheckBox 'Group member West' On).Toggle()
    $null = Wait-CheckBox 'Group member West' Off
    Name-Group 'East only'
    Open-FleetPalette
    Click "Open SSH group${dot}Fleet"
    Dismiss-PaletteError 'Finish editing the SSH group before opening another group.' 3
    $null = Wait-CheckBox 'Group member West' Off
    Click 'Save group'
    $null = Wait-Until 'group editor closes after rename' { Find-Element 'Open group' $button }
    $groups = (Catalog).ssh_host_groups
    if ($groups.Fleet -or ($groups.'East only' -join ',') -cne 'East') {
        throw 'The renamed group has the wrong saved membership'
    }
    $defaults = (Catalog).ssh_host_group_defaults
    if ($defaults.Fleet -or $defaults.'East only'.order -cne 'label' -or
        $defaults.'East only'.command_interval -cne '2s') {
        throw 'Roster defaults did not follow the group rename'
    }
    Invoke-NativeMenuAction 'Saved group actions' 'Edit group'
    Click 'Delete group'
    Click 'Confirm delete group'
    $null = Wait-Until 'group editor closes after delete' { Find-Element 'New group' $button }
    $saved = Catalog
    if ($saved.ssh_host_groups -or $saved.ssh_host_group_defaults -or !$saved.profiles.East -or !$saved.profiles.West -or $saved.other -ne 17) {
        throw 'The deletion changed unrelated profile data or left the group behind'
    }
    if (@((Control @('list')).sessions).Count -ne 3) { throw 'Editing or deleting the group changed its running sessions' }

    $saveSelection = 'Save selection as group' + [char]0x2026
    $eastPane = ($sessions | Where-Object label -ceq 'East').id
    $westPane = ($sessions | Where-Object label -ceq 'West').id
    $withProfiles = [IO.File]::ReadAllBytes($profiles)
    $changed = Catalog
    $changed.profiles.PSObject.Properties.Remove('East')
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Invoke-NativeMenuAction 'Roster actions' $saveSelection
    $null = Wait-CheckBox 'Group member West' On
    $null = Wait-Until 'a selected pane has lost its saved profile' {
        Find-Element '1 selected pane has no available saved SSH profile.'
    }
    Click 'Cancel'
    $null = Wait-Until 'selection draft canceled' { Find-Element 'Roster actions' $button -Visible }
    if ((Catalog).ssh_host_groups) { throw 'Canceling the selection draft saved a group' }
    [IO.File]::WriteAllBytes($profiles, $withProfiles)
    Filter-Roster 'west'
    $null = Wait-Until 'East is hidden from the selectable roster' {
        (Find-Element "Focus pane $westPane" $button) -and !(Find-Element "Focus pane $eastPane" $button)
    }
    Invoke-NativeMenuAction 'Roster actions' $saveSelection
    $null = Wait-CheckBox 'Group member West' On
    Filter-GroupProfiles 'east'
    $null = Wait-CheckBox 'Group member East' Off
    Name-Group 'Selected West'
    Click 'Save group'
    $null = Wait-Until 'new group saved from the roster' { Find-Element 'SSH group saved' }
    if (((Catalog).ssh_host_groups.'Selected West' -join ',') -cne 'West' -or
        @((Control @('list')).sessions).Count -ne 3) {
        throw 'Saving the visible selection changed the running panes or saved the wrong membership'
    }
    Filter-Roster ''
    foreach ($name in 'East','West') {
        $pane = ($sessions | Where-Object label -ceq $name).id
        $port = (Catalog).profiles.$name.port
        $null = Wait-CheckBox "$name${dot}test@127.0.0.1:${port}${dot}Pane $pane" On
    }
} catch {
    $failure = $_
    $groups = (Catalog).ssh_host_groups | ConvertTo-Json -Depth 4 -Compress
    $messages = if ($app -and !$app.HasExited) {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $filter = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::Text)
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $filter) |
            ForEach-Object { $_.Current.Name }
    }
    throw "$($failure.Exception.Message)`nGroups: $groups`nWindow text: $($messages -join ', ')`n$($failure.ScriptStackTrace)"
} finally {
    Close-GroupWindow
}
