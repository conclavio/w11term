# Called by workspace-ui-smoke.ps1 with its isolated profiles and catalog.
function Test-CreateWorkspace {
    function Start-ProfileDraft {
        Invoke-OrganizerButton ('New from profile' + [char]0x2026)
        Invoke-OrganizerButton 'Choose profile Build remote'
        Invoke-OrganizerButton 'Start layout'
        Wait-EditableTab "Tab 1${dot}Build remote${dot}1 pane"
    }

    $app = $null
    $Cli = $ctl
    $dot = ' ' + [char]0xb7 + ' '
    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $originalCatalog = [IO.File]::ReadAllBytes($catalog)
    $before = [IO.File]::ReadAllText($catalog)
    try {
        $app = Start-WorkspaceGui @('--demo') 'create-workspace.err'
        $window = Wait-InputWindow
        $pane = Wait-Until 'the lab pane before creating a layout' {
            $reply = & $ctl --pid $app.Id list 2>$null | ConvertFrom-Json
            if ($reply.ok -and $reply.result.sessions.Count -eq 1) { $reply.result.sessions[0].id }
        }
        $null = Open-WorkspacePicker
        Start-ProfileDraft
        Invoke-OrganizerButton 'Cancel'
        $null = Wait-Until 'cancel returns to the workspace list' { Find-Element 'Find workspace' }
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Cancelling a new workspace wrote to the catalog' }

        Start-ProfileDraft
        Press-Key 0x77 # F8 must preserve even a draft with no name yet.
        $name = Wait-Until 'reopening Workspaces preserves the unsaved layout' {
            if (Find-Element 'Save or cancel your tab changes before leaving this editor.') {
                Find-Element 'New workspace name' $edit
            }
        }
        $name.GetCurrentPattern($value).SetValue('two-tabs')
        $null = Wait-Until 'the existing workspace cannot be overwritten' {
            $create = Find-Element 'Create workspace' ([System.Windows.Automation.ControlType]::Button)
            $create -and !$create.Current.IsEnabled -and
                (Find-Element 'That workspace already exists. Choose another name.')
        }
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'A draft changed the catalog before Create' }
        $name = Find-Element 'New workspace name' $edit
        $name.GetCurrentPattern($value).SetValue('Offline desk')
        Invoke-OrganizerButton 'Create workspace'
        $null = Wait-Until 'the new layout was saved' { Find-Element 'Created workspace Offline desk' }

        $layouts = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces
        $desk = $layouts.'Offline desk'
        $tab = $desk.tabs[0]
        if ($desk.active_tab -ne 0 -or $desk.tabs.Count -ne 1 -or $tab.layout.type -cne 'leaf' -or
            $null -eq $tab.focused -or $tab.focused -ne $tab.layout.slot -or
            $tab.layout.source.kind -cne 'saved_profile' -or $tab.layout.source.value -cne 'Build remote' -or
            ($layouts.'two-tabs'.tabs.focused -join ',') -cne '22,33') {
            throw 'Creating an SSH layout lost its profile, focus or the existing workspace'
        }
        Assert-OnlyLabPane $pane
        Write-Output 'Offline workspace creation smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllBytes($catalog, $originalCatalog)
    }
}
