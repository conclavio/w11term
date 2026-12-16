# Called by workspace-ui-smoke.ps1 with its isolated catalog and UI helpers.
function Test-SplitWorkspace {
    function Select-SplitProfile {
        Invoke-OrganizerButton 'Split pane from profile'
        $null = Wait-Until 'the split profile picker' {
            Find-Element 'Find a profile' ([System.Windows.Automation.ControlType]::Edit)
        }
        Invoke-OrganizerButton 'Choose profile Build remote'
        $null = Wait-Until 'both split directions are available for the reviewed SSH profile' {
            $right = Find-Element 'Split right' $button
            $below = Find-Element 'Split below' $button
            $right -and $right.Current.IsEnabled -and $below -and $below.Current.IsEnabled -and
                ((Get-NativeTextLabels) -match 'ops@build\.example\.test:2290')
        }
    }

    function Wait-SplitPane([string]$Label, [bool]$FocusedOnOpen) {
        $null = Wait-Until "editing '$Label' with the original saved focus" {
            try {
                $combo = Find-Element 'Pane to edit' ([System.Windows.Automation.ControlType]::ComboBox)
                $focus = Find-Element 'Focus on open' $button
                if (!$combo -or !$focus) { return }
                $selected = @($combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
                $selected.Count -eq 1 -and $selected[0].Current.Name -ceq $Label -and
                    $focus.Current.IsEnabled -ne $FocusedOnOpen
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
            }
        }
    }

    $app = $null
    $Cli = $ctl
    $button = [System.Windows.Automation.ControlType]::Button
    $dot = ' ' + [char]0xb7 + ' '
    $split = "Tab 3${dot}Build console${dot}2 panes"
    $originalCatalog = [IO.File]::ReadAllBytes($catalog)
    $before = New-FourTabCatalog
    try {
        [IO.File]::WriteAllText($catalog, $before, $encoding)
        $app = Start-WorkspaceGui @('--demo') 'split-workspace.err'
        $window = Wait-InputWindow
        $pane = Wait-Until 'the lab pane before splitting a saved pane' {
            $reply = & $ctl --pid $app.Id list 2>$null | ConvertFrom-Json
            if ($reply.ok -and $reply.result.sessions.Count -eq 1) { $reply.result.sessions[0].id }
        }
        $null = Open-WorkspacePicker
        Invoke-Button (Wait-Until 'manage the incomplete layout' { Find-Element 'Manage workspace missing-profile' })
        Invoke-Button (Wait-Until 'organize saved tabs' { Find-Element ('Organize tabs' + [char]0x2026) })
        Select-NativeComboItem 'Tab to edit' $split -Close
        Wait-EditableTab $split
        Invoke-Button (Wait-Until 'edit the saved split' {
            Find-Element ('Edit panes' + [char]0x2026) ([System.Windows.Automation.ControlType]::Hyperlink)
        })
        Wait-SplitPane 'Pane 2' $true
        Select-SplitProfile
        Invoke-OrganizerButton 'Cancel'
        Wait-SplitPane 'Pane 2' $true
        $null = Wait-Until 'cancelling the picker left the pane draft untouched' {
            $apply = Find-Element 'Apply pane changes' $button
            $apply -and !$apply.Current.IsEnabled
        }

        Select-SplitProfile
        Invoke-OrganizerButton 'Split right'
        Wait-SplitPane "Pane 3${dot}Build remote" $false
        Select-SplitProfile
        Invoke-OrganizerButton 'Split below'
        Wait-SplitPane "Pane 4${dot}Build remote" $false
        Invoke-OrganizerButton 'Apply pane changes'
        Wait-EditableTab "Tab 3${dot}Build console${dot}4 panes"
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'The new splits were published before Save' }
        Assert-OnlyLabPane $pane
        Invoke-OrganizerButton 'Save tab changes'
        $null = Wait-Until 'the nested splits were saved' { Find-Element 'Updated tabs in missing-profile' }
        $saved = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'missing-profile'
        $tree = $saved.tabs[2].layout
        $right = $tree.second
        $stack = $right.second
        if ($saved.active_tab -ne 0 -or ($saved.tabs.focused -join ',') -cne '44,55,22,33' -or
            $tree.axis -cne 'columns' -or [Math]::Abs($tree.ratio - 1.0/3) -gt 0.000001 -or
            $tree.first.slot -ne 11 -or $tree.first.pane_name -cne 'Log tail' -or
            $right.first.slot -ne 22 -or $right.first.source.kind -cne 'demo') {
            throw 'Splitting the second pane changed an existing pane, divider or saved focus'
        }
        if ($right.axis -cne 'columns' -or $right.ratio -ne 0.5 -or
            $stack.axis -cne 'rows' -or $stack.ratio -ne 0.5) {
            throw 'The second split should divide only the new right pane into equal rows'
        }
        $slots = @($saved.tabs[0].layout.slot, $saved.tabs[1].layout.slot, $tree.first.slot,
            $right.first.slot, $stack.first.slot, $stack.second.slot, $saved.tabs[3].layout.slot)
        if ($slots -contains $null -or @($slots | Sort-Object -Unique).Count -ne 7) {
            throw 'The new splits need distinct pane slots across the entire workspace'
        }
        foreach ($leaf in @($stack.first, $stack.second)) {
            if ($leaf.type -cne 'leaf' -or $leaf.source.kind -cne 'saved_profile' -or
                $leaf.source.value -cne 'Build remote' -or $null -ne $leaf.pane_name) {
                throw 'Both added panes should use the SSH profile by name with automatic pane names'
            }
        }
        Assert-OnlyLabPane $pane
        Write-Output 'Offline workspace pane split smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllBytes($catalog, $originalCatalog)
    }
}
