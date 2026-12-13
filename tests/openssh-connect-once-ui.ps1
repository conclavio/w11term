param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$env:USERPROFILE = Join-Path $State 'ssh-home'
$null = [IO.Directory]::CreateDirectory((Join-Path $env:USERPROFILE '.ssh'))
$isAdmin = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
$known = if ($isAdmin) { Join-Path $env:W11TERM_DATA_DIR 'known_hosts' } else { Join-Path $env:USERPROFILE '.ssh/known_hosts' }
$config = Join-Path $State 'config'
$originalConfig = [IO.File]::ReadAllText($config)
$originalCatalog = [IO.File]::ReadAllText($profiles)
$peer = ($originalCatalog | ConvertFrom-Json).profiles.'palette-ssh'
$endpoint = "$($peer.user)@$($peer.host):$($peer.port)"
$trustAlias = 'one-time-config.test'
$pin = [IO.File]::ReadAllText((Join-Path $State 'host-key-fingerprint'))
$edit = [System.Windows.Automation.ControlType]::Edit
$tabItem = [System.Windows.Automation.ControlType]::TabItem
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = [char]0xb7

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name' button" {
        $control = Find-Element $Name $button
        if ($control -and $control.Current.IsEnabled) { $control }
    })
}
function Field([string]$Name) {
    (Wait-Until $Name { Find-Element $Name $edit }).GetCurrentPattern($value)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    Run-Palette ('Quick connect' + [char]0x2026)
    $draft = 'draft@example.test'
    (Field 'SSH destination').SetValue($draft)
    Click ('OpenSSH aliases' + [char]0x2026)
    (Field 'OpenSSH config path').SetValue('')
    $null = Wait-Until 'Preview hosts observes the cleared path' {
        $preview = Find-Element 'Preview hosts' $button
        $preview -and !$preview.Current.IsEnabled
    }
    (Field 'OpenSSH config path').SetValue($config)
    Click 'Preview hosts'
    $aliasSearch = 'Search OpenSSH aliases'
    try {
        $null = Field $aliasSearch
    } catch {
        throw "$($_.Exception.Message). OpenSSH preview: $((Get-NativeTextLabels) -join ' | ')"
    }
    Click 'Show OpenSSH alias search syntax'
    $null = Wait-Until 'OpenSSH alias search help opens' { Find-Element 'OpenSSH alias search syntax' }
    Click 'Hide OpenSSH alias search syntax'
    $null = Wait-Until 'OpenSSH alias search help closes' { !(Find-Element 'OpenSSH alias search syntax') }
    $editAlias = 'Edit and test' + [char]0x2026
    foreach ($name in 'blocked-route','blocked-trust') {
        (Field $aliasSearch).SetValue(('^{0}$' -f $name))
        $null = Wait-Until "blocked OpenSSH alias '$name'" {
            $connection = Find-Element 'Connect once' $button
            $review = Find-Element $editAlias $button
            (Find-Element "Cannot import $name") -and $connection -and !$connection.Current.IsEnabled -and
                $review -and !$review.Current.IsEnabled
        }
    }

    (Field $aliasSearch).SetValue('unmatched-host')
    $null = Wait-Until 'an empty result clears the preview and connection actions' {
        (Find-Element 'No matching OpenSSH aliases') -and
            !(Find-Element 'Cannot import blocked-trust') -and !(Find-Element 'Connect once' $button)
    }
    $aliasQuery = 'PSSH ^{0}@{1}:{2}$ !blocked' -f $peer.user, $peer.host, $peer.port
    (Field $aliasSearch).SetValue($aliasQuery)
    $null = Wait-Until 'the connection preview uses the selected config despite the matching profile name' {
        $connection = Find-Element 'Connect once' $button
        $save = Find-Element 'Profile already exists' $button
        $picker = Find-Element 'Host alias' ([System.Windows.Automation.ControlType]::ComboBox)
        if ($connection -and $save -and $picker) {
            $selected = $picker.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq 'palette-ssh' -and
                $connection.Current.IsEnabled -and !$save.Current.IsEnabled
        }
    }
    if (@((Sessions)).Count -ne 1 -or (Find-Element 'Accept and save' $button)) {
        throw 'Previewing the OpenSSH config attempted a connection'
    }
    Click 'Connect once'
    $null = Wait-Until 'host-key verification uses the reviewed alias and peer fingerprint' {
        (Find-Element "Connecting to $($peer.host):$($peer.port)`nSave the host key as $trustAlias") -and
            (Find-Element "ssh-ed25519`n$pin")
    }
    Click 'Accept and save'
    $pane = Wait-Until 'active one-time OpenSSH tab' {
        (Sessions | Where-Object { $_.active -and $_.label -ceq "palette-ssh $dot OpenSSH" }).id
    }
    Wait-Text $pane 'ready'
    Send-Remote $pane 'one-time alias echo'
    if (!(Test-Path -LiteralPath $known) -or !([IO.File]::ReadAllText($known).Contains("$trustAlias ssh-ed25519 "))) {
        throw 'The accepted host key was not recorded under the reviewed alias'
    }

    $preview = Wait-Until 'OpenSSH preview tab is still open' { Find-Element 'Import OpenSSH config' $tabItem }
    $preview.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'the preview still shows the selected alias' { Find-Element 'Profile already exists' $button }
    Click $editAlias
    $null = Wait-Until 'a separate profile draft retains the reviewed endpoint and identity' {
        (Field 'Profile name').Current.Value -ceq 'palette-ssh copy' -and
            (Field 'Host').Current.Value -ceq $peer.host -and
            (Field 'User').Current.Value -ceq $peer.user -and
            (Field 'Port').Current.Value -eq [string]$peer.port -and
            (Field 'Private key file').Current.Value -like '*one time identity'
    }
    if (@((Sessions)).Count -ne 2 -or [IO.File]::ReadAllText($profiles) -cne $originalCatalog) {
        throw 'Opening the reviewed alias in the editor saved a profile or opened another terminal'
    }
    Click 'Test connection'
    $null = Wait-Until 'the imported key and host key alias work without opening a shell' {
        Find-Element "SSH login succeeded for $($peer.user)@$($peer.host) on port $($peer.port)."
    }
    $preview = Wait-Until 'original import preview beside the draft' { Find-Element 'Import OpenSSH config' $tabItem }
    $preview.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'editing preserves the alias filter and selection' {
        (Find-Element 'Profile already exists' $button) -and (Field $aliasSearch).Current.Value -ceq $aliasQuery
    }
    Run-Palette ('Quick connect' + [char]0x2026)
    if ((Field 'SSH destination').Current.Value -cne $draft) { throw 'Opening the alias changed the Quick Connect draft' }
    if ([IO.File]::ReadAllText($profiles) -cne $originalCatalog -or [IO.File]::ReadAllText($config) -cne $originalConfig) {
        throw 'The one-time connection changed the profiles catalog or OpenSSH config'
    }
} finally {
    Close-FixtureApp $app
}
