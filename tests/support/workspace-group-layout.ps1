# Called by workspace-ui-smoke.ps1 with its isolated catalog and demo session.
function Test-WorkspaceGroupLayout {
    function Select-GroupLayout([string]$Choice, [string]$Layout) {
        Invoke-OrganizerButton $Choice
        $null = Wait-Until "distinct layout choices for $Choice" {
            $grid = Find-Element 'One tab with a grid' $button
            (Find-Element 'One tab per host' $button) -and ([bool]$grid -eq ($Choice -eq 'Choose SSH group Fleet')) -and
                (Find-Element 'One tab with columns' $button) -and (Find-Element 'One tab with rows' $button)
        }
        Invoke-OrganizerButton $Layout
    }

    $app = $null
    $Cli = $ctl
    $button = [System.Windows.Automation.ControlType]::Button
    $dot = ' ' + [char]0xb7 + ' '
    $originalProfiles = [IO.File]::ReadAllBytes($profiles)
    $originalCatalog = [IO.File]::ReadAllBytes($catalog)
    $before = [IO.File]::ReadAllText($catalog)
    $fleet = @{
        startup_profile = 'Build'
        profiles = @{
            Edge = @{ host = 'edge.example.test'; port = 2291; user = 'ops'; auth = 'none' }
            Build = @{ host = 'build.example.test'; port = 2290; user = 'ops'; auth = 'none' }
            Worker = @{ host = 'worker.example.test'; port = 2292; user = 'ops'; auth = 'none' }
            Cache = @{ host = 'cache.example.test'; port = 2293; user = 'ops'; auth = 'none' }
        }
        ssh_host_groups = @{ Fleet = @('Edge', 'Build', 'Worker', 'Cache') }
        ssh_recipient_sets = @{ Fleet = @{ Pair = @('Cache', 'Build') } }
    } | ConvertTo-Json -Depth 6
    try {
        [IO.File]::WriteAllText($profiles, $fleet, $encoding)
        $profileHash = (Get-FileHash -LiteralPath $profiles).Hash
        $app = Start-WorkspaceGui @('--demo') 'workspace-group-layout.err'
        $window = Wait-InputWindow
        $pane = Wait-Until 'the original lab pane' {
            $reply = & $ctl --pid $app.Id list 2>$null | ConvertFrom-Json
            if ($reply.ok -and $reply.result.sessions.Count -eq 1) { $reply.result.sessions[0].id }
        }
        $null = Open-WorkspacePicker
        Invoke-OrganizerButton ('New from profile' + [char]0x2026)
        Select-GroupLayout 'Choose SSH group Fleet' 'One tab with a grid'
        $null = Wait-Until 'the grid preview lists all four hosts in group order' {
            (Get-NativeTextLabels) -match '(?s)One tab with 4 panes in a grid.*ops@edge\.example\.test:2291.*ops@build\.example\.test:2290.*ops@worker\.example\.test:2292.*ops@cache\.example\.test:2293'
        }
        Invoke-OrganizerButton 'Start layout'
        Wait-EditableTab "Tab 1${dot}4 panes"
        Set-WorkspaceLaunchField 'New workspace name' '' 'Fleet dashboard'
        Invoke-OrganizerButton 'Add tab from profile'
        Select-GroupLayout 'Choose SSH set Fleet / Pair' 'One tab with rows'
        $null = Wait-Until 'the row preview includes only the two recipients in group order' {
            $summary = (Get-NativeTextLabels) -match '(?s)One tab with 2 panes in rows.*ops@build\.example\.test:2290.*ops@cache\.example\.test:2293'
            $summary -and !($summary -match 'ops@(edge|worker)\.')
        }
        Invoke-OrganizerButton 'Add tab'
        Wait-EditableTab "Tab 2${dot}2 panes"
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Building the layout wrote the draft before Create' }
        Assert-OnlyLabPane $pane
        Invoke-OrganizerButton 'Create workspace'
        $null = Wait-Until 'the two-tab dashboard was saved' { Find-Element 'Created workspace Fleet dashboard' }

        $saved = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'Fleet dashboard'
        $grid = $saved.tabs[0].layout
        $rows = $saved.tabs[1].layout
        if ($saved.tabs.Count -ne 2 -or $grid.axis -cne 'rows' -or $rows.axis -cne 'rows' -or
            $grid.first.axis -cne 'columns' -or $grid.second.axis -cne 'columns' -or
            $grid.ratio -ne 0.5 -or $grid.first.ratio -ne 0.5 -or $grid.second.ratio -ne 0.5 -or $rows.ratio -ne 0.5) {
            throw 'Expected a balanced four-host grid followed by two equal rows'
        }
        $leaves = @($grid.first.first, $grid.first.second, $grid.second.first, $grid.second.second, $rows.first, $rows.second)
        if ($saved.active_tab -ne 0 -or $saved.tabs[0].focused -ne $leaves[0].slot -or
            $saved.tabs[1].focused -ne $rows.first.slot -or @($leaves.slot | Sort-Object -Unique).Count -ne 6 -or
            ($leaves.source.value -join ',') -cne 'Edge,Build,Worker,Cache,Build,Cache') {
            throw 'The dashboard lost host order, unique pane slots or the saved focus'
        }
        foreach ($leaf in $leaves) {
            if ($leaf.type -cne 'leaf' -or $leaf.source.kind -cne 'saved_profile' -or @($leaf.source.PSObject.Properties).Count -ne 2) {
                throw 'Each pane should contain only a saved SSH profile reference'
            }
        }
        if ((Get-FileHash -LiteralPath $profiles).Hash -cne $profileHash) { throw 'The profile or startup settings changed' }
        Assert-OnlyLabPane $pane
        Write-Output 'Offline SSH group workspace layout smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllBytes($profiles, $originalProfiles)
        [IO.File]::WriteAllBytes($catalog, $originalCatalog)
    }
}
