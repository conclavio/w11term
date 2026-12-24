# Build with cargo build --bins --features ui-smoke before running this script.
[CmdletBinding()]
param(
    [string]$GuiPath = (Join-Path $PSScriptRoot '..\target\debug\w11term.exe'),
    [string]$CliPath,
    # The single-tab scenario also runs on an isolated Windows desktop. The
    # multi-window scenarios below it check the interactive foreground HWND.
    [switch]$SingleTabOnly,
    # Exercise the foreground-window handoffs without replaying the layout editor tests.
    [switch]$MultiWindowOnly,
    [ValidateSet('Tabs', 'Split', 'Replace', 'Create', 'Startup', 'Local', 'Command', 'Group', 'Set', 'Arrange', 'GroupLayout')]
    [string]$ComposeOnly
)
$ErrorActionPreference = 'Stop'
if ($MultiWindowOnly -and ($SingleTabOnly -or $ComposeOnly)) {
    throw 'Choose one workspace smoke scenario'
}
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/organize-panes.ps1')
. (Join-Path $PSScriptRoot 'support/compose-workspace.ps1')
. (Join-Path $PSScriptRoot 'support/split-workspace.ps1')
. (Join-Path $PSScriptRoot 'support/replace-workspace-pane.ps1')
. (Join-Path $PSScriptRoot 'support/create-workspace.ps1')
. (Join-Path $PSScriptRoot 'support/workspace-startup-edit.ps1')
. (Join-Path $PSScriptRoot 'support/workspace-local-directory.ps1')
. (Join-Path $PSScriptRoot 'support/workspace-saved-startup.ps1')
. (Join-Path $PSScriptRoot 'support/workspace-group-tabs.ps1')
. (Join-Path $PSScriptRoot 'support/workspace-recipient-tabs.ps1')
. (Join-Path $PSScriptRoot 'support/workspace-pane-arrangement.ps1')
. (Join-Path $PSScriptRoot 'support/workspace-group-layout.ps1')
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class WorkspaceFocus {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr window, int command);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
}
'@
$gui = (Resolve-Path -LiteralPath $GuiPath).Path
if (-not $CliPath) { $CliPath = Join-Path (Split-Path -Parent $gui) 'w11term-cli.exe' }
$ctl = (Resolve-Path -LiteralPath $CliPath).Path
$state = Join-Path $PSScriptRoot ('..\.local\workspace-ui-smoke\' + [guid]::NewGuid().ToString('N'))
$data = (New-Item -ItemType Directory -Path (Join-Path $state 'data') -Force).FullName
$state = Split-Path -Parent $data
$profiles = Join-Path $state 'profiles.json'
$catalog = Join-Path $data 'workspaces.json'
$encoding = [Text.UTF8Encoding]::new($false)
$variables = @('W11TERM_DATA_DIR', 'W11TERM_SETTINGS_PATH', 'W11TERM_UI_SMOKE', 'W11TERM_WORKSPACE_SMOKE')
$previous = @{}
foreach ($name in $variables) { $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }

function Start-WorkspaceGui([string[]]$Arguments, [string]$LogName) {
    Start-Process -FilePath $gui -ArgumentList (@('--profiles', ('"' + $profiles + '"')) + $Arguments) -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $state $LogName)
}
function Stop-WorkspaceGui([Diagnostics.Process]$Process) {
    if ($Process -and -not $Process.HasExited) {
        $null = $Process.CloseMainWindow()
        if (-not $Process.WaitForExit(5000)) { $Process.Kill(); $Process.WaitForExit() }
    }
}
function Assert-FailedLaunch([string]$Name, [string]$Expected, [string]$Mode = '--workspace') {
    $log = "$Name-$Mode.err"
    $child = Start-WorkspaceGui @($Mode, $Name) $log
    try {
        if (-not $child.WaitForExit(15000) -or $child.ExitCode -ne 1 -or
            -not (Select-String -LiteralPath (Join-Path $state $log) -SimpleMatch $Expected)) {
            throw "Expected startup failure '$Expected'. See $state\$log"
        }
    } finally { Stop-WorkspaceGui $child }
}

function Open-WorkspacePicker([switch]$AfterWindowSwitch, [switch]$SinglePress) {
    # A native flyout can dismiss when activation moves between the fixture's
    # windows. Address the Workspaces action to the intended HWND each time.
    Press-Key 0x77 # F8 in this fixture
    $retry = [Diagnostics.Stopwatch]::StartNew()
    $scenario = (Get-PSCallStack)[1].Command
    Wait-Until "workspace search box in process $($app.Id) for $scenario" {
        $field = Find-Element 'Find workspace' ([System.Windows.Automation.ControlType]::Edit)
        if ($field) { return $field }
        # The control pipe can answer before the new demo window finishes
        # activating. Allow one more Show on startup, within the original
        # timeout. Never replay a selection, layout edit or launch.
        if (!$SinglePress -and $retry.IsRunning -and $retry.ElapsedMilliseconds -ge 1000) {
            if (!$AfterWindowSwitch) {
                $retry.Stop()
                if (Find-Element 'Workspaces' ([System.Windows.Automation.ControlType]::TabItem)) { return }
            }
            Write-Host "Retrying workspace picker in process $($app.Id) for $scenario"
            Press-Key 0x77
            if ($AfterWindowSwitch) { $retry.Restart() }
        }
    }
}

