# Called by workspace-ui-smoke.ps1 with its isolated data directory and startup editor helpers.
function Test-WorkspaceSavedStartup {
    $app = $null
    $Cli = $ctl
    $dot = ' ' + [char]0xb7 + ' '
    $target = "Tab 2${dot}Build remote${dot}1 pane"
    $button = [System.Windows.Automation.ControlType]::Button
    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $choice = 'Choose saved command Service logs'
    $library = Join-Path $data 'saved-commands.json'
    $commands = '[{"name":"Service logs","text":"journalctl -u worker"},{"name":"System load","text":"uptime"}]'
    $hadLibrary = [IO.File]::Exists($library)
    if ($hadLibrary) { $originalLibrary = [IO.File]::ReadAllBytes($library) }
    $originalCatalog = [IO.File]::ReadAllBytes($catalog)
    $before = New-FourTabCatalog
    try {
        [IO.File]::WriteAllText($catalog, $before, $encoding)
        [IO.File]::WriteAllText($library, $commands, $encoding)
        $app = Start-WorkspaceGui @('--demo') 'workspace-saved-startup.err'
        $window = Wait-InputWindow
        $pane = Open-WorkspacePaneEditor $target
        Invoke-OrganizerButton 'Edit pane startup'
        Set-WorkspaceLaunchField 'Remote starting directory' '/srv/test' '/srv/manual'
        Set-WorkspaceLaunchField 'Remote startup command' 'echo preview-only' 'echo manual'
        Invoke-OrganizerButton 'Choose saved startup command'
        $null = Wait-Until 'both saved commands are available' {
            (Find-Element $choice $button) -and (Find-Element 'Choose saved command System load' $button)
        }
        Set-WorkspaceLaunchField 'Find saved startup command' '' 'journalctl'
        $null = Wait-Until 'filtering by command text leaves only Service logs' {
            (Find-Element $choice $button) -and !(Find-Element 'Choose saved command System load' $button)
        }

        # Another editor changed the command after this picker displayed it.
        [IO.File]::WriteAllText($library, $commands.Replace('worker', 'other'), $encoding)
        Invoke-OrganizerButton $choice
        $null = Wait-Until 'the picker refuses a changed command' {
            Find-Element 'The saved command changed. Go back and choose it again.'
        }
        Invoke-OrganizerButton 'Back to startup'
        $null = Wait-Until 'cancelling keeps both manual startup fields' {
            $directory = Find-Element 'Remote starting directory' $edit
            $command = Find-Element 'Remote startup command' $edit
            $directory -and $directory.GetCurrentPattern($value).Current.Value -ceq '/srv/manual' -and
                $command -and $command.GetCurrentPattern($value).Current.Value -ceq 'echo manual'
        }

        [IO.File]::WriteAllText($library, $commands, $encoding)
        Invoke-OrganizerButton 'Choose saved startup command'
        Invoke-OrganizerButton $choice
        Set-WorkspaceLaunchField 'Remote startup command' 'journalctl -u worker' 'journalctl -u worker -f'
        Invoke-OrganizerButton 'Apply startup'
        Invoke-OrganizerButton 'Apply pane changes'
        Wait-EditableTab $target
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Command selection changed the catalog before Save' }
        Assert-OnlyLabPane $pane
        Invoke-OrganizerButton 'Save tab changes'
        $null = Wait-Until 'the edited command was saved' { Find-Element 'Updated tabs in missing-profile' }

        $saved = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'missing-profile'
        $source = $saved.tabs[1].layout.source.value
        if ($source.connection.value -cne 'Build remote' -or $source.launch.directory -cne '/srv/manual' -or
            $source.launch.command -cne 'journalctl -u worker -f' -or [IO.File]::ReadAllText($library) -cne $commands) {
            throw 'Editing a command copy changed the saved command library, profile or startup fields'
        }
        Assert-OnlyLabPane $pane
        Write-Output 'Offline saved workspace startup command smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllBytes($catalog, $originalCatalog)
        if ($hadLibrary) { [IO.File]::WriteAllBytes($library, $originalLibrary) }
        elseif ([IO.File]::Exists($library)) { Remove-Item -LiteralPath $library }
    }
}
