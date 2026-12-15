# Called by workspace-ui-smoke.ps1 with the isolated catalog and pane editor helpers.
function Test-WorkspacePaneArrangement {
    function Wait-PanePosition([string]$Description, [string]$PathPattern) {
        # The four-row diagram may be too tall to display. The selected pane's
        # position still describes every divider from outside to inside.
        $null = Wait-Until $Description {
            (Get-NativeTextLabels) -match "^$PathPattern.*Focused on open$"
        }
    }

    function Reopen-OriginalPanes {
        $null = Wait-Until 'no pane edits remain staged' {
            $save = Find-Element 'Save tab changes' ([System.Windows.Automation.ControlType]::Button)
            $save -and !$save.Current.IsEnabled
        }
        Invoke-Button (Wait-Until 'reopen the pane editor' {
            Find-Element ('Edit panes' + [char]0x2026) ([System.Windows.Automation.ControlType]::Hyperlink)
        })
        Wait-PanePosition 'restored the lower left pane in the original layout' 'Left 40%.*Bottom 50%'
    }

    $app = $null
    $Cli = $ctl
    $dot = ' ' + [char]0xb7 + ' '
    $target = "Tab 3${dot}Build console${dot}4 panes"
    $originalCatalog = [IO.File]::ReadAllBytes($catalog)
    $document = New-FourTabCatalog | ConvertFrom-Json
    $tab = $document.workspaces.'missing-profile'.tabs[2]
    $tab.layout = @{
        type = 'split'; axis = 'columns'; ratio = 0.4
        first = @{
            type = 'split'; axis = 'rows'; ratio = 0.5
            first = $tab.layout.first; second = $tab.layout.second
        }
        second = @{
            type = 'split'; axis = 'rows'; ratio = 0.5
            first = @{ type = 'leaf'; slot = 70; pane_name = 'Worker'; source = @{ kind = 'saved_profile'; value = 'Build remote' } }
            second = @{ type = 'leaf'; slot = 60; pane_name = 'Status'; source = @{ kind = 'demo' } }
        }
    }
    $before = $document | ConvertTo-Json -Depth 20
    try {
        [IO.File]::WriteAllText($catalog, $before, $encoding)
        $app = Start-WorkspaceGui @('--demo') 'workspace-pane-arrangement.err'
        $window = Wait-InputWindow
        $pane = Open-WorkspacePaneEditor $target
        Invoke-OrganizerButton 'Arrange panes in rows'
        Wait-PanePosition 'the selected pane is in a stack of rows' '(Top|Bottom) \d+%.*(Top|Bottom) \d+%'
        Invoke-OrganizerButton 'Cancel'
        Wait-EditableTab $target
        Reopen-OriginalPanes

        Invoke-OrganizerButton 'Arrange panes in columns'
        Wait-PanePosition 'the selected pane is in a row of columns' '(Left|Right) \d+%.*(Left|Right) \d+%'
        Invoke-OrganizerButton 'Apply pane changes'
        Wait-EditableTab $target
        Invoke-OrganizerButton 'Reset tab changes'
        Wait-EditableTab "Tab 1${dot}absent-profile${dot}1 pane"
        Select-NativeComboItem 'Tab to edit' $target -Close
        Wait-EditableTab $target
        Reopen-OriginalPanes

        Invoke-OrganizerButton 'Arrange panes in a grid'
        Wait-PanePosition 'the focused second pane is now in the upper right' 'Top 50%.*Right 50%'
        Invoke-OrganizerButton 'Apply pane changes'
        Wait-EditableTab $target
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Arranging panes wrote the layout before Save' }
        Assert-OnlyLabPane $pane
        Invoke-OrganizerButton 'Save tab changes'
        $null = Wait-Until 'the grid was saved' { Find-Element 'Updated tabs in missing-profile' }

        $saved = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'missing-profile'
        $tree = $saved.tabs[2].layout
        if ($tree.axis -cne 'rows' -or $tree.first.axis -cne 'columns' -or $tree.second.axis -cne 'columns' -or
            $tree.ratio -ne 0.5 -or $tree.first.ratio -ne 0.5 -or $tree.second.ratio -ne 0.5) {
            throw 'The four-pane grid was not saved as two equal rows of equal columns'
        }
        $leaves = @($tree.first.first, $tree.first.second, $tree.second.first, $tree.second.second)
        if ($saved.active_tab -ne 0 -or ($saved.tabs.focused -join ',') -cne '44,55,22,33' -or
            ($leaves.slot -join ',') -cne '11,22,70,60' -or $leaves[0].pane_name -cne 'Log tail' -or
            $leaves[2].pane_name -cne 'Worker' -or $leaves[3].pane_name -cne 'Status' -or
            ($leaves.source.kind -join ',') -cne 'demo,demo,saved_profile,demo' -or
            $leaves[2].source.value -cne 'Build remote') {
            throw 'Arranging panes changed their order, identities, launch sources or focus'
        }
        Assert-OnlyLabPane $pane
        Write-Output 'Offline saved pane arrangements smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllBytes($catalog, $originalCatalog)
    }
}
