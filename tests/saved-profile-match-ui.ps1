param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$original = [IO.File]::ReadAllText($profiles)
$catalog = $original | ConvertFrom-Json
$peer = $catalog.profiles.'palette-ssh'
$endpoint = "$($peer.user)@$($peer.host):$($peer.port)"
$quick = 'Quick connect' + [char]0x2026
$matching = 'Find profiles for this SSH address' + [char]0x2026
$offer = "Find 1 saved profile for $endpoint"
$search = 'Search matching SSH profiles'
$profile = 'palette-ssh ' + [char]0xb7 + " $endpoint"
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$folder = '/keep-in-quick-connect'

function Wait-Field([string]$Name, [string]$Expected) {
    Wait-Until "field $Name is '$Expected'" {
        $field = Find-Element $Name $edit
        if ($field) {
            $pattern = $field.GetCurrentPattern($value)
            if ($pattern.Current.Value -ceq $Expected) { return $pattern }
        }
    }
}
function Wait-SavedProfile {
    $null = Wait-PickerEditor $search 'review saved profile matches'
    $null = Wait-Until 'saved endpoint' { Find-Element $profile $button -Visible }
}

$launch = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '110', '--rows', '30')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $origin = (Sessions)[0].id
    Run-Palette $quick
    (Wait-Field 'SSH destination' '').SetValue("ssh://$endpoint")
    (Wait-Field 'Remote starting directory' '').SetValue($folder)
    $null = Wait-Field 'Remote starting directory' $folder
    Invoke-Button (Wait-Until 'saved profile indicator' { Find-Element $offer $button -Visible })
    Wait-SavedProfile

    # A catalog edit in another window must not turn an offered match into
    # a connection to another account.
    $peer.user = 'different-login'
    [IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 40))
    Press-Key 13
    $null = Wait-Until 'reject the stale profile' { Find-Element 'No saved profiles for this SSH address' }
    Press-Key 27
    $null = Wait-PickerEditor 'SSH destination' 'back to original draft'
    $null = Wait-Until 'stale indicator removed' { !(Find-Element $offer $button) }
    if (@((Sessions)).Count -ne 1) { throw 'A changed profile opened a session' }

    [IO.File]::WriteAllText($profiles, $original)
    Run-Palette $matching
    Wait-SavedProfile
    Invoke-Button (Find-Element 'Edit palette-ssh from profile search' $button)
    $null = Wait-Field 'Profile name' 'palette-ssh'
    if (Find-Element $offer $button) { throw 'The editor offered its own profile as a duplicate' }
    Invoke-Button (Find-Element 'Cancel' $button)
    $null = Wait-Until 'editor closed' { !(Find-Element 'Profile name' $edit) }
    Run-Palette $quick
    $null = Wait-Field 'SSH destination' "ssh://$endpoint"
    Invoke-Button (Wait-Until 'saved profile restored' { Find-Element $offer $button -Visible })
    Wait-SavedProfile
    Press-Key 13
    $remote = Wait-Until 'explicitly launched saved SSH tab' {
        $pane = Sessions | Where-Object { $_.active -and $_.id -ne $origin -and $_.label -ceq 'palette-ssh' }
        if ($pane) { $pane.id }
    }
    Wait-Text $remote 'ready'
    Send-Remote $remote 'saved-profile-echo'
    Run-Palette $quick
    $null = Wait-Field 'SSH destination' "ssh://$endpoint"
    $null = Wait-Field 'Remote starting directory' $folder
    if ([IO.File]::ReadAllText($profiles) -cne $original -or @((Sessions)).Count -ne 2 -or
        [IO.File]::Exists((Join-Path $env:W11TERM_DATA_DIR 'recent-ssh-addresses.json'))) {
        throw 'The saved-profile launch changed Quick Connect history, the catalog or the session count'
    }
} finally {
    Close-FixtureApp $app
}
