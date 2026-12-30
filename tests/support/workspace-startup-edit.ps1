# Open a tab's pane editor in New-FourTabCatalog without starting the saved sessions.
function Open-WorkspacePaneEditor([string]$TabLabel) {
    $pane = Wait-Until 'the lab pane before editing a saved launch' {
        $reply = & $ctl --pid $app.Id list 2>$null | ConvertFrom-Json
        if ($reply.ok -and $reply.result.sessions.Count -eq 1) { $reply.result.sessions[0].id }
    }
    $null = Open-WorkspacePicker
    Invoke-Button (Wait-Until 'manage the incomplete layout' { Find-Element 'Manage workspace missing-profile' })
    Invoke-Button (Wait-Until 'organize saved tabs' { Find-Element ('Organize tabs' + [char]0x2026) })
    $null = Select-NativeComboItem 'Tab to edit' $TabLabel -Close
    Wait-EditableTab $TabLabel
    Invoke-Button (Wait-Until 'edit the saved panes' {
        Find-Element ('Edit panes' + [char]0x2026) ([System.Windows.Automation.ControlType]::Hyperlink)
    })
    return $pane
}

function Set-WorkspaceLaunchField([string]$Label, [string]$From, [string]$To) {
    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $inputField = Wait-Until "'$Label' showing '$From'" {
        $field = Find-Element $Label $edit
        if ($field -and $field.GetCurrentPattern($value).Current.Value -ceq $From) { $field }
    }
    $inputField.GetCurrentPattern($value).SetValue($To)
    $null = Wait-Until "'$Label' changed to '$To'" {
        $field = Find-Element $Label $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $To
    }
}

function Test-WorkspaceStartupEdit {
    $app = $null
    $Cli = $ctl
    $dot = ' ' + [char]0xb7 + ' '
    $target = "Tab 2${dot}Build remote${dot}1 pane"
    $button = [System.Windows.Automation.ControlType]::Button
    $originalCatalog = [IO.File]::ReadAllBytes($catalog)
    $before = New-FourTabCatalog
    try {
        [IO.File]::WriteAllText($catalog, $before, $encoding)
        $app = Start-WorkspaceGui @('--demo') 'workspace-startup-edit.err'
        $window = Wait-InputWindow
        $pane = Open-WorkspacePaneEditor $target
        Invoke-OrganizerButton 'Edit pane startup'
        Set-WorkspaceLaunchField 'Remote starting directory' '/srv/test' 'relative'
        $null = Wait-Until 'a relative SSH directory blocks Apply' {
            $apply = Find-Element 'Apply startup' $button
            $apply -and !$apply.Current.IsEnabled -and (Find-Element 'Enter an absolute remote directory')
        }
        Set-WorkspaceLaunchField 'Remote starting directory' 'relative' '/srv/discard'
        Set-WorkspaceLaunchField 'Remote startup command' 'echo preview-only' 'echo discard'
        Invoke-OrganizerButton 'Cancel'
        $null = Wait-Until 'cancelling startup edits leaves the saved pane unchanged' {
            $apply = Find-Element 'Apply pane changes' $button
            $apply -and !$apply.Current.IsEnabled
        }

        Invoke-OrganizerButton 'Edit pane startup'
        Set-WorkspaceLaunchField 'Remote starting directory' '/srv/test' '/srv/build'
        Set-WorkspaceLaunchField 'Remote startup command' 'echo preview-only' 'echo build-only'
        Invoke-OrganizerButton 'Apply startup'
        Invoke-OrganizerButton 'Apply pane changes'
        Wait-EditableTab $target
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Startup edits were published before Save' }
        Assert-OnlyLabPane $pane
        Invoke-OrganizerButton 'Save tab changes'
        $null = Wait-Until 'the startup changes were saved' { Find-Element 'Updated tabs in missing-profile' }

        $saved = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'missing-profile'
        $leaf = $saved.tabs[1].layout
        $source = $leaf.source.value
        $launch = $source.launch
        if ($saved.active_tab -ne 0 -or ($saved.tabs.focused -join ',') -cne '44,55,22,33' -or
            $leaf.slot -ne 55 -or $leaf.source.kind -cne 'startup' -or
            $source.connection.kind -cne 'saved_profile' -or $source.connection.value -cne 'Build remote' -or
            $launch.host -cne 'build.example.test' -or $launch.port -ne 2290 -or $launch.user -cne 'ops' -or
            $launch.directory -cne '/srv/build' -or $launch.command -cne 'echo build-only') {
            throw 'Editing SSH startup lost the saved values, account, pane identity or focus'
        }
        Assert-OnlyLabPane $pane
        Write-Output 'Offline SSH workspace startup editing smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllBytes($catalog, $originalCatalog)
    }
}
