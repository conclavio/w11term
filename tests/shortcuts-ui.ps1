# Run by tests/sftp/native_gui.rs against an isolated two-pane workspace.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State, [Parameter(Mandatory)][string]$Trace)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'

function Edit-Shortcut([string]$Label) {
    Invoke-Button (Wait-Until "edit $Label" { Find-Element "Edit $Label" })
    $field = Wait-Until 'shortcut editor' { Find-Element "Shortcut for $Label" }
    return $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
}

function Start-ShortcutRecording {
    Invoke-Button (Wait-Until 'record shortcut' { Find-Element 'Record shortcut' })
    $null = Wait-Until 'recording keys in the editor' { Find-Element 'Stop recording' }
    foreach ($label in 'Save shortcut','Clear shortcut','Restore default') {
        $button = Find-Element $label
        if (!$button -or $button.Current.IsEnabled) { throw "Expected $label to be disabled while recording" }
    }
}

function Record-Shortcut([uint32]$Key) {
    Start-ShortcutRecording
    Press-Key $Key
    $null = Wait-Until 'recording stopped' { Find-Element 'Record shortcut' }
}

function Find-ByKey([uint32]$Key) {
    Invoke-Button (Wait-Until 'find by key' { Find-Element 'Find by key' })
    $null = Wait-Until 'shortcut lookup listening' { Find-Element 'Stop listening' }
    Press-Key $Key
    $null = Wait-Until 'lookup finished' { Find-Element 'Find by key' }
}

function Shortcut-Search {
    $field = Wait-Until 'keyboard search' { Find-Element 'Search keyboard shortcuts' }
    return $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
}

function Test-ShortcutLookup {
    $original = [IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH)
    (Shortcut-Search).SetValue('focus right')
    $null = Wait-Until 'typed shortcut filter' { (Find-Element 'Edit Focus right') -and !(Find-Element 'Edit Resize right') }
    Find-ByKey 0x1b
    if ((Shortcut-Search).Current.Value -cne 'focus right') { throw 'Escape discarded the search' }
    Find-ByKey 0x78 # F9, assigned to Resize right
    $null = Wait-Until 'only the F9 action' { (Find-Element 'Edit Resize right') -and !(Find-Element 'Edit Focus right') }
    Find-ByKey 0x7a # F11, reserved
    $null = Wait-Until 'F11 is unavailable' { Find-Element 'F11 is already used by Windows or a terminal editing command.' }
    Find-ByKey 0x76
    $null = Wait-Until 'unused F7' { Find-Element 'F7 is unassigned. Choose an action to preview the change.' }
    if (Find-Element 'Assign F7 to Summon this window') { throw 'An unsuitable global shortcut was offered' }
    (Shortcut-Search).SetValue('one line')
    $assign = Wait-Until 'filtered assignment list' {
        if (!(Find-Element 'Assign F7 to Focus right')) { Find-Element 'Assign F7 to Copy selection as one line' }
    }
    Invoke-Button $assign
    $field = Wait-Until 'prefilled F7' { Find-Element 'Shortcut for Copy selection as one line' }
    if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne 'F7') {
        throw 'Lookup failed to prefill the draft'
    }
    if ([IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH) -cne $original) { throw 'Lookup changed a binding without saving' }
    Invoke-Button (Wait-Until 'assign F7 to copy' {
        $save = Find-Element 'Save shortcut'
        if ($save -and $save.Current.IsEnabled) { $save }
    })
    $null = Wait-Until 'lookup reflects the newly assigned key' { Find-Element 'Edit Copy selection as one line' }
    Invoke-Button (Wait-Until 'exit key lookup' { Find-Element 'Back to search' })
    if ((Shortcut-Search).Current.Value -cne 'focus right') { throw 'Returning from lookup discarded the original query' }
    (Shortcut-Search).SetValue('')
    $null = Wait-Until 'unfiltered list' { Find-Element 'Edit Resize right' }
}

