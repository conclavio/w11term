# Called by workspace-ui-smoke.ps1 with the same isolated catalog and UI helpers.
function Test-OrganizeWorkspacePanes {
    function Open-SavedPanes {
        Invoke-Button (Wait-Until 'open the saved pane editor' {
            $link = Find-Element ('Edit panes' + [char]0x2026) ([System.Windows.Automation.ControlType]::Hyperlink)
            if ($link -and $link.Current.IsEnabled) { $link }
        })
        $null = Wait-Until 'the second pane has the saved focus' {
            $focus = Find-Element 'Focus on open' $button
            $later = Find-Element 'Move pane later' $button
            $focus -and !$focus.Current.IsEnabled -and $later -and !$later.Current.IsEnabled
        }
    }

    $app = $null
    $Cli = $ctl
    $dot = ' ' + [char]0xb7 + ' '
    $button = [System.Windows.Automation.ControlType]::Button
    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $split = "Tab 3${dot}Build console${dot}2 panes"
    $before = New-FourTabCatalog
    try {
        [IO.File]::WriteAllText($catalog, $before, $encoding)
        $app = Start-WorkspaceGui @('--demo') 'organize-panes.err'
        $window = Wait-InputWindow
        $original = Wait-Until 'the lab pane before editing the split' {
            $reply = & $ctl --pid $app.Id list 2>$null | ConvertFrom-Json
            if ($reply.ok -and $reply.result.sessions.Count -eq 1) { $reply.result.sessions[0].id }
        }
        $null = Open-WorkspacePicker
        Invoke-Button (Wait-Until 'manage the incomplete layout' { Find-Element 'Manage workspace missing-profile' })
        Invoke-Button (Wait-Until 'organize saved tabs' { Find-Element ('Organize tabs' + [char]0x2026) })
        Select-NativeComboItem 'Tab to edit' $split -Close
        Wait-EditableTab $split

        Open-SavedPanes
        $null = Wait-Until 'split buttons match the left third and the right two thirds' {
            $first = Find-Element 'Select pane 1' $button
            $second = Find-Element 'Select pane 2' $button
            if (!$first -or !$second) { return }
            $left = $first.Current.BoundingRectangle
            $right = $second.Current.BoundingRectangle
            $left.Width -gt 0 -and $left.Right -le $right.Left -and
                [Math]::Abs($left.Top - $right.Top) -le 2 -and
                [Math]::Abs(2 * $left.Width - $right.Width) -le 5
        }
        Invoke-OrganizerButton 'Select pane 1'
        $null = Wait-Until 'diagram selects the pane without changing its saved focus' {
            $field = Find-Element 'Saved pane name' $edit
            $focus = Find-Element 'Focus on open' $button
            $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'Log tail' -and
                $focus -and $focus.Current.IsEnabled
        }
        Invoke-OrganizerButton 'Remove pane from layout'
        $null = Wait-Until 'the remaining pane cannot be removed' {
            $remove = Find-Element 'Remove pane from layout' $button
            $remove -and !$remove.Current.IsEnabled -and !(Find-Element 'Select pane 1' $button)
        }
        Invoke-OrganizerButton 'Cancel'
        Wait-EditableTab $split
        $null = Wait-Until 'cancelling the removal leaves no draft edits' {
            $save = Find-Element 'Save tab changes' $button
            $save -and !$save.Current.IsEnabled
        }

        Open-SavedPanes
        Select-NativeComboItem 'Pane to edit' "Pane 1${dot}Log tail" -Close
        $name = Wait-Until 'the first pane name is editable' {
            $field = Find-Element 'Saved pane name' $edit
            if ($field -and $field.GetCurrentPattern($value).Current.Value -ceq 'Log tail') { $field }
        }
        $name.GetCurrentPattern($value).SetValue('Worker output')
        Invoke-OrganizerButton 'Focus on open'
        $null = Wait-Until 'the renamed pane has the saved focus' {
            $field = Find-Element 'Saved pane name' $edit
            $focus = Find-Element 'Focus on open' $button
            $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'Worker output' -and
                $focus -and !$focus.Current.IsEnabled
        }
        Invoke-OrganizerButton 'Move pane later'
        $null = Wait-Until 'the focused pane moved into the last position' {
            $later = Find-Element 'Move pane later' $button
            $focus = Find-Element 'Focus on open' $button
            $later -and !$later.Current.IsEnabled -and $focus -and !$focus.Current.IsEnabled
        }
        Invoke-OrganizerButton 'Apply pane changes'
        Wait-EditableTab $split
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Applying the pane draft changed the catalog before Save' }
        Invoke-OrganizerButton 'Save tab changes'
        $null = Wait-Until 'the updated pane layout was saved' { Find-Element 'Updated tabs in missing-profile' }

        $saved = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'missing-profile'
        $tree = $saved.tabs[2].layout
        if ($saved.active_tab -ne 0 -or ($saved.tabs.focused -join ',') -cne '44,55,11,33' -or
            $tree.type -cne 'split' -or $tree.axis -cne 'columns' -or [Math]::Abs($tree.ratio - (1 / 3)) -gt 0.000001 -or
            $tree.first.slot -ne 22 -or $tree.first.pane_name -or
            $tree.second.slot -ne 11 -or $tree.second.pane_name -cne 'Worker output') {
            throw 'The reordered panes, focus, title or split proportions did not survive saving'
        }
        $sessions = @((Control @('list')).sessions)
        if ($sessions.Count -ne 1 -or $sessions[0].id -ne $original) { throw 'Editing saved panes changed live sessions' }
        Write-Output 'Saved workspace pane organizer smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllText($catalog, $fixture, $encoding)
    }
}
