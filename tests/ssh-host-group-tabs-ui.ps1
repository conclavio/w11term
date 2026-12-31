[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_EXPORT_SMOKE_DIR = Join-Path $State 'exports'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'host-picker-copy.txt'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_EXPORT_SMOKE_DIR)
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","close_tab":"F6","find_tab":"F10"}}')
$profiles = Join-Path $State 'profiles.json'
$config = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).profiles
$dot = ' ' + [char]0xb7 + ' '
$button = [System.Windows.Automation.ControlType]::Button
$tabItem = [System.Windows.Automation.ControlType]::TabItem
$edit = [System.Windows.Automation.ControlType]::Edit
$comboBox = [System.Windows.Automation.ControlType]::ComboBox
$listItem = [System.Windows.Automation.ControlType]::ListItem
$selectionItem = [System.Windows.Automation.SelectionItemPattern]::Pattern
$groupScope = 'Group panes'
$windowScope = 'All window panes'

function Find-RosterScope {
    foreach ($scope in $groupScope, $windowScope) {
        if (Find-Element $scope $button -Visible) { return $scope }
    }
}
function Invoke-RosterScopeAction([string]$Name) {
    $scope = Wait-Until 'named roster scope button' { Find-RosterScope }
    Invoke-NativeMenuAction $scope $Name
}

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $entry = Find-Element $Name $button
        if ($entry -and $entry.Current.IsEnabled) { $entry }
    })
}
function Field([string]$Name) {
    Wait-Until "editable '$Name'" {
        $entry = Find-Element $Name $edit
        $provider = $null
        if ($entry -and $entry.TryGetCurrentPattern(
                [System.Windows.Automation.ValuePattern]::Pattern, [ref]$provider)) { $provider }
    }
}
function Expect-Field([string]$Name, [string]$Value) {
    $null = Wait-Until "$Name is '$Value'" {
        ((Field $Name).Current.Value -ceq $Value)
    }
}
function Wait-Tab([string]$Name) {
    try {
        $null = Wait-Until "tab '$Name' is selected" {
            $tab = Find-Element $Name $tabItem
            $tab -and $tab.GetCurrentPattern($selectionItem).Current.IsSelected
        }
    } catch {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $scope = [System.Windows.Automation.TreeScope]::Descendants
        $condition = [System.Windows.Automation.AutomationElement]::ControlTypeProperty
        $tabs = $root.FindAll($scope, [System.Windows.Automation.PropertyCondition]::new($condition, $tabItem))
        $texts = $root.FindAll($scope, [System.Windows.Automation.PropertyCondition]::new($condition, [System.Windows.Automation.ControlType]::Text))
        $names = @($tabs | ForEach-Object { $_.Current.Name })
        $status = @($texts | ForEach-Object { $_.Current.Name } | Where-Object { $_ } | Select-Object -Last 15)
        throw "$_ Tabs: $($names -join ' | '). UI text: $($status -join ' | ')"
    }
}
function Select-Tab([string]$Name) {
    $tab = Wait-Until "tab '$Name'" { Find-Element $Name $tabItem }
    $tab.GetCurrentPattern($selectionItem).Select()
    Wait-Tab $Name
}
function Choose-SavedGroup([string]$Name) {
    $combo = Wait-Until 'saved SSH group chooser' { Find-Element 'Saved SSH groups' $comboBox }
    $popup = $combo.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
    $popup.Expand()
    $item = Wait-Until "'$Name' in the group chooser" {
        Find-Element $Name $listItem -Visible
    }
    $item.GetCurrentPattern($selectionItem).Select()
    $null = Wait-Until "'$Name' is selected in the group chooser" {
        $selection = (Find-Element 'Saved SSH groups' $comboBox).GetCurrentPattern(
            [System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
        $selection.Count -eq 1 -and $selection[0].Current.Name -ceq $Name
    }
    if ($popup.Current.ExpandCollapseState -eq 'Expanded') { $popup.Collapse() }
}
function Expect-Choice([string]$FieldName, [string]$Choice) {
    $null = Wait-Until "'$FieldName' selects '$Choice'" {
        $field = Find-Element $FieldName $comboBox
        if ($field) {
            $selection = $field.GetCurrentPattern(
                [System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
            $selection.Count -eq 1 -and $selection[0].Current.Name -ceq $Choice
        }
    }
}
function Choose-Option([string]$FieldName, [string]$Choice) {
    $combo = Wait-Until $FieldName { Find-Element $FieldName $comboBox }
    $selected = $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
    if ($selected.Count -eq 1 -and $selected[0].Current.Name -ceq $Choice) { return }
    $item = Wait-Until "visible option '$Choice'" {
        $field = Find-Element $FieldName $comboBox
        if ($field) {
            $expand = $field.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
            if ($expand.Current.ExpandCollapseState -eq 'Collapsed') { $expand.Expand() }
            Find-Element $Choice $listItem -Visible
        }
    }
    $item.GetCurrentPattern($selectionItem).Select()
    Expect-Choice $FieldName $Choice
    $field = Find-Element $FieldName $comboBox
    if ($field) {
        $expand = $field.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
        if ($expand.Current.ExpandCollapseState -eq 'Expanded') { $expand.Collapse() }
    }
}
function Session([string]$Name) {
    Wait-Until "SSH pane '$Name'" { (Control @('list')).sessions | Where-Object label -ceq $Name }
}
function Target-Label([string]$HostName, [uint64]$Pane) {
    $port = $config.$HostName.port
    "$HostName${dot}test@127.0.0.1:${port}${dot}Pane $Pane"
}
function Submit([string]$Command) {
    (Field 'Group command').SetValue($Command)
    Click 'Send to 1 host'
    $null = Wait-Until "'$Command' was submitted" { Find-Element "Submitted${dot}$Command" }
}
function Open-GroupCommandSearch([string]$Query) {
    # The fixture can exercise the palette through its own UIA providers even
    # when another window owns the desktop foreground.
    Press-Key 0x76
    (Field 'Search commands').SetValue($Query)
}
function Accept-GroupCommandWithEnter([string]$Command) {
    $null = Wait-Until "enabled group command '$Command'" {
        $item = Find-Element $Command $button
        $item -and $item.Current.IsEnabled
    }
    Press-Key 13
    $null = Wait-Until 'Enter closes the command palette' { !(Find-Element 'Search commands' $edit) }
}
function Choose-GroupCommand([string]$Command) {
    Open-GroupCommandSearch $Command
    Invoke-PaletteResult $Command
}
function Select-TabSearchResult([string]$Query, [string]$Title) {
    (Field 'Search tabs').SetValue($Query)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $kind = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    $null = Wait-Until "the tab picker finds '$Title'" {
        foreach ($result in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $kind)) {
            if ($result.Current.Name.StartsWith("$Title    Tab ")) { return $true }
        }
    }
    Press-Key 13
    $null = Wait-Until 'Enter closes tab search' { !(Find-Element 'Search tabs' $edit) }
}

$argsForApp = @('--profiles',('"' + $profiles + '"'),'--demo','--cols','110','--rows','34')
$app = Start-Process -FilePath $Gui -ArgumentList $argsForApp -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $origin = (Wait-Until 'the active Demo pane' {
        (Control @('list')).sessions | Where-Object active | Select-Object -First 1
    }).id
    $groupReview = "Review SSH group${dot}Fleet Lab"
    Open-GroupCommandSearch 'review fleet lab group'
    Accept-GroupCommandWithEnter $groupReview
    $null = Wait-Until 'the keyboard opens the first page of a large review' {
        (Find-Element $groupReview) -and (Find-Element "0 to reuse${dot}30 to open") -and
            (Find-Element "30 matches${dot}Page 1 of 2")
    }
    if (Find-Element 'Include profile North') { throw 'A second-page profile was shown on the first page' }
    Click 'Next profiles'
    $null = Wait-Until 'the last review page is available' { Find-Element "30 matches${dot}Page 2 of 2" }
    $null = Wait-CheckBox 'Include profile North' On
    (Field 'Find launch profiles').SetValue('CATALOG-ONLY.TEST')
    $null = Wait-Until 'a filter resets the page and preserves launch choices' {
        (Find-Element "28 matches${dot}Page 1 of 2") -and (Find-Element "0 to reuse${dot}30 to open")
    }
    Click 'Include only matches'
    $null = Wait-Until 'the scope includes matching hosts on both pages' {
        Find-Element "0 to reuse${dot}28 to open${dot}2 skipped"
    }
    $eastQuery = "EAST 127.0.0.1:$($config.East.port)"
    (Field 'Find launch profiles').SetValue($eastQuery)
    $null = Wait-CheckBox 'Include profile East' Off
    Click 'Include only matches'
    $null = Wait-Until 'only the matching SSH address is offered' {
        Find-Element "0 to reuse${dot}1 to open${dot}29 skipped"
    }
    Click 'Refresh review'
    Expect-Field 'Find launch profiles' $eastQuery
    $null = Wait-CheckBox 'Include profile East' On
    (Field 'Find launch profiles').SetValue('NORTH')
    $null = Wait-CheckBox 'Include profile North' Off
    Click 'Include matches'
    $null = Wait-Until 'adding matches preserves the hidden East choice' {
        Find-Element "0 to reuse${dot}2 to open${dot}28 skipped"
    }
    Click 'Skip matches'
    $null = Wait-CheckBox 'Include profile North' Off
    (Field 'Find launch profiles').SetValue('no matching fixture address')
    $null = Wait-Until 'an empty search keeps the earlier choice' {
        $only = Find-Element 'Include only matches' $button
        ($only -and !$only.Current.IsEnabled) -and
            (Find-Element 'No SSH profiles match this search.') -and
            (Find-Element "0 to reuse${dot}1 to open${dot}29 skipped")
    }
    $hostFile = Join-Path $env:W11TERM_EXPORT_SMOKE_DIR 'ssh-hosts.txt'
    $hostList = "test@127.0.0.1:$($config.East.port)`n"
    Click ('Export included hosts' + [char]0x2026)
    $null = Wait-Until 'launch host list preview' { Find-Element 'SSH host list preview' }
    Click ('Save host list' + [char]0x2026)
    $dialog = Wait-Until 'launch host list save dialog' { Find-OwnedDialog 'Save SSH host list' }
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($hostFile))
    $null = Wait-Until 'save all included hosts even under an empty filter' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'only the selected hidden East address was saved' {
        [IO.File]::Exists($hostFile) -and [IO.File]::ReadAllText($hostFile, [Text.UTF8Encoding]::new($false, $true)) -ceq $hostList
    }
    Click 'Back to launch review'
    Expect-Field 'Find launch profiles' 'no matching fixture address'
    Click ('Save as recipient set' + [char]0x2026)
    $null = Wait-Until 'recipient profile preview' { Find-Element 'Recipient set profiles' }
    (Field 'Launch recipient set name').SetValue('Before connect')
    $beforeSaving = [IO.File]::ReadAllBytes($profiles)
    $changed = [Text.Encoding]::UTF8.GetString($beforeSaving) | ConvertFrom-Json
    $changed.profiles.East.port = 1
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Click 'Save recipient set'
    $null = Wait-Until 'an edited profile blocks saving the reviewed set' {
        Find-Element 'SSH profiles changed. Refresh the review before continuing.'
    }
    if ((Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_recipient_sets) {
        throw 'Saving a stale launch set changed the catalog'
    }
    [IO.File]::WriteAllBytes($profiles, $beforeSaving)
    Click 'Save recipient set'
    $null = Wait-Until 'the launch recipient set is saved' { Find-Element 'Saved recipient set Before connect' }
    Expect-Field 'Find launch profiles' 'no matching fixture address'
    Expect-Choice 'Launch recipient set' 'Before connect'
    $sets = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_recipient_sets
    if (($sets.'Fleet Lab'.'Before connect' -join ',') -cne 'East') {
        throw 'The saved set did not include exactly the hidden East profile'
    }
    if (@((Control @('list')).sessions).Count -ne 1) { throw 'Opening the group review started an SSH session' }
    Click 'Cancel'
    Wait-Focus $origin
    if (Find-Element "SSH group${dot}Fleet Lab" $tabItem) { throw 'Cancelling left a draft group tab' }
    $savedLaunch = "Review SSH recipient set${dot}Fleet Lab${dot}Before connect"
    Open-GroupCommandSearch 'review fleet lab before connect'
    Accept-GroupCommandWithEnter $savedLaunch
    $null = Wait-Until 'the new preset reopens with just East selected' {
        Find-Element "0 to reuse${dot}1 to open${dot}29 skipped"
    }
    Expect-Choice 'Launch recipient set' 'Before connect'
    if (@((Control @('list')).sessions).Count -ne 1) { throw 'Reopening the new recipient set started an SSH session' }
    $updateSet = 'Update recipient set' + [char]0x2026
    Click $updateSet
    Expect-Choice 'Existing recipient set' 'Before connect'
    $null = Wait-Until 'an unchanged recipient set needs no save' {
        $save = Find-Element 'Update recipient set' $button
        ($save -and !$save.Current.IsEnabled) -and
            (Find-Element 'The included profiles already match this set.')
    }
    Click 'Back to launch review'
    (Field 'Find launch profiles').SetValue('NORTH')
    $null = Wait-CheckBox 'Include profile North' Off
    Click 'Include only matches'
    $null = Wait-CheckBox 'Include profile North' On
    Click $updateSet
    Choose-Option 'Existing recipient set' 'Before connect'
    $null = Wait-Until 'the update previews both membership changes' {
        (Find-Element 'Add North') -and (Find-Element 'Remove East')
    }
    $beforeUpdate = [IO.File]::ReadAllBytes($profiles)
    $changed = [Text.Encoding]::UTF8.GetString($beforeUpdate) | ConvertFrom-Json
    $changed.ssh_recipient_sets.'Fleet Lab'.'Before connect' = @('Lab 01')
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Click 'Update recipient set'
    $null = Wait-Until 'a concurrent update cannot be replaced by the stale preview' {
        Find-Element 'This name is already in use or the recipient set changed. Reopen recipient sets.'
    }
    $sets = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_recipient_sets
    if (($sets.'Fleet Lab'.'Before connect' -join ',') -cne 'Lab 01') { throw 'A stale update replaced the recipient set' }
    [IO.File]::WriteAllBytes($profiles, $beforeUpdate)
    Click 'Update recipient set'
    $null = Wait-Until 'the reviewed change is saved' { Find-Element 'Updated recipient set Before connect' }
    Expect-Choice 'Launch recipient set' 'Before connect'
    Expect-Field 'Find launch profiles' 'NORTH'
    $sets = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_recipient_sets
    if (($sets.'Fleet Lab'.'Before connect' -join ',') -cne 'North' -or @((Control @('list')).sessions).Count -ne 1) {
        throw 'Updating the preset saved the wrong hosts or opened an SSH session'
    }
    $manageSets = 'Manage sets' + [char]0x2026
    Click $manageSets
    Expect-Choice 'Existing recipient set' 'Before connect'
    (Field 'New recipient set name').SetValue('North pilot')
    Click 'Rename recipient set'
    $null = Wait-Until 'the reviewed set is renamed' { Find-Element 'Renamed recipient set Before connect to North pilot' }
    Expect-Choice 'Launch recipient set' 'North pilot'
    Expect-Field 'Find launch profiles' 'NORTH'
    $null = Wait-CheckBox 'Include profile North' On
    $sets = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_recipient_sets
    if ($sets.'Fleet Lab'.'Before connect' -or ($sets.'Fleet Lab'.'North pilot' -join ',') -cne 'North') {
        throw 'Renaming the recipient set altered its members or left the old name'
    }
    Click 'Cancel'
    Wait-Focus $origin
    Open-GroupCommandSearch 'review fleet lab north pilot'
    Accept-GroupCommandWithEnter "Review SSH recipient set${dot}Fleet Lab${dot}North pilot"
    Expect-Choice 'Launch recipient set' 'North pilot'
    (Field 'Find launch profiles').SetValue('NORTH')
    $null = Wait-CheckBox 'Include profile North' On
    Click $manageSets
    Click 'Delete recipient set'
    $sets = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_recipient_sets
    if (!$sets.'Fleet Lab'.'North pilot') { throw 'The set was deleted before confirmation' }
    Click 'Confirm delete recipient set'
    $null = Wait-Until 'the selected set is deleted' { Find-Element 'Deleted recipient set North pilot' }
    $null = Wait-CheckBox 'Include profile North' On
    $sets = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_recipient_sets
    if ($sets.'Fleet Lab'.'North pilot' -or @((Control @('list')).sessions).Count -ne 1) {
        throw 'Deleting the preset left the saved name or opened an SSH session'
    }
    Click 'Cancel'
    Wait-Focus $origin

    $eastTab = "SSH group${dot}Fleet East"
    $westTab = "SSH group${dot}Fleet West"
    Choose-GroupCommand "Open SSH group${dot}Fleet East"
    Wait-Tab $eastTab
    $east = (Session 'East').id
    $eastName = Target-Label 'East' $east
    $null = Wait-CheckBox $eastName On
    $null = Wait-Until 'East is ready' { Find-Element "Pane $east${dot}Connected${dot}Ready" }
    Submit 'east-probe'
    $null = Wait-Until 'East command stays running across the tab switch' { Find-Element "$eastName${dot}Running" }
    (Field 'Group command').SetValue('east-only draft')
    (Field 'Host filter').SetValue('east')
    Expect-Field 'Group command' 'east-only draft'
    Expect-Field 'Host filter' 'east'

    Choose-SavedGroup 'Fleet West'
    Invoke-NativeMenuAction 'Saved group actions' 'Open in new tab'
    Wait-Tab $westTab
    $west = (Session 'West').id
    $westName = Target-Label 'West' $west
    $null = Wait-CheckBox $westName On
    if (Find-Element "Focus pane $east" $button) { throw 'East leaked into the West roster' }
    Expect-Field 'Group command' ''
    Expect-Field 'Host filter' ''
    $null = Wait-Until 'West is ready' { Find-Element "Pane $west${dot}Connected${dot}Ready" }
    Submit 'west-probe'
    $null = Wait-Until 'only the West submission result is shown' {
        (Find-Element "$westName${dot}Exit 0") -and !(Find-Element "Submitted${dot}east-probe")
    }

    $runSearch = 'Find group runs across tabs' + [char]0x2026
    $runField = 'Search group runs across tabs'
    $eastRun = "$eastTab${dot}Run 1${dot}east-probe    Running${dot}0 of 1 settled"
    $westRun = "$westTab${dot}Run 1${dot}west-probe    Finished${dot}1 of 1 settled"
    Choose-GroupCommand $runSearch
    $null = Wait-Until 'the run picker distinguishes identical run numbers across tabs' {
        (Find-Element $eastRun $button) -and (Find-Element $westRun $button)
    }
    (Field $runField).SetValue('EAST probe #10')
    $null = Wait-Until 'a run number is matched exactly' { Find-Element 'No matching group runs' }
    (Field $runField).SetValue('FLEET EAST probe #1')
    $null = Wait-Until 'search matches group title and command' {
        (Find-Element $eastRun $button) -and !(Find-Element $westRun $button)
    }
    Press-Key 27
    $null = Wait-Until 'Escape closes the cross-tab run picker' { !(Find-Element $runField $edit) }
    Wait-Tab $westTab
    Choose-GroupCommand $runSearch
    Press-Key 0x75 # F6 enables fuzzy run search.
    $null = Wait-CheckBox 'Fuzzy group run search' On
    (Field $runField).SetValue('fltes ^east-probe$ #10 !west')
    $null = Wait-Until 'a fuzzy filter still requires an exact run number' { Find-Element 'No matching group runs' }
    $eastRunQuery = 'fltes ^east-probe$ #1 !west'
    (Field $runField).SetValue($eastRunQuery)
    $null = Wait-Until 'the background running command can be selected' { Find-Element $eastRun $button }
    Press-Key 0x70 # F1 explains the operators without clearing the filter.
    $null = Wait-Until 'group run syntax is visible' { Find-Element 'Group run search syntax' }
    Expect-Field $runField $eastRunQuery
    Press-Key 0x70
    $null = Wait-Until 'the group run syntax closes' { !(Find-Element 'Group run search syntax') }
    Press-Key 13
    Wait-Tab $eastTab
    $null = Wait-Until 'Enter opens the original background run' {
        (Find-Element "Submitted${dot}east-probe") -and (Find-Element "$eastName${dot}Running")
    }
    Expect-Field 'Group command' 'east-only draft'
    Expect-Field 'Host filter' 'east'

    $alertPicker = 'Find armed SSH output alerts' + [char]0x2026
    $alertField = 'Search armed SSH output alerts'
    $query = 'release witness'
    Click ('Live output' + [char]0x2026)
    Click 'Pause output'
    Choose-Option 'Filter live output by host' $eastName
    (Field 'Find in live output').SetValue($query)
    Click 'Notify on next match'
    $null = Wait-Until 'East has an armed output alert' { Find-Element "Armed output search${dot}$query" }
    Select-Tab $westTab
    Choose-GroupCommand $alertPicker
    $alertRow = "$eastTab${dot}Run 1${dot}$eastName${dot}$query${dot}east-probe    Running${dot}0 of 1 settled"
    $null = Wait-Until 'a background alert appears with its host and saved query' { Find-Element $alertRow $button }
    (Field $alertField).SetValue('WEST #1')
    $null = Wait-Until 'a retained run without an alert is omitted' { Find-Element 'No matching armed SSH output alerts' }
    (Field $alertField).SetValue('WITNESS EAST #1')
    $null = Wait-Until 'the alert can be found by its saved query and run' { Find-Element $alertRow $button }
    (Wait-CheckBox 'Fuzzy armed output alert search' Off).Toggle()
    $null = Wait-CheckBox 'Fuzzy armed output alert search' On
    (Field $alertField).SetValue('fltes #1 ^other\ rule$')
    $null = Wait-Until 'a different alert rule is excluded' { Find-Element 'No matching armed SSH output alerts' }
    (Field $alertField).SetValue('fltes #1 ^release\ witness$ !west')
    $null = Wait-Until 'a fuzzy group name and exact saved rule find the armed alert' {
        Find-Element $alertRow $button
    }
    Press-Key 13
    Wait-Tab $eastTab
    $null = Wait-Until 'opening the alert preserves the paused view of the same run' {
        (Find-Element 'SSH group live output') -and (Find-Element 'Resume output' $button) -and
            (Find-Element "Armed output search${dot}$query")
    }
    Expect-Field 'Find in live output' $query
    Click 'Back to results'
    Select-Tab $westTab

    Invoke-NativeMenuAction 'Command library' ('Recent commands' + [char]0x2026)
    $null = Wait-Until 'West recent commands excludes the East submission' {
        (Find-Element 'west-probe' $button) -and !(Find-Element 'east-probe' $button)
    }
    $recentField = 'Search recent group commands'
    (Wait-CheckBox 'Fuzzy recent group command search' Off).Toggle()
    $null = Wait-CheckBox 'Fuzzy recent group command search' On
    (Field $recentField).SetValue('easprb')
    $null = Wait-Until 'searching for the East draft in West returns no matches' { Find-Element 'No matching recent commands' }
    (Field $recentField).SetValue('wstprb | easprb')
    $null = Wait-Until 'fuzzy recall stays scoped to the current group' {
        (Find-Element 'west-probe' $button) -and !(Find-Element 'east-probe' $button)
    }
    Press-Key 27
    $null = Wait-Until 'West recent command picker closes' {
        !(Find-Element $recentField $edit)
    }

    $findHost = 'Find SSH host in group' + [char]0x2026
    $eastSearch = "eat ^test@127.0.0.1 :$($config.East.port)" + '$ !west'
    Choose-GroupCommand $findHost
    (Field 'Find SSH host in group').SetValue($eastSearch)
    $null = Wait-Until 'the West host picker excludes the other group' {
        (Find-Element 'No matching SSH hosts in this roster') -and @(Get-PickerRows).Count -eq 0
    }
    Press-Key 27
    $null = Wait-Until 'Escape returns to the West roster' {
        !(Find-Element 'Find SSH host in group' $edit) -and (Find-Element 'Host filter' $edit)
    }
    Wait-Tab $westTab
    Invoke-NativeMenuAction $groupScope 'Show all window SSH panes'
    $null = Wait-Until 'the window-wide roster includes the running East pane' {
        Find-Element "Pane $east${dot}Connected${dot}Waiting for a fresh prompt"
    }
    Choose-Option 'Filter host state' 'Ready'
    Choose-GroupCommand $findHost
    (Field 'Find SSH host in group').SetValue($eastSearch)
    $null = Wait-Until 'the Ready filter keeps the running East pane out of the picker' {
        (Find-Element 'No matching SSH hosts in this roster') -and @(Get-PickerRows).Count -eq 0
    }
    $eastOwner = (Control @('list-ssh-groups')).windows | Where-Object { $_.groups.label -ccontains $eastTab }
    $eastGroup = $eastOwner.groups | Where-Object label -ceq $eastTab
    if (!$eastOwner.window_id -or !$eastGroup.tab_id) { throw 'East is missing from the SSH group listing' }
    [IO.File]::WriteAllText((Join-Path $State 'release-east'), '')
    $null = Control @('wait-for-text','--pane',"$east",'--timeout','15','East finished east-probe')
    $null = Wait-Until 'East appears in the open picker when it becomes ready' {
        $results = @(Get-PickerRows)
        $results.Count -eq 1 -and $results[0].Contains("test@127.0.0.1:$($config.East.port)")
    }
    Press-Key 0x70 # F1 keeps the selected host and explains the operators.
    $null = Wait-Until 'the SSH host syntax guide retains the matching East host' {
        (Find-Element 'SSH host search syntax') -and @(Get-PickerRows).Count -eq 1
    }
    Expect-Field 'Find SSH host in group' $eastSearch
    Press-Key 0x70
    $null = Wait-Until 'F1 dismisses SSH host syntax help' { !(Find-Element 'SSH host search syntax') }
    $address = "test@127.0.0.1:$($config.West.port)"
    (Field 'Find SSH host in group').SetValue("wst ^$address" + '$ !east')
    $null = Wait-Until 'only West matches its SSH address' {
        $results = @(Get-PickerRows)
        $results.Count -eq 1 -and $results[0].Contains($address)
    }
    Click 'Copy selected pane address'
    $null = Wait-Until 'copy leaves the matching West host selected in the roster search' {
        (Read-ClipboardFixture) -ceq $address -and
            (Find-Element 'Find SSH host in group' $edit).Current.HasKeyboardFocus
    }
    Press-Key 13
    $null = Wait-Until 'choosing West closes the host picker' {
        !(Find-Element 'Find SSH host in group' $edit)
    }
    Wait-Focus $west
    $null = Control @('wait-ssh-group-run','--window',"$($eastOwner.window_id)",'--tab',"$($eastGroup.tab_id)",
        '--run','1','--timeout','15','--require-success')
    Choose-GroupCommand $alertPicker
    Expect-Field $alertField ''
    $null = Wait-Until 'settlement retires the background alert from the picker' { Find-Element 'No armed SSH output alerts' }
    Press-Key 27
    $null = Wait-Until 'the empty alert picker closes' { !(Find-Element $alertField $edit) }
    Wait-Focus $west
    Choose-GroupCommand 'SSH host group'
    Wait-Tab $westTab
    Expect-Choice 'Filter host state' 'Ready'
    Choose-Option 'Filter host state' 'All host states'
    Invoke-NativeMenuAction $windowScope 'Show group panes only'

    Click "Focus result pane $west"
    Wait-Focus $west
    Choose-GroupCommand $runSearch
    (Field $runField).SetValue('west #1')
    $null = Wait-Until 'the run picker is also available from a terminal tab' { Find-Element $westRun $button }
    Press-Key 13
    Wait-Tab $westTab
    Invoke-NativeMenuAction $groupScope 'Show all window SSH panes'
    (Wait-CheckBox $eastName Off).Toggle()
    $null = Wait-CheckBox $eastName On
    Invoke-NativeMenuAction $windowScope 'Show group panes only'
    $null = Wait-Until 'the East pane leaves the West scope' { !(Find-Element "Focus pane $east" $button) }
    Invoke-NativeMenuAction $groupScope 'Show all window SSH panes'
    $null = Wait-CheckBox $eastName Off
    $null = Wait-CheckBox $westName On
    Invoke-NativeMenuAction $windowScope 'Show group panes only'

    Select-Tab $eastTab
    Expect-Field 'Group command' 'east-only draft'
    Expect-Field 'Host filter' 'east'
    $null = Wait-CheckBox $eastName On
    $null = Wait-Until 'East completed while the tabs remained independent' {
        (Find-Element "Submitted${dot}east-probe") -and (Find-Element "$eastName${dot}Exit 0") -and
            !(Find-Element "Submitted${dot}west-probe")
    }

    Choose-GroupCommand 'New SSH group tab'
    Wait-Tab 'SSH host group'
    $null = Wait-CheckBox $eastName Off
    $null = Wait-CheckBox $westName Off
    Expect-Field 'Group command' ''
    if (@((Control @('list')).sessions).Count -ne 3) { throw 'Changing group tabs started or closed an SSH pane' }
    Press-Key 0x75
    $null = Wait-Until 'the finished window-wide roster closes' { !(Find-Element 'SSH host group' $tabItem) }
    Select-Tab $westTab
    $null = Wait-CheckBox $westName On
    $null = Wait-Until 'West retains its own results and narrow scope' {
        (Find-Element "Submitted${dot}west-probe") -and !(Find-Element "Focus pane $east" $button)
    }

    Select-Tab $eastTab
    (Field 'Host filter').SetValue('')
    $manage = 'Manage live panes' + [char]0x2026
    Invoke-RosterScopeAction $manage
    $null = Wait-CheckBox "Include $eastName" On
    $null = Wait-CheckBox "Include $westName" Off
    (Field 'Find SSH panes').SetValue("WEST $($config.West.port)")
    $null = Wait-Until 'membership search isolates West' {
        (Find-Element "Include $westName") -and !(Find-Element "Include $eastName")
    }
    (Wait-CheckBox "Include $westName" Off).Toggle()
    $null = Wait-CheckBox "Include $westName" On
    Click 'Cancel'
    $null = Wait-Until 'cancel leaves the committed East roster intact' {
        (Find-Element $groupScope $button -Visible) -and !(Find-Element "Focus pane $west" $button)
    }
    Invoke-RosterScopeAction $manage
    (Wait-CheckBox "Include $westName" Off).Toggle()
    $null = Wait-CheckBox "Include $westName" On
    Click 'Apply membership'
    $null = Wait-CheckBox $eastName On
    $null = Wait-CheckBox $westName Off
    Expect-Field 'Group command' 'east-only draft'
    $null = Wait-Until 'adding a member preserves the previous submission' { Find-Element "Submitted${dot}east-probe" }
    (Wait-CheckBox $eastName On).Toggle()
    $null = Wait-CheckBox $eastName Off
    (Wait-CheckBox $westName Off).Toggle()
    $null = Wait-CheckBox $westName On
    Submit 'shared-probe'
    $null = Wait-Until 'the shared command is running' { Find-Element "$westName${dot}Running" }
    Click "Focus result pane $west"
    Wait-Focus $west
    Choose-GroupCommand $runSearch
    (Field $runField).SetValue('shared-probe')
    $sharedRun = "$eastTab${dot}Run 2${dot}shared-probe"
    $null = Wait-Until 'the picker follows the active run from its terminal tab' {
        Find-Element "$sharedRun    Running${dot}0 of 1 settled" $button
    }
    [IO.File]::WriteAllText((Join-Path $State 'release-shared'), '')
    $null = Wait-Until 'the open picker updates in place after a background run settles' {
        (Find-Element "$sharedRun    Finished${dot}1 of 1 settled" $button) -and
            !(Find-Element "$sharedRun    Running${dot}0 of 1 settled" $button)
    }
    Press-Key 13
    Wait-Tab $eastTab
    $null = Wait-Until 'West receives the intentionally selected command' { Find-Element "$westName${dot}Exit 0" }

    Invoke-RosterScopeAction $manage
    (Wait-CheckBox "Include $westName" On).Toggle()
    $null = Wait-CheckBox "Include $westName" Off
    Click 'Apply membership'
    $null = Wait-Until 'removal hides West on the named East roster' {
        (Find-Element $groupScope $button -Visible) -and !(Find-Element "Focus pane $west" $button)
    }
    Invoke-NativeMenuAction $groupScope 'Show all window SSH panes'
    $null = Wait-CheckBox $westName Off
    Select-Tab $westTab
    $null = Wait-CheckBox $westName On
    $null = Wait-Until 'the other group retains its selection and own result' {
        (Find-Element "Submitted${dot}west-probe") -and !(Find-Element "Submitted${dot}shared-probe")
    }
    $current = (Session 'West')
    if ($current.id -ne $west -or @((Control @('list')).sessions).Count -ne 3) {
        throw 'Editing membership replaced a running SSH session'
    }

    Choose-SavedGroup 'Fleet Mixed'
    $reuse = 'Review group launch' + [char]0x2026
    Invoke-NativeMenuAction 'Saved group actions' $reuse
    $null = Wait-Until 'review offers to reuse East and open North' {
        (Find-Element "Review SSH group${dot}Fleet Mixed") -and
            (Find-Element "1 to reuse${dot}1 to open")
    }
    Expect-Choice 'Connection for East' "Reuse${dot}$eastName"
    Expect-Choice 'Connection for North' 'Open a new SSH pane'
    (Field 'Find launch profiles').SetValue('NORTH')
    $null = Wait-Until 'North has no reusable connection and East is hidden' {
        $bulk = Find-Element 'Reuse unique matches' $button
        ($bulk -and !$bulk.Current.IsEnabled) -and
            !(Find-Element 'Connection for East' $comboBox)
    }
    (Field 'Find launch profiles').SetValue('EAST')
    $null = Wait-CheckBox 'Include profile East' On
    Click 'Use new panes for matches'
    $null = Wait-Until 'bulk fresh choice leaves both hosts included' {
        Find-Element "0 to reuse${dot}2 to open"
    }
    Expect-Choice 'Connection for East' 'Open a new SSH pane'
    Click 'Refresh review'
    Expect-Field 'Find launch profiles' 'EAST'
    Expect-Choice 'Connection for East' 'Open a new SSH pane'
    Click 'Reuse unique matches'
    $null = Wait-Until 'the bulk reuse choice restores the unique match' {
        Find-Element "1 to reuse${dot}1 to open"
    }
    Expect-Choice 'Connection for East' "Reuse${dot}$eastName"
    (Field 'Find launch profiles').SetValue('')
    Click 'Clear included hosts'
    $null = Wait-CheckBox 'Include profile East' Off
    (Wait-CheckBox 'Include profile North' Off).Toggle()
    $null = Wait-Until 'the launch can include North alone' {
        Find-Element "0 to reuse${dot}1 to open${dot}1 skipped"
    }
    Click 'Refresh review'
    $null = Wait-CheckBox 'Include profile East' Off
    $null = Wait-CheckBox 'Include profile North' On
    Click 'Clear included hosts'
    $null = Wait-Until 'an empty launch is disabled' {
        $open = Find-Element 'Open reviewed group' $button
        $open -and !$open.Current.IsEnabled
    }
    Click 'Include all available'
    $null = Wait-Until 'both available hosts are included again' { Find-Element "1 to reuse${dot}1 to open" }
    Click 'Cancel'
    $null = Wait-Until 'cancelling the launch review returns to the group' { Find-Element 'Saved group actions' $button }
    if (@((Control @('list')).sessions).Count -ne 3) { throw 'Cancelling the review opened a session' }

    Invoke-NativeMenuAction 'Saved group actions' $reuse
    Expect-Choice 'Connection for East' "Reuse${dot}$eastName"
    $original = [IO.File]::ReadAllBytes($profiles)
    $changed = Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json
    $changed.profiles.East.host = 'localhost'
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Click 'Open reviewed group'
    $null = Wait-Until 'changed settings require another review' {
        Find-Element 'SSH profiles changed. Refresh the review before continuing.'
    }
    if (@((Control @('list')).sessions).Count -ne 3) { throw 'A stale review opened a session' }
    [IO.File]::WriteAllBytes($profiles, $original)
    Click 'Refresh review'
    $null = Wait-Until 'refresh clears the stale review message' {
        !(Find-Element 'SSH profiles changed. Refresh the review before continuing.')
    }
    Expect-Choice 'Connection for East' "Reuse${dot}$eastName"
    $generation = (Session 'East').connection_generation
    Click 'Open reviewed group'
    Wait-Tab "SSH group${dot}Fleet Mixed"
    $north = (Session 'North').id
    $northName = Target-Label 'North' $north
    $null = Wait-CheckBox $eastName On
    $null = Wait-CheckBox $northName On
    $null = Wait-Until 'the new group reports its mixed launch' {
        Find-Element "Reused 1${dot}Opened 1 for Fleet Mixed"
    }
    $eastStill = (Session 'East')
    if ($eastStill.id -ne $east -or $eastStill.connection_generation -ne $generation -or
            @((Control @('list')).sessions).Count -ne 4) {
        throw 'The launch created a second East SSH session'
    }
    (Wait-CheckBox $northName On).Toggle()
    $null = Wait-CheckBox $northName Off
    Submit 'reuse-probe'
    $null = Wait-Until 'the reviewed East session accepts the new group command' {
        Find-Element "$eastName${dot}Exit 0"
    }
    Press-Key 0x75
    $null = Wait-Until 'the finished mixed roster closes' { !(Find-Element "SSH group${dot}Fleet Mixed" $tabItem) }
    Select-Tab $westTab
    $null = Wait-Until 'the source group retains its earlier result' { Find-Element "Submitted${dot}west-probe" }

    Select-Tab $eastTab
    Choose-SavedGroup 'Fleet Mixed'
    Invoke-RosterScopeAction $manage
    (Wait-CheckBox "Include $westName" Off).Toggle()
    $null = Wait-CheckBox "Include $westName" On
    Click 'Apply membership'
    $null = Wait-CheckBox $westName Off
    (Field 'Group command').SetValue('retained roster draft')
    (Field 'Host filter').SetValue('east')
    Expect-Field 'Host filter' 'east'
    $update = 'Update saved group' + [char]0x2026
    $original = [IO.File]::ReadAllBytes($profiles)
    Invoke-RosterScopeAction $update
    $null = Wait-Until 'the roster review targets its source group and includes unchecked, hidden West' {
        (Find-Element "Update saved SSH group${dot}Fleet East") -and (Find-Element 'Add profile West')
    }
    Click 'Cancel'
    $null = Wait-Until 'cancelling the roster review returns to the tab' { Find-RosterScope }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($profiles)) -cne
            [Convert]::ToBase64String($original)) { throw 'Cancelling the roster review edited the catalog' }

    Invoke-RosterScopeAction $update
    $null = Wait-Until 'West is available at the start of the review' { Find-Element 'Add profile West' }
    $changed = Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json
    $changed.profiles.PSObject.Properties.Remove('West')
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Click 'Save roster changes'
    $null = Wait-Until 'the save refreshes the preview when a roster profile disappears' {
        (Find-Element 'Live panes changed. Review the new membership before saving.') -and
            (Find-Element 'Panes without an available saved SSH profile: 1') -and
            !(Find-Element 'Add profile West')
    }
    [IO.File]::WriteAllBytes($profiles, $original)
    Click 'Cancel'
    $null = Wait-Until 'the updated preview closes' { Find-RosterScope }

    Invoke-RosterScopeAction $update
    $null = Wait-Until 'the roster review proposes West' { Find-Element 'Add profile West' }
    $changed = Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json
    $changed.ssh_host_groups.'Fleet East' = @('East', 'North')
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Click 'Save roster changes'
    $null = Wait-Until 'an external roster edit rejects the reviewed save' {
        Find-Element 'The SSH group changed on disk. Reopen it before saving.'
    }
    $groups = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_host_groups
    if (($groups.'Fleet East' -join ',') -cne 'East,North') { throw 'A stale review replaced the saved group' }
    [IO.File]::WriteAllBytes($profiles, $original)
    Click 'Save roster changes'
    $null = Wait-Until 'the confirmed roster is saved' { Find-Element 'Saved live membership for Fleet East' }
    $groups = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_host_groups
    if (($groups.'Fleet East' -join ',') -cne 'East,West' -or
            ($groups.'Fleet Mixed' -join ',') -cne 'East,North' -or
            ($groups.'Fleet West' -join ',') -cne 'West') { throw 'The wrong saved group was updated' }
    Expect-Field 'Group command' 'retained roster draft'
    Expect-Field 'Host filter' 'east'
    $null = Wait-Until 'the last command remains in the group' { Find-Element "Submitted${dot}shared-probe" }

    $setsButton = 'Recipient sets' + [char]0x2026
    (Wait-CheckBox $eastName Off).Toggle()
    $null = Wait-CheckBox $eastName On
    Invoke-NativeMenuAction 'Roster actions' $setsButton
    $null = Wait-Until 'recipient sets belong to the tab source group' {
        (Find-Element "Recipient sets${dot}Fleet East") -and (Find-Element "Current selection${dot}East")
    }
    (Field 'Recipient set name').SetValue('Canaries')
    Click 'Save recipient set'
    $null = Wait-Until 'the canary set is saved' { Find-Element 'Saved recipient set Canaries' }
    Click 'Back to SSH group'
    (Field 'Host filter').SetValue('')
    (Wait-CheckBox $westName Off).Toggle()
    $null = Wait-CheckBox $westName On
    Invoke-NativeMenuAction 'Roster actions' $setsButton
    (Field 'Recipient set name').SetValue('Fleet')
    Click 'Save recipient set'
    $null = Wait-Until 'the fleet set is saved' { Find-Element 'Saved recipient set Fleet' }
    $sets = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_recipient_sets.'Fleet East'
    if (($sets.Canaries -join ',') -cne 'East' -or ($sets.Fleet -join ',') -cne 'East,West') {
        throw 'Saved sets do not match the reviewed profile selections'
    }
    Click 'Back to SSH group'

    $null = Wait-Until 'the scope button reports all window panes' { Find-Element $windowScope $button -Visible }
    Select-Tab $westTab
    Open-GroupCommandSearch 'apply recipient canaries'
    $null = Wait-Until 'the West group does not offer the East group canaries' {
        Find-Element 'No matching commands'
    }
    Press-Key 27
    $null = Wait-Until 'Esc closes the command palette' { !(Find-Element 'Search commands' $edit) }
    Select-Tab $eastTab
    (Field 'Host filter').SetValue('west')
    Expect-Field 'Host filter' 'west'
    Open-GroupCommandSearch 'apply canaries recipient'
    $applyCanaries = "Apply recipient set${dot}Canaries"
    $null = Wait-Until 'the palette has the reviewed Canaries set' { Find-Element $applyCanaries $button }
    $beforePresetEdit = [IO.File]::ReadAllBytes($profiles)
    $changed = Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json
    $changed.ssh_recipient_sets.'Fleet East'.Canaries = @('West')
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Accept-GroupCommandWithEnter $applyCanaries
    $null = Wait-Until 'a changed preset cannot be applied from an old palette row' {
        Find-Element 'The recipient set changed on disk. Open it again before applying.'
    }
    Expect-Field 'Host filter' 'west'
    $null = Wait-CheckBox $westName On
    [IO.File]::WriteAllBytes($profiles, $beforePresetEdit)
    Open-GroupCommandSearch 'apply CANARIES recipient'
    Accept-GroupCommandWithEnter $applyCanaries
    $null = Wait-Until 'applying a recipient set restores group scope' { Find-Element $groupScope $button -Visible }
    Expect-Field 'Host filter' ''
    Expect-Field 'Group command' 'retained roster draft'
    $null = Wait-CheckBox $eastName On
    $null = Wait-CheckBox $westName Off
    Open-GroupCommandSearch "Apply recipient set${dot}Fleet"
    Accept-GroupCommandWithEnter "Apply recipient set${dot}Fleet"
    $null = Wait-CheckBox $eastName On
    $null = Wait-CheckBox $westName On

    Select-Tab $westTab
    Choose-SavedGroup 'Fleet East'
    Invoke-NativeMenuAction 'Saved group actions' $reuse
    Choose-Option 'Connection for West' 'Open a new SSH pane'
    Choose-Option 'Launch recipient set' 'Canaries'
    $null = Wait-CheckBox 'Include profile East' On
    $null = Wait-CheckBox 'Include profile West' Off
    $null = Wait-Until 'only the canary connection is offered' {
        Find-Element "1 to reuse${dot}0 to open${dot}1 skipped"
    }
    $beforePresetLaunch = [IO.File]::ReadAllBytes($profiles)
    $changed = Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json
    $changed.ssh_recipient_sets.'Fleet East'.Canaries = @('West')
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Click 'Open reviewed group'
    $null = Wait-Until 'stale launch preset requires another review' {
        Find-Element 'Recipient set Canaries changed. Refresh the review before continuing.'
    }
    if (@((Control @('list')).sessions).Count -ne 4) { throw 'A stale recipient set opened a new SSH pane' }
    [IO.File]::WriteAllBytes($profiles, $beforePresetLaunch)
    Click 'Refresh review'
    $null = Wait-Until 'refreshed preset is ready' {
        !(Find-Element 'Recipient set Canaries changed. Refresh the review before continuing.')
    }
    Expect-Choice 'Launch recipient set' 'Canaries'
    Click 'Open reviewed group'
    Wait-Tab "SSH group${dot}Fleet East (2)"
    $null = Wait-CheckBox $eastName On
    $null = Wait-Until 'only the canary is in the new roster' {
        (Find-Element "Reused 1${dot}Opened 0 for Fleet East${dot}Skipped 1") -and
            !(Find-Element "Focus pane $west" $button)
    }
    $null = Get-NativeMenuAction $groupScope 'Show all window SSH panes'
    if (Find-Element $update ([System.Windows.Automation.ControlType]::MenuItem) -Visible) {
        throw 'The partial tab offered to replace saved group membership'
    }
    Close-NativeMenu 'Show all window SSH panes'
    if (@((Control @('list')).sessions).Count -ne 4 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($profiles)) -cne
            [Convert]::ToBase64String($beforePresetLaunch)) {
        throw 'The canary launch created another connection or edited the saved group'
    }
    Select-Tab $westTab
    Click "Focus pane $west"
    Wait-Focus $west
    $canaryReview = "Review SSH recipient set${dot}Fleet East${dot}Canaries"
    Open-GroupCommandSearch 'review canaries fleet east'
    $null = Wait-Until 'the terminal command palette offers the saved set' { Find-Element $canaryReview $button }
    $changed = Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json
    $changed.ssh_recipient_sets.'Fleet East'.Canaries = @('West')
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Accept-GroupCommandWithEnter $canaryReview
    $staleError = 'Recipient set Canaries changed. Open the command palette again.  ' + [char]0xb7 + '  Dismiss'
    Click $staleError
    Wait-Focus $west
    $keyboardCanaryTab = "SSH group${dot}Fleet East (3)"
    if ((Find-Element $keyboardCanaryTab $tabItem) -or @((Control @('list')).sessions).Count -ne 4) {
        throw 'A stale palette offer opened a review or a connection'
    }

    [IO.File]::WriteAllBytes($profiles, $beforePresetLaunch)
    Open-GroupCommandSearch 'review canaries fleet east'
    Accept-GroupCommandWithEnter $canaryReview
    Wait-Tab $keyboardCanaryTab
    Expect-Choice 'Launch recipient set' 'Canaries'
    $null = Wait-CheckBox 'Include profile East' On
    $null = Wait-CheckBox 'Include profile West' Off
    $null = Wait-Until 'keyboard review offers the existing East connection only' {
        Find-Element "1 to reuse${dot}0 to open${dot}1 skipped"
    }
    Click 'Open reviewed group'
    Wait-Tab $keyboardCanaryTab
    $null = Wait-CheckBox $eastName On
    $null = Wait-Until 'the keyboard review became the canary roster' {
        (Find-Element "Reused 1${dot}Opened 0 for Fleet East${dot}Skipped 1") -and
            !(Find-Element "Focus pane $west" $button)
    }
    if ((Find-Element "SSH group${dot}Fleet East (4)" $tabItem) -or
            @((Control @('list')).sessions).Count -ne 4) {
        throw 'Approving the keyboard review created an extra tab or SSH connection'
    }

    Choose-GroupCommand 'New SSH group tab'
    $null = Wait-Until 'the window-wide roster replaces the canary report' {
        !(Find-Element "Reused 1${dot}Opened 0 for Fleet East${dot}Skipped 1") -and (Find-Element 'Group command' $edit)
    }
    (Field 'Group command').SetValue('first roster draft')
    Expect-Field 'Group command' 'first roster draft'
    Choose-GroupCommand 'New SSH group tab'
    Expect-Field 'Group command' ''
    (Field 'Group command').SetValue('overflow roster draft')
    Expect-Field 'Group command' 'overflow roster draft'
    Press-Key 0x79
    Select-TabSearchResult 'WEST' 'West'
    Wait-Focus $west
    Press-Key 0x79
    (Field 'Search tabs').SetValue('a tab that does not exist')
    $null = Wait-Until 'the tab search reports an empty result' { Find-Element 'No matching tabs' }
    Press-Key 27
    $null = Wait-Until 'Escape closes tab search' { !(Find-Element 'Search tabs' $edit) }
    Wait-Focus $west

    Choose-GroupCommand ("Find tab$([char]0x2026)    F10")
    Select-TabSearchResult 'TAB 10' 'SSH host group (2)'
    Expect-Field 'Group command' 'overflow roster draft'
    if (@((Control @('list')).sessions).Count -ne 4) { throw 'Navigating the tab picker changed the SSH sessions' }
    Press-Key 0x79
    Select-TabSearchResult $eastTab $eastTab
    Expect-Field 'Group command' 'retained roster draft'
    Invoke-RosterScopeAction $manage
    (Wait-CheckBox "Include $westName" On).Toggle()
    $null = Wait-CheckBox "Include $westName" Off
    Click 'Apply membership'
    Choose-GroupCommand ('Manage recipient sets' + [char]0x2026)
    Click 'Apply recipient set Fleet'
    $null = Wait-Until 'a missing roster member blocks the whole preset' {
        Find-Element 'West has no matching live pane in this roster.'
    }
    Click 'Back to SSH group'
    $null = Wait-CheckBox $eastName On
    Invoke-RosterScopeAction $update
    $null = Wait-Until 'a second review uses the just-saved roster' { Find-Element 'Remove profile West' }
    Click 'Save roster changes'
    $null = Wait-Until 'the second update is saved' { Find-Element 'Saved live membership for Fleet East' }
    $groups = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_host_groups
    if (($groups.'Fleet East' -join ',') -cne 'East') { throw 'The second roster change did not persist' }
    Invoke-NativeMenuAction 'Roster actions' $setsButton
    Click 'Delete recipient set Fleet'
    Click 'Confirm delete recipient set Fleet'
    $null = Wait-Until 'the invalidated set can be removed' { Find-Element 'Deleted recipient set Fleet' }
    $sets = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_recipient_sets.'Fleet East'
    if ($sets.Fleet -or ($sets.Canaries -join ',') -cne 'East') { throw 'Deleting a set edited another set' }
    Click 'Back to SSH group'
    if (@((Control @('list')).sessions).Count -ne 4) { throw 'Roster and recipient edits changed the SSH sessions' }

    $beforeAdd = @((Control @('list')).sessions)
    (Field 'Host filter').SetValue('east')
    Expect-Field 'Host filter' 'east'
    $addProfiles = 'Add saved profiles' + [char]0x2026
    Invoke-NativeMenuAction 'Saved group actions' $addProfiles
    (Field 'Find saved SSH profiles').SetValue('WEST')
    $null = Wait-CheckBox 'Add SSH profile West' Off
    Click 'Check matches'
    $null = Wait-CheckBox 'Add SSH profile West' On
    (Field 'Find saved SSH profiles').SetValue('NORTH')
    (Wait-CheckBox 'Add SSH profile North' Off).Toggle()
    $null = Wait-CheckBox 'Add SSH profile North' On
    Click 'Review selected profiles'
    $westLabel = "West${dot}test@127.0.0.1:$($config.West.port)"
    Choose-Option "Connection for $westLabel" "Reuse${dot}$westName"
    $beforeStale = [IO.File]::ReadAllBytes($profiles)
    $changed = [Text.Encoding]::UTF8.GetString($beforeStale) | ConvertFrom-Json
    $changed.profiles.North.port = 1
    [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 30))
    Click 'Use 2 checked hosts'
    $null = Wait-Until 'a changed saved profile returns to the picker' {
        Find-Element 'SSH profile North changed. Refresh saved profiles and review again.'
    }
    if (@((Control @('list')).sessions).Count -ne $beforeAdd.Count) { throw 'A stale profile review opened a pane' }
    [IO.File]::WriteAllBytes($profiles, $beforeStale)
    Click 'Refresh saved profiles'
    Expect-Field 'Find saved SSH profiles' 'NORTH'
    $null = Wait-CheckBox 'Add SSH profile North' On
    Click 'Review selected profiles'
    Choose-Option "Connection for $westLabel" "Reuse${dot}$westName"
    Click 'Use 2 checked hosts'
    $null = Wait-Until 'the selected profiles are added to the named roster' {
        Find-Element "Reused 1${dot}Opened 1 from saved profiles"
    }
    Expect-Field 'Group command' 'retained roster draft'
    Expect-Field 'Host filter' 'east'
    $null = Wait-CheckBox $eastName On
    $newNorth = Wait-Until 'exactly one fresh North pane is opened' {
        $current = @((Control @('list')).sessions)
        if ($current.Count -eq ($beforeAdd.Count + 1)) {
            $current | Where-Object { $_.label -ceq 'North' -and $_.id -notin $beforeAdd.id }
        }
    }
    (Field 'Host filter').SetValue('')
    $null = Wait-CheckBox $westName Off
    $null = Wait-CheckBox (Target-Label 'North' $newNorth.id) Off
    if (((Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).ssh_host_groups.'Fleet East' -join ',') -cne 'East') {
        throw 'Adding profiles changed the saved group membership'
    }

    # East and West each printed two probe results. North has a real, idle
    # SSH shell and no matching output. The Rust fixture checks exact input
    # and a single session channel on each server when the window closes.
    Click "Focus pane $east"
    Wait-Focus $east
    $null = Control @('wait-ssh-connected','--pane',"$north",'--timeout','15')
    $beforeFind = @((Control @('list')).sessions)
    $beforeSearchGroup = [IO.File]::ReadAllBytes($profiles)
    Choose-GroupCommand ('Find in all panes' + [char]0x2026)
    (Field 'Find in all panes').SetValue('finished')
    $null = Wait-Until 'two separate SSH panes match the probe output' {
        $rows = @(Get-PickerRows '^Pane [0-9]+ ')
        $rows.Count -eq 2 -and ($rows -like "Pane $east *2 matches*East finished *") -and
            ($rows -like "Pane $west *2 matches*West finished *")
    }
    Wait-Focus $east
    Invoke-NativeMenuAction 'Group matching SSH panes' 'Open temporary SSH group'
    $searchTab = 'SSH group' + $dot + 'Search results'
    Wait-Tab $searchTab
    Expect-Field 'Group command' ''
    $null = Wait-CheckBox $eastName On
    $null = Wait-CheckBox $westName On
    $searchOwner = (Control @('list-ssh-groups')).windows | Where-Object { $_.groups.label -ccontains $searchTab }
    $searchGroup = @($searchOwner.groups | Where-Object label -ceq $searchTab)
    if ($searchOwner.window_id -ne $eastOwner.window_id -or $searchGroup.Count -ne 1) {
        throw 'Find did not create exactly one group in the original window'
    }
    $roster = (Control @('get-ssh-group-roster','--window',"$($searchOwner.window_id)",
        '--tab',"$($searchGroup[0].tab_id)")).roster
    if ($roster.scope -cne 'group' -or $roster.counts.hosts -ne 2 -or $roster.counts.checked_shown -ne 2 -or
            $east -notin $roster.hosts.pane_id -or $west -notin $roster.hosts.pane_id -or
            ($roster.hosts | Where-Object { !$_.connected })) {
        throw "Expected only the two connected matches in the roster. $($roster | ConvertTo-Json -Depth 5)"
    }
    # Invoking Check SSH Health would start a collection. Inspect the offer only.
    $health = 'Check SSH Health' + [char]0x2026
    $null = Get-NativeMenuAction 'Roster actions' $health
    Close-NativeMenu $health
    $afterFind = @((Control @('list')).sessions)
    if ($afterFind.Count -ne $beforeFind.Count -or
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($profiles)) -cne
            [Convert]::ToBase64String($beforeSearchGroup)) {
        throw 'Creating a temporary group changed the session count or saved profiles'
    }
    foreach ($original in $beforeFind) {
        $current = $afterFind | Where-Object id -eq $original.id
        if (!$current -or $current.tab_id -ne $original.tab_id -or
                $current.connection_generation -ne $original.connection_generation) {
            throw "Creating a temporary group moved or replaced pane $($original.id)"
        }
    }
} catch {
    throw ($_.Exception.Message + [Environment]::NewLine + $_.ScriptStackTrace)
} finally {
    Close-FixtureApp $app
}
