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
    $document = New-FourTabCatalog | ConvertFrom-Json
    $last = $document.workspaces.'missing-profile'.tabs[3]
    $last.layout = @{
        type = 'split'; axis = 'columns'; ratio = 0.5
        first = @{ type = 'leaf'; slot = 60; source = @{ kind = 'demo' } }
        second = @{
            type = 'split'; axis = 'rows'; ratio = 0.5
            first = @{ type = 'leaf'; slot = 61; source = @{ kind = 'demo' } }
            second = $last.layout
        }
    }
    $before = $document | ConvertTo-Json -Depth 20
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
        Invoke-OrganizerButton 'Rotate split'
        $sliderType = [System.Windows.Automation.ControlType]::Slider
        $range = [System.Windows.Automation.RangeValuePattern]::Pattern
        $slider = Wait-Until 'the left pane is now on top' {
            $top = Find-Element 'Top pane height' $sliderType
            $first = Find-Element 'Select pane 1' $button
            $second = Find-Element 'Select pane 2' $button
            if ($top -and $first -and $second -and
                $first.Current.BoundingRectangle.Bottom -le $second.Current.BoundingRectangle.Top) {
                $top
            }
        }
        $slider.GetCurrentPattern($range).SetValue(60.0)
        $null = Wait-Until 'diagram reflects a 60 percent upper pane' {
            $first = Find-Element 'Select pane 1' $button
            $second = Find-Element 'Select pane 2' $button
            $first -and $second -and $second.Current.BoundingRectangle.Height -gt 0 -and
                [Math]::Abs($first.Current.BoundingRectangle.Height / $second.Current.BoundingRectangle.Height - 1.5) -lt 0.1 -and
                (Find-Element 'Top 60%')
        }
        $slider.GetCurrentPattern($range).SetValue(5.0)
        $null = Wait-Until 'small panes show a warning and retain the picker' {
            !(Find-Element 'Select pane 1' $button) -and (Find-Element 'Pane to edit') -and
                ((Get-NativeTextLabels) -match 'Too little room to preview every pane')
        }
        Invoke-OrganizerButton 'Make panes equal'
        $null = Wait-Until 'the split is balanced' {
            $slider = Find-Element 'Top pane height' $sliderType
            $slider -and $slider.GetCurrentPattern($range).Current.Value -eq 50 -and
                (Find-Element 'Select pane 1' $button)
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
        $null = Wait-Until 'cancel restored the original side-by-side divider' {
            $slider = Find-Element 'Left pane width' $sliderType
            $slider -and [Math]::Abs($slider.GetCurrentPattern($range).Current.Value - (100.0/3)) -lt 1
        }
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
        $slider = Find-Element 'Left pane width' $sliderType
        $slider.GetCurrentPattern($range).SetValue(40.0)
        $null = Wait-Until 'the focused pane is on the right at sixty percent' {
            (Get-NativeTextLabels) -match 'Right 60%'
        }
        Invoke-OrganizerButton 'Apply pane changes'
        Wait-EditableTab $split
        # The bottom-right pane shares two dividers. Only edit its outer split.
        $nested = "Tab 4${dot}3 panes"
        Select-NativeComboItem 'Tab to edit' $nested -Close
        Wait-EditableTab $nested
        Open-SavedPanes
        $null = Wait-Until 'the nearest divider is initially selected' { Find-Element 'Top pane height' $sliderType }
        Select-NativeComboItem 'Divider to edit' "Outer${dot}Left / right" -Close
        $outer = Wait-Until 'the outer divider has been selected' { Find-Element 'Left pane width' $sliderType }
        $outer.GetCurrentPattern($range).SetValue(65.0)
        $null = Wait-Until 'the inner split is still balanced' {
            (Get-NativeTextLabels) -match 'Right 35%.*Bottom 50%'
        }
        Invoke-OrganizerButton 'Apply pane changes'
        Wait-EditableTab $nested
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Applying the pane draft changed the catalog before Save' }
        Invoke-OrganizerButton 'Save tab changes'
        $null = Wait-Until 'the updated pane layout was saved' { Find-Element 'Updated tabs in missing-profile' }

        $saved = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'missing-profile'
        $tree = $saved.tabs[2].layout
        $nestedTree = $saved.tabs[3].layout
        if ($nestedTree.ratio -ne 0.65 -or $nestedTree.axis -ne 'columns' -or
            $nestedTree.second.axis -ne 'rows' -or $nestedTree.second.ratio -ne 0.5 -or $nestedTree.second.second.slot -ne 33) {
            throw 'Changing the outer divider changed a nested split or its focused pane'
        }
        if ($saved.active_tab -ne 0 -or ($saved.tabs.focused -join ',') -cne '44,55,11,33' -or
            $tree.type -cne 'split' -or $tree.axis -cne 'columns' -or [Math]::Abs($tree.ratio - 0.4) -gt 0.000001 -or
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
