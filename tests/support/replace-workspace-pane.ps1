# Called by workspace-ui-smoke.ps1 with its isolated catalog and UI helpers.
function Test-ReplaceWorkspacePane {
    $app = $null
    $Cli = $ctl
    $dot = ' ' + [char]0xb7 + ' '
    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $target = "Tab 2${dot}Build remote${dot}1 pane"
    $originalCatalog = [IO.File]::ReadAllBytes($catalog)
    $before = New-FourTabCatalog
    try {
        [IO.File]::WriteAllText($catalog, $before, $encoding)
        $app = Start-WorkspaceGui @('--demo') 'replace-workspace-pane.err'
        $window = Wait-InputWindow
        $pane = Wait-Until 'the lab pane before replacing a saved source' {
            $reply = & $ctl --pid $app.Id list 2>$null | ConvertFrom-Json
            if ($reply.ok -and $reply.result.sessions.Count -eq 1) { $reply.result.sessions[0].id }
        }
        $null = Open-WorkspacePicker
        Invoke-Button (Wait-Until 'manage the incomplete layout' { Find-Element 'Manage workspace missing-profile' })
        Invoke-Button (Wait-Until 'organize saved tabs' { Find-Element ('Organize tabs' + [char]0x2026) })
        Select-NativeComboItem 'Tab to edit' $target -Close
        Wait-EditableTab $target
        Invoke-Button (Wait-Until 'edit the SSH startup pane' {
            Find-Element ('Edit panes' + [char]0x2026) ([System.Windows.Automation.ControlType]::Hyperlink)
        })
        $name = Wait-Until 'the editable pane name' { Find-Element 'Saved pane name' $edit }
        $name.GetCurrentPattern($value).SetValue('Build tools')
        $null = Wait-Until 'the new name is staged' {
            $field = Find-Element 'Saved pane name' $edit
            $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'Build tools'
        }
        Invoke-OrganizerButton 'Replace pane from profile'
        $null = Wait-Until 'the chooser explains which SSH command replacement removes' {
            $labels = Get-NativeTextLabels
            (Find-Element 'Find a profile' $edit) -and ($labels -match 'echo preview-only') -and
                ($labels -match 'removes the saved SSH startup')
        }
        Invoke-OrganizerButton 'Choose profile Startup fallback'
        Invoke-OrganizerButton 'Replace pane'
        Invoke-OrganizerButton 'Apply pane changes'
        Wait-EditableTab "Tab 2${dot}Startup fallback${dot}1 pane"
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Pane replacement was published before Save' }
        Invoke-OrganizerButton 'Save tab changes'
        $null = Wait-Until 'the replacement was saved' { Find-Element 'Updated tabs in missing-profile' }

        $saved = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'missing-profile'
        $tabs = $saved.tabs
        $leaf = $tabs[1].layout
        if ($saved.active_tab -ne 0 -or ($tabs.focused -join ',') -cne '44,55,22,33' -or
            $tabs[0].layout.source.value -cne 'absent-profile' -or $tabs[2].title -cne 'Build console' -or
            $tabs[2].layout.first.pane_name -cne 'Log tail' -or $tabs[2].layout.second.slot -ne 22 -or
            $tabs[3].layout.source.kind -cne 'demo') {
            throw 'Replacing one saved pane changed tab focus or a neighboring tab'
        }
        if ($leaf.type -cne 'leaf' -or $leaf.slot -ne 55 -or $leaf.pane_name -cne 'Build tools' -or
            $leaf.source.kind -cne 'local' -or $leaf.source.value.name -cne 'Startup fallback' -or
            $leaf.source.value.shell.executable -cne 'cmd.exe' -or ($leaf.source.value.shell.args -join ',') -cne '/d,/q' -or
            ($tabs[1] | ConvertTo-Json -Depth 20) -match 'Build remote|echo preview-only|/srv/test|build\.example\.test') {
            throw 'The local replacement lost pane identity or retained the old SSH startup recipe'
        }
        Assert-OnlyLabPane $pane
        Write-Output 'Offline workspace pane replacement smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllBytes($catalog, $originalCatalog)
    }
}