function New-FourTabCatalog {
    # One missing profile, an SSH startup command, a split and a plain tab.
    $document = $fixture | ConvertFrom-Json
    $workspace = $document.workspaces.'missing-profile'
    $remote = $workspace.tabs[1].layout
    $remote.source = @{
        kind = 'startup'
        value = @{
            connection = $remote.source
            launch = @{ user='ops'; host='build.example.test'; port=2290; directory='/srv/test'; command='echo preview-only' }
        }
    }
    $workspace.tabs += $document.workspaces.'two-tabs'.tabs
    $document | ConvertTo-Json -Depth 20
}

function Test-OpenOneTab {
    $demo = $null
    try {
        $before = New-FourTabCatalog
        [IO.File]::WriteAllText($catalog, $before, $encoding)
        $demo = Start-WorkspaceGui @('--demo') 'selected-tab.err'
        $app = $demo
        $window = Wait-InputWindow
        $oldPane = Wait-Until 'the original lab pane' {
            $reply = & $ctl --pid $demo.Id list 2>$null | ConvertFrom-Json
            if ($reply.ok -and $reply.result.sessions.Count -eq 1) { $reply.result.sessions[0].id }
        }
        $value = [System.Windows.Automation.ValuePattern]::Pattern
        $dot = ' ' + [char]0xb7 + ' '
        Press-Key 0x78 # F9 opens Find workspace.
        $finder = Wait-PickerEditor 'Search workspaces' 'the workspace filter shortcut'
        $finder.GetCurrentPattern($value).SetValue('has:command is:split ^ops@')
        $null = Wait-Until 'the finder finds the split layout with a startup command' {
            (Find-Element "missing-profile    4 tabs${dot}5 panes") -and
                !(Find-Element "two-tabs    2 tabs${dot}3 panes")
        }
        Press-Key 27
        $null = Wait-Until 'the workspace finder closes' { !(Find-Element 'Search workspaces') }
        # This window already handled F9 and Escape. Require the very first F8.
        $field = Open-WorkspacePicker -SinglePress
        $field.GetCurrentPattern($value).SetValue('is:split !has:missing')
        $null = Wait-Until 'the workspace page excludes the incomplete layout' {
            (Find-Element 'Manage workspace two-tabs') -and !(Find-Element 'Manage workspace missing-profile')
        }
        $field.GetCurrentPattern($value).SetValue('has:missing :2290$')
        $null = Wait-Until 'the missing profile and SSH address target the same workspace' {
            !(Find-Element 'Manage workspace two-tabs') -and (Find-Element 'Manage workspace missing-profile')
        }
        Invoke-Button (Wait-Until 'manage a workspace with a missing profile' { Find-Element 'Manage workspace missing-profile' })
        Invoke-Button (Wait-Until 'choose an individual tab' { Find-Element ('Open one tab' + [char]0x2026) })
        $null = Wait-Until 'only the unresolved tab is unavailable' {
            $open = Find-Element 'Open selected tab'
            $open -and !$open.Current.IsEnabled -and (Find-Element 'Unknown workspace profile absent-profile')
        }
        Select-NativeComboItem 'Saved workspace tab' "Tab 2${dot}Build remote${dot}1 pane" -Close
        $null = Wait-Until 'review the command and current SSH destination before opening' {
            $labels = (Get-NativeTextLabels) -join ' '
            $labels.Contains('Startup command echo preview-only') -and $labels.Contains('Directory /srv/test') -and
                $labels.Contains('ops@build.example.test:2290')
        }
        Select-NativeComboItem 'Saved workspace tab' "Tab 3${dot}Build console${dot}2 panes" -Close
        $open = Wait-Until 'the selected split replaced the previous command preview' {
            $labels = (Get-NativeTextLabels) -join ' '
            $open = Find-Element 'Open selected tab'
            if ($open -and $open.Current.IsEnabled -and $labels.Contains('Log tail') -and
                $labels.Contains('Focused pane') -and !$labels.Contains('echo preview-only')) { $open }
        }
        $reply = & $ctl --pid $demo.Id list | ConvertFrom-Json
        if (!$reply.ok -or $reply.result.sessions.Count -ne 1 -or $reply.result.sessions[0].id -ne $oldPane) {
            throw 'Previewing a saved tab started a session or replaced the original pane'
        }
        Invoke-Button $open
        $null = Wait-Until 'append only the selected tab and preserve its focus and proportions' {
            $reply = & $ctl --pid $demo.Id list | ConvertFrom-Json
            $sessions = @($reply.result.sessions)
            $active = @($sessions | Where-Object active)
            $other = @($sessions | Where-Object { $_.visible -and !$_.active })
            $reply.ok -and $sessions.Count -eq 3 -and $active.Count -eq 1 -and $other.Count -eq 1 -and
                @($sessions | Where-Object { !$_.visible -and $_.id -eq $oldPane }).Count -eq 1 -and
                $active[0].tab_id -eq $other[0].tab_id -and $other[0].cols -gt 0 -and
                [Math]::Abs($active[0].cols - (2 * $other[0].cols)) -le 5
        }
        Test-OpenOneTabFromCli
        Test-OpenOneTabOnLaunch
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Opening one tab changed the saved layout' }
        Write-Output 'Selected workspace tab smoke passed'
    } finally {
        Stop-WorkspaceGui $demo
        [IO.File]::WriteAllText($catalog, $fixture, $encoding)
    }
}

