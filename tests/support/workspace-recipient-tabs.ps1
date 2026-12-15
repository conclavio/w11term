# Called by workspace-ui-smoke.ps1 with isolated profiles, catalog and lab.
function Test-WorkspaceRecipientTabs {
    $app = $null
    $Cli = $ctl
    $button = [System.Windows.Automation.ControlType]::Button
    $dot = ' ' + [char]0xb7 + ' '
    $newLayout = 'New from profile' + [char]0x2026
    $choice = 'Choose SSH set Fleet / Canaries'
    $originalProfiles = [IO.File]::ReadAllBytes($profiles)
    $originalCatalog = [IO.File]::ReadAllBytes($catalog)
    # Only the selected profiles must exist. The parent roster defines tab order.
    $document = @{
        profiles = @{
            Edge = @{ host = 'edge.example.test'; port = 2291; user = 'operator:fixture-hidden'; auth = 'none' }
            Build = @{ host = 'build.example.test'; port = 2290; user = 'ops'; auth = 'none' }
        }
        ssh_host_groups = @{ Fleet = @('Edge', 'missing', 'Build') }
        ssh_recipient_sets = @{ Fleet = @{ Canaries = @('Build', 'Edge') } }
    }
    $before = $document | ConvertTo-Json -Depth 6
    try {
        [IO.File]::WriteAllText($profiles, $before, $encoding)
        $app = Start-WorkspaceGui @('--demo') 'workspace-recipient-tabs.err'
        $window = Wait-InputWindow
        $pane = Wait-Until 'the original lab pane' {
            $reply = & $ctl --pid $app.Id list 2>$null | ConvertFrom-Json
            if ($reply.ok -and $reply.result.sessions.Count -eq 1) { $reply.result.sessions[0].id }
        }
        $null = Open-WorkspacePicker
        Invoke-OrganizerButton $newLayout
        $null = Wait-Until 'the incomplete parent group and its usable set appear together' {
            (Find-Element 'Choose SSH group Fleet' $button) -and (Find-Element $choice $button)
        }
        Invoke-OrganizerButton $choice
        $null = Wait-Until 'the reviewed set follows the parent order' {
            $labels = Get-NativeTextLabels
            !($labels -match 'fixture-hidden') -and
                ($labels -match '(?s)SSH user@edge\.example\.test:2291.*ops@build\.example\.test:2290')
        }
        $document.ssh_recipient_sets.Fleet.Canaries = @('Build')
        [IO.File]::WriteAllText($profiles, ($document | ConvertTo-Json -Depth 6), $encoding)
        Invoke-OrganizerButton 'Start layout'
        $null = Wait-Until 'the picker refuses changed set membership' {
            Find-Element 'The SSH group or one of its profiles changed. Reopen the picker and review it again.'
        }
        Invoke-OrganizerButton 'Cancel'
        [IO.File]::WriteAllText($profiles, $before, $encoding)

        Invoke-OrganizerButton $newLayout
        Set-WorkspaceLaunchField 'Find a profile' '' 'fixture-hidden'
        $null = Wait-Until 'masked login text cannot match a profile, group or set' {
            Find-Element 'No matching profiles.'
        }
        Set-WorkspaceLaunchField 'Find a profile' 'fixture-hidden' 'edge.example.test'
        $null = Wait-Until 'the displayed host matches the profile, group and set' {
            (Find-Element 'Choose profile Edge' $button) -and (Find-Element 'Choose SSH group Fleet' $button) -and
                (Find-Element $choice $button)
        }
        Set-WorkspaceLaunchField 'Find a profile' 'edge.example.test' 'Canaries'
        $null = Wait-Until 'searching by set name hides individual profiles' {
            (Find-Element $choice $button) -and !(Find-Element 'Choose profile Edge' $button)
        }
        Invoke-OrganizerButton $choice
        Invoke-OrganizerButton 'Start layout'
        Wait-EditableTab "Tab 1${dot}Edge${dot}1 pane"
        Set-WorkspaceLaunchField 'New workspace name' '' 'Canary desk'
        Assert-OnlyLabPane $pane
        Invoke-OrganizerButton 'Create workspace'
        $null = Wait-Until 'the recipient workspace was saved' { Find-Element 'Created workspace Canary desk' }
        $saved = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'Canary desk'
        $tabs = $saved.tabs
        if ($saved.active_tab -ne 0 -or $tabs.Count -ne 2 -or $tabs[0].focused -eq $tabs[1].focused -or
            ($tabs.layout.source.value -join ',') -cne 'Edge,Build') {
            throw 'The workspace did not preserve the selected recipients in parent group order'
        }
        foreach ($tab in $tabs) {
            $leaf = $tab.layout
            if ($null -ne $tab.title -or $leaf.type -cne 'leaf' -or $null -eq $leaf.slot -or $leaf.slot -ne $tab.focused -or
                $leaf.source.kind -cne 'saved_profile' -or @($leaf.source.PSObject.Properties).Count -ne 2) {
                throw 'Each recipient must be an independent tab with only a saved profile reference'
            }
        }
        Assert-OnlyLabPane $pane
        Write-Output 'Offline SSH recipient workspace smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllBytes($profiles, $originalProfiles)
        [IO.File]::WriteAllBytes($catalog, $originalCatalog)
    }
}
