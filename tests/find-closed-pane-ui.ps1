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
    $null = Wait-Until 'no matches or separate action' {
        (Find-Element 'No matching closed panes') -and !(Find-Element 'Reopen in new tab' $button)
    }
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
    $null = Control @('close-pane','--pane',"$($fresh.id)")
    Wait-Focus $top
    Press-Key 0x72
    $null = Wait-PickerEditor 'Search closed panes' 'a split that could be restored in place'
    Invoke-Button (Wait-Until 'reopen in a new tab even with a valid neighbor' {
        $item = Find-Element 'Reopen in new tab' $button
        if ($item -and $item.Current.IsEnabled -and (Find-Element $newer $button)) { $item }
    })
    $separate = Wait-Until 'reopened shell is in its own tab' {
        $rows = @(Sessions)
        $row = $rows | Where-Object active
        $survivor = $rows | Where-Object id -eq $top
        if ($rows.Count -eq 4 -and $survivor -and $row.label -ceq 'Palette PowerShell' -and
            $row.id -ne $fresh.id -and $row.tab_id -notin @($survivor.tab_id,$restored.tab_id)) { $row }
    }
    Wait-Text $separate.id 'PS '

    # Change the original split after closing its right side. Enter must
    # follow the fallback shown by the picker without splitting the replacement.
    $null = Control @('close-pane','--pane',"$($local.id)")
    $changed = (Control @('split-pane','--pane',"$($restored.id)",'--profile','Palette PowerShell','--axis','rows')).pane
    Wait-Text $changed 'PS '
    Wait-Focus $separate.id
    Press-Key 0x72
    $null = Wait-PickerEditor 'Search closed panes' 'invalidated split location'
    $null = Wait-Until 'the result warns that Enter will open a new tab' {
        Find-Element "Palette PowerShell    New tab $dot Operations $dot Right" $button
    }
    Press-Key 13
    $fallback = Wait-Until 'the replacement split remains intact' {
        $rows = @(Sessions)
        $row = $rows | Where-Object active
        if ($rows.Count -eq 5 -and $row.label -ceq 'Palette PowerShell' -and
            ($rows | Where-Object id -eq $changed).tab_id -eq $restored.tab_id -and
            @($rows | Where-Object tab_id -eq $restored.tab_id).Count -eq 2 -and
            @($rows.tab_id | Select-Object -Unique).Count -eq 4) { $row }
    }
    Wait-Text $fallback.id 'PS '
    Press-Key 0x72
    $null = Wait-Until 'no consumed pane remains in history' { Find-Element 'No recently closed split panes' }
    Press-Key 27
    Wait-Focus $fallback.id
    $catalog = [IO.File]::ReadAllText($profiles)
    $workspaceFile = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
    $workspaces = [IO.File]::ReadAllText($workspaceFile)
    $null = Control @('close-pane','--pane',"$changed")
    $liveIds = @((Sessions).id | Sort-Object)
    Press-Key 0x72
    $null = Wait-PickerEditor 'Search closed panes' 'history before removing the remaining entry'
    Invoke-Button (Wait-Until 'remove the closed split without starting a shell' {
        $item = Find-Element 'Remove from history' $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
    $null = Wait-Until 'removed split disappears and the action goes away' {
        (Find-Element 'No recently closed split panes') -and !(Find-Element 'Remove from history' $button)
    }
    Press-Key 27
    Wait-Focus $fallback.id
    if ((Compare-Object $liveIds @((Sessions).id | Sort-Object)) -or
        [IO.File]::ReadAllText($profiles) -cne $catalog -or [IO.File]::ReadAllText($workspaceFile) -cne $workspaces) {
        throw 'Removing a closed split changed live panes, profiles or saved workspaces'
    }
} finally {
    Close-FixtureApp $app
}