function Test-OpenOneTabOnLaunch {
    $app = Start-WorkspaceGui @('--workspace', 'missing-profile', '--tab-index', '2', '--skip-ssh-commands') 'partial-launch.err'
    try {
        $window = Wait-InputWindow
        $null = Wait-Until 'direct launch opened only the selected split with its focused pane' {
            $reply = & $ctl --pid $app.Id list 2>$null | ConvertFrom-Json
            $sessions = @($reply.result.sessions)
            $focused = @($sessions | Where-Object active)
            $other = @($sessions | Where-Object { !$_.active })
            $reply.ok -and $sessions.Count -eq 2 -and $focused.Count -eq 1 -and $other.Count -eq 1 -and
                $focused[0].tab_id -eq $other[0].tab_id -and $other[0].cols -gt 0 -and
                [Math]::Abs($focused[0].cols - (2 * $other[0].cols)) -le 5
        }
        $instance = Get-Content -Raw -LiteralPath (Get-ControlManifestPath $app.Id) | ConvertFrom-Json
        if ($instance.pid -ne $app.Id -or $instance.workspace_windows) {
            throw 'A partial launch registered a full workspace'
        }
    } finally { Stop-WorkspaceGui $app }
}

function Test-OpenOneTabFromCli {
    # Reuse the four-tab catalog and the foreground selection from the UI test.
    $Cli = $ctl
    $original = @((Control @('list')).sessions)
    $selected = @($original | Where-Object active)
    if ($selected.Count -ne 1) { throw 'Expected one selected pane before the CLI restore' }
    $target = $selected[0].window_id
    $recipe = @('--window', "$target", '--name', 'missing-profile')
    $firstTab = Control (@('get-workspace') + $recipe + @('--tab-index', '0'))
    if ($firstTab.tab_index -ne 0 -or $firstTab.tabs.Count -ne 1 -or
        ($firstTab.required_ssh_profiles -join ',') -cne 'absent-profile' -or
        ($firstTab.profile_check.missing_ssh_profiles -join ',') -cne 'absent-profile') {
        throw 'The first tab should report only its missing SSH profile'
    }
    $remote = Control (@('get-workspace') + $recipe + @('--tab-index', '1'))
    $source = $remote.tabs[0].layout[0].source
    if (!$source.startup -or !$source.startup_command -or !$source.startup_directory -or
        ($remote | ConvertTo-Json -Depth 10) -match 'echo preview-only|/srv/test') {
        throw 'Expected the saved SSH startup flags without the private command or directory'
    }
    $preview = Control (@('get-workspace') + $recipe + @('--tab-index', '2'))
    $split = $preview.tabs[0]
    $nodes = $split.layout
    if ($preview.name -cne 'missing-profile' -or $preview.tab_index -ne 2 -or
        $preview.active_tab -ne 0 -or $preview.tabs.Count -ne 1 -or $preview.required_ssh_profiles.Count -ne 0 -or
        $preview.profile_check.window_id -ne $target -or $preview.profile_check.missing_ssh_profiles.Count -ne 0 -or
        $split.title -cne 'Build console' -or $split.focused_slot -ne 22 -or $nodes.Count -ne 3 -or
        $nodes[0].axis -cne 'columns' -or $nodes[$nodes[0].first].pane_name -cne 'Log tail' -or
        $nodes[$nodes[0].second].slot -ne $split.focused_slot) {
        throw "Unexpected selected tab preview: $($preview | ConvertTo-Json -Depth 8 -Compress)"
    }
    foreach ($verb in 'get-workspace', 'open-workspace') {
        $failed = & $Cli --pid $app.Id $verb @recipe --tab-index 4 | ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*tab*') {
            throw "$verb did not reject the first out-of-range tab index"
        }
    }

    $opened = Control (@('open-workspace') + $recipe + @('--tab-index', '2', '--skip-ssh-commands'))
    if ($opened.window_id -ne $target -or $opened.active -or $opened.tab_index -ne 2 -or
        !$opened.skip_ssh_commands -or $opened.tabs.Count -ne 1 -or $opened.tabs[0].panes.Count -ne 2 -or
        $opened.workspace_active_pane -ne $opened.tabs[0].panes[1]) {
        throw "Unexpected selected tab restore: $($opened | ConvertTo-Json -Depth 5 -Compress)"
    }
    $null = Wait-Until 'the CLI appends just the selected split without switching panes' {
        $sessions = @((Control @('list')).sessions)
        $added = @($sessions | Where-Object { $_.id -notin $original.id })
        $active = @($sessions | Where-Object active)
        $sessions.Count -eq ($original.Count + 2) -and $active.Count -eq 1 -and
            $active[0].id -eq $selected[0].id -and $added.Count -eq 2 -and
            @($added | Where-Object {
                !$_.visible -and $_.window_id -eq $target -and $_.tab_id -eq $opened.tabs[0].tab_id -and
                    $_.id -in $opened.tabs[0].panes
            }).Count -eq 2
    }

    $child = Control @('open-workspace', '--new-window', '--name', 'missing-profile', '--tab-index', '3', '--skip-ssh-commands')
    if ($child.window_id -eq $target -or $child.tab_index -ne 3 -or !$child.skip_ssh_commands -or
        $child.tabs.Count -ne 1 -or $child.tabs[0].panes.Count -ne 1 -or
        $child.workspace_active_pane -ne $child.tabs[0].panes[0]) {
        throw "Unexpected selected tab in a new window: $($child | ConvertTo-Json -Depth 5 -Compress)"
    }
    $windows = @((Control @('list-windows')).windows)
    $copy = $windows | Where-Object window_id -eq $child.window_id
    if ($windows.Count -ne 2 -or $copy.tab_count -ne 1 -or $copy.pane_count -ne 1) {
        throw 'The new window should contain just the fourth tab'
    }
    $manifest = Get-ControlManifestPath $app.Id
    $instance = Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json
    if ($instance.pid -ne $app.Id -or ($instance.workspace_windows | Where-Object window_id -eq $child.window_id)) {
        throw 'Opening a single tab must not register its window as the owner of the full workspace'
    }
    # Close the original window here so the fixture can shut down the child in finally.
    $null = [FixtureMessages]::PostMessage($window, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero) # WM_CLOSE
    $null = Wait-Until 'only the child window remains' {
        $windows = @((Control @('list-windows')).windows)
        $windows.Count -eq 1 -and $windows[0].window_id -eq $child.window_id
    }
    $app.Refresh()
    Write-Output 'Selected workspace tab CLI smoke passed'
}