function Test-ShortcutConflict {
    # Taking a default disables its previous action. Restoring that default
    # must preview the reverse transfer before changing either binding.
    $value = Edit-Shortcut 'Copy selection as one line'
    $value.SetValue('Ctrl+Alt+Right')
    Invoke-Button (Wait-Until 'take the default from Focus right' { Find-Element 'Reassign Ctrl+Alt+Right' })
    $value = Edit-Shortcut 'Focus right'
    if ($value.Current.Value) { throw 'The previous action kept its default' }
    $taken = [IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH)
    Invoke-Button (Wait-Until 'request default' { Find-Element 'Restore default' })
    $restore = Wait-Until 'restore needs confirmation' { Find-Element 'Reassign Ctrl+Alt+Right' }
    if ([IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH) -cne $taken) { throw 'Restore took the key without confirmation' }
    Invoke-Button $restore
    $value = Edit-Shortcut 'Copy selection as one line'
    if ($value.Current.Value) { throw 'Restoring the default left copy assigned' }
    Invoke-Button (Wait-Until 'close the unassigned action' { Find-Element 'Cancel' })
    Test-ShortcutLookup
    $value = Edit-Shortcut 'Focus right'
    $original = [IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH)
    Record-Shortcut 0x1b
    if ($value.Current.Value -cne 'Ctrl+Alt+Right') { throw 'Escape changed the binding' }
    Record-Shortcut 0x7a
    $null = Wait-Until 'reserved F11 recorded without switching to fullscreen' {
        Find-Element 'F11 is already used by Windows or a terminal editing command.'
    }
    if ($value.Current.Value -cne 'F11') { throw 'The recorder did not populate the field' }
    $value.SetValue('Ctrl+V')
    $null = Wait-Until 'reserved key explanation' {
        Find-Element 'Ctrl+V is already used by Windows or a terminal editing command.'
    }
    if ((Find-Element 'Save shortcut').Current.IsEnabled) { throw 'Reserved key allowed' }
    Record-Shortcut 0x76
    $null = Wait-Until 'both sides of the change' {
        Find-Element 'Copy selection as one line will become unassigned. Focus right will change from Ctrl+Alt+Right to F7.'
    }
    if (Find-Element 'Save shortcut') { throw 'Conflicting key can be saved without reassignment' }
    Invoke-Button (Wait-Until 'cancel reassignment' { Find-Element 'Cancel' })
    $null = Wait-Until 'back to action list' { Find-Element 'Edit Focus right' }
    if ([IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH) -cne $original) { throw 'Cancel changed the saved keys' }
}

function Test-CustomizedShortcuts {
    $toggle = 'Show customized shortcuts only'
    $before = [IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH)
    (Wait-CheckBox $toggle Off).Toggle()
    $null = Wait-Until 'custom shortcuts with original bindings' {
        (Find-Element 'Edit Focus right') -and (Find-Element 'Edit Resize right') -and
            (Find-Element 'Default  Ctrl+Alt+Right') -and !(Find-Element 'Edit Focus left') -and
            !(Find-Element 'Edit Summon this window')
    }
    (Shortcut-Search).SetValue('^ctrl+alt+right$')
    $null = Wait-Until 'matching the original binding' {
        (Find-Element 'Edit Focus right') -and !(Find-Element 'Edit Resize right')
    }
    $value = Edit-Shortcut 'Focus right'
    if ($value.Current.Value -cne 'F7') { throw 'Customized view opened the wrong binding' }
    Invoke-Button (Wait-Until 'cancel filtered edit' { Find-Element 'Cancel' })
    $null = Wait-CheckBox $toggle On
    if ((Shortcut-Search).Current.Value -cne '^ctrl+alt+right$') { throw 'Cancel discarded the customized search' }
    (Shortcut-Search).SetValue('^f7$')
    $null = Wait-Until 'matching current key' { (Find-Element 'Edit Focus right') -and !(Find-Element 'Edit Resize left') }
    (Shortcut-Search).SetValue('^focus left$')
    $null = Wait-Until 'explain an empty customized search' { Find-Element 'No customized shortcuts match this search.' }
    (Wait-CheckBox $toggle On).Toggle()
    $null = Wait-Until 'ordinary search again' { Find-Element 'Edit Focus left' }
    (Shortcut-Search).SetValue('')
    $null = Wait-Until 'all shortcuts visible' { Find-Element 'Edit Resize left' }
    if ([IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH) -cne $before) { throw 'Filtering wrote to settings' }
}

function Open-KeyboardSettings {
    Invoke-Button (Wait-Until 'tab menu' { Find-Element 'Tab menu' })
    Invoke-Button (Wait-Until 'settings menu' { Find-Element 'Settings' ([System.Windows.Automation.ControlType]::MenuItem) })
    Invoke-Button (Wait-Until 'keyboard settings' { Find-Element 'Keyboard' })
}

