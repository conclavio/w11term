# Called by workspace-ui-smoke.ps1 with the shared startup editor helpers.
function Test-WorkspaceLocalDirectory {
    if (!('FixtureDialog' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'save-dialog.cs') }
    $app = $null
    $Cli = $ctl
    $dot = ' ' + [char]0xb7 + ' '
    $target = "Tab 4${dot}Startup fallback${dot}1 pane"
    $button = [System.Windows.Automation.ControlType]::Button
    $directory = (New-Item -ItemType Directory -Path (Join-Path $state 'Local build output') -Force).FullName
    $profileHash = (Get-FileHash -LiteralPath $profiles).Hash
    $originalCatalog = [IO.File]::ReadAllBytes($catalog)
    $document = New-FourTabCatalog | ConvertFrom-Json
    $document.workspaces.'missing-profile'.tabs[3].layout.source = @{
        kind = 'local'
        value = @{ name = 'Startup fallback'; shell = @{ executable = 'cmd.exe'; args = @('/d', '/q') } }
    }
    $before = $document | ConvertTo-Json -Depth 20
    try {
        [IO.File]::WriteAllText($catalog, $before, $encoding)
        $app = Start-WorkspaceGui @('--demo') 'workspace-local-directory.err'
        $window = Wait-InputWindow
        $pane = Open-WorkspacePaneEditor $target
        Invoke-OrganizerButton 'Edit pane startup'
        Set-WorkspaceLaunchField 'Local starting directory' '' 'relative'
        $null = Wait-Until 'a relative local directory blocks Apply' {
            $apply = Find-Element 'Apply startup' $button
            $apply -and !$apply.Current.IsEnabled
        }
        Set-WorkspaceLaunchField 'Local starting directory' 'relative' $directory
        $null = Wait-Until 'the absolute directory allows Apply' {
            $apply = Find-Element 'Apply startup' $button
            $apply -and $apply.Current.IsEnabled
        }
        Invoke-OrganizerButton 'Cancel'
        Invoke-OrganizerButton 'Edit pane startup'
        Set-WorkspaceLaunchField 'Local starting directory' '' $state
        $dialog = Open-VerifiedPicker 'Browse for workspace folder' 'Choose a starting directory' {
            Find-Element 'Local starting directory' ([System.Windows.Automation.ControlType]::Edit)
        }
        Select-DialogItem $dialog ([IO.Path]::GetFileName($directory))
        $null = Wait-Until 'select the project directory' { [FixtureDialog]::ClickButton($dialog, 1) }
        $null = Wait-Until 'the chosen folder is back in the workspace draft' {
            $field = Find-Element 'Local starting directory' ([System.Windows.Automation.ControlType]::Edit)
            $field -and [FixtureDialog]::DirectoryPath($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value) -ieq [FixtureDialog]::DirectoryPath($directory)
        }
        Invoke-OrganizerButton 'Apply startup'
        Invoke-OrganizerButton 'Apply pane changes'
        Wait-EditableTab $target
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'The directory was published before Save' }
        Assert-OnlyLabPane $pane
        Invoke-OrganizerButton 'Save tab changes'
        $null = Wait-Until 'the local directory was saved' { Find-Element 'Updated tabs in missing-profile' }

        $saved = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'missing-profile'
        $leaf = $saved.tabs[3].layout
        $shell = $leaf.source.value.shell
        if ($saved.active_tab -ne 0 -or ($saved.tabs.focused -join ',') -cne '44,55,22,33' -or
            $leaf.slot -ne 33 -or $leaf.source.kind -cne 'local' -or $leaf.source.value.name -cne 'Startup fallback' -or
            [FixtureDialog]::DirectoryPath($shell.cwd) -ine [FixtureDialog]::DirectoryPath($directory) -or
            $shell.executable -cne 'cmd.exe' -or ($shell.args -join ',') -cne '/d,/q') {
            throw 'Editing the local directory lost the saved path, launch settings, slot or focus'
        }
        if ((Get-FileHash -LiteralPath $profiles).Hash -cne $profileHash) {
            throw 'Editing a workspace directory changed the original profiles file'
        }
        Assert-OnlyLabPane $pane
        Write-Output 'Offline local workspace starting directory smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllBytes($catalog, $originalCatalog)
    }
}
