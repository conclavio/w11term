[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$peer = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'
$button = [System.Windows.Automation.ControlType]::Button
$combo = [System.Windows.Automation.ControlType]::ComboBox
$edit = [System.Windows.Automation.ControlType]::Edit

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
function Wait-Actions([bool]$Enabled) {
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
    $null = Wait-Until 'test connection before scrolling' { Find-Element 'Test connection' $button -Visible }
    Wait-Actions $true
    foreach ($name in 'Connection settings','Terminal and appearance','Device key','Game and sound','SSH jump hosts') {
        $null = Wait-Until "initially collapsed '$name'" {
            (Get-NativeExpander $name).Current.ExpandCollapseState -eq 'Collapsed'
        }
    }

    Click 'Save and connect'
    $null = Wait-Until 'visible missing name error' { Find-Element 'Enter a profile name' -Visible }
    Set-Field 'Host' $peer.host
    Set-Field 'Port' $peer.port
    Set-Field 'User' $peer.user
    Select-NativeComboItem 'Authentication' 'Private key file' -Close
    $null = Wait-Until 'private key input' { Find-Element 'Private key file' $edit }
    Click 'Test connection'
    $null = Wait-Until 'visible missing key error' { Find-Element 'Enter the private key file path' -Visible }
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
        Click 'Test connection'
        $null = Wait-Until 'local server receives an SSH attempt' { $stalled.Pending() }
        Wait-Actions $false
        Click 'Cancel test'
        Wait-Actions $true
        Set-Field 'Port' $peer.port
    } finally { $stalled.Stop() }
    Set-Field 'Host fingerprint' ('SHA256:' + ('A' * 43))
    Click 'Test connection'
    $null = Wait-Until 'connection test refuses a different host key' {
        Get-NativeTextLabels | Where-Object { $_ -like 'Connection test failed*host key mismatch*' }
    }
    Set-Field 'Host fingerprint' $peer.host_key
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
            Get-NativeTextLabels | Where-Object { $_ -like '*authentication cancelled*' }
        }
    } catch {
        throw "$_ Visible feedback: $((Get-NativeTextLabels) -join ' | ')"
    }
    Select-NativeComboItem 'Authentication' 'None (keyless server)' -Close
    Click 'Test connection'
    $success = "SSH login succeeded for $($peer.user)@$($peer.host) on port $($peer.port)."
    $null = Wait-Until 'a successful SSH login without naming the profile' { Find-Element $success -Visible }
    if ([IO.File]::ReadAllText($profiles) -cne $original -or @((Control @('list')).sessions).Count -ne 1) {
        throw 'Testing a connection changed the catalog or opened a terminal'
    }
    Set-Field 'User' 'changed'
    $null = Wait-Until 'editing the destination clears the previous test result' { !(Find-Element $success) }
    Set-Field 'User' $peer.user
    Set-Field 'Profile name' 'New test profile'
    Set-NativeExpansion 'SSH jump hosts' $true
    Wait-Actions $true
    Click 'Add jump host'
    Set-Field 'Jump host address' 'unfinished.example'
    Set-NativeExpansion 'SSH jump hosts' $false
    Wait-Actions $false
    if ((Find-Element 'Test connection' $button).Current.IsEnabled) {
        throw 'Testing is allowed while a jump edit is pending'
    }
    $null = Wait-Until 'visible explanation and recovery for a collapsed, pending jump host' {
        (Find-Element 'Apply the pending edit in SSH jump hosts or discard it here.' -Visible) -and
            (Find-Element 'Discard jump edit' $button -Visible)
    }
    Click 'Discard jump edit'
    Wait-Actions $true
    Click 'Save and connect'
    $pane = Wait-Until 'saved SSH pane' {
        ((Control @('list')).sessions | Where-Object label -eq 'New test profile').id
    }
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','ready')
    $saved = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'New test profile'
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
} finally {
    Close-FixtureApp $app
}