function Open-ResetPreview {
    Invoke-Button (Wait-Until 'review reset' { Find-Element ('Review reset' + [char]0x2026) })
    $null = Wait-Until 'all three customized keys including hidden results' {
        (Find-Element 'Restore 3 customized shortcuts?') -and (Find-Element 'Resize left') -and
            (Find-Element 'F10') -and (Find-Element 'Alt+Shift+Left') -and
            (Find-Element 'Focus right') -and (Find-Element 'Ctrl+Alt+Right')
    }
}

function Test-ShortcutExport {
    Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
    $portable = Join-Path $State 'keyboard backup.json'
    Invoke-Button (Wait-Until 'export current shortcuts' { Find-Element 'Export keyboard shortcuts' })
    $dialog = Wait-OwnedDialog 'Export keyboard shortcuts'
    $null = Wait-Until 'timestamped shortcut export' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $portable, 'w11term-shortcuts.json')
    }
    $null = Wait-Until 'save shortcut export' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'completed shortcut export' {
        $prefix = 'Exported keyboard shortcuts to '
        foreach ($label in Get-NativeTextLabels) {
            if ($label.StartsWith($prefix, [StringComparison]::Ordinal) -and
                [IO.File]::Exists($portable) -and
                [FixtureDialog]::SameFile($portable, $label.Substring($prefix.Length))) { return $true }
        }
    }
    $file = [IO.File]::ReadAllText($portable) | ConvertFrom-Json
    if ($file.format -cne 'w11term-keyboard-shortcuts' -or $file.schema_version -ne 1 -or
        $file.bindings.focus_right -cne 'F8' -or $file.bindings.resize_right -cne 'F9' -or
        $file.bindings.focus_left -cne 'Ctrl+Alt+Left' -or $file.bindings.PSObject.Properties['summon_window'] -or
        !$file.bindings.PSObject.Properties['copy_selection_one_line'] -or $null -ne $file.bindings.copy_selection_one_line) {
        throw 'The shortcut backup did not capture the complete local layout'
    }
    if ((Shortcut-Search).Current.Value -cne '^f8$') { throw 'Export lost the active search' }
}

function Open-ShortcutImport {
    $portable = Join-Path $State 'keyboard backup.json'
    Invoke-Button (Wait-Until 'import keyboard shortcuts' { Find-Element 'Import keyboard shortcuts' })
    $dialog = Wait-OwnedDialog 'Import keyboard shortcuts'
    Enter-OpenDialogPath $dialog $portable
    $null = Wait-Until 'open shortcut backup' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'review the complete layout despite the F8 filter' {
        (Find-Element 'Import 3 shortcuts?') -and (Find-Element 'Imported') -and
            (Find-Element 'Focus right') -and (Find-Element 'Ctrl+Alt+Right') -and
            (Find-Element 'F8') -and (Find-Element 'F9') -and (Find-Element 'F10')
    }
}

function Test-ShortcutImport {
    $path = $env:W11TERM_SETTINGS_PATH
    $original = [IO.File]::ReadAllText($path)
    Open-ShortcutImport
    Invoke-Button (Wait-Until 'cancel import' { Find-Element 'Cancel' })
    $null = Wait-Until 'cancelled shortcut review' { Find-Element 'All saved keyboard shortcuts use their defaults.' }
    if ((Shortcut-Search).Current.Value -cne '^f8$' -or [IO.File]::ReadAllText($path) -cne $original) {
        throw 'Cancel changed the keyboard filter or settings'
    }

    Open-ShortcutImport
    # A change on disk after the preview must never replace the reviewed keys.
    [IO.File]::WriteAllText((Join-Path $State 'keyboard backup.json'), '{}')
    Invoke-Button (Wait-Until 'apply reviewed keys' { Find-Element 'Apply shortcuts' })
    $null = Wait-Until 'F8 found again after import' { Find-Element 'Edit Focus right' }
    $keys = (Get-Content -Raw -LiteralPath $path | ConvertFrom-Json).shortcuts
    if ($keys.focus_right -cne 'F8' -or $keys.resize_left -cne 'F10' -or
        $keys.resize_right -cne 'F9' -or $keys.future_action -cne 'F19') {
        throw 'The saved layout differed from the reviewed changes'
    }

    Invoke-Button (Wait-Until 'back after import' { Find-Element 'Back to settings' })
    Picker-Query 'fixture-ssh'
    Press-Key 13
    Wait-Focus $remote
    Press-Key 0x77 # Imported F8 must take effect without restarting.
    Wait-Focus $local

    Open-KeyboardSettings
    Open-ResetPreview
    Invoke-Button (Wait-Until 'release the imported shortcuts' { Find-Element 'Restore defaults' })
    $null = Wait-Until 'defaults restored after import' { Find-Element 'Edit Focus right' }
}

