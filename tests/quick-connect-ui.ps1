param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.shortcuts.test_connection = 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))

$env:USERPROFILE = Join-Path $State 'ssh-home'
$null = [IO.Directory]::CreateDirectory((Join-Path $env:USERPROFILE '.ssh'))
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$elevated = [Security.Principal.WindowsPrincipal]::new($identity).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator
)
$known = if ($elevated) {
    Join-Path $env:W11TERM_DATA_DIR 'known_hosts'
} else {
    Join-Path $env:USERPROFILE '.ssh/known_hosts'
}
$before = [IO.File]::ReadAllText($profiles)
$peer = ($before | ConvertFrom-Json).profiles.'palette-ssh'
$endpoint = "$($peer.user)@$($peer.host):$($peer.port)"
$recentHistory = Join-Path $env:W11TERM_DATA_DIR 'recent-ssh-addresses.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'selection-clipboard.txt'
$label = 'Quick connect' + [char]0x2026
$newProfile = 'New Profile' + [char]0x2026
$selectionAction = 'Quick connect from selected address'
$directoryName = 'Remote starting directory'
$startingDirectory = '/srv/Pilot''s Work'
$menu = [System.Windows.Automation.ControlType]::MenuItem
$edit = [System.Windows.Automation.ControlType]::Edit
$combo = [System.Windows.Automation.ControlType]::ComboBox
$tab = [System.Windows.Automation.ControlType]::TabItem
$item = [System.Windows.Automation.ControlType]::ListItem
$value = [System.Windows.Automation.ValuePattern]::Pattern

