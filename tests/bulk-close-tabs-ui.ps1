param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$tab = [System.Windows.Automation.ControlType]::TabItem
$menu = [System.Windows.Automation.ControlType]::MenuItem

function New-LocalPane([int]$Existing) {
    Run-Palette ('New tab with Palette PowerShell ' + [char]0xb7 + ' Local')
    $id = Wait-Until 'new active PowerShell tab' {
        $pane = Sessions | Where-Object { $_.active -and $_.label -eq 'Palette PowerShell' -and $_.id -ne $Existing }
        if ($pane) { $pane.id }
    }
    Wait-Text $id 'PS '
    return $id
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','120','--rows','28') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $original = @(Sessions)[0]
    $ssh = $original.id
    Wait-Text $ssh 'ready'
    Send-Remote $ssh 'before/'
    Run-Palette 'Pin tab'
    $null = Wait-Until 'pinned SSH tab' { Find-Element 'Pinned: palette-ssh' $tab }

    $left = New-LocalPane 0
    $before = Identity $left 'BeforeCloseRight' '$global:DupValue="original"; '
    Run-Palette 'Settings'
    $null = Wait-Until 'open Settings tab' { Find-Element 'Settings' $tab }
    $right = New-LocalPane $left
    $closing = Identity $right 'OriginalRight' '$global:DupValue="closing"; '

    Press-Key 0x78 # F9 selects the second tab, beside the pinned SSH tab
    Wait-Focus $left
    Run-Palette 'Close tabs to the right'
    $null = Wait-Until 'only pinned SSH and the selected PowerShell remain' {
        $panes = @(Sessions)
        $panes.Count -eq 2 -and ($panes | Where-Object { $_.id -eq $left -and $_.active }) -and
            ($panes | Where-Object id -eq $ssh) -and !(Find-Element 'Settings' $tab)
    }
    $after = Identity $left 'AfterCloseRight' ''
    if ($after[1].Value -cne $before[1].Value -or $after[2].Value -cne 'original') {
        throw 'Close tabs to the right replaced the selected PowerShell shell'
    }

    Run-Palette 'Reopen last closed tab layout'
    $reopened = Wait-Until 'fresh PowerShell restored from close history' {
        $pane = Sessions | Where-Object { $_.active -and $_.label -eq 'Palette PowerShell' -and $_.id -ne $left -and $_.id -ne $right }
        if ($pane) { $pane.id }
    }
    Wait-Text $reopened 'PS '
    $fresh = Identity $reopened 'ReopenedRight' 'if ($null -eq $global:DupValue) { $global:DupValue="fresh" }; '
    if ($fresh[1].Value -ceq $closing[1].Value -or $fresh[2].Value -cne 'fresh') {
        throw 'Close history did not start a fresh shell for the closed tab'
    }

    Invoke-Button (Wait-Until 'tab menu' { Find-Element 'Tab menu' $button })
    Expand-TabCategory 'Tabs'
    Invoke-Button (Wait-Until 'Close other tabs' { Find-Element 'Close other tabs' $menu })
    $null = Wait-Until 'only pinned SSH and the reopened PowerShell remain' {
        $panes = @(Sessions)
        $panes.Count -eq 2 -and ($panes | Where-Object { $_.id -eq $reopened -and $_.active }) -and
            ($panes | Where-Object { $_.id -eq $ssh -and $_.connection_generation -eq $original.connection_generation })
    }
    $after = Identity $reopened 'AfterCloseOther' ''
    if ($after[1].Value -cne $fresh[1].Value -or $after[2].Value -cne 'fresh') {
        throw 'Close other tabs replaced the selected PowerShell shell'
    }
    Send-Remote $ssh 'after/'

    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $select = [System.Windows.Automation.SelectionItemPattern]::Pattern
    $catalog = [IO.File]::ReadAllText($profiles)
    Invoke-Button (Get-NativeMenuAction 'New tab' ('New Profile' + [char]0x2026))
    $name = Wait-Until 'new SSH profile editor' { Find-Element 'Profile name' $edit }
    $name.GetCurrentPattern($value).SetValue('Unfinished profile')
    $title = 'New ' + [char]0xb7 + ' Unfinished profile'
    $null = Wait-Until 'draft named' {
        Find-Element $title $tab
    }
    Press-Key 0x78
    Wait-Focus $reopened
    Run-Palette 'Settings'
    $null = Wait-Until 'Settings next to the profile editor' { Find-Element 'Settings' $tab }
    Press-Key 0x78
    Wait-Focus $reopened
    Run-Palette 'Close other tabs'
    $null = Wait-Until 'review includes two tabs' { Find-Element 'Close 2 tabs' $button }
    Invoke-Button (Wait-Until 'cancel the close' { Find-Element 'Cancel' $button -Visible })
    $null = Wait-Until 'cancel keeps both tabs' {
        !(Find-Element 'Close 2 tabs' $button) -and (Find-Element 'Settings' $tab) -and
            (Find-Element $title $tab)
    }
    Run-PaletteAfterDialog 'Close tabs to the right'
    Invoke-Button (Wait-Until 'keep only the editor' { Find-Element 'Keep editors' $button -Visible })
    $draft = Wait-Until 'only Settings closed' {
        if (!(Find-Element 'Settings' $tab)) { Find-Element $title $tab }
    }
    Wait-Focus $reopened
    $draft.GetCurrentPattern($select).Select()
    $null = Wait-Until 'unfinished profile name survived' {
        $field = Find-Element 'Profile name' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'Unfinished profile'
    }
    Press-Key 0x78
    Wait-Focus $reopened
    Run-Palette 'Close other tabs'
    Invoke-Button (Wait-Until 'explicitly discard the editor' { Find-Element 'Close 1 tab' $button -Visible })
    $null = Wait-Until 'discarded the profile' { !(Find-Element $title $tab) }
    Wait-Focus $reopened
    if ([IO.File]::ReadAllText($profiles) -cne $catalog) { throw 'Closing the draft saved a profile' }
    $live = @(Sessions)
    if ($live.Count -ne 2 -or !($live | Where-Object { $_.id -eq $ssh -and $_.connection_generation -eq $original.connection_generation })) {
        throw 'Closing the profile disturbed a live session'
    }
    $last = New-LocalPane $reopened
    Run-Palette 'Close tabs to the left'
    $null = Wait-Until 'close left preserved the selected shell and the pin' {
        $panes = @(Sessions)
        $panes.Count -eq 2 -and ($panes | Where-Object { $_.id -eq $last -and $_.active }) -and
            ($panes | Where-Object { $_.id -eq $ssh -and $_.connection_generation -eq $original.connection_generation })
    }
} finally {
    Close-FixtureApp $app
}
