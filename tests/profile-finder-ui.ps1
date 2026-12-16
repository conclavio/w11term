[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'profile-address.txt'
$appearance = Get-Content -LiteralPath $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json
$appearance.shortcuts | Add-Member NoteProperty 'find_profile' 'F13'
$appearance.shortcuts | Add-Member NoteProperty 'open_profile_in_new_window' 'F14'
$appearance.shortcuts | Add-Member NoteProperty 'find_profile_split_right' 'F15'
$appearance.shortcuts | Add-Member NoteProperty 'find_profile_split_below' 'F16'
$appearance.shortcuts | Add-Member NoteProperty 'quick_connect' 'F17'
$appearance.shortcuts | Add-Member NoteProperty 'new_profile' 'F18'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($appearance | ConvertTo-Json -Depth 8))
$profiles = Join-Path $State 'profiles.json'
$original = [IO.File]::ReadAllBytes($profiles)
$catalog = [Text.Encoding]::UTF8.GetString($original) | ConvertFrom-Json
$port = $catalog.profiles.'Fleet North'.port
$newPort = if ($port -eq 65535) { $port - 1 } else { $port + 1 }
$dot = ' ' + [char]0xb7 + ' '
$findProfile = 'Find profile' + [char]0x2026 + '    F13'
$findRight = 'Find profile to split right' + [char]0x2026 + '    F15'
$findBelow = 'Find profile to split below' + [char]0x2026 + '    F16'
$quickConnect = 'Quick connect' + [char]0x2026 + '    F17'
$newProfile = 'New Profile' + [char]0x2026 + '    F18'
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$north = "Fleet North${dot}test@127.0.0.1:$port"

function Open-ProfileFinder {
    $entry = Get-NativeMenuAction 'New tab' $findProfile
    # A live window request invalidates the title bar while the native menu is open.
    $null = Control @('list-saved-ssh-groups','--window',"$windowId")
    Invoke-Button $entry
    Wait-PickerEditor 'Search profiles' 'the New tab profile finder'
}
function Select-Search([string]$Query, [string]$Result, [string]$Editor = 'Search profiles') {
    $field = Wait-PickerEditor $Editor 'the current profile finder'
    $field.GetCurrentPattern($value).SetValue($Query)
    $null = Wait-Until "profile result '$Result'" { Find-Element $Result $button -Visible }
    Press-Key 13
}

function Edit-SearchResult([string]$Name) {
    Invoke-Button (Wait-Until "pencil for $Name" {
        Find-Element "Edit $Name from profile search" $button -Visible
    })
}
function Cancel-Draft {
    Invoke-Button (Wait-Until 'cancel the active SSH draft' { Find-Element 'Cancel' $button -Visible })
}
function Wait-BlankProfile([string]$Source) {
    $null = Wait-Field 'Profile name' ''
    $null = Wait-Field 'Host' ''
    $null = Wait-Until "Profile name ready for typing from $Source" {
        $field = Find-Element 'Profile name' $edit -Visible
        # Do not take keyboard focus from another application during a background run.
        $field -and ([FixtureMessages]::GetForegroundWindow() -ne $window -or $field.Current.HasKeyboardFocus)
    }
}
function Wait-Field([string]$Name, [string]$Expected) {
    Wait-Until "editor $Name shows '$Expected'" {
        $item = Find-Element $Name $edit
        if ($item) {
            $field = $item.GetCurrentPattern($value)
            if ($field.Current.Value -ceq $Expected) { return $field }
        }
    }
}