function Click([string]$Name, $Type = $button) {
    Invoke-Button (Wait-Until "enabled '$Name' control" {
        $control = Find-Element $Name $Type
        if ($control -and $control.Current.IsEnabled) { $control }
    })
}
function Address {
    $caller = $MyInvocation.ScriptLineNumber
    try {
        Wait-Until "SSH destination focus requested at line $caller" {
            $field = Find-Element 'SSH destination' $edit
            if ($field -and ([FixtureMessages]::GetForegroundWindow() -ne $window -or $field.Current.HasKeyboardFocus)) {
                $field.GetCurrentPattern($value)
            }
        }
    } catch {
        $mounted = $null -ne (Find-Element 'SSH destination' $edit)
        $focused = [System.Windows.Automation.AutomationElement]::FocusedElement
        $focus = if ($focused -and $focused.Current.ProcessId -eq $app.Id) { $focused.Current.Name } else { '(outside fixture)' }
        throw "$_ Address mounted: $mounted. Foreground HWND: $([FixtureMessages]::GetForegroundWindow()), fixture HWND: $window. Focus: $focus"
    }
}
function Directory {
    Wait-Until 'remote starting directory field' {
        $field = Find-Element $directoryName $edit
        if ($field) { $field.GetCurrentPattern($value) }
    }
}
function Wait-RecentAddressMenuClosed {
    # Invoking a menu item can update the form before WinUI has dismissed
    # the flyout. Quick Connect restores focus after that close animation.
    # A background fixture may never own keyboard focus, so also require
    # the menu to stay closed through the 200 ms focus handoff.
    $settled = [Diagnostics.Stopwatch]::new()
    $null = Wait-Until 'recent addresses flyout closes and returns to the SSH field' {
        try {
            $field = Find-Element 'SSH destination' $edit -Visible
            if (!$field -or (Find-Element 'Clear recent addresses' $menu -Visible) -or
                (Find-Element 'Forget address' $menu -Visible) -or
                ([FixtureMessages]::GetForegroundWindow() -eq $window -and !$field.Current.HasKeyboardFocus)) {
                $settled.Reset()
                return
            }
            if (!$settled.IsRunning) { $settled.Start() }
            $settled.ElapsedMilliseconds -ge 200
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
            $settled.Reset()
        }
    }
}
function Stop-Fixture {
    Close-FixtureApp $app
}
function Wait-Control {
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
}
function Wait-Connected([string]$Ready = 'ready') {
    $id = Wait-Until 'one-off SSH tab becomes the active pane' {
        $pane = Sessions | Where-Object { $_.active -and $_.label -ceq $endpoint }
        if ($pane) { $pane.id }
    }
    Wait-Text $id $Ready
    Send-Remote $id 'quick-connect-echo'
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    Wait-Control
    Click 'New tab'
    Click $label $menu
    $null = Address
    $null = Wait-Until 'empty Quick Connect cannot start an SSH test' {
        $item = Find-Element 'Test connection' $button -Visible
        $item -and !$item.Current.IsEnabled
    }
    Run-Palette 'Close tab    F10'
    $null = Wait-Until 'empty Quick Connect closed without confirmation' { !(Find-Element 'Quick connect' $tab) }
    Run-Palette $label
    (Address).SetValue("ssh://$endpoint/path")
    Click 'Connect'
    $null = Wait-Until 'invalid address message' { Find-Element 'Enter an SSH address without spaces, a path, query, or fragment' }
    if ([IO.File]::Exists($recentHistory)) { throw 'An invalid address entered recent history' }

    Run-Palette 'Close tab    F10'
    Click 'Resume draft'
    $null = Wait-Until 'close review dismissed' { !(Find-Element 'Discard and close' $button) }
    if ((Address).Current.Value -cne "ssh://$endpoint/path") { throw 'Close review lost the incomplete SSH address' }
    Run-PaletteAfterDialog 'Close tab    F10'
    Click 'Discard and close'
    $null = Wait-Until 'discarded Quick Connect tab closed' { !(Find-Element 'Quick connect' $tab) }
    Run-PaletteAfterDialog $label
    (Address).SetValue("ssh://$endpoint/path")

    Press-Key 0x77 # Select the original terminal lab tab.
    $null = Wait-Until 'Quick Connect editor hidden' { !(Find-Element 'SSH destination' $edit) }
    $draft = Wait-Until 'the inactive Quick Connect tab' { Find-Element 'Quick connect' $tab }
    $draft.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    if ((Address).Current.Value -cne "ssh://$endpoint/path") { throw 'Selecting the tab changed the address' }
    Press-Key 0x77
    $null = Wait-Until 'the draft is back in the background' { !(Find-Element 'SSH destination' $edit) }
    Run-Palette $label
    $address = Address
    if ($address.Current.Value -cne "ssh://$endpoint/path") { throw 'The palette did not reopen the current draft' }
    $unsupported = "ssh ssh://$endpoint uptime"
    $address.SetValue($unsupported)
    Click 'Review SSH command'
    $null = Wait-Until 'remote command is rejected' {
        Find-Element 'Enter one SSH destination and omit the remote command'
    }
    if ((Address).Current.Value -cne $unsupported -or (Find-Element 'Connect' $button).Current.IsEnabled -or
        (Find-Element $newProfile $button).Current.IsEnabled) {
        throw 'The rejected command changed the draft or enabled a connection or profile'
    }

    $identityFile = Join-Path $State 'example private key'
    $via = 'ssh -J ops@edge.test:2201,team@[2001:db8::1] -i "{0}" {1}' -f $identityFile,$endpoint
    (Address).SetValue($via)
    Click 'Review SSH command'
    $null = Wait-Until 'jump command opens an editable route and keeps the key on the destination' {
        $keyField = Find-Element 'Private key file' $edit
        $hostField = Find-Element 'Host' $edit
        $labels = Get-NativeTextLabels
        $hostField -and $hostField.GetCurrentPattern($value).Current.Value -ceq $peer.host -and
            $keyField -and $keyField.GetCurrentPattern($value).Current.Value -ceq $identityFile -and
            ($labels | Where-Object { $_ -like 'Jump host 1*ops@edge.test:2201 (SSH agent)' }) -and
            ($labels | Where-Object { $_ -match '^Jump host 2.*team@\[2001:db8::1\]:22 \(SSH agent\)' })
    }
    Click 'Cancel'
    $returnAddress = Address
    $null = Wait-Until 'returning to Quick Connect keeps the route and disables direct connect' {
        $returnAddress.Current.Value -ceq $via -and !(Find-Element 'Connect' $button).Current.IsEnabled
    }
    $returnAddress.SetValue(('ssh -o IdentityFile="{0}" -p {1} ssh://{2}@{3}' -f $identityFile,$peer.port,$peer.user,$peer.host))
    Click 'Review SSH command'
    $null = Wait-Until 'review fills both the address and the literal Windows key path' {
        $destination = Find-Element 'SSH destination' $edit
        $keyField = Find-Element 'Private key file' $edit
        $destination -and $keyField -and
            $destination.GetCurrentPattern($value).Current.Value -ceq "ssh://$endpoint" -and
            $keyField.GetCurrentPattern($value).Current.Value -ceq $identityFile
    }
    if ([IO.File]::Exists($recentHistory) -or (Find-Element 'Accept and save' $button)) {
        throw 'Reviewing an SSH command recorded a destination or attempted SSH'
    }

    (Directory).SetValue($startingDirectory)
    Click $newProfile
    $expected = @{
        'Profile name' = ''
        Host = $peer.host
        User = $peer.user
        Port = [string]$peer.port
        'Private key file' = $identityFile
    }
    $null = Wait-Until 'New Profile contains the reviewed address and key' {
        foreach ($name in $expected.Keys) {
            $field = Find-Element $name $edit
            if (!$field -or $field.GetCurrentPattern($value).Current.Value -cne $expected[$name]) { return }
        }
        $true
    }
    Set-NativeExpansion 'Connection settings' $true
    if ((Directory).Current.Value -cne $startingDirectory) { throw 'New Profile lost the starting directory' }
    (Directory).SetValue('/different')
    Click 'Cancel'
    $null = Wait-Until 'original Quick Connect draft is intact' {
        $field = Find-Element 'SSH destination' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq "ssh://$endpoint" -and
            (Directory).Current.Value -ceq $startingDirectory
    }
    if ((Address).Current.Value -cne "ssh://$endpoint") { throw 'Cancel did not return to the original draft' }
    if ([IO.File]::Exists($recentHistory) -or [IO.File]::ReadAllText($profiles) -cne $before) {
        throw 'Opening a draft saved a profile or recorded a recent address'
    }

    $authentication = Wait-Until 'authentication selector' { Find-Element 'Authentication' $combo }
    $expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
    $selection = [System.Windows.Automation.SelectionPattern]::Pattern
    $authentication.GetCurrentPattern($expand).Expand()
    $keyless = Wait-Until 'visible keyless choice' {
        $control = Find-Element 'None (keyless server)' $item
        if ($control -and !$control.Current.IsOffscreen) { $control }
    }
    $keyless.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'keyless authentication selected' {
        $control = Find-Element 'Authentication' $combo
        if ($control) {
            $selected = $control.GetCurrentPattern($selection).Current.GetSelection()
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq 'None (keyless server)'
        }
    }
    $popup = (Find-Element 'Authentication' $combo).GetCurrentPattern($expand)
    if ($popup.Current.ExpandCollapseState -eq 'Expanded') { $popup.Collapse() }
    (Directory).SetValue('relative/project')
    Press-Key 0x7c # Test connection checks the same directory as Connect.
    $null = Wait-Until 'relative directory is rejected before connecting' {
        Find-Element 'Enter an absolute remote directory'
    }
    if ([IO.File]::Exists($recentHistory) -or (Find-Element 'Accept and save' $button)) {
        throw 'An invalid starting directory recorded a destination or attempted SSH'
    }
    (Directory).SetValue($startingDirectory)
    $stalled = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $stalled.Start()
    try {
        (Find-Element 'SSH destination' $edit).GetCurrentPattern($value).SetValue("test@127.0.0.1:$($stalled.LocalEndpoint.Port)")
        Run-Palette 'Test connection    F13' -Enter
        $null = Wait-Until 'Quick Connect keeps the login test separate from a session' {
            $stalled.Pending() -and (Find-Element 'Cancel test' $button -Visible) -and
                !(Find-Element 'Connect' $button).Current.IsEnabled -and
                !(Find-Element $newProfile $button).Current.IsEnabled
        }
        Click 'Cancel test'
        $null = Wait-Until 'cancelling leaves Quick Connect ready to use' {
            (Find-Element 'Test connection' $button).Current.IsEnabled -and
                (Find-Element 'Connect' $button).Current.IsEnabled
        }
    } finally { $stalled.Stop() }
    $disconnect = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $disconnect.Start()
    try {
        (Find-Element 'SSH destination' $edit).GetCurrentPattern($value).SetValue("test@127.0.0.1:$($disconnect.LocalEndpoint.Port)")
        $accepted = $disconnect.AcceptTcpClientAsync()
        Click 'Test connection'
        $null = Wait-Until 'test login reaches the loopback listener' { $accepted.IsCompleted }
        try {
            $null = Wait-Until 'the TCP connection completed before the forced disconnect' {
                Get-NativeTextLabels | Where-Object { $_ -like 'Exchanging SSH keys*Destination*' }
            }
        } finally { $accepted.Result.Close() }
        Set-NativeExpansion 'Failed SSH test timings' $true
        $null = Wait-Until 'Quick Connect shows the interrupted exchange without claiming a verified route' {
            !(Get-NativeExpander 'Verified SSH route') -and
                (Get-NativeTextLabels | Where-Object { $_ -like 'SSH setup*Destination*TCP*ms*Key exchange*ms (failed)' })
        }
    } finally { $disconnect.Stop() }
    (Find-Element 'SSH destination' $edit).GetCurrentPattern($value).SetValue("ssh://$endpoint")
    $null = Wait-Until 'the next destination starts without old timings' { !(Get-NativeExpander 'Failed SSH test timings') }
    Click 'Test connection'
    Click 'Accept and save'
    $success = "SSH login succeeded for $($peer.user)@$($peer.host) on port $($peer.port)."
    $null = Wait-Until 'an in-place login succeeds and keeps the form open' {
        (Find-Element $success -Visible) -and (Find-Element 'SSH destination' $edit) -and
            (Find-Element 'Connect' $button).Current.IsEnabled
    }
    Set-NativeExpansion 'Verified SSH route' $true
    $null = Wait-Until 'the login report identifies the verified host' {
        Find-Element "Host key   $($peer.host_key)"
    }
    Run-Palette 'Copy verified SSH route' -Enter
    $report = Wait-Until 'copy the successful test and its setup timings' {
        $text = Read-ClipboardFixture
        if ($text -and $text.StartsWith('Verified SSH route (connection test)') -and
            $text.Contains("Destination   $endpoint") -and $text.Contains("Host key   $($peer.host_key)") -and
            $text.Contains('SSH setup   ') -and $text.Contains('Authentication   None')) { $text }
    }
    if ($report.Contains($startingDirectory) -or $report.Contains($identityFile)) {
        throw 'The SSH report included private paths from the draft'
    }
    Press-Key 0x77
    $null = Wait-Until 'leave the login report' { !(Find-Element 'SSH destination' $edit) }
    Press-Key 0x78
    $null = Wait-Until 'the expanded login report survives switching tabs' {
        (Get-NativeExpander 'Verified SSH route').Current.ExpandCollapseState -eq 'Expanded' -and
            (Find-Element "Host key   $($peer.host_key)")
    }
    if ([IO.File]::Exists($recentHistory) -or [IO.File]::ReadAllText($profiles) -cne $before -or @((Sessions)).Count -ne 1) {
        throw 'Testing wrote recent addresses, saved a profile or started a terminal'
    }
    Click $newProfile
    $nameField = Wait-Until 'the profile copy keeps the successful, expanded report' {
        $field = Find-Element 'Profile name' $edit
        if ($field -and (Find-Element $success) -and
            (Get-NativeExpander 'Verified SSH route').Current.ExpandCollapseState -eq 'Expanded' -and
            (Find-Element "Host key   $($peer.host_key)")) { $field }
    }
    $nameField.GetCurrentPattern($value).SetValue('verified draft')
    $null = Wait-Until 'naming the copy preserves the verified login' {
        (Find-Element ("New " + [char]0xb7 + " verified draft") $tab) -and (Find-Element $success)
    }
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before profile copy')
    Run-Palette 'Copy verified SSH route'
    $null = Wait-Until 'the profile copy has the same route and original timings' {
        (Read-ClipboardFixture) -ceq $report
    }
    Set-NativeExpansion 'Connection settings' $true
    if ((Find-Element 'Host fingerprint' $edit).GetCurrentPattern($value).Current.Value) {
        throw 'The test silently pinned a host key in the profile'
    }
    (Find-Element 'User' $edit).GetCurrentPattern($value).SetValue('changed')
    $null = Wait-Until 'editing the profile clears its own test' {
        !(Find-Element $success) -and !(Get-NativeExpander 'Verified SSH route')
    }
    Click 'Cancel'
    $null = Wait-Until 'the original Quick Connect report survived editing the copy' {
        (Find-Element 'SSH destination' $edit) -and (Find-Element $success) -and
            (Get-NativeExpander 'Verified SSH route').Current.ExpandCollapseState -eq 'Expanded'
    }
    (Directory).SetValue('/edited')
    $null = Wait-Until 'edits remove stale verification details' {
        !(Find-Element $success) -and !(Find-Element 'Verified SSH route')
    }
    (Directory).SetValue($startingDirectory)
    Click 'Connect'
    Wait-Connected 'workspace-command-started'
    $history = [IO.File]::ReadAllText($recentHistory) | ConvertFrom-Json
    if ($history.version -ne 1 -or @($history.addresses).Count -ne 1 -or
        $history.addresses[0] -cne "ssh://$endpoint" -or
        @($history.PSObject.Properties.Name | Where-Object { $_ -cnotin 'version','addresses' }).Count) {
        throw 'Quick Connect history did not contain just the submitted destination'
    }
    if (Find-Element 'Quick connect' $tab) { throw 'The editor did not become the SSH tab' }
    if (!(Test-Path -LiteralPath $known) -or !(Get-Content -LiteralPath $known -Raw).Contains("[$($peer.host)]:$($peer.port)")) {
        throw 'Quick Connect did not save the accepted host key in the fixture home'
    }
    if ([IO.File]::ReadAllText($profiles) -cne $before) { throw 'Quick Connect changed the profiles catalog' }

    $original = Sessions | Where-Object active
    Run-Palette ('Save SSH connection as profile' + [char]0x2026)
    $field = Wait-Until 'name the connected profile' { Find-Element 'Profile name' $edit }
    $field.GetCurrentPattern($value).SetValue('project-shell')
    Click 'Save profile'
    $null = Wait-Until 'live SSH pane acquired the profile without reconnecting' {
        $pane = Sessions | Where-Object id -eq $original.id
        $pane.active -and $pane.label -ceq 'project-shell' -and
            $pane.connection_generation -eq $original.connection_generation
    }
    $before = [IO.File]::ReadAllText($profiles)
    if (($before | ConvertFrom-Json).profiles.'project-shell'.remote_starting_directory -cne $startingDirectory) {
        throw 'Saving the live connection lost its starting directory'
    }
    $fresh = (Control @('open','--profile','project-shell','--activate')).pane
    if ($fresh -eq $original.id) { throw 'Opening the saved profile reused the live pane' }
    Wait-Text $fresh 'workspace-command-started'
    Send-Remote $fresh 'saved-directory-echo'

    $historyBefore = [IO.File]::ReadAllText($recentHistory)
    Run-Palette $label
    (Address).SetValue("ssh://$endpoint")
    (Directory).SetValue($startingDirectory)
    $open = "Find 2 open panes for $endpoint"
    Click $open
    $null = Wait-PickerEditor 'Find pane' 'open SSH panes by address'
    $null = Wait-Until 'only the two project shells are offered' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and !($rows | Where-Object { $_ -notlike '*project-shell*' })
    }
    Press-Key 27
    if ((Address).Current.Value -cne "ssh://$endpoint" -or (Directory).Current.Value -cne $startingDirectory) {
        throw 'Browsing SSH panes changed the Quick Connect draft'
    }
    Run-Palette ('Find tab' + [char]0x2026)
    $tabs = Wait-PickerEditor 'Search tabs' 'searching for the Quick Connect draft'
    $tabs.GetCurrentPattern($value).SetValue('draft quick')
    $offer = "Find 2 open panes for draft $endpoint"
    $null = Wait-Until 'the matching draft offers both open shells' { Find-Element $offer $button }
    Click 'Copy selected tab address'
    $null = Wait-Until 'copying a draft produces only its address and keeps the filter focused' {
        $field = Find-Element 'Search tabs' $edit
        $field -and $field.Current.HasKeyboardFocus -and (Read-ClipboardFixture) -ceq $endpoint
    }
    Press-Key 0x73
    $field = Wait-PickerEditor 'Find pane' 'F4 on the draft result'
    $field.GetCurrentPattern($value).SetValue('project-shell')
    $null = Wait-Until 'the draft opens a scoped pane search' {
        (Find-Element 'Back to tab search' $button) -and @(Get-PickerRows).Count -eq 2
    }
    Press-Key 27
    $tabs = Wait-PickerEditor 'Search tabs' 'returning from draft pane search'
    if ($tabs.GetCurrentPattern($value).Current.Value -cne 'draft quick') {
        throw 'The picker lost the draft search'
    }
    Click $offer
    $null = Wait-PickerEditor 'Find pane' 'the open count on the draft'
    Click 'Back to tab search'
    $null = Wait-PickerEditor 'Search tabs' 'the draft result after browsing'
    Press-Key 27
    $null = Wait-Until 'back to the same Quick Connect draft' {
        !(Find-Element 'Search tabs' $edit) -and (Find-Element 'SSH destination' $edit)
    }
    $addressField = Wait-PickerEditor 'SSH destination' 'Escape returns keyboard input to Quick Connect'
    if ($addressField.GetCurrentPattern($value).Current.Value -cne "ssh://$endpoint") {
        throw 'Escape changed the SSH destination'
    }
    Run-Palette ('Find tab' + [char]0x2026)
    Click 'Close tab search'
    $addressField = Wait-PickerEditor 'SSH destination' 'closing Find tab with the mouse'
    $addressField.GetCurrentPattern($value).SetValue("other@$($peer.host):$($peer.port)")
    $null = Wait-Until 'another username clears the open pane offer' { !(Find-Element $open $button) }
    if ([IO.File]::ReadAllText($recentHistory) -cne $historyBefore -or
        [IO.File]::ReadAllText($profiles) -cne $before -or @((Sessions)).Count -ne 3) {
        throw 'Browsing existing panes recorded or opened a connection'
    }
} finally {
    Stop-Fixture
}

