[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$prefs = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
$prefs.shortcuts | Add-Member -NotePropertyName test_connection -NotePropertyValue 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($prefs | ConvertTo-Json -Depth 6))
$profiles = Join-Path $State 'profiles.json'
$peer = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'
$button = [System.Windows.Automation.ControlType]::Button
$combo = [System.Windows.Automation.ControlType]::ComboBox
$edit = [System.Windows.Automation.ControlType]::Edit
$tabItem = [System.Windows.Automation.ControlType]::TabItem
$dot = " $([char]0xb7) "
$saveOnly = 'Save profile without connecting'

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Set-Field([string]$Name, [string]$Text) {
    $null = Wait-Until "'$Name' contains the entered value" {
        $element = Find-Element $Name $edit
        if (!$element) { return }
        $field = $element.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
        if ($field.Current.Value -ceq $Text) { return $true }
        $field.SetValue($Text)
    }
}
function Get-DraftValue([string]$Name) {
    $field = Find-Element $Name $edit
    if ($field) { $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value }
}
function Wait-ProblemField([string]$Section, [string]$Name) {
    try {
        $null = Wait-Until "validation reveals '$Name'" {
            if ($Section -and (Get-NativeExpander $Section).Current.ExpandCollapseState -ne 'Expanded') { return }
            $field = Find-Element $Name $edit -Visible
            # A background fixture can scroll but does not own the desktop keyboard.
            $field -and ([FixtureMessages]::GetForegroundWindow() -ne $window -or $field.Current.HasKeyboardFocus)
        }
    } catch {
        $field = Find-Element $Name $edit
        $state = if ($Section) { (Get-NativeExpander $Section).Current.ExpandCollapseState }
        throw "$_ Section=$state, field=$($field.Current.BoundingRectangle), offscreen=$($field.Current.IsOffscreen), focused=$($field.Current.HasKeyboardFocus). Labels: $((Get-NativeTextLabels) -join ', ')"
    }
}
function Wait-Actions([bool]$Enabled) {
    $null = Wait-Until "save only enabled=$Enabled even when scrolled away" {
        $item = Find-Element $saveOnly $button
        $item -and $item.Current.IsEnabled -eq $Enabled
    }
    foreach ($name in 'Save and connect','Connect without saving') {
        $null = Wait-Until "visible '$name' enabled=$Enabled" {
            $item = Find-Element $name $button -Visible
            $item -and $item.Current.IsEnabled -eq $Enabled
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"'),'--cols','80','--rows','24') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    Invoke-Button (Get-NativeMenuAction 'New tab' ('New Profile' + [char]0x2026))
    foreach ($name in 'Profile name','Host','Port','User') {
        $null = Wait-Until "visible '$name' before scrolling" { Find-Element $name $edit -Visible }
    }
    $null = Wait-Until 'authentication before scrolling' { Find-Element 'Authentication' $combo -Visible }
    $null = Wait-Until 'save without connecting beside the name' {
        $item = Find-Element $saveOnly $button -Visible
        $name = Find-Element 'Profile name' $edit -Visible
        $item -and $name -and $item.Current.BoundingRectangle.Left -ge $name.Current.BoundingRectangle.Right -and
            [Math]::Abs($item.Current.BoundingRectangle.Bottom - $name.Current.BoundingRectangle.Bottom) -lt 4
    }
    $null = Wait-Until 'test connection before scrolling' { Find-Element 'Test connection' $button -Visible }
    Wait-Actions $true
    foreach ($name in 'Connection settings','Terminal and appearance','Device key','Game and sound','SSH jump hosts') {
        $null = Wait-Until "initially collapsed '$name'" {
            (Get-NativeExpander $name).Current.ExpandCollapseState -eq 'Collapsed'
        }
    }

    Click 'Save and connect'
    $null = Wait-Until 'visible missing name error' { Find-Element 'Enter a profile name' -Visible }
    Wait-ProblemField '' 'Profile name'
    Press-Key 0x7c # F13 validates the current profile without requiring a name.
    Wait-ProblemField '' 'Host'
    $original = [IO.File]::ReadAllText($profiles)
    $login = "$($peer.user)@$($peer.host)"
    Set-Field 'Host' "ssh $login uptime"
    Wait-Actions $false
    $null = Wait-Until 'reject a remote command before filling in any fields' {
        (Find-Element 'Enter one SSH destination and omit the remote command' -Visible) -and
            !(Find-Element 'Fill fields' $button)
    }
    $key = 'keys\my key'
    Set-Field 'Host' ('ssh -p ' + $peer.port + ' -i "' + $key + '" ' + $login)
    $null = Wait-Until 'review the address and private key before applying them' {
        $summary = "Use ${login}:$($peer.port)?`nPrivate key $([char]0xb7) $key"
        (Find-Element $summary -Visible) -and (Find-Element 'Fill fields' $button -Visible) -and
            !(Find-Element 'Test connection' $button).Current.IsEnabled
    }
    Click 'Fill fields'
    Wait-Actions $true
    foreach ($field in 'Host','User','Port','Private key file') {
        $value = if ($field -eq 'Private key file') { $key } else { $peer.$field }
        $null = Wait-Until "pasted command fills $field" {
            $item = Find-Element $field $edit
            $item -and $item.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $value
        }
    }
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Filling in a command wrote the profile catalog' }
    Set-Field 'Private key file' ''
    Click 'Test connection'
    $null = Wait-Until 'visible missing key error' { Find-Element 'Enter the private key file path' -Visible }
    Wait-ProblemField '' 'Private key file'
    Select-NativeComboItem 'Authentication' 'None (keyless server)' -Close
    $null = Wait-Until 'irrelevant key error cleared' {
        !(Find-Element 'Private key file' $edit) -and !(Find-Element 'Enter the private key file path')
    }

    Set-NativeExpansion 'Connection settings' $true
    $original = [IO.File]::ReadAllText($profiles)
    # An accepted TCP connection with no SSH greeting must stay cancellable.
    $stalled = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $stalled.Start()
    try {
        Set-Field 'Port' $stalled.LocalEndpoint.Port
        Run-Palette 'Test connection    F13' -Enter
        $null = Wait-Until 'local server receives an SSH attempt' { $stalled.Pending() }
        $endpoint = "$($peer.user)@$($peer.host):$($stalled.LocalEndpoint.Port)"
        $null = Wait-Until 'the footer identifies the stalled SSH handshake and endpoint' {
            Get-NativeTextLabels | Where-Object { $_ -like "Exchanging SSH keys*Destination*$endpoint*" }
        }
        Set-Field 'Profile name' 'Naming during login'
        $null = Wait-Until 'the draft tab shows progress without copying handshake details' {
            $item = Find-Element "New${dot}Naming during login" $tabItem
            $item -and $item.Current.HelpText -ceq "Draft${dot}Testing${dot}$endpoint"
        }
        Wait-Actions $false
        Click 'Cancel test'
        Wait-Actions $true
        $null = Wait-Until 'cancelling removes the test label' {
            $item = Find-Element "New${dot}Naming during login" $tabItem
            $item -and $item.Current.HelpText -ceq "Draft${dot}$endpoint"
        }
        $null = Wait-Until 'cancelling clears the handshake progress' {
            !(Get-NativeTextLabels | Where-Object { $_ -like '*Exchanging SSH keys*' })
        }
        Press-Key 0x7c
        $null = Wait-Until 'the next login reaches the local server' {
            Get-NativeTextLabels | Where-Object { $_ -like "Exchanging SSH keys*Destination*$endpoint*" }
        }
        Run-Palette ('Find tab' + [char]0x2026)
        Set-Field 'Search tabs' 'draft naming'
        $rowTitle = "New${dot}Naming during login${dot}Draft${dot}"
        $rowEnd = "${dot}$endpoint    Tab 2${dot}Current"
        $null = Wait-Until 'the picker shows a live connection test' {
            Find-Element "${rowTitle}Testing$rowEnd" $button
        }
        $stalled.Stop()
        $null = Wait-Until 'the open picker updates when the test ends' {
            Find-Element "${rowTitle}Test failed$rowEnd" $button
        }
        Press-Key 27
        $null = Wait-Until 'back in the profile editor' { !(Find-Element 'Search tabs' $edit) }
        Set-Field 'Profile name' ''
        Set-Field 'Port' $peer.port
    } finally { $stalled.Stop() }
    Set-Field 'Host fingerprint' ('SHA256:' + ('A' * 43))
    Click 'Test connection'
    $null = Wait-Until 'connection test refuses a different host key' {
        Get-NativeTextLabels | Where-Object {
            $_ -like 'Connection test failed*Exchanging SSH keys*Destination*ms in this step*host key mismatch*'
        }
    }
    $firstTitle = "New${dot}$($peer.host):$($peer.port)"
    $null = Wait-Until 'the draft tab reports failure without copying the error' {
        $item = Find-Element $firstTitle $tabItem
        $item -and $item.Current.HelpText -ceq "Draft${dot}Test failed${dot}${login}:$($peer.port)"
    }
    $null = Wait-Until 'failure timings are collapsed and no route was verified' {
        (Get-NativeExpander 'Failed SSH test timings').Current.ExpandCollapseState -eq 'Collapsed' -and
            !(Get-NativeExpander 'Verified SSH route')
    }
    Set-NativeExpansion 'Failed SSH test timings' $true
    $null = Wait-Until 'a host key mismatch stops before authentication' {
        Get-NativeTextLabels | Where-Object {
            $_ -like 'SSH setup*ms*Destination*TCP*ms*Key exchange*ms (failed)' -and
                $_ -notlike '*Authentication*' -and $_ -notlike '*SHA256:*'
        }
    }
    Set-Field 'Host fingerprint' $peer.host_key
    $null = Wait-Until 'fixing the fingerprint clears old timings' { !(Get-NativeExpander 'Failed SSH test timings') }
    $saveTop = (Find-Element 'Save and connect' $button -Visible).Current.BoundingRectangle.Top
    $search = @{ scroll = $null }
    $null = Wait-Until 'host fingerprint scrolled into view with save still in place' {
        $field = Find-Element 'Host fingerprint' $edit
        if (!$field -or $field.Current.IsOffscreen) {
            Move-NativeControlIntoView $field $search
            return
        }
        $save = Find-Element 'Save and connect' $button -Visible
        $save -and $save.Current.BoundingRectangle.Top -eq $saveTop
    }
    Set-Field 'Remote starting directory' 'relative'
    Set-NativeExpansion 'Connection settings' $false
    Click 'Test connection'
    Wait-ProblemField 'Connection settings' 'Remote starting directory'
    $null = Wait-Until 'a relative path is rejected before SSH login' {
        Get-NativeTextLabels | Where-Object { $_ -like '*absolute remote directory*' }
    }
    Set-Field 'Remote starting directory' "/srv/Pilot's Work"
    Set-Field 'Port' '65536'
    Click 'Connect without saving'
    Wait-ProblemField '' 'Port'
    Set-Field 'Port' $peer.port
    Set-Field 'Unanswered keepalives allowed' '0'
    Set-NativeExpansion 'Connection settings' $false
    Click 'Connect without saving'
    Wait-ProblemField 'Connection settings' 'Unanswered keepalives allowed'
    Set-Field 'Unanswered keepalives allowed' '2'
    Set-NativeExpansion 'Connection settings' $false
    Select-NativeComboItem 'Authentication' 'Password' -Close
    Click 'Test connection'
    $password = Wait-Until 'password challenge during test login' {
        $password = Find-Element 'Password' $edit -Visible
        if ($password -and $password.Current.IsPassword) { $password }
    }
    # Use the Cancel button in the password dialog, not the profile footer.
    $walker = [System.Windows.Automation.TreeWalker]::RawViewWalker
    $cancel = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, 'Cancel')
    $ancestor = $walker.GetParent($password)
    while ($ancestor -and $ancestor.Current.ProcessId -eq $app.Id) {
        $choice = $ancestor.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cancel)
        if ($choice) { break }
        $ancestor = $walker.GetParent($ancestor)
    }
    Invoke-Button $choice
    try {
        $null = Wait-Until 'cancelled authentication reported in the editor' {
            Get-NativeTextLabels | Where-Object { $_ -like '*Authenticating SSH user*Destination*ms in this step*authentication cancelled*' }
        }
    } catch {
        throw "$_ Visible feedback: $((Get-NativeTextLabels) -join ' | ')"
    }
    Select-NativeComboItem 'Authentication' 'None (keyless server)' -Close
    Click 'Test connection'
    $success = "SSH login succeeded for $($peer.user)@$($peer.host) on port $($peer.port)."
    $null = Wait-Until 'a successful SSH login without naming the profile' { Find-Element $success -Visible }
    $null = Wait-Until 'verified route starts collapsed' {
        (Get-NativeExpander 'Verified SSH route').Current.ExpandCollapseState -eq 'Collapsed'
    }
    Set-NativeExpansion 'Verified SSH route' $true
    $null = Wait-Until 'verified route includes setup times for each SSH step' {
        Get-NativeTextLabels | Where-Object { $_ -like 'SSH setup*ms*Destination*TCP*ms*Key exchange*ms*Authentication*ms' }
    }
    $null = Wait-Until 'verified destination details available after disconnect' {
        (Find-Element "Host key   $($peer.host_key)") -and
            (Find-Element 'Authentication   None') -and
            (Get-NativeTextLabels | Where-Object { $_ -like 'Cipher   *' })
    }
    $search = @{ scroll = $null }
    $null = Wait-Until 'the host fingerprint can be selected without the label' {
        try {
            $hostKey = Find-Element "Host key   $($peer.host_key)"
            if (!$hostKey -or $hostKey.Current.IsOffscreen) {
                Move-NativeControlIntoView $hostKey $search
                return
            }
            $pattern = $hostKey.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
            # The native WinUI TextBlock provider does not implement FindText.
            $range = $pattern.DocumentRange
            $null = $range.MoveEndpointByUnit([System.Windows.Automation.Text.TextPatternRangeEndpoint]::Start,
                [System.Windows.Automation.Text.TextUnit]::Character, 'Host key   '.Length)
            $range.Select()
            (@($pattern.GetSelection() | ForEach-Object { $_.GetText(-1) }) -join '') -ceq $peer.host_key
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            $search.scroll = $null
        }
    }
    if ([IO.File]::ReadAllText($profiles) -cne $original -or @((Control @('list')).sessions).Count -ne 1) {
        throw 'Testing a connection changed the catalog or opened a terminal'
    }
    $secondTitle = "New $([char]0xb7) Build farm"
    Invoke-Button (Get-NativeMenuAction 'New tab' ('New Profile' + [char]0x2026))
    $null = Wait-Until "the tested draft keeps the tab title '$firstTitle'" { Find-Element $firstTitle $tabItem }
    $null = Wait-Until 'a second new profile starts with empty fields and no test result' {
        $field = Find-Element 'Host' $edit
        $field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq '' -and
            !(Find-Element $success)
    }
    $null = Wait-Until 'a fresh form starts scrolled to the host field' { Find-Element 'Host' $edit -Visible }
    Set-Field 'Host' 'build.example'
    Set-Field 'User' 'ops'
    Set-Field 'Profile name' 'Build farm'
    $null = Wait-Until 'the named draft tab identifies its address in the tooltip' {
        $item = Find-Element $secondTitle $tabItem
        $item -and $item.Current.HelpText -ceq "Draft${dot}ops@build.example:22"
    }
    Run-Palette ('Find tab' + [char]0x2026)
    Set-Field 'Search tabs' 'farm ops@build'
    $null = Wait-Until 'a named draft matches its address and title together' {
        Find-Element "$secondTitle${dot}Draft${dot}ops@build.example:22    Tab 3${dot}Current" $button
    }
    Press-Key 0x73 # F4 on a draft must leave tab search open
    Set-Field 'Search tabs' "draft passed ${login}:$($peer.port)"
    Click "$firstTitle${dot}Draft${dot}Test passed${dot}${login}:$($peer.port)    Tab 2"
    $null = Wait-Until 'the first draft keeps its tested route independently' {
        (Find-Element $success -Visible) -and
            (Get-NativeExpander 'Verified SSH route').Current.ExpandCollapseState -eq 'Expanded'
    }
    if ([IO.File]::ReadAllText($profiles) -cne $original -or @((Control @('list')).sessions).Count -ne 1) {
        throw 'Finding a draft saved a profile or started a terminal'
    }
    Click $saveOnly
    $null = Wait-Until 'a missing name takes priority over the login result' {
        Find-Element 'Enter a profile name' -Visible
    }
    Wait-ProblemField '' 'Profile name'
    Set-Field 'Profile name' 'New test profile'
    Set-NativeExpansion 'Terminal and appearance' $true
    Set-Field 'Terminal text size' 'bad'
    Set-NativeExpansion 'Terminal and appearance' $false
    Click $saveOnly
    Wait-ProblemField 'Terminal and appearance' 'Terminal text size'
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Saved a profile with an invalid text size' }
    Set-Field 'Terminal text size' '14'
    Set-Field 'Scrollback lines' '4000'
    Select-NativeComboItem 'Tab color' 'Blue' -Close
    Set-NativeExpansion 'Terminal and appearance' $false
    $null = Wait-Until 'naming and styling a tested profile keeps the expanded verification' {
        (Find-Element $success -Visible) -and
            (Get-NativeExpander 'Verified SSH route').Current.ExpandCollapseState -eq 'Expanded' -and
            (Find-Element "Host key   $($peer.host_key)")
    }
    Set-Field 'User' 'changed'
    $null = Wait-Until 'editing the destination clears the previous test result' {
        !(Find-Element $success) -and !(Get-NativeExpander 'Verified SSH route')
    }
    Set-Field 'User' $peer.user
    Set-NativeExpansion 'SSH jump hosts' $true
    Wait-Actions $true
    Click 'Add jump host'
    Set-Field 'Jump host address' 'unfinished.example'
    Set-NativeExpansion 'SSH jump hosts' $false
    Wait-Actions $false
    if ((Find-Element 'Test connection' $button).Current.IsEnabled) {
        throw 'Testing is allowed while a jump edit is pending'
    }
    Press-Key 0x7c
    $search = Open-Palette 'Test connection'
    $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Test connection')
    $null = Wait-Until 'a pending jump edit also blocks the palette test command' {
        $item = Find-Element 'Test connection    F13' $button
        $item -and !$item.Current.IsEnabled
    }
    Press-Key 27
    $null = Wait-Until 'return to the pending jump edit' { !(Find-Element 'Search commands' $edit) }
    $null = Wait-Until 'visible explanation and recovery for a collapsed, pending jump host' {
        (Find-Element 'Apply the pending edit in SSH jump hosts or discard it here.' -Visible) -and
            (Find-Element 'Discard jump edit' $button -Visible)
    }
    Click 'Show jump edit'
    Wait-ProblemField 'SSH jump hosts' 'Jump host address'
    Wait-Actions $false
    Set-NativeExpansion 'SSH jump hosts' $false
    Run-Palette 'Close tab    Ctrl+Shift+W'
    Click 'Resume draft'
    $null = Wait-Until 'resume the pending hop without saving it' {
        !(Find-Element 'Discard and close' $button) -and (Find-Element 'Discard jump edit' $button)
    }
    Wait-ProblemField 'SSH jump hosts' 'Jump host address'
    $null = Wait-Until 'unsaved jump address survived tab close' {
        $field = Find-Element 'Jump host address' $edit
        $field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'unfinished.example'
    }
    Set-NativeExpansion 'SSH jump hosts' $false
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Resuming the jump host changed the profile file' }
    Click 'Discard jump edit'
    Wait-Actions $true
    if (Find-Element 'Show jump edit' $button) { throw 'Jump shortcut survived cancellation' }
    Set-NativeExpansion 'Saved local forwards' $true
    Wait-Actions $true
    Set-Field 'Saved forward Windows port' '15432'
    Set-NativeExpansion 'Saved local forwards' $false
    Wait-Actions $false
    $null = Wait-Until 'collapsed forward explains the missing remote port' {
        (Find-Element 'Enter a remote port from 1 to 65535 for this forward.' -Visible) -and
            (Find-Element 'Clear ports' $button -Visible) -and
            !(Find-Element 'Test connection' $button).Current.IsEnabled
    }
    Click 'Show forward'
    Wait-ProblemField 'Saved local forwards' 'Saved forward remote port'
    Set-Field 'Saved forward remote port' '5432'
    Set-NativeExpansion 'Saved local forwards' $false
    $null = Wait-Until 'complete pair still needs confirmation' {
        Find-Element 'Choose Add saved forward to keep this port pair.' -Visible
    }
    Wait-Actions $false
    Run-Palette 'Close tab    Ctrl+Shift+W'
    Click 'Resume draft'
    Wait-ProblemField 'Saved local forwards' 'Saved forward Windows port'
    foreach ($port in @(@('Windows','15432'),@('remote','5432'))) {
        $field = Find-Element "Saved forward $($port[0]) port" $edit
        if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $port[1]) {
            throw 'Returning to an unfinished forward changed a port'
        }
    }
    Click 'Clear ports'
    Wait-Actions $true
    if (Find-Element 'Show forward' $button) { throw 'Forward shortcut survived clearing the inputs' }
    Click 'Save and connect'
    $pane = Wait-Until 'saved SSH pane' {
        ((Control @('list')).sessions | Where-Object label -eq 'New test profile').id
    }
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','workspace-command-started')
    $saved = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'New test profile'
    if ($saved.local_forwards) { throw 'Clearing the port fields left a saved forward' }
    if ($saved.remote_starting_directory -cne "/srv/Pilot's Work") {
        throw 'Save and connect lost the remote starting directory'
    }
    if ($saved.proxy_jump -or $saved.host_key -cne $peer.host_key -or $saved.auth -cne 'none') {
        throw 'Discarding the pending hop changed the destination or saved a jump host'
    }

    $original = [IO.File]::ReadAllText($profiles)
    Run-Palette 'Settings'
    Click 'Edit profile New test profile'
    foreach ($user in 'edited','copied') {
        if ($user -eq 'copied') {
            Click ('Duplicate saved profile' + [char]0x2026)
            $null = Wait-Until 'duplicate profile form' { Find-Element 'Duplicate Profile' }
        }
        Set-Field 'User' $user
        Click 'Test connection'
        $expected = "SSH login succeeded for ${user}@$($peer.host) on port $($peer.port)."
        $null = Wait-Until "the $user draft uses its unsaved login" { Find-Element $expected -Visible }
        if ([IO.File]::ReadAllText($profiles) -cne $original) {
            throw "Testing the $user draft modified the profile catalog"
        }
    }
    Click 'Save profile changes'
    $null = Wait-Until 'saving a tested copy replaces the login result' {
        (Find-Element 'Changes saved.' -Visible) -and !(Find-Element $expected)
    }

    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    try {
        $original = [IO.File]::ReadAllText($profiles)
        $sessions = @((Control @('list')).sessions).Count
        Invoke-Button (Get-NativeMenuAction 'New tab' ('New Profile' + [char]0x2026))
        $null = Wait-Until 'new profile is ready for offline entry' { Find-Element $saveOnly $button -Visible }
        Set-Field 'Profile name' 'New test profile'
        Set-Field 'Host' '127.0.0.1'
        Set-Field 'Port' $listener.LocalEndpoint.Port
        Set-Field 'User' 'offline'
        Select-NativeComboItem 'Authentication' 'None (keyless server)' -Close
        Click $saveOnly
        $null = Wait-Until 'saving offline refuses an existing name' {
            Find-Element 'Profile New test profile already exists' -Visible
        }
        if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'An offline save replaced an existing profile' }
        Set-Field 'Profile name' 'Offline profile'
        Set-NativeExpansion 'Connection settings' $true
        $disconnectAlert = 'Notify when SSH disconnects or reconnects'
        (Wait-CheckBox 'Reconnect after a network interruption' On).Toggle()
        $null = Wait-CheckBox 'Reconnect after a network interruption' Off
        (Wait-CheckBox $disconnectAlert Off).Toggle()
        $null = Wait-CheckBox $disconnectAlert On
        Set-NativeExpansion 'Connection settings' $false
        Click $saveOnly
        $null = Wait-Until 'saving keeps the editor open on the stored profile' {
            (Find-Element 'Changes saved.' -Visible) -and (Find-Element 'Save profile changes' $button -Visible) -and
                !(Find-Element $saveOnly $button)
        }
        Set-Field 'User' 'corrected'
        Click 'Save profile changes'
        $null = Wait-Until 'subsequent changes update the same profile' { Find-Element 'Changes saved.' -Visible }
        $stored = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'Offline profile'
        if ($stored.user -cne 'corrected' -or $stored.port -ne $listener.LocalEndpoint.Port -or
            $stored.player.reconnect -or !$stored.player.notify_on_disconnect -or
            @((Control @('list')).sessions).Count -ne $sessions -or $listener.Pending()) {
            throw 'Saving offline lost the form values, created a pane or contacted the server'
        }
        $null = Wait-Until 'saved profile title' { Find-Element 'Edit Offline profile' $tabItem }
        Run-Palette 'Close tab    Ctrl+Shift+W'
        $null = Wait-Until 'a saved SSH profile closes without another prompt' {
            !(Find-Element 'Edit Offline profile' $tabItem) -and !(Find-Element 'Discard and close' $button)
        }
        Run-Palette ('Find unsaved drafts' + [char]0x2026)
        $field = Wait-PickerEditor 'Search unsaved drafts' 'find an unsaved profile in another tab'
        $sourceRow = "Resume SSH profile${dot}New test profile${dot}tab 5"
        $buildRow = "Resume SSH profile${dot}Build farm${dot}tab 3"
        $null = Wait-Until 'the edited profile and unsaved new profile remain' {
            (Find-Element $sourceRow $button) -and (Find-Element $buildRow $button)
        }
        if (Find-Element "Resume SSH profile${dot}New test profile copy${dot}tab 6" $button) {
            throw 'The finder still lists the saved copy'
        }
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('New test profile')
        $null = Wait-Until 'filtered to the original profile' { !(Find-Element $buildRow $button) }
        Invoke-PaletteResult $sourceRow -Enter
        $null = Wait-Until 'returned to the edited source without starting a login' {
            $userField = Find-Element 'User' $edit
            $userField -and $userField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'edited'
        }
        if ($listener.Pending() -or @((Control @('list')).sessions).Count -ne $sessions) {
            throw 'Finding an unsaved profile opened a connection'
        }
    } finally { $listener.Stop() }

    # Only "test" has a live pane on this host. The resumed "edited" draft
    # already passed Test connection, which must not have looked up a home.
    $original = [IO.File]::ReadAllText($profiles)
    $verify = 'Verify SSH account and home'
    Set-NativeExpansion 'SSH dotfiles' $true
    $null = Wait-Until 'a tested draft without its own SSH pane offers account verification' {
        (Find-Element "SSH login succeeded for edited@$($peer.host) on port $($peer.port).") -and
            (Find-Element $verify $button) -and !(Find-Element 'Use connected SSH account' $button) -and
            (Get-DraftValue 'Dotfiles host-key fingerprint') -ceq '' -and
            (Get-DraftValue 'Remote SFTP home') -ceq ''
    }
    Click $verify
    $null = Wait-Until 'verification fills the draft key and SFTP home without approving sync' {
        $disable = Find-Element 'Disable dotfiles sync' $button
        $disable -and !$disable.Current.IsEnabled -and !(Find-Element $verify $button) -and
            (Get-DraftValue 'Dotfiles host-key fingerprint') -ceq $peer.host_key -and
            (Get-DraftValue 'Remote SFTP home') -ceq '/home/edited' -and
            (Get-DraftValue 'Dotfiles bundle') -ceq ''
    }
    Set-NativeExpansion 'SSH dotfiles' $false
    Set-NativeExpansion 'SSH tools' $true
    $reuse = 'Reuse verified SSH account for tools'
    $null = Wait-Until 'the checked home is offered for tools without editing the other section' {
        (Find-Element $reuse $button) -and !(Find-Element 'Verify SSH account and home for tools' $button) -and
            (Get-DraftValue 'Tool bundle SFTP home') -ceq '' -and
            (Get-DraftValue 'Tool bundle host-key fingerprint') -ceq ''
    }
    Click $reuse
    $null = Wait-Until 'reusing the checked login fills both tool fields and keeps sync off' {
        $disable = Find-Element 'Disable tool sync' $button
        $disable -and !$disable.Current.IsEnabled -and !(Find-Element $reuse $button) -and
            (Get-DraftValue 'Tool bundle host-key fingerprint') -ceq $peer.host_key -and
            (Get-DraftValue 'Tool bundle SFTP home') -ceq '/home/edited'
    }
    if ([IO.File]::ReadAllText($profiles) -cne $original -or @((Control @('list')).sessions).Count -ne $sessions) {
        throw 'Verifying the SSH account changed the profile catalog or opened a terminal'
    }
} finally {
    Close-FixtureApp $app
}
