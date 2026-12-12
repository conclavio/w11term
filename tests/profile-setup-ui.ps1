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
    Wait-Actions $true
    foreach ($name in 'Connection settings','Terminal and appearance','Device key','Game and sound','SSH jump hosts') {
        $null = Wait-Until "initially collapsed '$name'" {
            (Get-NativeExpander $name).Current.ExpandCollapseState -eq 'Collapsed'
        }
    }

    Click 'Save and connect'
    $null = Wait-Until 'visible missing name error' { Find-Element 'Enter a profile name' -Visible }
    Set-Field 'Profile name' 'New test profile'
    Set-Field 'Host' $peer.host
    Set-Field 'Port' $peer.port
    Set-Field 'User' $peer.user
    Select-NativeComboItem 'Authentication' 'Private key file' -Close
    $null = Wait-Until 'private key input' { Find-Element 'Private key file' $edit }
    Click 'Save and connect'
    $null = Wait-Until 'visible missing key error' { Find-Element 'Enter the private key file path' -Visible }
    Select-NativeComboItem 'Authentication' 'None (keyless server)' -Close
    $null = Wait-Until 'irrelevant key error cleared' {
        !(Find-Element 'Private key file' $edit) -and !(Find-Element 'Enter the private key file path')
    }

    Set-NativeExpansion 'Connection settings' $true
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
    Set-NativeExpansion 'SSH jump hosts' $true
    Wait-Actions $true
    Click 'Add jump host'
    Set-Field 'Jump host address' 'unfinished.example'
    Set-NativeExpansion 'SSH jump hosts' $false
    Wait-Actions $false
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
} finally {
    Close-FixtureApp $app
}