$forgetAddress = 'former@retired.test:2222'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'next-selection-clipboard.txt'
$history = [IO.File]::ReadAllText($recentHistory) | ConvertFrom-Json
$history.addresses = @($forgetAddress) + @($history.addresses)
[IO.File]::WriteAllText($recentHistory, ($history | ConvertTo-Json))
$app = Start-Process -FilePath $Gui -ArgumentList @('ssh',"ssh://$endpoint",'--auth','none','--profiles',('"' + $profiles + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'cli-gui.log')
try {
    $window = Wait-InputWindow
    Wait-Control
    Wait-Connected
    if (Find-Element 'Accept and save' $button) { throw 'The CLI launch did not reuse the verified host key' }
    Run-Palette $label
    if ((Address).Current.Value) { throw 'A new Quick Connect draft unexpectedly selected a destination' }
    Invoke-NativeFlyoutAction 'Recent addresses' "ssh://$endpoint" 'Clear recent addresses' -VisibleItem
    Wait-RecentAddressMenuClosed
    $null = Wait-Until 'choosing history fills the native edit field' {
        $field = Find-Element 'SSH destination' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq "ssh://$endpoint"
    }
    if ((Address).Current.Value -cne "ssh://$endpoint") { throw 'Choosing history did not refill the destination' }
    if ((Directory).Current.Value) { throw 'Recent history restored the earlier starting directory' }
    $auth = (Find-Element 'Authentication' $combo).GetCurrentPattern($selection).Current.GetSelection()
    if ($auth.Count -ne 1 -or $auth[0].Current.Name -cne 'Windows SSH agent' -or @((Sessions)).Count -ne 1) {
        throw 'Choosing a recent address restored authentication or opened a new SSH connection'
    }
    $forget = Get-NativeMenuAction 'Recent addresses' "Forget $forgetAddress" -Submenu 'Forget address' -VisibleItem
    # The submenu provider can appear mid-animation. Require a second
    # matching on-screen layout before issuing the one destructive action.
    $layout = @{ Bounds = $forget.Current.BoundingRectangle }
    $forget = Wait-Until 'expanded Forget address submenu and stable target' {
        try {
            $parent = Find-Element 'Forget address' $menu -Visible
            if (!$parent -or $parent.GetCurrentPattern($expand).Current.ExpandCollapseState -ne 'Expanded') { return }
            $target = Find-Element "Forget $forgetAddress" $menu -Visible
            if (!$target -or !$target.Current.IsEnabled) { return }
            $bounds = $target.Current.BoundingRectangle
            if ($bounds.Width -gt 0 -and $bounds.Height -gt 0 -and $bounds.Equals($layout.Bounds)) {
                return $target
            }
            $layout.Bounds = $bounds
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    Invoke-Button $forget
    Wait-RecentAddressMenuClosed
    $null = Wait-Until 'forgetting one address keeps the other address and current draft' {
        $saved = Read-AtomicFixtureJson $recentHistory
        $saved -and $saved.addresses.Count -eq 1 -and $saved.addresses[0] -ceq "ssh://$endpoint"
    }
    if ((Address).Current.Value -cne "ssh://$endpoint" -or @((Sessions)).Count -ne 1) {
        throw 'Forgetting another recent address changed the draft or opened a new SSH connection'
    }
    Invoke-NativeFlyoutAction 'Recent addresses' 'Clear recent addresses' 'Forget address' -VisibleItem
    $null = Wait-Until 'recent addresses are removed without editing the draft' {
        $saved = Read-AtomicFixtureJson $recentHistory
        $saved -and $saved.version -eq 1 -and $saved.addresses -is [array] -and
            $saved.addresses.Count -eq 0 -and !(Find-Element 'Recent addresses' $button)
    }
    if ((Address).Current.Value -cne "ssh://$endpoint") { throw 'Clearing history changed the current destination' }
    $manualDraft = 'other@manual-draft.test'
    (Address).SetValue($manualDraft)
    (Directory).SetValue($startingDirectory)
    $remote = (Sessions | Where-Object label -ceq $endpoint).id
    Press-Key 0x77 # The original command-line SSH pane.
    Wait-Focus $remote
    $invalid = 'https://docs.example.test/'
    $selected = 'ssh://fixture@[2001:db8::1]:2222'
    Send-Remote $remote $invalid
    $concealed = "`r`nfixture@sam" + [char]27 + '[8mple' + [char]27 + "[28m.test`r`n"
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($concealed))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$wire)
    Send-Remote $remote $selected
    Run-Palette 'Enable read-only pane input'
    $null = Wait-Until 'the source pane is read-only' { (Sessions | Where-Object id -eq $remote).read_only }
    Select-NativeTerminalText $endpoint $invalid
    Invoke-NativeMenuAction 'Tab menu' $selectionAction -Submenu 'SSH & profiles'
    Click ('Select one SSH address with a username. Use an ssh:// address  ' + [char]0xb7 + '  Dismiss')
    Wait-Focus $remote
    Select-NativeTerminalText $endpoint 'fixture@sam   .test'
    Run-Palette $selectionAction
    Click ('Select one fully visible SSH address of at most 2048 bytes.  ' + [char]0xb7 + '  Dismiss')
    Wait-Focus $remote
    Select-NativeTerminalText $endpoint $selected
    Run-Palette $selectionAction
    if ((Address).Current.Value -cne $selected) { throw 'The picker did not fill the selected SSH address' }
    if ((Directory).Current.Value) { throw 'A new review inherited the other draft directory' }
    $selectedTab = 'Quick connect review'
    if (!(Find-Element $selectedTab $tab) -or @((Sessions)).Count -ne 1 -or
        ([IO.File]::ReadAllText($recentHistory) | ConvertFrom-Json).addresses.Count -or
        [IO.File]::Exists($env:W11TERM_TEST_COPY_FILE)) {
        throw 'Opening an address from a selection wrote to the clipboard or started a connection'
    }
    Click 'Cancel'
    $null = Wait-Until 'the prefilled draft closes independently' { !(Find-Element $selectedTab $tab) }
    Run-Palette $label
    $reopenedAddress = (Address).Current.Value
    $reopenedDirectory = (Directory).Current.Value
    if ($reopenedAddress -cne $manualDraft -or $reopenedDirectory -cne $startingDirectory) {
        throw "Quick Connect replaced the older draft. Found address '$reopenedAddress' and directory '$reopenedDirectory'."
    }
    Press-Key 0x77
    Wait-Focus $remote
    Run-Palette 'Copy SSH address'
    $null = Wait-Until 'copy uses the read-only SSH pane rather than the terminal selection or draft' {
        [IO.File]::Exists($env:W11TERM_TEST_COPY_FILE) -and
            (Read-ClipboardFixture) -ceq $endpoint
    }
    if (@((Sessions)).Count -ne 1 -or ([IO.File]::ReadAllText($recentHistory) | ConvertFrom-Json).addresses.Count) {
        throw 'Copying the SSH address started a connection or changed Quick Connect history'
    }
    if ([IO.File]::ReadAllText($profiles) -cne $before) { throw 'The direct SSH launch changed the profiles catalog' }
} finally {
    Stop-Fixture
}