$launch = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '110', '--rows', '28')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $initial = (Control @('list')).sessions[0]
    $origin = $initial.id
    $windowId = $initial.window_id
    # Both shortcuts open editors. Opening a profile from a utility tab must
    # leave its draft intact and must never implicitly connect or save.
    Press-Key 0x80 # F17
    (Wait-Field 'SSH destination' '').SetValue('ops@draft.example')
    $null = Wait-Field 'SSH destination' 'ops@draft.example'
    Press-Key 0x81 # F18
    Wait-BlankProfile 'the shortcut'
    Cancel-Draft
    $null = Wait-Field 'SSH destination' 'ops@draft.example'
    Cancel-Draft
    Wait-Focus $origin

    Invoke-Button (Get-NativeMenuAction 'New tab' $newProfile)
    Wait-BlankProfile 'the New tab menu'
    Cancel-Draft
    Wait-Focus $origin
    Run-Palette $newProfile
    Wait-BlankProfile 'the command palette'
    Cancel-Draft
    Wait-Focus $origin
    Run-Palette $quickConnect
    $null = Wait-Field 'SSH destination' ''
    Cancel-Draft
    Wait-Focus $origin
    if (@((Control @('list')).sessions).Count -ne 1) { throw 'A draft shortcut started a session' }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($profiles)) -cne [Convert]::ToBase64String($original)) {
        throw 'Opening a draft changed the profile catalog'
    }

    $field = Open-ProfileFinder
    $null = Wait-Until 'the initial profile list is paged' { Find-Element 'Next profiles' $button }
    # Keep the name in one term. A separate 01$ also matches a port ending in 01.
    $fleetOne = 'type:ssh auth:none !has:jump ^fleet\ 01$'
    $field.GetCurrentPattern($value).SetValue($fleetOne)
    $null = Wait-Until 'a keyless destination matches the profile type and the name together' {
        (Find-Element "Fleet 01${dot}ops@fleet-01.invalid:22    Keyless" $button -Visible) -and
            !(Find-Element "Fleet 03${dot}ops@fleet-03.invalid:50001    Keyless" $button) -and
            !(Find-Element "$north    Keyless" $button)
    }
    $field.GetCurrentPattern($value).SetValue('user:^ops$ host:fleet-02 port:22 via:BASTION')
    $null = Wait-Until 'the result identifies the matching second jump host' {
        (Find-Element "Fleet 02${dot}ops@fleet-02.invalid:22    Via bastion.invalid" $button -Visible) -and
            !(Find-Element 'Next profiles' $button)
    }
    $field.GetCurrentPattern($value).SetValue('fixture-hidden')
    $null = Wait-Until 'hidden login text is absent from profile search' { Find-Element 'No matching profiles' }
    $field.GetCurrentPattern($value).SetValue('fleet-04.invalid')
    $null = Wait-Until 'a host match shows the masked login' {
        Find-Element "Fleet 04${dot}SSH user@fleet-04.invalid:22" $button -Visible
    }
    $field.GetCurrentPattern($value).SetValue('type:local auth:none')
    $null = Wait-Until 'local profiles cannot be matched as keyless SSH logins' {
        Find-Element 'No matching profiles'
    }
    $field.GetCurrentPattern($value).SetValue('no matches here')
    $null = Wait-Until 'profile search has an empty state' { Find-Element 'No matching profiles' }
    Press-Key 27
    $null = Wait-Until 'Escape closes the profile finder' { !(Find-Element 'Search profiles' $edit) }
    Wait-Focus $origin
    if (@((Control @('list')).sessions).Count -ne 1) { throw 'Canceling the profile finder created a pane' }

    Press-Key 0x7d
    $null = Wait-PickerEditor 'Search profiles for a new window' 'the new-window shortcut'
    Press-Key 27
    $null = Wait-Until 'cancel new-window profile search' { !(Find-Element 'Search profiles for a new window' $edit) }
    Wait-Focus $origin
    Press-Key 0x7c
    $field = Wait-PickerEditor 'Search profiles' 'the new-tab shortcut'
    $field.GetCurrentPattern($value).SetValue('fleet north')
    $null = Wait-Until 'the currently offered SSH endpoint' { Find-Element $north $button -Visible }
    Press-Key 0x71 # F2
    $null = Wait-Until 'preview SSH auth and host key policy without opening a session' {
        (Find-Element "Profile details${dot}Fleet North") -and
            (Find-Element "Destination   test@127.0.0.1:${port}${dot}No authentication${dot}Pinned host key")
    }
    $catalog.profiles.'Fleet North'.auth = 'password'
    [IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 40))
    Press-Key 13
    $null = Wait-Until 'a changed authentication method at the same address needs review' {
        (Find-Element "Profile changed${dot}Review before opening${dot}Fleet North") -and
            (Find-Element "Destination   test@127.0.0.1:${port}${dot}Password${dot}Pinned host key")
    }
    $catalog.profiles.'Fleet North'.auth = 'none'
    [IO.File]::WriteAllBytes($profiles, $original)
    Invoke-Button (Wait-Until 'test the selected SSH profile' { Find-Element 'Test saved SSH connection' $button -Visible })
    $null = Wait-Until 'the restored authentication method refreshes without connecting' {
        (Find-Element 'Saved settings changed. Review the profile before testing.') -and
            (Find-Element "Destination   test@127.0.0.1:${port}${dot}No authentication${dot}Pinned host key")
    }
    Press-Key 0x75 # F6
    $field = Wait-Until 'pin the selected SSH profile and retain focus' {
        $entry = Find-Element 'Search profiles' $edit
        if ((Find-Element 'Pinned Fleet North to New Tab') -and $entry.Current.HasKeyboardFocus -and
            $entry.GetCurrentPattern($value).Current.Value -ceq 'fleet north') { $entry }
    }
    $saved = Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json
    if ($saved.pinned_profiles -cnotcontains 'Fleet North') { throw 'F6 did not save the New Tab pin' }
    $field.GetCurrentPattern($value).SetValue('is:pinned fleet north')
    $null = Wait-Until 'the pinned filter labels the matching profile' {
        (Find-Element "${north}    Pinned" $button -Visible) -and !(Find-Element 'Pinned Fleet North to New Tab')
    }
    Invoke-Button (Wait-Until 'unpin in the preview' { Find-Element 'Unpin Fleet North from New Tab' $button -Visible })
    $field = Wait-Until 'unpinning removes the last match without losing the query' {
        $entry = Find-Element 'Search profiles' $edit
        if ((Find-Element 'No matching profiles') -and $entry.Current.HasKeyboardFocus -and
            $entry.GetCurrentPattern($value).Current.Value -ceq 'is:pinned fleet north') { $entry }
    }
    $saved = Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json
    if ($saved.PSObject.Properties['pinned_profiles'] -and $saved.pinned_profiles -ccontains 'Fleet North') {
        throw 'Unpin did not remove the saved pin'
    }
    [IO.File]::WriteAllBytes($profiles, $original)
    $field.GetCurrentPattern($value).SetValue('fleet north')
    $null = Wait-Until 'the profile is available to pin again' { Find-Element 'Pin Fleet North to New Tab' $button -Visible }
    Invoke-Button (Wait-Until 'collapse profile details' { Find-Element 'Hide profile details' $button -Visible })
    $null = Wait-Until 'details close without losing the search' {
        (Find-Element 'Show profile details' $button -Visible) -and (Find-Element 'Search profiles' $edit).Current.HasKeyboardFocus
    }
    $copy = 'Copy selected profile address'
    Invoke-Button (Wait-Until 'copy the selected SSH profile address' {
        $entry = Find-Element $copy $button -Visible
        if ($entry -and $entry.Current.IsEnabled) { $entry }
    })
    $null = Wait-Until 'copy writes only the endpoint and keeps the filter focused' {
        $field = Find-Element 'Search profiles' $edit
        $field -and $field.Current.HasKeyboardFocus -and
            $field.GetCurrentPattern($value).Current.Value -ceq 'fleet north' -and
            [IO.File]::Exists($env:W11TERM_TEST_COPY_FILE) -and
            (Read-ClipboardFixture) -ceq "test@127.0.0.1:$port"
    }
    if (@((Control @('list')).sessions).Count -ne 1) { throw 'Copying an address opened a pane' }
    $catalog.profiles.'Fleet North'.port = $newPort
    [IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 40))
    Press-Key 13
    $null = Wait-Until 'a changed endpoint is displayed before it can be accepted' {
        (Find-Element "Fleet North${dot}test@127.0.0.1:$newPort" $button -Visible) -and
            !(Find-Element $north $button -Visible)
    }
    Wait-Focus $origin
    if (@((Control @('list')).sessions).Count -ne 1) { throw 'A stale profile row opened a pane' }
    [IO.File]::WriteAllBytes($profiles, $original)
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'unchanged')
    Invoke-Button (Wait-Until 'copy a stale result' { Find-Element $copy $button -Visible })
    $null = Wait-Until 'a stale copy refreshes the address and keeps the search open' {
        (Find-Element $north $button -Visible) -and (Find-Element 'Search profiles' $edit).Current.HasKeyboardFocus
    }
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'unchanged') { throw 'A stale result changed the clipboard' }
    [IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 40))
    Edit-SearchResult 'Fleet North'
    $null = Wait-Until 'a stale edit refreshes the endpoint and keeps the finder open' {
        (Find-Element "Fleet North${dot}test@127.0.0.1:$newPort" $button -Visible) -and (Find-Element 'Search profiles' $edit -Visible) -and
            !(Find-Element 'Profile name' $edit)
    }
    [IO.File]::WriteAllBytes($profiles, $original)
    Press-Key 13
    $null = Wait-Until 'restore the original profile after the stale edit' { Find-Element $north $button -Visible }
    Select-Search ('^fleet FLTNRTH test@127.0.0.1:{0}$ !south' -f $port) $north
    $remote = Wait-Until 'the matching SSH profile opens in a new pane' {
        ((Control @('list')).sessions | Where-Object { $_.label -ceq 'Fleet North' -and $_.active }).id
    }
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready')

    Run-Palette $findProfile
    $field = Wait-PickerEditor 'Search profiles' 'the palette profile finder'
    $query = '^palette PLPSH !fleet type:local'
    Invoke-Button (Wait-Until 'preview the selection' { Find-Element 'Show profile details' $button -Visible })
    $field = Wait-PickerEditor 'Search profiles' 'profile details retain keyboard focus'
    $field.GetCurrentPattern($value).SetValue($query)
    $null = Wait-Until 'details follow the local profile match' {
        (Find-Element "Profile details${dot}Palette PowerShell") -and (Find-Element 'Local shell   powershell.exe') -and
            !(Find-Element 'Test saved SSH connection' $button)
    }
    Press-Key 0x74 # F5 is inert on a local profile
    Press-Key 0x70
    $null = Wait-Until 'profile syntax help retains the current fuzzy result' {
        $entry = Find-Element $copy $button -Visible
        $entry -and !$entry.Current.IsEnabled -and !(Find-Element 'Local shell   powershell.exe') -and
            (Find-Element 'Profile search syntax') -and (Find-Element "Palette PowerShell${dot}Local" $button -Visible)
    }
    Press-Key 0x70
    $null = Wait-Until 'F1 closes the profile syntax guide while retaining the query' {
        $editField = Find-Element 'Search profiles' $edit
        !(Find-Element 'Profile search syntax') -and $editField -and
            $editField.GetCurrentPattern($value).Current.Value -ceq $query
    }
    Press-Key 13
    $local = Wait-Until 'the selected local profile opens in another pane' {
        ((Control @('list')).sessions | Where-Object { $_.label -ceq 'Palette PowerShell' -and $_.active }).id
    }
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    $ids = @((Control @('list')).sessions.id)
    if ($ids.Count -ne 3 -or $origin -notin $ids -or $remote -notin $ids) {
        throw 'The profile finder changed the previous live panes'
    }

    $tabId = ((Control @('list')).sessions | Where-Object id -eq $local).tab_id
    $full = Wait-Until 'measured unsplit PowerShell' {
        $area = Control @('inspect','--pane',"$local")
        if ($area.pixel_width -gt 0 -and $area.pixel_height -gt 0) { $area }
    }
    Invoke-NativeMenuAction 'Pane layout' $findRight
    $field = Wait-PickerEditor 'Search profiles to split right' 'Pane layout'
    $field.GetCurrentPattern($value).SetValue('Fleet North')
    $null = Wait-Until 'the right split offers the SSH profile' { Find-Element $north $button -Visible }
    Press-Key 27
    $null = Wait-Until 'Escape closes the split finder' { !(Find-Element 'Search profiles to split right' $edit) }
    Wait-Focus $local
    if (@((Control @('list')).sessions).Count -ne $ids.Count) { throw 'Canceling the split created a pane' }

    Press-Key 0x7c # F13 opens the ordinary tab launcher.
    $field = Wait-PickerEditor 'Search profiles' 'a new tab before changing destination'
    $routeQuery = '^fleet\ 01$ | fltnrth'
    $field.GetCurrentPattern($value).SetValue($routeQuery)
    Press-Key 0x71 # F2
    $null = Wait-Until 'the first result is selected by default' {
        (Find-Element "Profile details${dot}Fleet 01") -and (Find-Element $north $button -Visible)
    }
    Press-Key 40
    $null = Wait-Until 'highlight the second SSH result' { Find-Element "Profile details${dot}Fleet North" }
    Press-Key 0x76 # F7 cycles from tab to window.
    $field = Wait-PickerEditor 'Search profiles for a new window' 'change destination from tab to window'
    if ($field.GetCurrentPattern($value).Current.Value -cne $routeQuery) { throw 'F7 changed the profile query' }
    Press-Key 0x76
    $field = Wait-PickerEditor 'Search profiles to split right' 'change destination from window to split'
    if ($field.GetCurrentPattern($value).Current.Value -cne $routeQuery -or
        !(Find-Element "Profile details${dot}Fleet North")) { throw 'Changing destination lost the selected profile' }
    if (@((Control @('list')).sessions).Count -ne $ids.Count) { throw 'Changing destination launched a session' }
    Press-Key 13
    $right = Wait-Until 'SSH opens on the PowerShell tab' {
        ((Control @('list')).sessions | Where-Object {
            $_.label -ceq 'Fleet North' -and $_.active -and $_.tab_id -eq $tabId
        }).id
    }
    $null = Control @('wait-for-text','--pane',"$right",'--timeout','15','ready')
    $rightArea = Wait-Until 'the right split divides the tab horizontally' {
        $left = Control @('inspect','--pane',"$local")
        $rightSize = Control @('inspect','--pane',"$right")
        if ($left.pixel_width -gt 0 -and $rightSize.pixel_width -gt 0 -and
            $left.pixel_width -lt $full.pixel_width -and $rightSize.pixel_width -lt $full.pixel_width -and
            $left.pixel_height -eq $rightSize.pixel_height) { $rightSize }
    }

    Run-Palette $findBelow
    $null = Wait-PickerEditor 'Search profiles to split below' 'the split-below palette action'
    Press-Key 27
    $null = Wait-Until 'cancel the lower split' { !(Find-Element 'Search profiles to split below' $edit) }
    Wait-Focus $right
    Press-Key 0x7f
    $field = Wait-PickerEditor 'Search profiles to split below' 'the lower split shortcut'
    $localQuery = "^palette 'local' !fleet"
    $field.GetCurrentPattern($value).SetValue($localQuery)
    $null = Wait-Until 'select the local result for a lower split' {
        Find-Element "Palette PowerShell${dot}Local" $button -Visible
    }
    Select-NativeComboItem 'Open profile in' 'New tab' -Close
    $null = Wait-PickerEditor 'Search profiles' 'choose a tab from the destination menu'
    Select-NativeComboItem 'Open profile in' 'Split below' -Close
    $field = Wait-PickerEditor 'Search profiles to split below' 'return to the lower split from the menu'
    if ($field.GetCurrentPattern($value).Current.Value -cne $localQuery) { throw 'The destination menu lost the local query' }
    Press-Key 13
    $below = Wait-Until 'another PowerShell opens below the SSH pane on the same tab' {
        ((Control @('list')).sessions | Where-Object {
            $_.label -ceq 'Palette PowerShell' -and $_.active -and $_.tab_id -eq $tabId -and $_.id -ne $local
        }).id
    }
    $null = Control @('wait-for-text','--pane',"$below",'--timeout','15','PS ')
    $null = Wait-Until 'the below split divides the right column vertically' {
        $upper = Control @('inspect','--pane',"$right")
        $lower = Control @('inspect','--pane',"$below")
        $upper.pixel_height -gt 0 -and $lower.pixel_height -gt 0 -and
            $upper.pixel_height -lt $rightArea.pixel_height -and $lower.pixel_height -lt $rightArea.pixel_height -and
            $upper.pixel_width -eq $lower.pixel_width
    }
    $ids += @($right, $below)

    # Both split and tab launchers can switch to an existing pane. Returning
    # from this scoped search must restore the original launch destination.
    Press-Key 0x7e
    $field = Wait-PickerEditor 'Search profiles to split right' 'the split launcher for open panes'
    $field.GetCurrentPattern($value).SetValue('!is:open fltnrth')
    $null = Wait-Until 'the closed profile filter excludes the open login' { Find-Element 'No matching profiles' }
    $field.GetCurrentPattern($value).SetValue('is:multiple fltnrth')
    $openNorth = 'Find 2 open panes for Fleet North'
    $null = Wait-Until 'the SSH count includes both the tab and the split' {
        Find-Element $openNorth $button -Visible
    }
    Press-Key 0x73 # F4
    $field = Wait-PickerEditor 'Find pane' 'only existing Fleet North panes'
    $null = Wait-Until 'two SSH panes in different tabs' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and $rows[0] -like '*Fleet North*Tab 2 / pane 1*' -and
            $rows[1] -like '*Fleet North*Tab 3 / pane 2*'
    }
    $field.GetCurrentPattern($value).SetValue('PowerShell')
    $null = Wait-Until 'another profile cannot escape the filter' {
        Find-Element 'No matching open panes for this profile. Press Escape to return.'
    }
    Press-Key 27
    $field = Wait-PickerEditor 'Search profiles to split right' 'Escape returns to the same split launcher'
    if ($field.GetCurrentPattern($value).Current.Value -cne 'is:multiple fltnrth') { throw 'Lost the original profile filter' }
    Wait-Focus $below
    Invoke-Button (Wait-Until 'open the SSH panes by count' { Find-Element $openNorth $button -Visible })
    $field = Wait-PickerEditor 'Find pane' 'filter existing SSH panes by location'
    $field.GetCurrentPattern($value).SetValue('^tab\ 2$')
    $null = Wait-Until 'one SSH pane on tab 2' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like '*Fleet North*Tab 2 / pane 1*'
    }
    Press-Key 13
    Wait-Focus $remote
    $field = Open-ProfileFinder
    $field.GetCurrentPattern($value).SetValue('plpsh')
    Invoke-Button (Wait-Until 'open the two local panes' {
        Find-Element 'Find 2 open panes for Palette PowerShell' $button -Visible
    })
    $field = Wait-PickerEditor 'Find pane' 'only the local profile panes'
    $null = Wait-Until 'two local results and no SSH panes' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and $rows[0] -like '*Palette PowerShell*' -and $rows[1] -like '*Palette PowerShell*'
    }
    Press-Key 40
    Press-Key 13
    Wait-Focus $below
    if (@((Control @('list')).sessions).Count -ne $ids.Count) { throw 'Viewing open panes launched a session' }

    $field = Open-ProfileFinder
    $field.GetCurrentPattern($value).SetValue('fltnrth')
    $null = Wait-Until 'saved SSH result for F5' { Find-Element $north $button -Visible }
    Press-Key 0x74
    $null = Wait-Until 'F5 checks the saved SSH login in its editor' {
        (Find-Element "SSH login succeeded for test@127.0.0.1 on port $port.") -and
            !(Find-Element 'Search profiles' $edit)
    }
    $null = Wait-Field 'Profile name' 'Fleet North'
    if (@((Control @('list')).sessions).Count -ne $ids.Count) { throw 'The saved login test started a session' }
    Cancel-Draft
    Wait-Focus $below

    Run-Palette 'Settings'
    $filter = Wait-Until 'profile filter in Settings' { Find-Element 'Filter profiles' $edit -Visible }
    $filter.SetFocus()
    $filter.GetCurrentPattern($value).SetValue('fixture-hidden')
    $null = Wait-Until 'Settings reports no matching profiles' {
        (Find-Element 'No profiles match this filter.') -and !(Find-Element 'Edit profile Fleet 04' $button)
    }
    $filter.GetCurrentPattern($value).SetValue('fleet-04.invalid')
    $null = Wait-Until 'Settings shows the same masked address as the finder' {
        (Find-Element "Fleet 04${dot}SSH user@fleet-04.invalid:22") -and (Find-Element 'Edit profile Fleet 04' $button)
    }
    $filter.GetCurrentPattern($value).SetValue('^palette pltpwsh ^local$')
    $null = Wait-Until 'Settings filters local profiles by name and kind' {
        (Find-Element 'Edit local profile Palette PowerShell' $button) -and
            !(Find-Element 'Edit profile Fleet North' $button)
    }
    $filter.GetCurrentPattern($value).SetValue('type:ssh auth:none !has:jump ^fleet 01$')
    $null = Wait-Until 'separate terms can match the profile name and the port suffix' {
        (Find-Element 'Edit profile Fleet 01' $button) -and (Find-Element 'Edit profile Fleet 03' $button)
    }
    $filter.GetCurrentPattern($value).SetValue($fleetOne)
    $null = Wait-Until 'Settings uses the same SSH constraints as the picker' {
        (Find-Element 'Edit profile Fleet 01' $button) -and
            !(Find-Element 'Edit profile Fleet 03' $button) -and
            !(Find-Element 'Edit profile Fleet North' $button)
    }
    $filter.GetCurrentPattern($value).SetValue('host:invalid$ user:ops port:22 via:^bastion.invalid$')
    $null = Wait-Until 'Settings uses the same SSH route filters as the picker' {
        (Find-Element 'Edit profile Fleet 02' $button) -and !(Find-Element 'Edit profile Fleet 01' $button)
    }
    $filter.GetCurrentPattern($value).SetValue('type:ssh is:multiple')
    $null = Wait-Until 'Settings includes the SSH pane count beside the matching profile' {
        (Find-Element "$north${dot}2 open") -and !(Find-Element 'Edit profile Fleet 01' $button)
    }
    $profileQuery = "fltnrth ^test@127.0.0.1 :$port" + '$ !local type:ssh !is:pinned is:open'
    $filter.GetCurrentPattern($value).SetValue($profileQuery)
    $null = Wait-Until 'the compound profile query finds only Fleet North' {
        (Find-Element 'Edit profile Fleet North' $button) -and
            !(Find-Element 'Edit local profile Palette PowerShell' $button) -and
            !(Find-Element 'Edit profile Fleet 01' $button)
    }
    Invoke-Button (Find-Element 'Show profile search syntax' $button)
    $null = Wait-Until 'profile syntax help preserves the query and match' {
        (Find-Element 'Profile search syntax') -and (Find-Element 'Edit profile Fleet North' $button) -and
            (Find-Element 'Filter profiles' $edit).GetCurrentPattern($value).Current.Value -ceq $profileQuery
    }
    Invoke-Button (Find-Element 'Hide profile search syntax' $button)
    $null = Wait-Until 'profile syntax help closes' { !(Find-Element 'Profile search syntax') }
    Invoke-Button (Wait-Until 'only the matching SSH profile can be edited' {
        $editProfile = Find-Element 'Edit profile Fleet North' $button
        if ($editProfile -and !(Find-Element 'Edit local profile Palette PowerShell' $button) -and
            !(Find-Element 'Edit profile Fleet 01' $button)) { $editProfile }
    })
    $null = Wait-Until 'the existing SSH profile opens with its saved values' {
        $name = Find-Element 'Profile name' $edit
        $hostField = Find-Element 'Host' $edit
        $portField = Find-Element 'Port' $edit
        $name -and $hostField -and $portField -and
            $name.GetCurrentPattern($value).Current.Value -ceq 'Fleet North' -and
            $hostField.GetCurrentPattern($value).Current.Value -ceq '127.0.0.1' -and
            $portField.GetCurrentPattern($value).Current.Value -ceq "$port"
    }
    # Both profile kinds should return to their existing draft even if the
    # displayed name or executable has already been changed in the editor.
    (Wait-Field 'Profile name' 'Fleet North').SetValue('Unsaved north')
    $null = Wait-Field 'Profile name' 'Unsaved north'
    $field = Open-ProfileFinder
    $field.GetCurrentPattern($value).SetValue('plpsh')
    Edit-SearchResult 'Palette PowerShell'
    $null = Wait-Field 'Profile name' 'Palette PowerShell'
    (Wait-Field 'Executable' 'powershell.exe').SetValue('draft.exe')
    $null = Wait-Field 'Executable' 'draft.exe'
    $field = Open-ProfileFinder
    $field.GetCurrentPattern($value).SetValue('fltnrth')
    $null = Wait-Until 'same profile with an unsaved draft' { Find-Element $north $button -Visible }
    Press-Key 0x74
    $null = Wait-Until 'F5 refuses to use an existing unsaved draft' {
        (Find-Element 'An editor is open for this profile. Press Ctrl+Enter to review it before testing.') -and
            (Find-Element 'Search profiles' $edit).Current.HasKeyboardFocus
    }
    Edit-SearchResult 'Fleet North'
    $null = Wait-Field 'Profile name' 'Unsaved north'
    $null = Wait-Field 'Port' "$port"
    $field = Open-ProfileFinder
    $field.GetCurrentPattern($value).SetValue('plpsh')
    Edit-SearchResult 'Palette PowerShell'
    $null = Wait-Field 'Executable' 'draft.exe'
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($profiles)) -cne [Convert]::ToBase64String($original)) {
        throw 'Opening an editor from search wrote to the saved catalog'
    }
    $afterEdit = @((Control @('list')).sessions.id | Sort-Object)
    if (($afterEdit -join ',') -cne (($ids | Sort-Object) -join ',')) {
        throw 'Editing from the filtered list changed the running sessions'
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