function Test-ShortcutReset {
    Open-KeyboardSettings
    $path = $env:W11TERM_SETTINGS_PATH
    $original = [IO.File]::ReadAllText($path)
    $toggle = 'Show customized shortcuts only'
    (Wait-CheckBox $toggle Off).Toggle()
    (Shortcut-Search).SetValue('^f8$')
    $null = Wait-Until 'one customized shortcut visible' {
        (Find-Element 'Edit Focus right') -and !(Find-Element 'Edit Resize left')
    }
    Test-ShortcutExport
    Open-ResetPreview
    Invoke-Button (Wait-Until 'cancel reset' { Find-Element 'Cancel' })
    $null = Wait-CheckBox $toggle On
    if ((Shortcut-Search).Current.Value -cne '^f8$') { throw 'Cancel lost the shortcut filter' }
    if ([IO.File]::ReadAllText($path) -cne $original) { throw 'Cancel wrote settings' }

    # Simulate a second window saving a new key during review.
    Open-ResetPreview
    $other = $original | ConvertFrom-Json
    $other.shortcuts.focus_right = 'F6'
    $other.shortcuts | Add-Member -NotePropertyName future_action -NotePropertyValue 'F19'
    $changed = $other | ConvertTo-Json -Depth 10
    [IO.File]::WriteAllText($path, $changed, [Text.UTF8Encoding]::new($false))
    Invoke-Button (Wait-Until 'confirm stale reset' { Find-Element 'Restore defaults' })
    $null = Wait-Until 'reject changed settings' { Find-Element 'Saved shortcuts changed. Reload shortcuts and review the changes again.' }
    if ([IO.File]::ReadAllText($path) -cne $changed) { throw 'An out-of-date reset overwrote newer shortcuts' }
    Invoke-Button (Wait-Until 'reload shortcut changes' { Find-Element 'Reload shortcuts' })
    $null = Wait-Until 'reload updated the filtered list' { Find-Element 'No customized shortcuts match this search.' }
    Open-ResetPreview
    if (!(Find-Element 'F6') -or (Find-Element 'F8')) { throw 'Preview missed the new binding' }
    Invoke-Button (Wait-Until 'apply reviewed reset' { Find-Element 'Restore defaults' })
    $null = Wait-Until 'no shortcut differences' { Find-Element 'All saved keyboard shortcuts use their defaults.' }
    $keys = (Get-Content -Raw -LiteralPath $path | ConvertFrom-Json).shortcuts
    if ($keys.focus_right -or $keys.resize_left -or $keys.resize_right -or $keys.future_action -cne 'F19') {
        throw 'Reset did not preserve exactly the future binding'
    }
    Test-ShortcutImport
    Invoke-Button (Wait-Until 'back after reset' { Find-Element 'Back to settings' })
    Picker-Query 'fixture-ssh'
    Press-Key 13
    Wait-Focus $remote
    $before = (Get-Item -LiteralPath $Trace).Length
    Press-Key 0x75 # released F6
    Press-Key 0x77 # released F8
    $null = Wait-Until 'both formerly assigned keys reached SSH' {
        (Get-Item -LiteralPath $Trace).Length -ge $before + 10
    }
    Wait-Focus $remote
}

function Set-FocusRight([string]$Before, [string]$After, [switch]$Reassign) {
    Open-KeyboardSettings
    if ($Reassign) { Test-ShortcutConflict }
    $caption = if ($Reassign) { "Reassign $After" } else { 'Save shortcut' }
    $value = Edit-Shortcut 'Focus right'
    if ($value.Current.Value -ne $Before) { throw "Expected $Before in Focus right, found $($value.Current.Value)" }
    if ($Reassign) { Record-Shortcut 0x76 } else { Record-Shortcut 0x77 }
    $save = Wait-Until "editor to recognize $After" {
        $button = Find-Element $caption
        if ($button -and $button.Current.IsEnabled -and $value.Current.Value -eq $After) { return $button }
    }
    Invoke-Button $save
    # The editor returns to the action list after committing the file. Repeated
    # reads during Save can lock the destination against replacement on Windows.
    $null = Wait-Until "saved $After binding" { Find-Element 'Edit Focus right' }
    $keys = (Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json).shortcuts
    if ($keys.focus_right -ne $After) { throw "Expected saved $After binding, found '$($keys.focus_right)'" }
    if ($keys.copy_selection_one_line) { throw 'Reassigned key was not released by copy' }
    if ($Reassign) { Test-CustomizedShortcuts }
    Invoke-Button (Wait-Until 'back to settings' { Find-Element 'Back to settings' })
    Picker-Query 'fixture-ssh'
    Press-Key 13
    Wait-Focus $remote
}

