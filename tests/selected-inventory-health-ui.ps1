param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern

function Assert-InventoryFilter([string]$FieldName, [string]$Query, [string]$Items,
                                [string]$MatchButton, [string]$OtherButton) {
    $null = Wait-Until "the $Items list shows only the match for '$Query'" {
        $field = Find-Element $FieldName $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $Query -and
            (Find-Element "1 of 2 $Items") -and (Find-Element $MatchButton $button) -and
            !(Find-Element $OtherButton $button)
    }
    $null = Wait-Until "clearing '$Query' restores the other row" {
        $field = Find-Element $FieldName $edit
        if (!$field) { return }
        $entry = $field.GetCurrentPattern($value)
        if ($entry.Current.Value -cne '') {
            $entry.SetValue('')
            return
        }
        (Find-Element "2 of 2 $Items") -and (Find-Element $MatchButton $button) -and
            (Find-Element $OtherButton $button)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile','palette-ssh','--cols','160') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Text $remote 'inventory-ready'
    Wait-Focus $remote
    Select-NativeTerminalText 'palette-ssh' 'worker@blue.service'
    Run-Palette 'Find selected service in SSH Health'
    Assert-InventoryFilter 'Filter systemd services' 'unit:worker@blue.service' 'services' `
        'Journal for worker@blue.service' 'Journal for old-worker@blue.service'

    Invoke-Button (Find-Element 'Close SSH Health' $button)
    $null = Wait-Until 'service inventory closes' { !(Find-Element 'Close SSH Health' $button) }
    Wait-Focus $remote
    Select-NativeTerminalText 'palette-ssh' 'a1b2c3d4e5f6'
    Run-Palette 'Find selected container in SSH Health'
    Assert-InventoryFilter 'Filter Docker containers' 'id:a1b2c3d4e5f6' 'containers' `
        'Logs for web' 'Logs for web-shadow'

    Invoke-Button (Find-Element 'Close SSH Health' $button)
    $null = Wait-Until 'container inventory closes' { !(Find-Element 'Close SSH Health' $button) }
    Wait-Focus $remote
    Select-NativeTerminalText 'palette-ssh' 'Backup.timer'
    Run-Palette 'Find selected timer in SSH Health'
    Assert-InventoryFilter 'Filter systemd timers' 'unit:Backup.timer' 'timers' `
        'Inspect timer Backup.timer' 'Inspect timer old-Backup.timer'
} finally {
    Close-FixtureApp $app
}
