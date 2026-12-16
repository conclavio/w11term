# Called by workspace-ui-smoke.ps1 with its isolated profiles and two-tab workspace fixtures.
function Test-WorkspaceGroupTabs {
    function Select-Fleet([string]$Action) {
        Invoke-OrganizerButton $Action
        Invoke-OrganizerButton 'Choose SSH group Fleet'
        $null = Wait-Until 'a single review lists both sanitized SSH destinations in group order' {
            $labels = Get-NativeTextLabels
            !($labels -match 'fixture-hidden') -and
                ($labels -match '(?s)SSH user@edge\.example\.test:2291.*ops@build\.example\.test:2290')
        }
    }

    function Assert-FleetTabs($Workspace, [int]$Offset) {
        $tabs = $Workspace.tabs
        $members = @('Edge', 'Build remote')
        if ($Workspace.active_tab -ne 0 -or $tabs.Count -ne ($Offset + 2) -or
            @($tabs.layout.slot | Sort-Object -Unique).Count -ne $tabs.Count) {
            throw 'Group tabs changed the active tab, lost a member or reused a pane slot'
        }
        for ($i = 0; $i -lt $members.Count; $i++) {
            $tab = $tabs[$Offset + $i]
            $leaf = $tab.layout
            if ($null -ne $tab.title -or $leaf.type -cne 'leaf' -or $null -eq $leaf.slot -or
                $tab.focused -ne $leaf.slot -or $leaf.source.kind -cne 'saved_profile' -or
                $leaf.source.value -cne $members[$i] -or @($leaf.source.PSObject.Properties).Count -ne 2) {
                throw "Expected an automatic tab referencing only the SSH profile $($members[$i])"
            }
        }
    }

    $app = $null
    $Cli = $ctl
    $dot = ' ' + [char]0xb7 + ' '
    $originalProfiles = [IO.File]::ReadAllBytes($profiles)
    $originalCatalog = [IO.File]::ReadAllBytes($catalog)
    $document = @{
        profiles = @{
            'Build remote' = @{ host = 'build.example.test'; port = 2290; user = 'ops'; auth = 'none' }
            Edge = @{ host = 'edge.example.test'; port = 2291; user = 'operator:fixture-hidden'; auth = 'none' }
        }
        ssh_host_groups = @{ Fleet = @('Edge', 'Build remote') }
    }
    $fleet = $document | ConvertTo-Json -Depth 5
    try {
        [IO.File]::WriteAllText($profiles, $fleet, $encoding)
        $app = Start-WorkspaceGui @('--demo') 'workspace-group-tabs.err'
        $window = Wait-InputWindow
        $pane = Wait-Until 'the original lab pane' {
            $reply = & $ctl --pid $app.Id list 2>$null | ConvertFrom-Json
            if ($reply.ok -and $reply.result.sessions.Count -eq 1) { $reply.result.sessions[0].id }
        }
        $null = Open-WorkspacePicker
        Select-Fleet ('New from profile' + [char]0x2026)
        Invoke-OrganizerButton 'Start layout'
        Wait-EditableTab "Tab 1${dot}Edge${dot}1 pane"
        Set-WorkspaceLaunchField 'New workspace name' '' 'Fleet layout'
        Invoke-OrganizerButton 'Create workspace'
        $null = Wait-Until 'the Fleet workspace was created' { Find-Element 'Created workspace Fleet layout' }
        $before = [IO.File]::ReadAllText($catalog)
        Assert-FleetTabs ($before | ConvertFrom-Json).workspaces.'Fleet layout' 0
        Assert-OnlyLabPane $pane

        Invoke-Button (Wait-Until 'manage the incomplete layout' { Find-Element 'Manage workspace missing-profile' })
        Invoke-Button (Wait-Until 'organize saved tabs' { Find-Element ('Organize tabs' + [char]0x2026) })
        Select-Fleet 'Add tab from profile'
        # Even a change in member order invalidates the reviewed layout.
        $document.ssh_host_groups.Fleet = @('Build remote', 'Edge')
        [IO.File]::WriteAllText($profiles, ($document | ConvertTo-Json -Depth 5), $encoding)
        Invoke-OrganizerButton 'Add 2 tabs'
        $null = Wait-Until 'the picker refuses the changed group' {
            Find-Element 'The SSH group or one of its profiles changed. Reopen the picker and review it again.'
        }
        Invoke-OrganizerButton 'Cancel'
        $null = Wait-Until 'the rejected group left no staged tabs' {
            $save = Find-Element 'Save tab changes' ([System.Windows.Automation.ControlType]::Button)
            $save -and !$save.Current.IsEnabled
        }
        [IO.File]::WriteAllText($profiles, $fleet, $encoding)
        Select-Fleet 'Add tab from profile'
        Invoke-OrganizerButton 'Add 2 tabs'
        Wait-EditableTab "Tab 3${dot}Edge${dot}1 pane"
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Group tabs were published before Save' }
        Invoke-OrganizerButton 'Save tab changes'
        $null = Wait-Until 'the group tabs were appended' { Find-Element 'Updated tabs in missing-profile' }
        $layouts = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces
        Assert-FleetTabs $layouts.'Fleet layout' 0
        Assert-FleetTabs $layouts.'missing-profile' 2
        $existing = $layouts.'missing-profile'.tabs[0..1]
        if (($existing.focused -join ',') -cne '44,55' -or
            ($existing.layout.source.value -join ',') -cne 'absent-profile,Build remote') {
            throw 'Appending the group changed the original tabs'
        }
        Assert-OnlyLabPane $pane
        Write-Output 'Offline SSH group workspace tabs smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllBytes($profiles, $originalProfiles)
        [IO.File]::WriteAllBytes($catalog, $originalCatalog)
    }
}