function Invoke-OrganizerButton([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $control = Find-Element $Name ([System.Windows.Automation.ControlType]::Button)
        if ($control -and $control.Current.IsEnabled) { $control }
    })
}
function Wait-EditableTab([string]$Label) {
    $null = Wait-Until "editing '$Label'" {
        try {
            $combo = Find-Element 'Tab to edit' ([System.Windows.Automation.ControlType]::ComboBox)
            if (!$combo) { return }
            $items = @($combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
            $items.Count -eq 1 -and $items[0].Current.Name -ceq $Label
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Test-OrganizeWorkspaceTabs {
    $app = $null
    $Cli = $ctl
    $dot = ' ' + [char]0xb7 + ' '
    $organize = 'Organize tabs' + [char]0x2026
    $split = "Tab 3${dot}Build console${dot}2 panes"
    $before = New-FourTabCatalog
    try {
        [IO.File]::WriteAllText($catalog, $before, $encoding)
        $app = Start-WorkspaceGui @('--demo') 'organize-tabs.err'
        $window = Wait-InputWindow
        $pane = Wait-Until 'the lab pane before editing the workspace' {
            $reply = & $ctl --pid $app.Id list 2>$null | ConvertFrom-Json
            if ($reply.ok -and $reply.result.sessions.Count -eq 1) { $reply.result.sessions[0].id }
        }
        $null = Open-WorkspacePicker
        Invoke-Button (Wait-Until 'manage the incomplete layout' { Find-Element 'Manage workspace missing-profile' })
        Invoke-Button (Wait-Until 'organize saved tabs' { Find-Element $organize })
        Select-NativeComboItem 'Tab to edit' $split -Close
        Wait-EditableTab $split
        Invoke-OrganizerButton 'Pin saved tab'
        $null = Wait-Until 'the pin is staged' { Find-Element 'Unpin saved tab' }
        Press-Key 0x77 # F8 must preserve edits when Workspaces is invoked again.
        $null = Wait-Until 'reopening Workspaces preserves the draft' {
            Find-Element 'Save or cancel your tab changes before leaving this editor.'
        }
        Run-Palette 'Close tab    Ctrl+Shift+W'
        $null = Wait-Until 'tab close identifies the layout draft' {
            Find-Element 'Closing will discard 1 unsaved workspace layout.'
        }
        Invoke-OrganizerButton 'Resume draft'
        $null = Wait-Until 'the pin survived close review' {
            !(Find-Element 'Discard and close') -and (Find-Element 'Unpin saved tab')
        }
        Run-PaletteAfterDialog ('Find unsaved drafts' + [char]0x2026)
        $picker = Wait-PickerEditor 'Search unsaved drafts' 'find the edited layout'
        $picker.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('workspace')
        Invoke-PaletteResult "Resume workspace layout${dot}tab 2" -Enter
        $null = Wait-Until 'the draft picker returned to the organizer' {
            !(Find-Element 'Search unsaved drafts') -and (Find-Element 'Unpin saved tab')
        }
        Invoke-OrganizerButton 'Cancel'
        $reopen = Wait-Until 'cancel returns to workspace management' { Find-Element $organize }
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Cancelling the organizer modified the saved layout' }

        Invoke-Button $reopen
        Select-NativeComboItem 'Tab to edit' "Tab 4${dot}1 pane" -Close
        Wait-EditableTab "Tab 4${dot}1 pane"
        Invoke-OrganizerButton 'Remove tab from layout'
        Wait-EditableTab $split
        Invoke-OrganizerButton 'Select on open'
        $null = Wait-Until 'the split will open selected' {
            $select = Find-Element 'Select on open'
            $select -and !$select.Current.IsEnabled
        }
        Invoke-OrganizerButton 'Move tab earlier'
        Wait-EditableTab "Tab 2${dot}Build console${dot}2 panes"
        $value = [System.Windows.Automation.ValuePattern]::Pattern
        $title = Find-Element 'Saved tab title' ([System.Windows.Automation.ControlType]::Edit)
        $title.GetCurrentPattern($value).SetValue('Build dashboard')
        $null = Wait-Until 'the new tab title is visible' {
            $field = Find-Element 'Saved tab title' ([System.Windows.Automation.ControlType]::Edit)
            $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'Build dashboard'
        }
        if ([IO.File]::ReadAllText($catalog) -cne $before) { throw 'Tab edits were published before Save' }
        if (![FixtureMessages]::PostMessage($window, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)) {
            throw 'Cannot request window close for the workspace organizer'
        }
        $null = Wait-Until 'window close identifies the workspace draft' {
            Find-Element 'Closing this window will discard 1 unsaved workspace layout, including any in pinned tabs.'
        }
        Invoke-OrganizerButton 'Resume draft'
        $null = Wait-Until 'resuming after window close preserved the title' {
            $field = Find-Element 'Saved tab title' ([System.Windows.Automation.ControlType]::Edit)
            !(Find-Element 'Discard and close') -and $field -and
                $field.GetCurrentPattern($value).Current.Value -ceq 'Build dashboard'
        }
        Invoke-OrganizerButton 'Save tab changes'
        $null = Wait-Until 'the organizer saved the incomplete layout' { Find-Element 'Updated tabs in missing-profile' }
        $workspace = ([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'missing-profile'
        $tabs = $workspace.tabs
        $job = $tabs[2].layout.source.value
        if ($workspace.active_tab -ne 1 -or ($tabs.focused -join ',') -cne '44,22,55' -or
            $tabs[0].layout.source.value -cne 'absent-profile' -or
            $tabs[1].title -cne 'Build dashboard' -or $tabs[1].pinned -or
            $tabs[1].layout.first.slot -ne 11 -or $tabs[1].layout.first.pane_name -cne 'Log tail' -or
            $tabs[1].layout.second.slot -ne 22 -or $tabs[1].layout.axis -cne 'columns' -or
            $job.connection.value -cne 'Build remote' -or $job.launch.command -cne 'echo preview-only' -or
            $job.launch.directory -cne '/srv/test') {
            throw 'The new tab order, selection, split or SSH recipes did not survive saving'
        }
        $sessions = @((Control @('list')).sessions)
        if ($sessions.Count -ne 1 -or $sessions[0].id -ne $pane) { throw 'Editing a saved layout changed live sessions' }
        Write-Output 'Saved workspace tab organizer smoke passed'
    } finally {
        Stop-WorkspaceGui $app
        [IO.File]::WriteAllText($catalog, $fixture, $encoding)
    }
}

function Test-StartupWorkspace {
    $manager = $null
    $restored = $null
    $follower = $null
    $fallback = $null
    try {
        $manager = Start-WorkspaceGui @('--demo') 'startup-manager.err'
        $app = $manager
        $window = Wait-InputWindow
        $null = Open-WorkspacePicker
        Invoke-Button (Wait-Until 'manage the startup workspace' { Find-Element 'Manage workspace two-tabs' })
        Invoke-Button (Wait-Until 'choose a startup workspace' { Find-Element 'Start with this workspace' })
        $null = Wait-Until 'the selected workspace is marked for startup' {
            (Find-Element 'Stop opening at startup') -and
                ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).startup_workspace.legacy -ceq 'two-tabs'
        }
        $field = Find-Element 'New workspace name'
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Startup desk')
        Invoke-Button (Wait-Until 'rename is enabled for the selected workspace' {
            $button = Find-Element 'Rename workspace'
            if ($button -and $button.Current.IsEnabled) { $button }
        })
        $null = Wait-Until 'the startup workspace is renamed' { Find-Element 'Switch to workspace Startup desk' }
        Stop-WorkspaceGui $manager

        $restored = Start-WorkspaceGui @() 'startup-restore.err'
        $app = $restored
        $window = Wait-InputWindow
        $sessions = Wait-Until 'a normal launch restores the renamed startup workspace' {
            $reply = & $ctl --pid $restored.Id list 2>$null | ConvertFrom-Json
            $panes = @($reply.result.sessions)
            if ($reply.ok -and $panes.Count -eq 3 -and
                ($panes | Where-Object { $_.active -and $_.tab_title -ceq 'Build console' })) { $panes }
        }
        $ids = @($sessions.id | Sort-Object) -join ','
        $follower = Start-WorkspaceGui @() 'startup-focus.err'
        if (-not $follower.WaitForExit(20000) -or $follower.ExitCode -ne 0) {
            throw "A normal launch did not focus the existing startup workspace. See $state\startup-focus.err"
        }
        $reply = & $ctl --pid $restored.Id list | ConvertFrom-Json
        if (-not $reply.ok -or (@($reply.result.sessions.id | Sort-Object) -join ',') -ne $ids) {
            throw 'Launching again replaced the existing startup workspace panes'
        }
        Stop-WorkspaceGui $restored

        $broken = [IO.File]::ReadAllText($catalog) | ConvertFrom-Json -AsHashtable
        $broken.workspaces['Startup desk'] = $broken.workspaces['missing-profile']
        [IO.File]::WriteAllText($catalog, ($broken | ConvertTo-Json -Depth 40), $encoding)
        $fallback = Start-WorkspaceGui @() 'startup-fallback.err'
        $app = $fallback
        $window = Wait-InputWindow
        $warning = 'Could not open the startup workspace. Unknown workspace profile absent-profile  ' + [char]0xb7 + '  Dismiss'
        $null = Wait-Until 'the fallback profile opens and gives the startup failure reason' {
            $reply = & $ctl --pid $fallback.Id list 2>$null | ConvertFrom-Json
            $reply.ok -and @($reply.result.sessions).Count -eq 1 -and
                $reply.result.sessions[0].label -ceq 'Startup fallback' -and (Find-Element $warning)
        }
        Invoke-Button (Find-Element $warning)
        Run-Palette 'Settings'
        $null = Wait-Until 'Settings labels the saved startup profile as the fallback' {
            Find-Element ('Fallback startup profile, Startup fallback ' + [char]0xb7 + ' Local')
        }
        Invoke-Button (Wait-Until 'clear the unavailable startup workspace' { Find-Element 'Clear startup workspace' })
        $null = Wait-Until 'clearing the workspace preserves the startup profile' {
            $saved = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
            -not $saved.startup_workspace -and $saved.startup_profile -ceq 'Startup fallback'
        }
    } finally {
        Stop-WorkspaceGui $fallback
        Stop-WorkspaceGui $follower
        Stop-WorkspaceGui $restored
        Stop-WorkspaceGui $manager
    }
}

$terminal = $null
$quick = $null
$picker = $null
$first = $null
$second = $null
$duplicate = $null
try {
    $env:W11TERM_DATA_DIR = $data
    $env:W11TERM_SETTINGS_PATH = Join-Path $state 'settings.json'
    [IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","workspaces":"F8","find_workspace":"F9"}}', $encoding)
    Remove-Item -LiteralPath Env:W11TERM_UI_SMOKE, Env:W11TERM_WORKSPACE_SMOKE -ErrorAction SilentlyContinue
    [IO.File]::WriteAllText($profiles, '{"startup_profile":"Startup fallback","profiles":{"Build remote":{"host":"build.example.test","port":2290,"user":"ops","auth":"none"},"Startup fallback":{"backend":"local","executable":"cmd.exe","args":["/d","/q"]}}}', $encoding)
    $fixture = @'
{
  "version": 1,
  "workspaces": {
    "two-tabs": {
      "active_tab": 0,
      "tabs": [
        {"title": "Build console", "focused": 22, "layout": {"type": "split", "axis": "columns", "ratio": 0.3333333333333333,
          "first":  {"type": "leaf", "slot": 11, "pane_name": "Log tail", "source": {"kind": "demo"}},
          "second": {"type": "leaf", "slot": 22, "source": {"kind": "demo"}}}},
        {"focused": 33, "layout": {"type": "leaf", "slot": 33, "source": {"kind": "demo"}}}
      ]
    },
    "missing-profile": {
      "active_tab": 0,
      "tabs": [
        {"focused": 44, "layout": {"type": "leaf", "slot": 44,
          "source": {"kind": "saved_profile", "value": "absent-profile"}}},
        {"focused": 55, "layout": {"type": "leaf", "slot": 55,
          "source": {"kind": "saved_profile", "value": "Build remote"}}}
      ]
    }
  }
}
'@
    [IO.File]::WriteAllText($catalog, $fixture, $encoding)
    if ($ComposeOnly -eq 'Tabs') { Test-ComposeWorkspace; return }
    if ($ComposeOnly -eq 'Split') { Test-SplitWorkspace; return }
    if ($ComposeOnly -eq 'Replace') { Test-ReplaceWorkspacePane; return }
    if ($ComposeOnly -eq 'Create') { Test-CreateWorkspace; return }
    if ($ComposeOnly -eq 'Startup') { Test-WorkspaceStartupEdit; return }
    if ($ComposeOnly -eq 'Local') { Test-WorkspaceLocalDirectory; return }
    if ($ComposeOnly -eq 'Command') { Test-WorkspaceSavedStartup; return }
    if ($ComposeOnly -eq 'Group') { Test-WorkspaceGroupTabs; return }
    if ($ComposeOnly -eq 'Set') { Test-WorkspaceRecipientTabs; return }
    if ($ComposeOnly -eq 'Arrange') { Test-WorkspacePaneArrangement; return }
    if ($ComposeOnly -eq 'GroupLayout') { Test-WorkspaceGroupLayout; return }
    if (!$MultiWindowOnly) {
        Assert-FailedLaunch 'absent-workspace' 'Unknown workspace absent-workspace'
        Assert-FailedLaunch 'missing-profile' 'Unknown workspace profile absent-profile'
        Test-OpenOneTab
        Test-OrganizeWorkspaceTabs
        Test-OrganizeWorkspacePanes
        Test-ComposeWorkspace
        Test-SplitWorkspace
        Test-ReplaceWorkspacePane
        Test-CreateWorkspace
        Test-WorkspaceStartupEdit
        Test-WorkspaceLocalDirectory
        Test-WorkspaceSavedStartup
        Test-WorkspaceGroupTabs
        Test-WorkspaceRecipientTabs
        Test-WorkspacePaneArrangement
        Test-WorkspaceGroupLayout
        if ($SingleTabOnly) { return }
    }
    $terminal = Start-WorkspaceGui @('--workspace', 'two-tabs') 'startup.err'
    $manifest = Get-ControlManifestPath $terminal.Id
    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    $ready = $false
    do {
        if ($terminal.HasExited) { throw "Workspace GUI exited early. See $state\startup.err" }
        if (Test-Path -LiteralPath $manifest) {
            $reply = & $ctl --pid $terminal.Id list | ConvertFrom-Json
            if ($LASTEXITCODE -eq 0 -and $reply.ok) {
                $sessions = @($reply.result.sessions)
                $focused = @($sessions | Where-Object active)
                $other = @($sessions | Where-Object { $_.visible -and -not $_.active })
                $hidden = @($sessions | Where-Object { -not $_.visible })
                if ($sessions.Count -eq 3 -and $focused.Count -eq 1 -and $other.Count -eq 1 -and $hidden.Count -eq 1) {
                    $right = $focused[0]
                    $left = $other[0]
                    $ready = $right.visible -and $right.tab_id -eq $left.tab_id -and $right.tab_id -ne $hidden[0].tab_id -and
                        $right.rows -eq $left.rows -and $right.rows -gt 0 -and $left.cols -gt 0 -and
                        [Math]::Abs($right.cols - (2 * $left.cols)) -le 5 -and
                        @($sessions.id | Sort-Object -Unique).Count -eq 3
                    if ($ready) { break }
                }
            }
        }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    if (-not $ready) { throw "Workspace layout, focus or grid mismatch. Last list: $($reply | ConvertTo-Json -Depth 5 -Compress). See $state" }
    $ids = @($sessions.id | Sort-Object) -join ','
    $quick = Start-WorkspaceGui @('--demo') 'quick.err'
    $app = $quick
    # The pipe and title can be ready while WinUI is still activating this
    # second window. Wait before F7 so startup focus cannot overtake the edit.
    $window = Wait-InteractiveFixtureWindow
    $origin = Wait-Until 'the workspace finder origin has a terminal pane' {
        $result = & $ctl --pid $quick.Id list 2>$null | ConvertFrom-Json
        if ($result.ok -and $result.result.sessions.Count -eq 1) { $result.result.sessions[0].id }
    }
    $command = 'Find workspace' + [char]0x2026
    $field = Open-Palette $command
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('fndwrk')
    $null = Wait-Until 'the palette lists the workspace finder and its shortcut' {
        Find-Element "$command    F9" ([System.Windows.Automation.ControlType]::Button) -Visible
    }
    Press-Key 13
    $field = Wait-PickerEditor 'Search workspaces' 'the command palette'
    $valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
    $operatorQuery = '^missing abprof ^ops@ :2290$'
    $field.GetCurrentPattern($valuePattern).SetValue($operatorQuery)
    $separator = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'the finder matches an address and shows the saved layout size' {
        (Find-Element "missing-profile    2 tabs$($separator)2 panes") -and
            -not (Find-Element "two-tabs    2 tabs$($separator)3 panes")
    }
    Press-Key 0x70 # F1 opens workspace search syntax.
    $null = Wait-Until 'the syntax guide keeps the filtered workspace' {
        (Find-Element 'Workspace search syntax') -and
            (Find-Element "missing-profile    2 tabs$($separator)2 panes")
    }
    Press-Key 0x70
    $null = Wait-Until 'closing the guide preserves the workspace query' {
        -not (Find-Element 'Workspace search syntax') -and
            (Find-Element 'Search workspaces').GetCurrentPattern($valuePattern).Current.Value -ceq $operatorQuery
    }
    Press-Key 13
    $null = Wait-Until 'a launch error stays inside the workspace finder' {
        (Find-Element 'Unknown workspace profile absent-profile') -and (Find-Element 'Search workspaces')
    }
    Press-Key 27
    $null = Wait-Until 'Escape dismisses the workspace finder' { -not (Find-Element 'Search workspaces') }
    $reply = & $ctl --pid $quick.Id list | ConvertFrom-Json
    if (-not $reply.ok -or (@($reply.result.sessions.id) -join ',') -cne "$origin") {
        throw 'The workspace finder changed the origin pane on Escape'
    }
    Press-Key 0x78 # F9 opens the finder directly.
    $null = Wait-PickerEditor 'Search workspaces' 'the assigned F9 shortcut'
    $null = Wait-Until 'two saved workspaces are available to the keyboard' {
        (Find-Element "missing-profile    2 tabs$($separator)2 panes") -and
            (Find-Element "two-tabs    2 tabs$($separator)3 panes")
    }
    Press-Key 0x28 # Down selects the second result.
    Press-Key 13
    $null = Wait-Until 'keyboard switching returns to the saved window' {
        [uint32]$foreground = 0
        [void][WorkspaceFocus]::GetWindowThreadProcessId([WorkspaceFocus]::GetForegroundWindow(), [ref]$foreground)
        $foreground -eq $terminal.Id -and -not (Find-Element 'Search workspaces')
    }
    $reply = & $ctl --pid $terminal.Id list | ConvertFrom-Json
    if (-not $reply.ok -or (@($reply.result.sessions.id | Sort-Object) -join ',') -ne $ids) {
        throw 'The keyboard switch replaced the original workspace panes'
    }
    Stop-WorkspaceGui $quick
    $picker = Start-WorkspaceGui @('--demo') 'picker.err'
    $app = $picker
    $window = Wait-InputWindow
    foreach ($attempt in 1..2) {
        $search = Open-WorkspacePicker -AfterWindowSwitch
        if ($attempt -eq 1) {
            $search.GetCurrentPattern($valuePattern).SetValue('^build !^missing')
            $null = Wait-Until 'the Workspaces filter excludes the layout with the missing profile' {
                (Find-Element 'Switch to workspace two-tabs') -and
                    -not (Find-Element 'Switch to workspace missing-profile')
            }
            Invoke-Button (Find-Element 'Show saved workspace search syntax')
            $null = Wait-Until 'the Workspaces page shows its syntax guide and keeps the filter' {
                (Find-Element 'Workspace search syntax') -and
                    (Find-Element 'Switch to workspace two-tabs') -and
                    -not (Find-Element 'Switch to workspace missing-profile')
            }
            Invoke-Button (Find-Element 'Hide saved workspace search syntax')
            $null = Wait-Until 'the Workspaces page dismisses syntax help' {
                -not (Find-Element 'Workspace search syntax')
            }
            $search = Wait-Until 'the Workspaces filter after closing help' { Find-Element 'Find workspace' }
            $search.GetCurrentPattern($valuePattern).SetValue('absent-profile')
            $null = Wait-Until 'find a workspace by its saved SSH profile' {
                (Find-Element 'Switch to workspace missing-profile') -and
                    -not (Find-Element 'Switch to workspace two-tabs')
            }
            $search.GetCurrentPattern($valuePattern).SetValue('^ops@ :2291$ abprof')
            $null = Wait-Until 'an unmatched SSH port produces no results' {
                Find-Element 'No matching workspaces'
            }
            $search.GetCurrentPattern($valuePattern).SetValue('^ops@ :2290$ abprof')
            $null = Wait-Until 'find a workspace by its SSH endpoint and profile abbreviation' {
                (Find-Element 'Switch to workspace missing-profile') -and
                    -not (Find-Element 'Switch to workspace two-tabs')
            }
            Invoke-Button (Wait-Until 'broken fixture workspace' { Find-Element 'Switch to workspace missing-profile' })
            $null = Wait-Until 'failed child error in the open picker' { Find-Element 'Unknown workspace profile absent-profile' }
            $terminal.Refresh()
            $targetWindow = $terminal.MainWindowHandle
            [void][WorkspaceFocus]::ShowWindowAsync($targetWindow, 6)
            $null = Wait-Until 'workspace minimized' { [WorkspaceFocus]::IsIconic($targetWindow) }
            $search = Wait-Until 'search field after failed launch' { Find-Element 'Find workspace' }
        }
        $query = if ($attempt -eq 1) { 'TWO' } else { 'bcon lgt' }
        $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($query)
        $switch = Wait-Until 'filtered switch result' {
            if (-not (Find-Element 'Switch to workspace missing-profile')) { Find-Element 'Switch to workspace two-tabs' }
        }
        Invoke-Button $switch
        $null = Wait-Until "original workspace in foreground and picker closed (switch $attempt)" {
            [uint32]$foregroundPid = 0
            [void][WorkspaceFocus]::GetWindowThreadProcessId([WorkspaceFocus]::GetForegroundWindow(), [ref]$foregroundPid)
            $foregroundPid -eq $terminal.Id -and -not [WorkspaceFocus]::IsIconic($targetWindow) -and
                -not (Find-Element 'Find workspace')
        }
        $reply = & $ctl --pid $terminal.Id list | ConvertFrom-Json
        if (-not $reply.ok -or (@($reply.result.sessions.id | Sort-Object) -join ',') -ne $ids) {
            throw 'Workspace switch replaced the original pane IDs'
        }
    }
    $duplicate = Start-WorkspaceGui @('--workspace', 'two-tabs') 'duplicate.err'
    $app = $duplicate
    $window = Wait-InputWindow
    Assert-FailedLaunch 'two-tabs' 'Multiple windows have this workspace open' '--switch-workspace'
    $null = Open-WorkspacePicker -AfterWindowSwitch
    Invoke-Button (Wait-Until 'same workspace from inside its second window' { Find-Element 'Switch to workspace two-tabs' })
    $null = Wait-Until 'second window kept its own sessions and closed the picker' {
        [uint32]$currentPid = 0
        [void][WorkspaceFocus]::GetWindowThreadProcessId([WorkspaceFocus]::GetForegroundWindow(), [ref]$currentPid)
        $currentPid -eq $duplicate.Id -and -not (Find-Element 'Find workspace')
    }
    Stop-WorkspaceGui $duplicate
    Stop-WorkspaceGui $picker
    & (Join-Path $PSScriptRoot 'tab-title-ui.ps1') -ProcessId $terminal.Id -Cli $ctl
    Stop-WorkspaceGui $terminal
    # Race two launches for a closed workspace, and verify that only the winner owns panes.
    $first = Start-WorkspaceGui @('--switch-workspace', 'two-tabs') 'switch-first.err'
    $second = Start-WorkspaceGui @('--switch-workspace', 'two-tabs') 'switch-second.err'
    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    while (-not $first.HasExited -and -not $second.HasExited -and [DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 100
    }
    $owners = @($first, $second | Where-Object { -not $_.HasExited })
    $followers = @($first, $second | Where-Object HasExited)
    if ($owners.Count -ne 1 -or $followers.Count -ne 1 -or $followers[0].ExitCode -ne 0) {
        throw "Concurrent switches did not elect exactly one owner. See $state"
    }
    $reply = & $ctl --pid $owners[0].Id list | ConvertFrom-Json
    if (-not $reply.ok -or @($reply.result.sessions).Count -ne 3) { throw 'Closed workspace did not restore three panes' }
    Stop-WorkspaceGui $owners[0]
    $env:W11TERM_UI_SMOKE = '1'
    $env:W11TERM_WORKSPACE_SMOKE = '1'
    $terminal = Start-WorkspaceGui @('--demo') 'save-restore.err'
    if (-not $terminal.WaitForExit(60000) -or $terminal.ExitCode -ne 0 -or
        -not (Select-String -LiteralPath (Join-Path $state 'save-restore.err') -SimpleMatch 'Workspace UI smoke passed')) {
        throw "Save/restore UI smoke failed. See $state\save-restore.err"
    }
    $saved = (Get-Content -LiteralPath $catalog -Raw | ConvertFrom-Json).workspaces
    if (-not $saved.'saved-by-smoke' -or -not $saved.'two-tabs' -or -not $saved.'missing-profile') {
        throw "Saving did not preserve all three named workspaces. See $catalog"
    }
    Remove-Item -LiteralPath Env:W11TERM_UI_SMOKE, Env:W11TERM_WORKSPACE_SMOKE
    Test-StartupWorkspace
    Write-Output "Workspace smoke passed. Artifacts: $state"
} finally {
    Stop-WorkspaceGui $duplicate
    Stop-WorkspaceGui $second
    Stop-WorkspaceGui $first
    Stop-WorkspaceGui $picker
    Stop-WorkspaceGui $quick
    Stop-WorkspaceGui $terminal
    foreach ($name in $variables) {
        if ($null -eq $previous[$name]) { Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
        else { [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process') }
    }
}
