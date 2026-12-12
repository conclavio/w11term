[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'verified-route-clipboard.txt'
$profiles = Join-Path $State 'profiles.json'
$jumps = Get-Content -Raw -LiteralPath (Join-Path $State 'fixture-jumps.json') | ConvertFrom-Json
$outer, $inner = $jumps
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$separator = [char]0xb7
$keyField = 'Jump host private key file'
$browseLabel = 'Browse for jump host private key'
$pickerTitle = 'Choose SSH private key'
$typedKey = 'jump keys\typed key'
$selectedKey = Join-Path $State 'jump keys\selected key'
$certField = 'Jump host user certificate file (optional)'
$selectedCert = Join-Path $State 'jump keys\selected key-cert.pub'

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Set-Field([string]$Name, [string]$Text) {
    # The value provider edits the draft without depending on desktop focus.
    $null = Wait-Until "'$Name' contains the entered value" {
        try {
            $field = Find-Element $Name $edit
            if (!$field -or !$field.Current.IsEnabled) { return }
            $editor = $field.GetCurrentPattern($value)
            if ($editor.Current.Value -ceq $Text) { return $true }
            $editor.SetValue($Text)
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            # Reacquire the editor if WinUI updates the draft during the edit.
        }
    }
}
function Select-JumpAuth([string]$Name) {
    $combo = [System.Windows.Automation.ControlType]::ComboBox
    $selection = [System.Windows.Automation.SelectionPattern]::Pattern
    Select-NativeComboItem 'Jump host authentication' $Name -Close
    $null = Wait-Until "'$Name' selected for the draft hop" {
        try {
            $field = Find-Element 'Jump host authentication' $combo
            if (!$field) { return }
            $selected = $field.GetCurrentPattern($selection).Current.GetSelection()
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq $Name
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            # Authentication changes can rebuild the editor.
        }
    }
}
function Key-Value([string]$Label = $keyField) {
    $field = Wait-Until "jump credential field '$Label'" { Find-Element $Label $edit }
    return $field.GetCurrentPattern($value).Current.Value
}
function Pick-JumpKey([string]$Name, [string]$Browse = $browseLabel, [string]$Title = $pickerTitle) {
    Click $Browse
    $dialog = Wait-Until 'owned jump host credential picker' { Find-OwnedDialog $Title }
    $action = if ($Name) { Select-DialogItem $dialog $Name; 1 } else { 2 }
    $null = Wait-Until 'activate jump host key picker button' { [FixtureDialog]::ClickButton($dialog, $action) }
    $null = Wait-Until 'jump host key picker closed' {
        !(Find-OwnedDialog $Title) -and (Find-Element $Browse $button).Current.IsEnabled
    }
}
function Wait-EditorClosed {
    $null = Wait-Until 'jump editor closed' { !(Find-Element 'Jump host address' $edit) }
}
function Add-Jump($Peer, [switch]$CheckInvalidPort) {
    Click 'Add jump host'
    Set-Field 'Jump host address' $Peer.host
    Set-Field 'Jump host user' $Peer.user
    Set-Field 'Jump host fingerprint' $Peer.host_key
    Select-JumpAuth 'None (keyless server)'
    # The native combo selection changes before the editor reconciles its fields.
    $null = Wait-Until 'keyless jump draft hides the agent pipe' {
        !(Find-Element 'Jump host SSH agent pipe (optional)' $edit)
    }
    if ($CheckInvalidPort) {
        Set-Field 'Jump host port' '0'
        Click 'Apply jump host'
        $null = Wait-Until 'zero jump port rejected' { Find-Element 'Port must be between 1 and 65535' }
        foreach ($name in 'Save profile changes','Save and connect') {
            $null = Wait-Until "disabled '$name' stays visible while a jump edit is pending" {
                $item = Find-Element $name $button -Visible
                $item -and !$item.Current.IsEnabled
            }
        }
    }
    Set-Field 'Jump host port' $Peer.port
    Click 'Apply jump host'
    Wait-EditorClosed
}
function Jump-Action([int]$Index, [string]$Name) {
    Invoke-Button (Get-ScrollableMenuAction "Jump host $Index actions" $Name -VisibleItem)
}
function Wait-Jump([int]$Index, $Peer, [string]$Alias, [string]$Auth = 'none') {
    $trust = if ($Alias) { ", host key alias $Alias" } else { '' }
    $label = "Jump host $Index $separator $($Peer.user)@$($Peer.host):$($Peer.port) ($Auth$trust)"
    try {
        $null = Wait-Until "'$label' in the route" { Find-Element $label }
    } catch {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $observed = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { $_.Current.Name } | Where-Object { $_ -like "Jump host * $separator *" }
        throw "$_ Route rows: $($observed -join ' | ')"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $original = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$original",'--timeout','15','ready')
    Run-Palette 'Settings'
    Click 'Edit profile palette-ssh'
    Set-NativeExpansion 'SSH jump hosts' $true

    Add-Jump $inner -CheckInvalidPort
    $pickGateway = 'From profile' + [char]0x2026
    $searchGateway = 'Search SSH profiles for a jump host'
    $gatewayResult = "Outer gateway $separator $($outer.user)@$($outer.host):$($outer.port)"
    foreach ($discard in $true,$false) {
        Click $pickGateway
        $null = Wait-Until 'jump profile finder excludes local profiles' {
            (Find-Element $searchGateway $edit) -and (Find-Element $gatewayResult $button) -and
                !(Find-Element "Palette PowerShell $separator Local" $button)
        }
        Set-Field $searchGateway "otrgw :$($outer.port)$"
        Click $gatewayResult
        $null = Wait-Until 'review the selected gateway and its pin before adding it' {
            $save = Find-Element 'Save and connect' $button
            $save -and !$save.Current.IsEnabled -and !(Find-Element 'Jump host 2 actions' $button) -and
                (Get-NativeTextLabels | Where-Object { $_ -like "ProxyJump route*$($outer.user)@*$($outer.host_key)*" })
        }
        Set-NativeExpansion 'SSH jump hosts' $false
        Click 'Show jump edit'
        $null = Wait-Until 'copied route is visible and still pending' {
            (Get-NativeExpander 'SSH jump hosts').Current.ExpandCollapseState -eq 'Expanded' -and
                (Find-Element 'Append jump hosts' $button -Visible) -and
                !(Find-Element 'Jump host 2 actions' $button) -and !(Find-Element 'Save and connect' $button).Current.IsEnabled
        }
        if ($discard) {
            Click 'Discard jump edit'
            Wait-Jump 1 $inner
        } else {
            Click 'Append jump hosts'
        }
    }
    Wait-Jump 1 $inner
    Wait-Jump 2 $outer
    Jump-Action 2 'Move earlier'
    Wait-Jump 1 $outer
    Wait-Jump 2 $inner

    Jump-Action 1 'Edit jump host'
    Set-Field 'Jump host key alias' 'OUTER.BASTION.TEST'
    Set-Field 'Jump host connection timeout (seconds)' '9'
    Set-Field 'Jump host keepalive interval (seconds)' '11'
    Set-Field 'Jump host unanswered keepalives allowed' '4'
    Select-JumpAuth 'Private key file'
    Set-Field $keyField $typedKey
    Pick-JumpKey
    if ((Key-Value) -cne $typedKey) { throw 'Cancelling Browse changed the typed jump key path' }
    Pick-JumpKey 'selected key'
    $chosenKey = Wait-Until 'the jump draft holds the chosen key path' {
        $path = Key-Value
        if ([FixtureDialog]::SameFile($selectedKey, $path)) { $path }
    }
    Set-Field $certField 'jump keys\typed-cert.pub'
    Pick-JumpKey 'selected key-cert.pub' 'Browse for jump host user certificate' 'Choose SSH user certificate'
    $chosenCert = Wait-Until 'the jump draft holds the chosen certificate path' {
        $path = Key-Value $certField
        if ([FixtureDialog]::SameFile($selectedCert, $path)) { $path }
    }
    if ((Key-Value) -cne $chosenKey) { throw 'Browsing for a certificate changed the private key path' }
    if (Find-Element 'Private key file' $edit) {
        throw 'Browsing for a jump key changed the destination authentication editor'
    }
    Click 'Apply jump host'
    Wait-EditorClosed
    Wait-Jump 1 $outer 'outer.bastion.test' "key file $chosenKey with user certificate $chosenCert"
    Jump-Action 1 'Edit jump host'
    if (![FixtureDialog]::SameFile($selectedKey, (Key-Value)) -or
        ![FixtureDialog]::SameFile($selectedCert, (Key-Value $certField))) {
        throw 'Reopening the jump draft lost the selected identity or certificate'
    }
    Set-Field 'Jump host user' 'discarded'
    Click 'Cancel jump host edit'
    Wait-EditorClosed
    Wait-Jump 1 $outer 'outer.bastion.test' "key file $chosenKey with user certificate $chosenCert"

    Add-Jump $inner
    Wait-Jump 3 $inner
    Jump-Action 3 'Remove jump host'
    $null = Wait-Until 'third jump removed' { !(Find-Element 'Jump host 3 actions' $button) }

    if ((Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'.proxy_jump) {
        throw 'Editing the route changed the profile before saving'
    }
    Set-NativeExpansion 'SSH jump hosts' $false
    Click 'Save and connect'
    $pane = Wait-Until 'new pane from the edited profile' {
        ((Control @('list')).sessions | Where-Object { $_.label -ceq 'palette-ssh' -and $_.id -ne $original }).id
    }
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','ready')
    $null = Control @('send-text','--pane',"$pane",'--no-paste','routed-shell-probe')
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','routed-shell-probe')
    $verified = (Control @('inspect','--pane',"$pane")).ssh.jump_hosts
    if ($verified.Count -ne 2 -or $verified[0].key_fingerprint -cne $outer.host_key -or
        $verified[1].key_fingerprint -cne $inner.host_key -or
        $verified[0].host_key_alias -cne 'outer.bastion.test') {
        throw "Wrong verified route: $($verified | ConvertTo-Json -Compress)"
    }
    Run-Palette 'Copy verified SSH route'
    $report = Wait-Until 'copy the authenticated multi-hop route from the live pane' {
        $text = Read-ClipboardFixture
        if ($text -and $text.StartsWith('Verified SSH route (live session)') -and
            $text.Contains("Host key   $($outer.host_key)") -and $text.Contains("Host key   $($inner.host_key)") -and
            $text.Contains('Host key alias   outer.bastion.test') -and $text.Contains('User certificate CA key   ') -and
            $text.Contains('Cipher   ') -and $text.Contains('Jump 1   ') -and
            $text.IndexOf('Jump 2   ') -gt $text.IndexOf('Jump 1   ')) { $text }
    }
    foreach ($excluded in @($selectedKey, $selectedCert, $chosenKey, $chosenCert, 'routed-shell-probe', 'SSH setup   ')) {
        if ($excluded -and $report.Contains($excluded)) { throw 'The live SSH report included a file path, shell text or test timings' }
    }
    $saved = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'.proxy_jump
    $source = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'Outer gateway'
    if ($source.auth -cne 'none' -or $source.host_key_alias -or $saved[0].host_key -cne $outer.host_key) {
        throw 'Editing the copied jump changed the saved source profile or lost its host key pin'
    }
    if ($saved.Count -ne 2 -or $saved[0].user -cne $outer.user -or $saved[0].port -ne $outer.port -or
        $saved[1].user -cne $inner.user -or $saved[1].port -ne $inner.port -or
        $saved[0].connect_timeout_seconds -ne 9 -or $saved[0].keepalive.interval_seconds -ne 11 -or
        $saved[0].keepalive.max_unanswered -ne 4 -or $saved[0].auth -cne 'identity' -or
        ![FixtureDialog]::SameFile($selectedKey, $saved[0].identity) -or
        ![FixtureDialog]::SameFile($selectedCert, $saved[0].certificate) -or
        $saved[1].auth -cne 'none') {
        throw "Wrong saved route: $($saved | ConvertTo-Json -Compress)"
    }
    if ((Control @('inspect','--pane',"$original")).ssh.jump_hosts.Count -ne 0) {
        throw 'Saving the profile changed an existing direct login'
    }
} finally {
    Close-FixtureApp $app
}
