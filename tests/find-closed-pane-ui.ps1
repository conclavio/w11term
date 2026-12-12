param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.shortcuts.find_closed_pane = 'F3'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$value = [System.Windows.Automation.ValuePattern]::Pattern
$edit = [System.Windows.Automation.ControlType]::Edit
$dot = [char]0x00b7
$command = 'Recently closed panes' + [char]0x2026 + '    F3'
$older = "palette-ssh    Operations $dot Left"
$newer = "Palette PowerShell    Tab 2 $dot Bottom"
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--workspace','duplicate','--cols','144','--rows','32') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = Wait-Until 'initial SSH' { Sessions | Where-Object label -eq 'palette-ssh' }
    $local = Wait-Until 'neighboring PowerShell' { Sessions | Where-Object label -eq 'Palette PowerShell' }
    Wait-Text $ssh.id 'ready'
    Wait-Text $local.id 'PS '
    Send-Remote $ssh.id 'before-search/'
    $null = Control @('close-pane','--pane',"$($ssh.id)")
    $top = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Text $top 'PS '
    $bottom = (Control @('split-pane','--pane',"$top",'--profile','Palette PowerShell','--axis','rows')).pane
    Wait-Text $bottom 'PS '
    $null = Control @('close-pane','--pane',"$bottom")
    Wait-Focus $top

    Run-Palette $command -Enter
    $field = Wait-PickerEditor 'Search closed panes' 'pane history from the palette'
    $null = Wait-Until 'both former split sides appear newest first' {
        $one = Find-Element $newer $button -Visible
        $two = Find-Element $older $button -Visible
        $one -and $two -and $one.Current.BoundingRectangle.Top -lt $two.Current.BoundingRectangle.Top
    }
    $field.GetCurrentPattern($value).SetValue('missing-profile')
    $null = Wait-Until 'no matches' { Find-Element 'No matching closed panes' }
    Press-Key 27
    $null = Wait-Until 'Escape keeps both history entries' { !(Find-Element 'Search closed panes' $edit) }
    Wait-Focus $top

    Press-Key 0x72
    $field = Wait-PickerEditor 'Search closed panes' 'remapped history command'
    $field.GetCurrentPattern($value).SetValue('oprtns ^test@127.0.0.1 !bottom')
    $null = Wait-Until 'only the older SSH entry matches' {
        (Find-Element $older $button) -and !(Find-Element $newer $button)
    }
    Press-Key 0x70
    $null = Wait-Until 'F1 opens search help' { Find-Element 'Closed pane search syntax' }
    Press-Key 0x70
    $null = Wait-Until 'F1 closes help and retains the result' {
        !(Find-Element 'Closed pane search syntax') -and (Find-Element $older $button)
    }
    Press-Key 13
    $restored = Wait-Until 'only the older SSH pane reopens next to its surviving shell' {
        $rows = @(Sessions)
        $row = $rows | Where-Object label -eq 'palette-ssh'
        if ($rows.Count -eq 3 -and $row.active -and $row.id -ne $ssh.id -and
            $row.tab_id -eq $local.tab_id -and ($rows | Where-Object id -eq $local.id).visible) { $row }
    }
    Wait-Text $restored.id 'ready'
    Send-Remote $restored.id 'after-search/'
    Run-Palette 'Reopen last closed pane' -Enter
    $fresh = Wait-Until 'newer entry still available from ordinary undo' {
        $rows = @(Sessions)
        $row = $rows | Where-Object active
        if ($rows.Count -eq 4 -and $row.id -notin @($top,$bottom) -and
            $row.tab_id -eq ($rows | Where-Object id -eq $top).tab_id -and $row.label -eq 'Palette PowerShell') { $row }
    }
    Wait-Text $fresh.id 'PS '
    Press-Key 0x72
    $null = Wait-Until 'no consumed pane remains in history' { Find-Element 'No recently closed split panes' }
} finally {
    Close-FixtureApp $app
}
