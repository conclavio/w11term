param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.shortcuts.find_recent_ssh_address = 'F13'
$keymap.shortcuts.find_matching_ssh_profiles = 'F14'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))

$before = [IO.File]::ReadAllText($profiles)
$peer = ($before | ConvertFrom-Json).profiles.'palette-ssh'
$endpoint = "$($peer.user)@$($peer.host):$($peer.port)"
$null = [IO.Directory]::CreateDirectory($env:W11TERM_DATA_DIR)
$history = Join-Path $env:W11TERM_DATA_DIR 'recent-ssh-addresses.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-address.txt'
$existing = 'former@retired.test:2222'
$replacement = "ssh://$existing"
$recent = "ssh://$endpoint"
$saved = "$recent    Profile " + [char]0xb7 + ' palette-ssh'
$finder = 'Find recent SSH address' + [char]0x2026
$matching = 'Find profiles for this SSH address' + [char]0x2026
$matchingSearch = 'Search matching SSH profiles'
$profileRow = 'palette-ssh ' + [char]0xb7 + " $endpoint"
$savedOffer = "Find 1 saved profile for $endpoint"
$search = 'Search recent SSH addresses'
$quick = 'Quick connect' + [char]0x2026
$edit = [System.Windows.Automation.ControlType]::Edit
$tab = [System.Windows.Automation.ControlType]::TabItem
$value = [System.Windows.Automation.ValuePattern]::Pattern

function Write-History([string]$Address) {
    [IO.File]::WriteAllText($history, (@{ version=1; addresses=@($recent,$Address) } | ConvertTo-Json))
}
function Wait-Destination([string]$Expected) {
    $null = Wait-Until "draft address '$Expected'" {
        $field = Find-Element 'SSH destination' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $Expected
    }
}