for ($launch = 1; $launch -le 2; $launch++) {
    $app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--workspace', 'shortcuts') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    try {
        $window = Wait-Until 'window handle' { $app.Refresh(); if ($app.MainWindowHandle -ne [IntPtr]::Zero) { $app.MainWindowHandle } }
        $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        $panes = (Control @('list')).sessions
        $remote = ($panes | Where-Object label -eq 'fixture-ssh').id
        $local = ($panes | Where-Object label -eq 'Windows PowerShell').id
        if ($panes.Count -ne 2 -or !$remote -or !$local) { throw "Missing SSH/PowerShell split" }
        $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready')
        Wait-Focus $remote
        if ($launch -eq 1) {
            # Unmodified F-keys can be addressed to the fixture HWND without
            # manipulating the Windows user's real Ctrl/Alt keyboard state.
            Set-FocusRight 'Ctrl+Alt+Right' 'F7' -Reassign
            Press-Key 0x76
            Wait-Focus $local
            Set-FocusRight 'F7' 'F8'
        }
        Press-Key 0x76
        $f7Length = ([string][char]27 + '[18~').Length
        $null = Wait-Until 'released F7 on the SSH wire' {
            (Get-Item -LiteralPath $Trace).Length -ge ($f7Length * $launch)
        }
        Wait-Focus $remote
        $before = (Control @('list')).sessions
        $remoteWidth = ($before | Where-Object id -eq $remote).cols
        $localWidth = ($before | Where-Object id -eq $local).cols
        Post-Key 0x100 0x78 # F9, resize right
        $wider = Wait-Until 'SSH to grow and PowerShell to shrink' {
            $now = (Control @('list')).sessions
            if (($now | Where-Object id -eq $remote).cols -gt $remoteWidth -and
                ($now | Where-Object id -eq $local).cols -lt $localWidth) { $now }
        }
        $ssh = $wider | Where-Object id -eq $remote
        $repeating = [FixtureMessages]::PostMessage($window, 0x100, [UIntPtr]::new([uint32]0x78), [IntPtr]::new(0x40000000))
        if (!$repeating) { throw 'Could not post the held resize key to the fixture' }
        Post-Key 0x101 0x78
        $held = Wait-Until 'the held key to keep resizing' {
            $current = (Control @('list')).sessions | Where-Object id -eq $remote
            if ($current.cols -gt $ssh.cols) { $current }
        }
        $null = Control @('wait-for-text','--pane',"$remote",'--timeout','12',"ssh-grid-$($held.cols)x$($held.rows)")
        Wait-Focus $remote
        Press-Key 0x77
        Wait-Focus $local
        Press-Key 0x79 # F10, resize left from the other side of the divider
        Press-Key 0x79
        $localGrid = Wait-Until 'PowerShell to regain its original columns' {
            $now = (Control @('list')).sessions
            $shell = $now | Where-Object id -eq $local
            if ($shell.cols -eq $localWidth -and ($now | Where-Object id -eq $remote).cols -eq $remoteWidth) { $shell }
        }
        Wait-Focus $local
        # Ask the shell itself for its ConPTY dimensions, distinct from the echoed command.
        $command = '"local-{0}x{1}" -f [Console]::WindowWidth,[Console]::WindowHeight'
        foreach ($ch in $command.ToCharArray()) { Post-Key 0x102 ([uint32]$ch) }
        Press-Key 13
        $null = Control @('wait-for-text','--pane',"$local",'--timeout','12',"local-$($localGrid.cols)x$($localGrid.rows)")
        if ($launch -eq 2) { Test-ShortcutReset }
    } finally {
        Close-FixtureApp $app
    }
}
