function Assert-OnlyLabPane([long]$PaneId) {
    # The Workspaces page stays selected while editing and after saving.
    $sessions = @((Control @('list')).sessions)
    if ($sessions.Count -ne 1 -or $sessions[0].id -ne $PaneId -or $sessions[0].active) {
        throw "Editing a saved layout changed the live sessions or stole focus from Workspaces"
    }
}

# Called by workspace-ui-smoke.ps1 with its isolated profiles, catalog and UI helpers.
function Test-ComposeWorkspace {
    function Select-WorkspaceProfile([string]$Name, [string]$Query, [string]$Other) {
        $filter = Wait-Until 'the workspace profile search and both choices' {
            $field = Find-Element 'Find a profile' ([System.Windows.Automation.ControlType]::Edit)
            if ($field -and (Find-Element "Choose profile $Name" $button) -and
                (Find-Element "Choose profile $Other" $button)) { $field }
        }
        $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
        $null = Wait-Until "filtering by '$Query' leaves only $Name" {
            (Find-Element "Choose profile $Name" $button) -and !(Find-Element "Choose profile $Other" $button)
        }
        Invoke-OrganizerButton "Choose profile $Name"
    }

    function Select-RemoteTab {
        Invoke-OrganizerButton 'Add tab from profile'
        Select-WorkspaceProfile 'Build remote' 'build' 'Startup fallback'
        $null = Wait-Until 'the reviewed SSH destination' {
            (Find-Element 'Add tab' $button) -and ((Get-NativeTextLabels) -match 'ops@build\.example\.test:2290')
        }
    }

    $app = $null
    $Cli = $ctl
    $dot = ' ' + [char]0xb7 + ' '
    $button = [System.Windows.Automation.ControlType]::Button
    $originalProfiles = [IO.File]::ReadAllBytes($profiles)
    $originalCatalog = [IO.File]::ReadAllBytes($catalog)
    $before = New-FourTabCatalog
    try {
        [IO.File]::WriteAllText($catalog, $before, $encoding)
        $app = Start-WorkspaceGui @('--demo') 'compose-workspace.err'
        $window = Wait-InputWindow
        $pane = Wait-Until 'the lab pane before composing a layout' {
            $reply = & $ctl --pid $app.Id list 2>$null | ConvertFrom-Json
            if ($reply.ok -and $reply.result.sessions.Count -eq 1) { $reply.result.sessions[0].id }
        }
        $null = Open-WorkspacePicker
        Invoke-Button (Wait-Until 'manage the incomplete layout' { Find-Element 'Manage workspace missing-profile' })
        Invoke-Button (Wait-Until 'organize saved tabs' {
            Find-Element ('Organize tabs' + [char]0x2026) ([System.Windows.Automation.ControlType]::Hyperlink)
        })

        # Simulate a second editor changing the endpoint after the user reviewed it.
        Select-RemoteTab
        $changed = [IO.File]::ReadAllText($profiles).Replace('build.example.test', 'changed.example.test')
        [IO.File]::WriteAllText($profiles, $changed, $encoding)
        Invoke-OrganizerButton 'Add tab'
        $null = Wait-Until 'the picker refuses a changed destination' {
            Find-Element 'The selected profile changed. Reopen the profile picker and review it again.'
        }
        [IO.File]::WriteAllBytes($profiles, $originalProfiles)
        Invoke-OrganizerButton 'Cancel'
        $null = Wait-Until 'cancelling profile selection leaves the draft unchanged' {
            $save = Find-Element 'Save tab changes' $button
            $save -and !$save.Current.IsEnabled
        }
        Select-RemoteTab
        Invoke-OrganizerButton 'Add tab'
        Wait-EditableTab "Tab 5${dot}Build remote${dot}1 pane"
        Invoke-OrganizerButton 'Add tab from profile'
        Select-WorkspaceProfile 'Startup fallback' 'fallback' 'Build remote'
        Invoke-OrganizerButton 'Add tab'
        Wait-EditableTab "Tab 6${dot}Startup fallback${dot}1 pane"
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Profile tabs were published before Save' }
        Assert-OnlyLabPane $pane

        Invoke-OrganizerButton 'Save tab changes'
        $null = Wait-Until 'the organizer saved both new tabs' { Find-Element 'Updated tabs in missing-profile' }
        $workspace = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'missing-profile'
        $tabs = $workspace.tabs
        if ($tabs.Count -ne 6 -or $workspace.active_tab -ne 0 -or
            ($tabs[0..3].focused -join ',') -cne '44,55,22,33' -or
            $tabs[0].layout.source.value -cne 'absent-profile' -or
            $tabs[1].layout.source.value.launch.command -cne 'echo preview-only') {
            throw 'Appending profile tabs changed the original layout or its selected tab'
        }
        $slots = @($tabs[0].layout.slot, $tabs[1].layout.slot, $tabs[2].layout.first.slot,
            $tabs[2].layout.second.slot, $tabs[3].layout.slot, $tabs[4].layout.slot, $tabs[5].layout.slot)
        if ($slots -contains $null -or @($slots | Sort-Object -Unique).Count -ne 7) {
            throw 'The new tabs need unique pane slots across the entire layout'
        }
        foreach ($tab in $tabs[4..5]) {
            if ($tab.layout.type -cne 'leaf' -or $tab.focused -ne $tab.layout.slot -or $null -ne $tab.title) {
                throw 'A new tab must focus its only pane and keep the automatic title'
            }
        }
        $ssh = $tabs[4].layout.source
        $local = $tabs[5].layout.source
        if ($ssh.kind -cne 'saved_profile' -or $ssh.value -cne 'Build remote' -or
            @($ssh.PSObject.Properties).Count -ne 2) {
            throw 'The SSH tab should store only a saved profile reference'
        }
        if ($local.kind -cne 'local' -or $local.value.name -cne 'Startup fallback' -or
            $local.value.shell.executable -cne 'cmd.exe' -or ($local.value.shell.args -join ',') -cne '/d,/q') {
            throw 'The local tab did not capture the profile launch settings'
        }
        Assert-OnlyLabPane $pane
        Write-Output 'Offline workspace composition smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllBytes($profiles, $originalProfiles)
        [IO.File]::WriteAllBytes($catalog, $originalCatalog)
    }
}