Write-History $existing
$launch = @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '110', '--rows', '30')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $origin = (Sessions)[0].id
    Run-Palette "$matching    F14"
    $field = Wait-PickerEditor $matchingSearch 'saved profiles for the live SSH session'
    $null = Wait-Until 'only matching SSH profiles are shown' {
        (Find-Element $profileRow $button -Visible) -and !(Find-Element 'Edit Palette PowerShell from profile search' $button)
    }
    $field.GetCurrentPattern($value).SetValue('plttssh')
    $null = Wait-Until 'matching profile offers its running pane' { Find-Element 'Find 1 open pane for palette-ssh' $button }
    Press-Key 0x73
    $null = Wait-PickerEditor 'Find pane' 'show matching profile panes'
    Press-Key 27
    $field = Wait-PickerEditor $matchingSearch 'return to the address-specific finder'
    if ($field.GetCurrentPattern($value).Current.Value -cne 'plttssh') { throw 'Lost the profile query' }
    $field.GetCurrentPattern($value).SetValue('powershell')
    $null = Wait-Until 'local shells cannot escape the address scope' { Find-Element 'No matching profiles' }
    Press-Key 27
    Wait-Focus $origin
    Run-Palette $quick
    $draft = Wait-PickerEditor 'SSH destination' 'original draft'
    $draft.GetCurrentPattern($value).SetValue('unchanged@draft')
    Wait-Destination 'unchanged@draft'
    Press-Key 0x7d # F14 uses the draft address, not the earlier SSH pane.
    $null = Wait-PickerEditor $matchingSearch 'no saved profiles at another address'
    $null = Wait-Until 'empty profile match for this draft' { Find-Element 'No saved profiles for this SSH address' }
    Press-Key 27
    $null = Wait-PickerEditor 'SSH destination' 'back from matching profiles'
    Wait-Destination 'unchanged@draft'
    Run-Palette "$finder    F13"
    $field = Wait-PickerEditor $search 'history search'
    $field.GetCurrentPattern($value).SetValue('frmr :2222$ !other')
    $null = Wait-Until 'one fuzzy login match' {
        (Find-Element $existing $button -Visible) -and !(Find-Element $saved $button)
    }
    # Another window changes the spelling of the destination. The old row
    # must refresh in place instead of invoking its replacement.
    Write-History $replacement
    $expected = [IO.File]::ReadAllText($history)
    Press-Key 13
    $null = Wait-Until 'revalidated history' { Find-Element $replacement $button -Visible }
    $null = Wait-PickerEditor $search 'stale result rejection'
    Press-Key 13
    Wait-Destination $replacement
    $null = Wait-Until 'separate review tab' { Find-Element 'Quick connect review' $tab }
    Invoke-Button (Find-Element 'Cancel' $button)
    $null = Wait-Until 'review closed independently' { !(Find-Element 'Quick connect review' $tab) }
    Run-Palette $quick
    $null = Wait-PickerEditor 'SSH destination' 'original draft after closing the separate review'
    Wait-Destination 'unchanged@draft'
    Invoke-NativeFlyoutAction 'Recent addresses' $finder 'Clear recent addresses' -VisibleItem
    $null = Wait-PickerEditor $search 'Quick Connect history menu'
    Press-Key 27
    $null = Wait-PickerEditor 'SSH destination' 'returning to original draft'
    Wait-Destination 'unchanged@draft'
    Press-Key 0x7c # F13 from an unfinished Quick Connect form
    $field = Wait-PickerEditor $search 'live address results'
    $filter = "plttssh :$($peer.port)$"
    $field.GetCurrentPattern($value).SetValue($filter)
    $offer = "Find 1 open pane for $recent"
    $null = Wait-Until 'one live endpoint in the finder' {
        (Find-Element $saved $button -Visible) -and (Find-Element $offer $button -Visible) -and
            !(Find-Element $replacement $button)
    }
    Invoke-Button (Find-Element 'Copy selected recent SSH address' $button)
    $null = Wait-Until 'copy writes the endpoint without the URI prefix' {
        (Read-ClipboardFixture) -ceq $endpoint
    }
    $null = Wait-PickerEditor $search 'refocused after copy'
    Press-Key 0x72 # F3 opens saved profiles for the selected historical login.
    $field = Wait-PickerEditor $matchingSearch 'profiles for the history entry rather than the underlying draft'
    $field.GetCurrentPattern($value).SetValue('plttssh')
    $null = Wait-Until 'the saved alias is selectable' { Find-Element $profileRow $button -Visible }
    Press-Key 0x73
    $null = Wait-PickerEditor 'Find pane' 'browse panes from the matching profile'
    Press-Key 27
    $field = Wait-PickerEditor $matchingSearch 'restore the nested profile filter'
    if ($field.GetCurrentPattern($value).Current.Value -cne 'plttssh') { throw 'Lost the nested profile filter' }
    Press-Key 27
    $field = Wait-PickerEditor $search 'restore the original history filter'
    if ($field.GetCurrentPattern($value).Current.Value -cne $filter) { throw 'Lost the original history filter' }
    Invoke-Button (Wait-Until 'click the saved profile label' { Find-Element "Find saved profiles for $recent" $button -Visible })
    $null = Wait-PickerEditor $matchingSearch 'matching profile link'
    Invoke-Button (Wait-Until 'back to recent addresses' { Find-Element 'Back to recent SSH addresses' $button -Visible })
    $field = Wait-PickerEditor $search 'history after using both mouse controls'
    if ($field.GetCurrentPattern($value).Current.Value -cne $filter) { throw 'Back lost the history filter' }
    Press-Key 0x73
    $null = Wait-PickerEditor 'Find pane' 'F4 finds the existing SSH session'
    $null = Wait-Until 'one matching pane from the profile' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like '*palette-ssh*'
    }
    Press-Key 27
    $field = Wait-PickerEditor $search 'Escape restores the finder'
    if ($field.GetCurrentPattern($value).Current.Value -cne $filter) { throw 'Lost the address filter' }
    Press-Key 13
    Wait-Destination $recent
    Invoke-Button (Wait-Until 'existing profile link in Quick Connect' {
        Find-Element $savedOffer $button -Visible
    })
    $null = Wait-PickerEditor $matchingSearch 'saved login from the Quick Connect title'
    $null = Wait-Until 'matching profile from Quick Connect' { Find-Element $profileRow $button -Visible }
    Press-Key 27
    $null = Wait-PickerEditor 'SSH destination' 'unchanged address after checking saved logins'
    Wait-Destination $recent
    $null = Wait-Until 'the profile match does not load saved authentication' {
        $combo = Find-Element 'Authentication' ([System.Windows.Automation.ControlType]::ComboBox)
        if (!$combo) { return }
        $auth = $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
        $auth.Count -eq 1 -and $auth[0].Current.Name -ceq 'Windows SSH agent'
    }
    Invoke-Button (Find-Element 'Cancel' $button)
    $null = Wait-Until 'matching address review closed' { !(Find-Element 'Quick connect review' $tab) }
    Run-Palette "$finder    F13"
    $null = Wait-PickerEditor $search 'address finder after review'
    Invoke-Button (Wait-Until 'browse the pane count' { Find-Element $offer $button -Visible })
    $null = Wait-PickerEditor 'Find pane' 'choose the running connection'
    Press-Key 13
    Wait-Focus $origin
    Press-Key 0x7c # F13 from a live SSH session
    $null = Wait-PickerEditor $search 'create profile from another destination'
    Invoke-Button (Wait-Until 'new profile action' { Find-Element "New profile from $replacement" $button -Visible })
    $null = Wait-Until 'new profile draft uses only the requested endpoint' {
        $nameField = Find-Element 'Profile name' $edit
        $hostField = Find-Element 'Host' $edit
        $portField = Find-Element 'Port' $edit
        $nameField -and $hostField -and $portField -and
            !$nameField.GetCurrentPattern($value).Current.Value -and
            $hostField.GetCurrentPattern($value).Current.Value -ceq 'retired.test' -and
            $portField.GetCurrentPattern($value).Current.Value -ceq '2222'
    }
    Run-Palette "$matching    F14"
    $null = Wait-PickerEditor $matchingSearch 'check a New Profile draft before saving'
    $null = Wait-Until 'no matching saved SSH login' { Find-Element 'No saved profiles for this SSH address' }
    Press-Key 27
    $null = Wait-Until 'resume the same profile draft' {
        $field = Find-Element 'Host' $edit
        $field -and !(Find-Element $matchingSearch $edit) -and $field.GetCurrentPattern($value).Current.Value -ceq 'retired.test'
    }
    if (Find-Element $savedOffer $button) { throw 'Another host offered the saved login' }
    foreach ($part in @(@('Host',$peer.host), @('Port',"$($peer.port)"), @('User',$peer.user))) {
        $name = $part[0]
        $text = $part[1]
        (Find-Element $name $edit).GetCurrentPattern($value).SetValue($text)
        $null = Wait-Until "$name changed in New Profile" {
            (Find-Element $name $edit).GetCurrentPattern($value).Current.Value -ceq $text
        }
    }
    Invoke-Button (Wait-Until 'saved login link appears when the complete draft matches' {
        Find-Element $savedOffer $button -Visible
    })
    $null = Wait-PickerEditor $matchingSearch 'saved login from the New Profile title'
    $null = Wait-Until 'matching profile from New Profile' { Find-Element $profileRow $button -Visible }
    Press-Key 27
    $null = Wait-Until 'back to the unsaved matching draft' { !(Find-Element $matchingSearch $edit) -and (Find-Element $savedOffer $button) }
    (Find-Element 'User' $edit).GetCurrentPattern($value).SetValue('other-user')
    $null = Wait-Until 'another username removes the saved link' { !(Find-Element $savedOffer $button) }
    Invoke-Button (Find-Element 'Cancel' $button)
    $null = Wait-Until 'profile draft closed' { !(Find-Element 'Profile name' $edit) }
    Run-Palette $quick
    Wait-Destination 'unchanged@draft'
    if ([IO.File]::ReadAllText($history) -cne $expected -or [IO.File]::ReadAllText($profiles) -cne $before -or
        @((Sessions)).Count -ne 1 -or (Sessions)[0].id -ne $origin) {
        throw 'Reviewing a recent address changed the history, profiles or SSH sessions'
    }
} finally {
    Close-FixtureApp $app
}
