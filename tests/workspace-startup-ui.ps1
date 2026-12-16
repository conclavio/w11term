# The loopback peer records the SSH exec request without executing the command.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State, [Parameter(Mandatory)][string]$Trace)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'settings.json'
$profiles = Join-Path $State 'profiles.json'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_DATA_DIR)
$library = Join-Path $env:W11TERM_DATA_DIR 'saved-commands.json'
$saved = '[{"name":"Service journal","text":"journalctl -u worker"}]'
[IO.File]::WriteAllText($library, $saved)
$buttonType = [System.Windows.Automation.ControlType]::Button
$choose = 'Choose a workspace startup command'
$savedChoice = 'Choose saved command Service journal'
$recentChoice = 'Choose recent command tail -f build.log'
$includeFolder = 'Use recorded directory when available'

function Set-Field([string]$Name, [string]$Value) {
    $edit = Wait-Until $Name { Find-Element $Name ([System.Windows.Automation.ControlType]::Edit) }
    $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Value)
}
foreach ($mode in @('profile', 'workspace')) {
    $name = if ($mode -eq 'profile') { 'fixture' } else { 'recipe' }
    $app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), "--$mode", $name) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    try {
        $window = Wait-Until 'window' { $app.Refresh(); if ($app.MainWindowHandle -ne [IntPtr]::Zero) { $app.MainWindowHandle } }
        $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        $pane = (Control @('list')).sessions[0].id
        if ($mode -eq 'workspace') {
            $null = Control @('wait-for-text','--pane',"$pane",'--timeout','12','workspace-command-started')
            continue
        }
        $null = Control @('wait-for-text','--pane',"$pane",'--timeout','12','workspace-folder-ready')
        Invoke-Button (Wait-Until 'tab menu' { Find-Element 'Tab menu' })
        Expand-TabCategory 'SSH & profiles'
        Invoke-Button (Wait-Until 'workspace startup' { Find-Element ('Workspace startup' + [char]0x2026) })
        # Exercise consecutive changes to both fields before applying the draft.
        Set-Field 'Remote startup command' 'initial command'
        Set-Field 'Remote starting directory' '/srv/manual'
        Set-Field 'Remote startup command' 'tail -f build.log'
        # WinUI posts TextChanged asynchronously after ValuePattern.SetValue returns.
        $manual = 'On reopen ' + [char]0xb7 + ' Run tail -f build.log in /srv/manual'
        $null = Wait-Until 'the editor to retain both manual fields' { Find-Element $manual }
        $null = Wait-ProfileControl $choose $buttonType -Invoke
        Set-Field 'Search workspace commands' 'service'
        $null = Wait-Until 'filter saved commands by name' {
            (Find-Element $savedChoice $buttonType) -and !(Find-Element $recentChoice $buttonType)
        }
        $null = Wait-ProfileControl $savedChoice $buttonType -Invoke
        $null = Wait-Until 'saved command keeps the manual directory' {
            Find-Element ('On reopen ' + [char]0xb7 + ' Run journalctl -u worker in /srv/manual')
        }
        Set-Field 'Remote startup command' 'journalctl -u worker -f'
        $null = Wait-Until 'the imported command remains editable' {
            Find-Element ('On reopen ' + [char]0xb7 + ' Run journalctl -u worker -f in /srv/manual')
        }
        if ([IO.File]::ReadAllText($library) -cne $saved) { throw 'Startup edits changed the saved command library' }
        $null = Wait-ProfileControl $choose $buttonType -Invoke
        $null = Wait-Until 'both recorded commands are available' {
            (Find-Element $recentChoice $buttonType) -and (Find-Element 'Choose recent command uptime' $buttonType)
        }
        Set-Field 'Search workspace commands' 'build.log'
        $null = Wait-Until 'filter recent commands by text' {
            (Find-Element $recentChoice $buttonType) -and !(Find-Element 'Choose recent command uptime' $buttonType)
        }
        (Wait-CheckBox $includeFolder Off).Toggle()
        $null = Wait-CheckBox $includeFolder On
        $null = Wait-ProfileControl $recentChoice $buttonType -Invoke
        $null = Wait-Until 'the selected command uses its original directory' {
            Find-Element ('On reopen ' + [char]0xb7 + ' Run tail -f build.log in /srv/history folder')
        }
        Invoke-Button (Wait-Until 'use the reported SSH folder' {
            $button = Find-Element 'Use current SSH folder' ([System.Windows.Automation.ControlType]::Button)
            if ($button -and $button.Current.IsEnabled) { $button }
        })
        $preview = 'On reopen ' + [char]0xb7 + " Run tail -f build.log in /srv/crew's project"
        $null = Wait-Until 'only the directory changed' { Find-Element $preview }
        Invoke-Button (Wait-Until 'Apply to pane' { Find-Element 'Apply to pane' })
        $null = Wait-Until 'staged workspace command' { Find-Element "$preview. Save or update the workspace to keep this setting." }
        Set-Field 'Workspace name' 'recipe'
        Invoke-Button (Wait-Until 'enabled Save workspace' {
            $button = Find-Element 'Save workspace'
            if ($button -and $button.Current.IsEnabled) { $button }
        })
        $null = Wait-Until 'workspace saved' { Find-Element 'Saved recipe' }
        if ((Get-Item -LiteralPath $Trace).Length -ne 0) { throw 'Editing the live pane dispatched a command' }

        # Skip commands for the GUI and CLI restores. The next process must still run the saved command.
        $catalog = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
        $before = [IO.File]::ReadAllText($catalog)
        $null = Wait-ProfileControl 'Manage workspace recipe' $buttonType -Invoke
        $null = Wait-ProfileControl ('Open one tab' + [char]0x2026) ([System.Windows.Automation.ControlType]::Hyperlink) -Invoke
        (Wait-CheckBox 'Skip SSH startup commands' Off).Toggle()
        $null = Wait-CheckBox 'Skip SSH startup commands' On
        $null = Wait-Until 'review the directory-only launch' {
            (Find-Element 'Open selected tab' $buttonType) -and
                (Find-Element 'SSH shells keep their starting directories. Other programs still start.')
        }
        if ((Get-Item -LiteralPath $Trace).Length -ne 0) { throw 'Preview dispatched a startup command' }
        $null = Wait-ProfileControl 'Open selected tab' $buttonType -Invoke
        $shell = Wait-Until 'the selected tab opens beside the original SSH pane' {
            $sessions = (Control @('list')).sessions
            if ($sessions.Count -eq 2 -and $sessions.id -contains $pane) {
                $sessions | Where-Object id -ne $pane
            }
        }
        $null = Control @('wait-for-text','--pane',"$($shell.id)",'--timeout','12','workspace-command-started')
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Skipping commands modified the saved workspace' }

        $opened = Control @('open-workspace','--name','recipe','--tab-index','0','--skip-ssh-commands','--window',"$($shell.window_id)")
        if ($opened.window_id -ne $shell.window_id -or $opened.active -ne $false -or $opened.tab_index -ne 0 -or
            $opened.skip_ssh_commands -ne $true -or $opened.tabs.Count -ne 1 -or $opened.tabs[0].panes.Count -ne 1 -or
            $opened.workspace_active_pane -ne $opened.tabs[0].panes[0] -or $opened.workspace_active_pane -in @($pane, $shell.id)) {
            throw "Unexpected background SSH restore: $($opened | ConvertTo-Json -Depth 5 -Compress)"
        }
        $null = Control @('wait-for-text','--pane',"$($opened.workspace_active_pane)",'--timeout','12','workspace-command-started')
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'CLI restore modified the saved workspace' }
    } finally {
        Close-FixtureApp $app
    }
}
