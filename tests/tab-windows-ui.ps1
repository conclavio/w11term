# The Rust loopback fixture starts one SSH session, two real PowerShell children and one GUI.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State,
      [Parameter(Mandatory)][ValidateSet('Origin','Destination','Existing','AllTabs','Context','Search','PaneSearch','TextSearch','PaneMove','PaneWindow','WindowName','WindowSearch','ProfileWindow','DuplicateWindow','WorkspaceWindow','ManageWorkspace','ReplaceWorkspace','CopyWorkspace','RepairWorkspace','CliWindows','CliCommandReference','CliWorkspace','CliWorkspaceWindow','CliProfiles','CliSplit','CliMove','CliPaneView','CliLayout','CliResizeSplit','CliSaveWorkspace','CliMoveTab','CliTabOrder','CliTerminalNames','CliTabAppearance','CliRepairWorkspace')][string]$FirstClose)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/tab-context.ps1')
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class TabFixtureWindows {
    private delegate bool Visit(IntPtr hwnd, IntPtr unused);
    [DllImport("user32.dll")] private static extern bool EnumWindows(Visit visitor, IntPtr unused);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint owner);
    [DllImport("user32.dll")] private static extern IntPtr GetWindow(IntPtr hwnd, uint relationship);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr hwnd, StringBuilder value, int limit);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetClassName(IntPtr hwnd, StringBuilder value, int limit);
    [DllImport("kernel32.dll", SetLastError=true)] public static extern bool GetExitCodeProcess(IntPtr process, out uint exitCode);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern int GetWindowLongW(IntPtr hwnd, int index);
    [StructLayout(LayoutKind.Sequential)]
    private struct Rect { public int left, top, right, bottom; }
    [DllImport("user32.dll", SetLastError=true)] private static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    public static bool IsTopmost(IntPtr hwnd) { return (GetWindowLongW(hwnd, -20) & 0x8) != 0; }
    public static bool HasCaptionStyle(IntPtr hwnd) { return (GetWindowLongW(hwnd, -16) & 0x00c00000) == 0x00c00000; }
    public static string Bounds(IntPtr hwnd) {
        Rect rect;
        if (!GetWindowRect(hwnd, out rect)) throw new System.ComponentModel.Win32Exception();
        return String.Format("{0},{1},{2},{3}", rect.left, rect.top, rect.right, rect.bottom);
    }
    public static uint ProcessId(IntPtr hwnd) {
        uint pid;
        GetWindowThreadProcessId(hwnd, out pid);
        return pid;
    }
    public static string Describe(IntPtr hwnd) {
        var windowClass = new StringBuilder(256);
        GetClassName(hwnd, windowClass, windowClass.Capacity);
        return String.Format("HWND {0}, PID {1}, class '{2}', owner {3}",
            hwnd, ProcessId(hwnd), windowClass, GetWindow(hwnd, 4)); // GW_OWNER
    }
    public static string Title(IntPtr hwnd) {
        var title = new StringBuilder(512);
        GetWindowText(hwnd, title, title.Capacity);
        return title.ToString();
    }
    public static IntPtr[] OwnedBy(int expected) {
        var found = new List<IntPtr>();
        EnumWindows(delegate(IntPtr hwnd, IntPtr unused) {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            if (owner != expected || !IsWindowVisible(hwnd) || GetWindow(hwnd, 4) != IntPtr.Zero) return true;
            if (Title(hwnd).StartsWith("w11term", StringComparison.OrdinalIgnoreCase)) found.Add(hwnd);
            return true;
        }, IntPtr.Zero);
        return found.ToArray();
    }
}
"@
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
if ($FirstClose -in 'PaneSearch','Search') { $env:W11TERM_TEST_COPY_FILE = Join-Path $State 'pane-address.txt' }

function Find-Here([IntPtr]$Hwnd, [string]$Name, [System.Windows.Automation.ControlType]$Type) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($Hwnd)
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    if ($Type) {
        $byType = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $Type)
        $condition = [System.Windows.Automation.AndCondition]::new($condition, $byType)
    }
    return $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}

function Use-Window([IntPtr]$Hwnd) {
    if ([TabFixtureWindows]::OwnedBy($app.Id) -notcontains $Hwnd) { throw "Unexpected fixture HWND $Hwnd" }
    if (![FixtureMessages]::HasForegroundInput($Hwnd)) {
        $null = [TabFixtureWindows]::SetForegroundWindow($Hwnd)
        $until = [DateTime]::UtcNow.AddMilliseconds(400)
        while (![FixtureMessages]::HasForegroundInput($Hwnd) -and [DateTime]::UtcNow -lt $until) { Start-Sleep -Milliseconds 20 }
        if (![FixtureMessages]::HasForegroundInput($Hwnd)) {
            $focusable = Wait-Until 'focusable button in the fixture HWND' {
                $normal = Find-Here $Hwnd 'New tab'
                if ($normal) { $normal } else { Find-Here $Hwnd 'Exit focus mode' }
            }
            try { $focusable.SetFocus() } catch [System.Management.Automation.MethodInvocationException] {
                # The HWND restore below handles a declined UI Automation focus request.
            }
        }
        if (![FixtureMessages]::HasForegroundInput($Hwnd)) {
            # Windows can decline activation by a background automation process.
            # Request a real restore on the verified fixture window's own GUI thread.
            $null = [TabFixtureWindows]::ShowWindowAsync($Hwnd, 7) # SW_SHOWMINNOACTIVE
            $null = Wait-Until 'fixture HWND to minimize' { [TabFixtureWindows]::IsIconic($Hwnd) }
            $null = [TabFixtureWindows]::ShowWindowAsync($Hwnd, 9) # SW_RESTORE
            $null = Wait-Until 'fixture HWND to restore' { ![TabFixtureWindows]::IsIconic($Hwnd) }
        }
        $null = Wait-Until "foreground input for fixture HWND $Hwnd" {
            if ([FixtureMessages]::HasForegroundInput($Hwnd)) { return $true }
            if ([TabFixtureWindows]::OwnedBy($app.Id) -notcontains $Hwnd) { throw "Fixture HWND $Hwnd closed while activating" }
            $null = [TabFixtureWindows]::SetForegroundWindow($Hwnd)
            return [FixtureMessages]::HasForegroundInput($Hwnd)
        }
    }
}

function Run-WindowCommand([IntPtr]$Hwnd, [string]$Action) {
    Use-Window $Hwnd
    $window = $Hwnd
    # Use the native palette controls when the window's toolbar is visible.
    $launcher = Find-Here $Hwnd 'Command palette'
    if ($launcher -and $launcher.Current.IsEnabled -and !$launcher.Current.IsOffscreen) {
        Invoke-Button $launcher
    } elseif (Find-Here $Hwnd 'Exit focus mode') {
        Press-Key 0x76 # F7 in the fixture's keymap
    } else {
        $menuLabel = 'Command palette' + [char]0x2026 + '    F7'
        Invoke-Button (Get-NativeMenuAction 'Tab menu' $menuLabel)
    }
    $field = Wait-Until "focused command palette for '$Action' in the requested HWND" {
        $element = Find-Here $Hwnd 'Search commands'
        if ($element -and $element.Current.HasKeyboardFocus) { $element }
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Action)
    $null = Wait-Until "invoke palette command '$Action' in the requested HWND" {
        try {
            $item = Find-Here $Hwnd $Action ([System.Windows.Automation.ControlType]::Button)
            $invoke = $null
            if ($item -and $item.Current.IsEnabled -and
                $item.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$invoke)) {
                $invoke.Invoke()
                return $true
            }
        } catch {
            $cause = $_.Exception.GetBaseException()
            $retired = $cause -is [System.Windows.Automation.ElementNotAvailableException] -or
                       ($cause -is [Runtime.InteropServices.COMException] -and $cause.HResult -eq -2147467259)
            if (!$retired) { throw }
        }
    }
    $null = Wait-Until "command palette closes after '$Action'" {
        [TabFixtureWindows]::OwnedBy($app.Id) -notcontains $Hwnd -or
            !(Find-Here $Hwnd 'Search commands')
    }
}

function Open-TabSearch([IntPtr]$Hwnd, [string]$Query, [string]$Result) {
    Use-Window $Hwnd
    $window = $Hwnd
    Press-Key 0x7b # F12, fixture Find tab shortcut
    $field = Wait-Until 'focused tab search in the requested HWND' {
        $element = Find-Here $Hwnd 'Search tabs'
        if ($element -and $element.Current.HasKeyboardFocus) { $element }
    }
    $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    # The wanted row can also be present before filtering. Wait for an empty result
    # first so Enter can only act on a selection from the requested query.
    $value.SetValue('w11term fixture search with no matching tab')
    $null = Wait-Until 'tab search renders an empty result' { Find-Here $Hwnd 'No matching tabs' }
    $value.SetValue($Query)
    $null = Wait-Until "tab search result '$Result'" { Find-Here $Hwnd $Result }
}

function Open-WindowSearch([IntPtr]$Hwnd, [string]$Query, [string]$Result) {
    Use-Window $Hwnd
    $window = $Hwnd
    Press-Key 0x70 # F1, fixture Find window shortcut
    $field = Wait-PickerEditor 'Search windows' "F1 for '$Query'"
    $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $value.SetValue('w11term fixture search with no matching window')
    $null = Wait-Until 'window search renders an empty result' { Find-Here $Hwnd 'No matching windows' }
    $value.SetValue($Query)
    $null = Wait-Until "window search result '$Result'" { Find-Here $Hwnd $Result }
}

function Set-FixtureWindowName([IntPtr]$Hwnd, [string]$Name) {
    Run-WindowCommand $Hwnd ('Rename window' + [char]0x2026)
    $field = Wait-Until 'window name editor' { Find-Here $Hwnd 'Window name' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Name)
    Invoke-Button (Wait-Until 'enabled Save for window name' {
        $button = Find-Here $Hwnd 'Save'
        if ($button -and $button.Current.IsEnabled) { $button }
    })
}

function Open-CrossWindowPaneSearch([IntPtr]$Hwnd, [string]$Query, [string]$Match, [switch]$AfterDialog) {
    Use-Window $Hwnd
    $window = $Hwnd
    if ($AfterDialog) {
        $field = Open-PickerAfterDialog 'Find pane' 0x75
    } else {
        Press-Key 0x75 # F6, fixture Find pane shortcut
        $field = Wait-PickerEditor 'Find pane' "F6 for '$Query'"
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
    $null = Wait-Until "one pane matching '$Match'" {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "*$Match*"
    }
}

function Wait-RemotePreview([IntPtr]$Hwnd, [string]$Marker, [long]$WindowId) {
    $text = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Text)
    $null = Wait-Until "preview from Window $WindowId containing '$Marker'" {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($Hwnd)
        foreach ($node in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $text)) {
            $name = $node.Current.Name
            if ($name.StartsWith('Preview of ') -and $name.Contains("Window $WindowId") -and $name.Contains($Marker)) {
                return $true
            }
        }
    }
}

function Open-WindowTextSearch([IntPtr]$Hwnd, [int]$LocalPane, [int]$RemotePane, [long]$RemoteWindow, [int]$LocalHits = 1) {
    Use-Window $Hwnd
    $window = $Hwnd
    Press-Key 0x73 # F4, fixture Find in all panes shortcut
    $field = Wait-PickerEditor 'Find in all panes' 'the fixture text search shortcut'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('fleet needle')
    $null = Wait-Until 'local PowerShell text and hidden sibling SSH history in order' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and $rows[0] -like "Pane $LocalPane *$LocalHits match*local fleet needle*" -and
            $rows[1] -like "Pane $RemotePane *Window $RemoteWindow*1 match*old fleet needle*"
    }
}

function Wait-WindowTextMatch([int]$LocalPane, [int]$RemotePane, [string]$Expected) {
    $null = Wait-Until "the local search result to show '$Expected' and retain the sibling" {
        try {
            $rows = @(Get-PickerRows)
            $rows.Count -eq 2 -and $rows[0] -like "Pane $LocalPane *$Expected*" -and
                $rows[1] -like "Pane $RemotePane *old fleet needle*"
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Choose-WindowPanePlacement([IntPtr]$Hwnd, [long]$WindowId, [string]$Label) {
    Use-Window $Hwnd
    $window = $Hwnd
    Press-Key 0x72 # F3, fixture Move pane to existing tab shortcut
    $field = Wait-PickerEditor 'Find destination pane' 'the fixture pane move shortcut'
    $query = "Window $WindowId ^$($Label.Replace(' ', '\ '))" + '$'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $field.GetCurrentPattern($value).SetValue($query)
    $null = Wait-Until 'only the intended sibling pane matches' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "*$Label*Window $WindowId*"
    }
    Press-Key 0x70
    $null = Wait-Until 'destination syntax help keeps the exact sibling match' {
        $editor = Find-Here $Hwnd 'Find destination pane'
        (Find-Here $Hwnd 'Destination pane search syntax') -and $editor -and
            $editor.GetCurrentPattern($value).Current.Value -ceq $query -and @(Get-PickerRows).Count -eq 1
    }
    Press-Key 0x70
    $null = Wait-Until 'destination syntax help closes' { !(Find-Here $Hwnd 'Destination pane search syntax') }
    Press-Key 13
    $null = Wait-Until 'the native placement controls' { Find-Here $Hwnd 'Move right' }
}

function Type-In([IntPtr]$Hwnd, [string]$Text, [switch]$Return) {
    Use-Window $Hwnd
    $window = $Hwnd
    foreach ($c in $Text.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    if ($Return) { Press-Key 13 }
}

function Send-Line([int]$Pane, [string]$Text) {
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Text + [char]13))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$encoded)
}

function Expect-Text([int]$Pane, [string]$Value) {
    $null = Control @('wait-for-text','--pane',"$Pane",'--timeout','15',$Value)
}

function Expect-Focus([IntPtr]$Hwnd, [int]$Pane, [string]$Stage, [switch]$PrepareWindow,
                      [switch]$RecoverExternalFocus, [int]$StableMilliseconds = 0) {
    $stableFocus = [Diagnostics.Stopwatch]::new()
    try {
        $null = Wait-Until "$Stage (pane $Pane, HWND $Hwnd)" {
            # Read the fixture's selection before preparing the desktop for input.
            # No CLI process should start between activation and the foreground check.
            $active = @((Control @('list')).sessions | Where-Object active)
            $matchesPane = $active.Count -eq 1 -and $active[0].id -eq $Pane
            $foreground = [TabFixtureWindows]::GetForegroundWindow()
            $inputIsHere = [FixtureMessages]::HasForegroundInput($Hwnd)
            if (!$inputIsHere -and $PrepareWindow) {
                Use-Window $Hwnd
            } elseif ($RecoverExternalFocus -and $matchesPane -and $active[0].visible -and
                    !$inputIsHere -and
                    $foreground -ne [IntPtr]::Zero -and
                    [TabFixtureWindows]::ProcessId($foreground) -ne $app.Id -and
                    ![TabFixtureWindows]::IsIconic($Hwnd)) {
                Write-Host "$Stage is reclaiming fixture focus from $([TabFixtureWindows]::Describe($foreground))"
                Use-Window $Hwnd
            }
            if (!$matchesPane -or ![FixtureMessages]::HasForegroundInput($Hwnd)) {
                $stableFocus.Reset()
                return $false
            }
            $stableFocus.Start()
            $stableFocus.ElapsedMilliseconds -ge $StableMilliseconds
        }
    } catch {
        $failure = $_.Exception.Message
        $target = [TabFixtureWindows]::Describe($Hwnd)
        $foregroundHwnd = [TabFixtureWindows]::GetForegroundWindow()
        $foreground = [TabFixtureWindows]::Describe($foregroundHwnd)
        $foregroundRoot = [FixtureMessages]::WindowRoot($foregroundHwnd)
        $focused = [FixtureMessages]::ForegroundFocus()
        $focusRoot = [FixtureMessages]::WindowRoot($focused)
        $minimized = [TabFixtureWindows]::IsIconic($Hwnd)
        $panes = (Control @('list')).sessions | Select-Object id,label,window_id,tab_id,active,visible,cols,rows
        throw "$Stage expected pane $Pane in $target (minimized $minimized). Foreground $foreground (root $foregroundRoot). Keyboard HWND $focused (root $focusRoot). Panes: $($panes | ConvertTo-Json -Compress). Cause: $failure"
    }
}

function Shell-State([int]$Pane, [string]$Label, [IntPtr]$Hwnd = [IntPtr]::Zero, [switch]$Init) {
    $line = if ($Init) { '$global:WindowNonce=[guid]::NewGuid().ToString("N"); ' } else { '' }
    $line += "'$Label=' + " + '$PID + "/" + $global:WindowNonce'
    if ($Hwnd -eq [IntPtr]::Zero) { Send-Line $Pane $line } else { Type-In $Hwnd $line -Return }
    # The echoed source contains the label but cannot contain the evaluated marker.
    $pattern = "$Label=([0-9]+/[a-f0-9]{32})"
    try {
        $result = Control @('wait-for-text','--pane',"$Pane",'--timeout','15','--regex',$pattern)
    } catch {
        $view = Control @('get-text','--pane',"$Pane")
        throw "$_ Pane $Pane is $($view.cols) columns wide. Visible terminal text: $($view.text)"
    }
    return [regex]::Match($result.text, $pattern).Groups[1].Value
}

function Close-FixtureWindow([IntPtr]$Hwnd) {
    if ([TabFixtureWindows]::OwnedBy($app.Id) -notcontains $Hwnd) { throw "Refusing unowned HWND $Hwnd" }
    if (![FixtureMessages]::PostMessage($Hwnd, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)) {
        throw "WM_CLOSE failed for fixture HWND $Hwnd"
    }
}

function Expect-Group([int]$Count, [long]$OldWindow) {
    return Wait-Until 'both panes and their titled 3:5 split to appear in another window' {
        $all = @((Control @('list')).sessions)
        $remote = $all | Where-Object id -eq $ssh.id
        $local = $all | Where-Object id -eq $moved.id
        if ($all.Count -eq $Count -and $local -and $remote -and $remote.window_id -and
            $remote.window_id -ne $OldWindow -and $remote.window_id -eq $local.window_id -and
            $remote.tab_id -eq $ssh.tab_id -and $local.tab_id -eq $ssh.tab_id -and
            $remote.visible -and $local.visible -and $remote.connection_generation -eq $ssh.connection_generation -and
            $remote.tab_title -eq 'Cockpit tools' -and $local.tab_title -eq $remote.tab_title -and
            $remote.cols -gt 4 -and $local.cols -gt 4) {
            # Cell counts no longer reflect divider proportions when the fonts differ.
            $left = (Control @('inspect','--pane',"$($remote.id)")).pixel_width
            $right = (Control @('inspect','--pane',"$($local.id)")).pixel_width
            if ($left -gt 0 -and $right -gt 0 -and [Math]::Abs($left / ($left + $right) - 0.375) -le 0.04) {
                return $remote.window_id
            }
        }
    }
}

function Wait-DetachedWindow([IntPtr]$Source) {
    Wait-Until 'a second native window in the same process' {
        $handles = [TabFixtureWindows]::OwnedBy($app.Id)
        if ($handles.Count -eq 2 -and $handles -contains $Source) {
            $handles | Where-Object { $_ -ne $Source }
        }
    }
}

function Test-PaneInNewWindow {
    Use-Window $origin
    $window = $origin
    Press-Key 0x77 # F8 focuses the PowerShell half of the split.
    Expect-Focus $origin $moved.id 'Right PowerShell pane before detaching' -PrepareWindow
    Run-WindowCommand $origin 'Move pane to new window    F2'
    $child = Wait-DetachedWindow $origin
    Expect-Focus $child $moved.id 'The detached PowerShell pane receives focus'
    $null = Wait-Until 'only the chosen pane is in the new window' {
        $all = @((Control @('list')).sessions)
        $local = $all | Where-Object id -eq $moved.id
        $remote = $all | Where-Object id -eq $ssh.id
        $all.Count -eq 3 -and $local.window_id -ne $ssh.window_id -and $local.tab_id -ne $ssh.tab_id -and
            $remote.window_id -eq $ssh.window_id -and $remote.tab_id -eq $ssh.tab_id -and
            $remote.tab_title -ceq 'Cockpit tools' -and $remote.connection_generation -eq $ssh.connection_generation
    }
    if ((Shell-State $moved.id 'NW' $child) -ne $localIdentity) { throw 'Detaching restarted the PowerShell process' }
    Use-Window $origin
    Expect-Focus $origin $ssh.id 'The SSH sibling stays in its original tab'
    Type-In $origin 'ssh-stays/'
    Expect-Text $ssh.id 'ssh-stays/'

    Choose-WindowPanePlacement $child $ssh.window_id 'window-ssh'
    $window = $child
    Press-Key 39
    $null = Wait-Until 'the empty child closes after joining the original split' {
        [TabFixtureWindows]::OwnedBy($app.Id) -notcontains $child
    }
    Expect-Focus $origin $moved.id 'PowerShell returns to the original tab'
    $window = $origin
    Press-Key 0x78 # F9 focuses the SSH pane again.
    Expect-Focus $origin $ssh.id 'Left SSH pane before detaching' -PrepareWindow
    Press-Key 0x71 # F2 runs the action directly.
    $child = Wait-DetachedWindow $origin
    Expect-Focus $child $ssh.id 'The remapped action detaches the active SSH pane'
    $null = Wait-Until 'the SSH pane keeps its original channel while the two shells stay behind' {
        $all = @((Control @('list')).sessions)
        $remote = $all | Where-Object id -eq $ssh.id
        $all.Count -eq 3 -and $remote.window_id -ne $ssh.window_id -and
            $remote.connection_generation -eq $ssh.connection_generation -and
            @($all | Where-Object { $_.id -in $moved.id,$anchor.id -and $_.window_id -eq $ssh.window_id }).Count -eq 2
    }
    Expect-Text $ssh.id 'ssh-stays/'
    Type-In $child 'ssh-moved/'
    Expect-Text $ssh.id 'ssh-moved/'
    Close-FixtureWindow $child
    $null = Wait-Until 'closing the SSH window leaves both original PowerShell sessions' {
        $all = @((Control @('list')).sessions)
        $all.Count -eq 2 -and $moved.id -in $all.id -and $anchor.id -in $all.id
    }
    if ((Shell-State $moved.id 'RJ') -ne $localIdentity -or (Shell-State $anchor.id 'AN') -ne $anchorIdentity) {
        throw 'The original local shell identities changed'
    }
}

function Open-ProfileWindowPicker([IntPtr]$Source, [switch]$FromPalette) {
    $action = 'Open profile in new window' + [char]0x2026
    $window = $Source
    if ($FromPalette) {
        Run-WindowCommand $Source $action
    } else {
        Use-Window $Source
        $button = [System.Windows.Automation.ControlType]::Button
        $menu = [System.Windows.Automation.ControlType]::MenuItem
        $attempt = @{ count = 0; clock = [Diagnostics.Stopwatch]::new() }
        $null = Wait-Until "open '$action' from the New tab menu on HWND $Source" {
            try {
                $item = if ($attempt.count) { Find-Element $action $menu -Visible }
                if ($item) {
                    if (!$item.Current.IsEnabled) { return }
                    Invoke-Button $item
                    return $true
                }
                # WinUI can retire the flyout during activation or picker dismissal.
                # Retry the trigger once, never the profile or window creation.
                if ($attempt.count -ge 2 -or ($attempt.count -and $attempt.clock.ElapsedMilliseconds -lt 1000)) { return }
                $trigger = Find-Here $Source 'New tab' $button
                if (!$trigger -or !$trigger.Current.IsEnabled -or $trigger.Current.IsOffscreen) { return }
                Invoke-Button $trigger
                $attempt.count++
                $attempt.clock.Restart()
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
            }
        }
    }
    Wait-PickerEditor 'Search profiles for a new window' 'the new-window profile picker'
}

function Test-ProfileInNewWindow {
    $field = Open-ProfileWindowPicker $origin
    $window = $origin
    Press-Key 27
    $null = Wait-Until 'Escape dismisses the new-window profile picker' {
        !(Find-Here $origin 'Search profiles for a new window')
    }
    Expect-Focus $origin $ssh.id 'Escape keeps the original SSH pane'
    if ([TabFixtureWindows]::OwnedBy($app.Id).Count -ne 1) { throw 'Escape opened a window' }

    $field = Open-ProfileWindowPicker $origin
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $field.GetCurrentPattern($value).SetValue('powershell local')
    $null = Wait-Until 'the PowerShell profile appears in the new window picker' {
        Find-Here $origin ('Destination PowerShell ' + [char]0x00b7 + ' Local')
    }
    Press-Key 13
    $localWindow = Wait-DetachedWindow $origin
    $local = Wait-Until 'the new PowerShell pane is on the original control pipe' {
        (Control @('list')).sessions | Where-Object {
            $_.label -eq 'Destination PowerShell' -and $_.window_id -ne $ssh.window_id
        }
    }
    Expect-Focus $localWindow $local.id 'The PowerShell profile opens in the new window'
    Expect-Text $local.id 'PS '
    $null = Wait-Until 'the new window restores the saved PowerShell cell grid' {
        $grid = Control @('inspect','--pane',"$($local.id)")
        $grid.cols -eq 96 -and $grid.rows -eq 28
    }
    $localProof = Shell-State $local.id 'freshLocal' -Init
    if ($localProof -in $localIdentity,$anchorIdentity) { throw 'A source PowerShell process was reused' }

    $field = Open-ProfileWindowPicker $origin -FromPalette
    $target = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'window-ssh'
    $field.GetCurrentPattern($value).SetValue("$($target.port) $($target.user)")
    $null = Wait-Until 'the SSH profile matches its address' {
        Find-Here $origin ("window-ssh " + [char]0x00b7 + " $($target.user)@$($target.host):$($target.port)")
    }
    Press-Key 13
    $remoteWindow = Wait-Until 'a third native window in the same process' {
        $handles = [TabFixtureWindows]::OwnedBy($app.Id)
        if ($handles.Count -eq 3 -and $handles -contains $origin -and $handles -contains $localWindow) {
            $handles | Where-Object { $_ -notin @($origin,$localWindow) }
        }
    }
    $remote = Wait-Until 'the new SSH pane has its own window and its login is ready' {
        (Control @('list')).sessions | Where-Object {
            $_.label -eq 'window-ssh' -and $_.id -ne $ssh.id -and
                $_.window_id -notin @($ssh.window_id,$local.window_id) -and $_.connection_generation -gt 0
        }
    }
    Expect-Focus $remoteWindow $remote.id 'The SSH profile opens in the third window'
    Expect-Text $remote.id 'ready'
    Type-In $remoteWindow 'fresh-window/'
    Expect-Text $remote.id 'fresh-window/'
    if ((Control @('get-text','--pane',"$($ssh.id)")).text.Contains('fresh-window/')) {
        throw 'New-window input reached the original SSH channel'
    }

    # The profile finder can switch to a particular existing login, even
    # though this picker normally launches an additional window.
    $field = Open-ProfileWindowPicker $origin
    $window = $origin
    $field.GetCurrentPattern($value).SetValue('is:multiple type:local destination')
    $null = Wait-Until 'one existing PowerShell pane does not count as multiple' {
        Find-Here $origin 'No matching profiles'
    }
    $extra = Control @('open','--window',"$($local.window_id)",'--profile','Destination PowerShell')
    $null = Wait-Until 'a second PowerShell in another window adds a match without typing' {
        Find-Here $origin 'Find 2 open panes for Destination PowerShell'
    }
    $null = Control @('close-pane','--pane',"$($extra.pane)")
    $null = Wait-Until 'closing the sibling removes the match without clearing the filter' {
        (Find-Here $origin 'No matching profiles') -and
            $field.GetCurrentPattern($value).Current.Value -ceq 'is:multiple type:local destination'
    }
    Expect-Focus $origin $ssh.id 'Changes to other windows keep the profile picker active'
    $field.GetCurrentPattern($value).SetValue('is:multiple window-ssh')
    $null = Wait-Until 'the profile count includes the sibling login' {
        Find-Here $origin 'Find 2 open panes for window-ssh'
    }
    Press-Key 0x73
    $paneField = Wait-PickerEditor 'Find pane' 'existing SSH windows for this exact profile'
    $paneField.GetCurrentPattern($value).SetValue("Window $($remote.window_id)")
    $null = Wait-Until 'only the new SSH login matches the window filter' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "*window-ssh*Window $($remote.window_id)*"
    }
    Expect-Focus $origin $ssh.id 'Previewing another login keeps the source in front'
    Press-Key 13
    Expect-Focus $remoteWindow $remote.id 'Enter activates the selected existing SSH window'
    if ([TabFixtureWindows]::OwnedBy($app.Id).Count -ne 3) { throw 'Pane search launched a fourth window' }
    Expect-Text $remote.id 'fresh-window/'

    Use-Window $origin
    Expect-Focus $origin $ssh.id 'Each new-window launch keeps the source selection'
    Send-Line $local.id 'Write-Output ("fresh-" + "window/")'
    Expect-Text $local.id 'fresh-window/'
    Press-Key 0x73
    $field = Wait-PickerEditor 'Find in all panes' 'search outside the source SSH login'
    $field.GetCurrentPattern($value).SetValue('fresh-window/')
    $null = Wait-Until 'both the sibling PowerShell and SSH windows match' {
        @(Get-PickerRows).Count -eq 2
    }
    Select-NativeComboItem 'Pane search scope' 'This profile' -Close
    $null = Wait-Until 'profile search isolates the other independent SSH login' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "Pane $($remote.id) *fresh-window/*"
    }
    Press-Key 13
    Expect-Focus $remoteWindow $remote.id 'Open the exact cross-window profile match'
    $window = $remoteWindow
    $null = Wait-PickerEditor 'Find in scrollback' 'destination search after a profile match'
    Press-Key 27
    $null = Wait-Until 'close the destination search' { !(Find-Here $remoteWindow 'Find in scrollback') }
    Use-Window $origin
    $window = $origin
    Report-TabFolder $ssh.id 'file:///srv/Build%20Logs' 'origin-folder/'
    Report-TabFolder $remote.id 'file://127.0.0.1/srv/Build%20Logs/' 'peer-folder/'
    Open-CrossWindowPaneSearch $origin "cwd:here Window $($remote.window_id)" "Window $($remote.window_id)"
    Press-Key 27
    $null = Wait-Until 'dismiss the cross-window folder picker' { !(Find-Here $origin 'Find pane') }
    Press-Key 0x73
    $field = Wait-PickerEditor 'Find in all panes' 'search the same folder across windows'
    $field.GetCurrentPattern($value).SetValue('fresh-window/')
    $null = Wait-Until 'the text is in both sibling windows before filtering' { @(Get-PickerRows).Count -eq 2 }
    Select-NativeComboItem 'Pane search scope' 'This folder' -Close
    $null = Wait-Until 'only SSH has the same folder as the original window' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "Pane $($remote.id) *fresh-window/*"
    }
    Press-Key 13
    Expect-Focus $remoteWindow $remote.id 'open the same-folder match in its original window'
    $window = $remoteWindow
    $null = Wait-PickerEditor 'Find in scrollback' 'destination search after a folder match'
    Press-Key 27
    $null = Wait-Until 'close the folder match' { !(Find-Here $remoteWindow 'Find in scrollback') }
    Use-Window $origin
    $window = $origin
    $original = (Control @('list')).sessions | Where-Object id -eq $ssh.id
    if ($original.tab_id -ne $ssh.tab_id -or $original.window_id -ne $ssh.window_id -or
        $original.connection_generation -ne $ssh.connection_generation -or
        (Shell-State $moved.id 'originalLocal') -ne $localIdentity) {
        throw 'A launch changed the original layout or a source process'
    }

    $window = $origin
    # Establish the input precondition after the CLI and shell identity probes.
    # Never reactivate a window between the toggle and the focus assertion.
    Use-Window $origin
    $bounds = [TabFixtureWindows]::Bounds($origin)
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'Always on top: Off    F13' -Submenu 'Window')
    $null = Wait-Until 'the source window is topmost' { [TabFixtureWindows]::IsTopmost($origin) }
    $localTop = [TabFixtureWindows]::IsTopmost($localWindow)
    $remoteTop = [TabFixtureWindows]::IsTopmost($remoteWindow)
    if ($localTop -or $remoteTop) {
        throw "Always on top changed a sibling. PowerShell topmost=$localTop, SSH topmost=$remoteTop"
    }
    $actualBounds = [TabFixtureWindows]::Bounds($origin)
    if ($actualBounds -cne $bounds) {
        throw "Always on top changed the source bounds from $bounds to $actualBounds"
    }
    # A WinUI menu can briefly own the foreground HWND. Check the actual
    # input root before starting another CLI process, as in Expect-Focus.
    try {
        $null = Wait-Until 'input stays in the source after Always on top' {
            [FixtureMessages]::HasForegroundInput($origin)
        }
    } catch {
        $foreground = [TabFixtureWindows]::GetForegroundWindow()
        $focused = [FixtureMessages]::ForegroundFocus()
        $focusRoot = [FixtureMessages]::WindowRoot($focused)
        throw "$_ Expected $origin. Foreground $([TabFixtureWindows]::Describe($foreground)). Keyboard HWND $focused (root $focusRoot)."
    }
    $null = Wait-Until 'only the source window publishes Always on top' {
        $topmost = @((Control @('list-windows')).windows | Where-Object always_on_top)
        $topmost.Count -eq 1 -and $topmost[0].window_id -eq $ssh.window_id
    }
    Press-Key 0x7a # F11
    $null = Wait-Until 'the source enters borderless fullscreen' { ![TabFixtureWindows]::HasCaptionStyle($origin) }
    if (![TabFixtureWindows]::IsTopmost($origin)) { throw 'Fullscreen cleared Always on top' }
    Press-Key 0x7a
    $null = Wait-Until 'the source leaves borderless fullscreen' { [TabFixtureWindows]::HasCaptionStyle($origin) }
    if (![TabFixtureWindows]::IsTopmost($origin)) { throw 'Leaving fullscreen cleared Always on top' }
    Run-WindowCommand $origin 'Always on top: On    F13'
    $null = Wait-Until 'the palette clears the source topmost state' { ![TabFixtureWindows]::IsTopmost($origin) }

    Test-WindowFocusMode $localWindow

    Run-WindowCommand $localWindow 'Settings'
    $null = Wait-Until 'PowerShell window opens Settings' { Find-Here $localWindow 'Search settings' }
    $window = $localWindow
    Press-Key 0x7c # F13
    $null = Wait-Until 'the configured shortcut works in Settings' { [TabFixtureWindows]::IsTopmost($localWindow) }
    if ([TabFixtureWindows]::IsTopmost($origin) -or [TabFixtureWindows]::IsTopmost($remoteWindow)) {
        throw 'Applying the shortcut changed a different window'
    }
    Press-Key 0x7c
    $null = Wait-Until 'the shortcut also clears topmost' { ![TabFixtureWindows]::IsTopmost($localWindow) }

    Type-In $origin 'source-window/'
    Expect-Text $ssh.id 'source-window/'
    $window = $localWindow
    Run-WindowCommand $localWindow ('Quick connect' + [char]0x2026)
    $endpoint = "$($target.user)@$($target.host):$($target.port)"
    $field = Wait-PickerEditor 'SSH destination' 'Quick Connect from the PowerShell window'
    $field.GetCurrentPattern($value).SetValue($endpoint)
    $null = Wait-Until 'Quick Connect counts both SSH windows' {
        Find-Here $localWindow "Find 2 open panes for $endpoint"
    }
    Close-FixtureWindow $origin
    $null = Wait-Until 'both new windows outlive their source' {
        $panes = @((Control @('list')).sessions)
        $panes.Count -eq 2 -and $remote.id -in $panes.id -and $local.id -in $panes.id
    }
    if ((Shell-State $local.id 'stillLocal') -ne $localProof) { throw 'The new PowerShell process restarted' }
    Invoke-Button (Wait-Until 'Quick Connect removes the closed source from its count' {
        Find-Here $localWindow "Find 1 open pane for $endpoint"
    })
    $null = Wait-PickerEditor 'Find pane' 'the remaining SSH address match'
    $null = Wait-Until 'the surviving pane is the only Quick Connect result' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "*window-ssh*Window $($remote.window_id)*"
    }
    Press-Key 13
    Expect-Focus $remoteWindow $remote.id 'Quick Connect switches to the original remote pane'
    $remaining = @((Control @('list')).sessions)
    if ($remaining.Count -ne 2 -or
        ($remaining | Where-Object id -eq $remote.id).connection_generation -ne $remote.connection_generation) {
        throw 'Browsing Quick Connect matches started a new SSH login'
    }
    Expect-Text $remote.id 'fresh-window/'
    # Switching to the SSH match leaves the populated Quick Connect form
    # open in the PowerShell window. Only that window should ask to discard it.
    $window = $localWindow
    Close-FixtureWindow $localWindow
    $button = [System.Windows.Automation.ControlType]::Button
    Invoke-Button (Wait-Until 'the PowerShell window protects its Quick Connect form' {
        $discard = Find-Element 'Discard and close' $button -Visible
        if ($discard -and $discard.Current.IsEnabled -and
            (Find-Element 'Closing this window will discard 1 Quick Connect form, including any in pinned tabs.' -Visible)) {
            $discard
        }
    })
    $null = Wait-Until 'only the selected SSH window survives discarding the form' {
        $handles = [TabFixtureWindows]::OwnedBy($app.Id)
        $handles.Count -eq 1 -and $handles[0] -eq $remoteWindow
    }
    Expect-Text $remote.id 'fresh-window/'
    Close-FixtureWindow $remoteWindow
}

function Test-WindowFocusMode([IntPtr]$Sibling) {
    $window = $origin
    $bounds = [TabFixtureWindows]::Bounds($origin)
    $terminal = 'Terminal ' + [char]0xb7 + ' window-ssh'
    $document = [System.Windows.Automation.ControlType]::Document
    $normalArea = (Wait-Until 'the source terminal document' { Find-Here $origin $terminal $document }).Current.BoundingRectangle
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'Enter focus mode    F14' -Submenu 'Window')
    $null = Wait-Until 'focus mode hides the source tab strip and toolbar' {
        (Find-Here $origin 'Exit focus mode') -and !(Find-Here $origin 'Tab menu') -and
            !(Find-Here $origin 'Cockpit tools' ([System.Windows.Automation.ControlType]::TabItem))
    }
    try {
        $null = Wait-Until 'the compact title bar gives the pane more height' {
            $pane = Find-Here $origin $terminal $document
            $pane -and $pane.Current.BoundingRectangle.Height -gt $normalArea.Height
        }
    } catch {
        $pane = Find-Here $origin $terminal $document
        throw "$_ Normal height $($normalArea.Height), focused height $($pane.Current.BoundingRectangle.Height)."
    }
    if ([TabFixtureWindows]::Bounds($origin) -cne $bounds -or ![TabFixtureWindows]::HasCaptionStyle($origin) -or
        !(Find-Here $Sibling 'Tab menu') -or [TabFixtureWindows]::GetForegroundWindow() -ne $origin) {
        throw 'Focus mode changed the window geometry, removed its caption, or changed another window'
    }
    if ([TabFixtureWindows]::OwnedBy($app.Id) -notcontains $origin) {
        throw "Focus mode changed the native window identity. Title '$([TabFixtureWindows]::Title($origin))'."
    }
    Expect-Focus $origin $ssh.id 'Entering focus mode keeps the active SSH pane'
    $dot = " $([char]0xb7) "
    $compactResult = "Window $($ssh.window_id)    Focus mode$($dot)Cockpit tools$($dot)Current"
    Open-WindowSearch $origin '^focus\ mode$ !always' $compactResult
    Press-Key 27
    $null = Wait-Until 'Escape returns to the compact terminal' { !(Find-Here $origin 'Search windows') }
    Expect-Focus $origin $ssh.id 'Searching by window settings preserves the SSH selection'
    Open-TabSearch $origin 'source powershell' 'Source PowerShell    Tab 2'
    Press-Key 13
    Expect-Focus $origin $anchor.id 'Find tab works with the tab strip hidden'
    Open-TabSearch $origin 'cockpit tools' 'Cockpit tools    Tab 1'
    Press-Key 13
    Expect-Focus $origin $ssh.id 'Find tab restores the remembered pane in focus mode'
    Run-WindowCommand $origin 'Exit focus mode    F14'
    $null = Wait-Until 'the palette restores the real tab strip' { Find-Here $origin 'Tab menu' }
    Expect-Focus $origin $ssh.id 'Restoring the tab strip keeps the selected pane'

    Press-Key 0x7d # F14, fixture focus mode binding
    $null = Wait-Until 'the remapped key enters focus mode' { Find-Here $origin 'Exit focus mode' }
    Press-Key 0x7a # F11
    $null = Wait-Until 'fullscreen can be combined with focus mode' {
        ![TabFixtureWindows]::HasCaptionStyle($origin) -and (Find-Here $origin 'Exit focus mode')
    }
    Press-Key 0x7d
    $null = Wait-Until 'leaving focus mode retains fullscreen' {
        ![TabFixtureWindows]::HasCaptionStyle($origin) -and (Find-Here $origin 'Tab menu')
    }
    Press-Key 0x7d
    $null = Wait-Until 'entering focus mode retains fullscreen' {
        ![TabFixtureWindows]::HasCaptionStyle($origin) -and (Find-Here $origin 'Exit focus mode')
    }
    Press-Key 0x7a
    $null = Wait-Until 'leaving fullscreen retains focus mode' {
        [TabFixtureWindows]::HasCaptionStyle($origin) -and (Find-Here $origin 'Exit focus mode')
    }
    Invoke-Button (Find-Here $origin 'Exit focus mode' ([System.Windows.Automation.ControlType]::Button))
    $null = Wait-Until 'the title bar exit restores the normal chrome and bounds' {
        (Find-Here $origin 'Tab menu') -and [TabFixtureWindows]::Bounds($origin) -ceq $bounds
    }
    Expect-Focus $origin $ssh.id 'Leaving both presentation modes keeps the same SSH pane'
}

function Test-WorkspaceInNewWindow {
    Run-WindowCommand $origin ('Workspaces' + [char]0x2026)
    Invoke-Button (Wait-Until 'the broken workspace offers a new window' {
        Find-Here $origin 'Open workspace broken-copy in new window'
    })
    $null = Wait-Until 'workspace preflight shows the missing profile in the original window' {
        Find-Here $origin 'Unknown workspace profile missing-window-profile'
    }
    if ([TabFixtureWindows]::OwnedBy($app.Id).Count -ne 1 -or @((Control @('list')).sessions).Count -ne 3) {
        throw 'An invalid workspace created a window or started a pane'
    }
    if (!(Find-Here $origin 'Open workspace two-windows in new tabs')) {
        throw 'The existing append action is missing'
    }

    Open-FixtureWorkspaceWindow $origin 'two-windows'
    $child = Wait-DetachedWindow $origin
    $copy = @(Wait-Until 'all three fresh panes and their two tabs are registered' {
        $panes = @((Control @('list')).sessions)
        $new = @($panes | Where-Object window_id -ne $ssh.window_id)
        if ($panes.Count -eq 6 -and $new.Count -eq 3 -and
            @($new.window_id | Sort-Object -Unique).Count -eq 1 -and
            @($new.tab_id | Sort-Object -Unique).Count -eq 2 -and
            !($new | Where-Object { $_.tab_id -in @($ssh.tab_id,$anchor.tab_id) })) { $new }
    })
    $copyAnchor = $copy | Where-Object label -eq 'Source PowerShell'
    $copyShell = $copy | Where-Object label -eq 'Moved PowerShell'
    $copySsh = $copy | Where-Object label -eq 'window-ssh'
    if (!$copyAnchor -or !$copyShell -or !$copySsh -or $copyShell.tab_id -ne $copySsh.tab_id -or
        $copySsh.tab_title -cne 'Cockpit tools') { throw 'The workspace copy lost its saved split or title' }
    Expect-Focus $child $copyAnchor.id 'The new window restores the saved active tab'
    Expect-Text $copyAnchor.id 'PS '
    if ((Shell-State $copyAnchor.id 'workspaceCopy' -Init) -eq $anchorIdentity) {
        throw 'The copied workspace reused the original PowerShell process'
    }
    $discovery = Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json
    $claims = @($discovery.workspace_windows | Where-Object window_id -in @($ssh.window_id,$copySsh.window_id))
    if ($claims.Count -ne 2 -or @($claims.workspace | Select-Object -Unique).Count -ne 1 -or
        !$claims[0].workspace) { throw 'The copy did not register the same workspace key' }

    Run-WindowCommand $child ('Workspaces' + [char]0x2026)
    Invoke-Button (Wait-Until 'the copy can select its own workspace' {
        Find-Here $child 'Switch to workspace two-windows'
    })
    Expect-Focus $child $copyAnchor.id 'Switch workspace from a registered copy stays in that window'
    $childSplit = Wait-Until 'the restored split header' { Find-Here $child 'Cockpit tools' }
    $childSplit.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Expect-Focus $child $copySsh.id 'The copy also restores the focused SSH split'
    Expect-Text $copySsh.id 'ready'
    $null = Wait-Until 'the copied split restores the saved asymmetric divider' {
        $panes = (Control @('list')).sessions
        $left = $panes | Where-Object id -eq $copySsh.id
        $right = $panes | Where-Object id -eq $copyShell.id
        $left.visible -and $right.visible -and $right.cols -gt $left.cols -and
            [Math]::Abs($left.cols / ($left.cols + $right.cols) - 0.375) -lt 0.04
    }
    Type-In $child 'workspace-copy/'
    Expect-Text $copySsh.id 'workspace-copy/'
    if ((Control @('get-text','--pane',"$($ssh.id)")).text.Contains('workspace-copy/')) {
        throw 'The copied workspace sent input to the original SSH channel'
    }

    Close-FixtureWindow $child
    $null = Wait-Until 'the original panes outlive the copied workspace' {
        @((Control @('list')).sessions).Count -eq 3
    }
    Use-Window $origin
    $sourceSplit = Wait-Until 'the original split header' { Find-Here $origin 'Cockpit tools' }
    $sourceSplit.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Expect-Focus $origin $ssh.id 'The original workspace remains usable'
    Type-In $origin 'original-workspace/'
    Expect-Text $ssh.id 'original-workspace/'
}

function Test-ManageWorkspace {
    Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
    $window = $origin
    $workspaceCommand = 'Workspaces' + [char]0x2026
    $managedName = 'Cockpit desk'
    $catalog = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $originalClaim = Wait-Until 'the legacy workspace registers its original window' {
        (Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json).workspace_windows |
            Where-Object { $_.window_id -eq $ssh.window_id -and $_.workspace }
    }

    $null = Control @('open','--profile','Destination PowerShell','--new-window')
    $manager = Wait-DetachedWindow $origin
    Run-WindowCommand $manager $workspaceCommand
    Invoke-Button (Wait-Until 'manage the existing saved layout' {
        Find-Here $manager 'Manage workspace two-windows'
    })

    $window = $manager
    Invoke-WorkspaceButton $manager 'Pin workspace'
    $null = Wait-Until 'the workspace is pinned' {
        (Find-Here $manager 'Pinned workspace two-windows') -and (Find-Here $manager 'Unpin workspace')
    }
    $shortcut = Join-Path $State 'Cockpit shortcut.lnk'
    Invoke-WorkspaceButton $manager ('Save Windows shortcut' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save Windows shortcut'
    $null = Wait-Until 'enter a workspace shortcut path' {
        [FixtureDialog]::SetFilename($dialog, $shortcut, 'w11term - two-windows.lnk') -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $shortcut)
    }
    $null = Wait-Until 'confirm the workspace shortcut' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the Windows shortcut is saved' {
        $prefix = 'Saved Windows shortcut to '
        foreach ($label in Get-NativeTextLabels) {
            if ($label.StartsWith($prefix, [StringComparison]::Ordinal) -and
                [IO.File]::Exists($shortcut) -and
                [FixtureDialog]::SameFile($shortcut, $label.Substring($prefix.Length))) { return $true }
        }
    }

    $portable = Join-Path $State 'portable workspace.json'
    $export = 'Export workspace' + [char]0x2026
    Invoke-WorkspaceButton $manager $export
    $dialog = Wait-OwnedDialog 'Export workspace'
    $null = Wait-Until 'enter a workspace export path' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $portable, 'workspace.json') -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $portable)
    }
    $null = Wait-Until 'confirm the workspace export' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the recipe is exported' {
        $prefix = 'Exported workspace to '
        foreach ($label in Get-NativeTextLabels) {
            if ($label.StartsWith($prefix, [StringComparison]::Ordinal) -and
                [IO.File]::Exists($portable) -and
                [FixtureDialog]::SameFile($portable, $label.Substring($prefix.Length))) { return $true }
        }
    }
    $document = [IO.File]::ReadAllText($portable) | ConvertFrom-Json
    if ($document.format -cne 'w11term-workspace' -or $document.name -cne 'two-windows' -or
        $document.layout.tabs[0].layout.ratio -ne 0.375 -or $document.layout.tabs[0].focused -ne 1) {
        throw 'The exported file does not describe the selected workspace'
    }
    $document.layout.tabs[0].layout.first.source.value = 'origin cockpit'
    $portableText = $document | ConvertTo-Json -Depth 40
    [IO.File]::WriteAllText($portable, $portableText)

    Invoke-WorkspaceButton $manager 'Back'
    Invoke-WorkspaceButton $manager ('Import workspace' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Import workspace'
    $null = Wait-Until 'enter the workspace to import' {
        [FixtureDialog]::SetFilename($dialog, $portable, '') -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $portable)
    }
    $null = Wait-Until 'select the workspace recipe' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'review shows the workspace before saving' {
        (Find-Here $manager 'Review imported workspace') -and
            (Find-Here $manager ('2 tabs ' + [char]0xb7 + ' 3 panes')) -and
            (Find-Here $manager 'Imported workspace name') -and
            (Find-Here $manager 'Imported SSH profile origin cockpit')
    }
    Invoke-WorkspaceButton $manager 'Save imported workspace'
    $collision = 'Workspace two-windows already exists. Review it before replacing it.'
    $null = Wait-Until 'the imported recipe cannot replace an existing name' { Find-Here $manager $collision }
    $field = Find-Here $manager 'Imported workspace name'
    $field.GetCurrentPattern($value).SetValue('Portable cockpit')
    $null = Wait-Until 'the reviewed name is updated' { !(Find-Here $manager $collision) }
    $profileText = [IO.File]::ReadAllText($profiles)
    $profileDocument = $profileText | ConvertFrom-Json
    $target = $profileDocument.profiles.'window-ssh'
    $targetHost = if ($target.host.Contains(':') -and !$target.host.StartsWith('[')) { "[$($target.host)]" } else { $target.host }
    $label = "window-ssh $([char]0xb7) $($target.user)@$($targetHost):$($target.port)"
    Select-NativeComboItem 'Imported SSH profile origin cockpit' $label
    $null = Wait-Until 'the preview shows the replacement profile' {
        Get-NativeTextLabels | Where-Object { $_.Contains('SSH profile window-ssh') }
    }
    try {
        $target.user = 'changed-import-user'
        [IO.File]::WriteAllText($profiles, ($profileDocument | ConvertTo-Json -Depth 40))
        Invoke-WorkspaceButton $manager 'Save imported workspace'
        $null = Wait-Until 'the changed SSH profile requires another review' {
            Find-Here $manager 'SSH profile window-ssh changed. Refresh SSH profiles and review the selection before saving.'
        }
        if (([IO.File]::ReadAllText($catalog) | ConvertFrom-Json).workspaces.'Portable cockpit') {
            throw 'A workspace was saved using a stale SSH profile selection'
        }
        Invoke-WorkspaceButton $manager 'Refresh SSH profiles'
        $null = Wait-Until 'refresh removes the stale selection' {
            Find-Here $manager ("origin cockpit $([char]0xb7) 1 pane $([char]0xb7) Missing profile")
        }
    } finally {
        [IO.File]::WriteAllText($profiles, $profileText)
    }
    Invoke-WorkspaceButton $manager 'Refresh SSH profiles'
    Select-NativeComboItem 'Imported SSH profile origin cockpit' $label
    $null = Wait-Until 'the replacement is selected in the refreshed preview' {
        Get-NativeTextLabels | Where-Object { $_.Contains('SSH profile window-ssh') }
    }
    Invoke-WorkspaceButton $manager 'Save imported workspace'
    $null = Wait-Until 'the imported workspace is listed' {
        (Find-Here $manager 'Imported workspace Portable cockpit') -and (Find-Here $manager 'Switch to workspace Portable cockpit')
    }
    $saved = (Get-Content -Raw -LiteralPath $catalog | ConvertFrom-Json).workspaces
    if (($saved.'Portable cockpit' | ConvertTo-Json -Depth 40 -Compress) -cne
        ($saved.'two-windows' | ConvertTo-Json -Depth 40 -Compress)) {
        $savedName = $saved.'Portable cockpit'.tabs[0].layout.first.source.value
        throw "Importing the recipe changed the saved layout. Saved SSH profile '$savedName'."
    }
    if ([IO.File]::ReadAllText($portable) -cne $portableText) {
        throw 'Importing the remapped workspace changed the portable file'
    }
    if (@((Control @('list')).sessions).Count -ne 4) { throw 'Importing started new terminal sessions' }
    Invoke-WorkspaceButton $manager 'Manage workspace two-windows'

    $field = Wait-Until 'the rename input' { Find-Here $manager 'New workspace name' }
    $field.GetCurrentPattern($value).SetValue('broken-copy')
    Invoke-Button (Wait-Until 'rename is enabled' {
        $button = Find-Here $manager 'Rename workspace'
        if ($button -and $button.Current.IsEnabled) { $button }
    })
    $null = Wait-Until 'the existing name is refused' {
        Find-Here $manager 'Workspace broken-copy already exists'
    }
    $field = Find-Here $manager 'New workspace name'
    $field.GetCurrentPattern($value).SetValue($managedName)
    $null = Wait-Until 'the updated rename value reaches the editor' {
        (Find-Here $manager 'New workspace name').GetCurrentPattern($value).Current.Value -ceq $managedName
    }
    Invoke-Button (Find-Here $manager 'Rename workspace')
    $pinnedName = "Switch to workspace $managedName $([char]0xb7) Pinned"
    $null = Wait-Until 'the list reflects the new name' {
        (Find-Here $manager $pinnedName) -and
            !(Find-Here $manager "Switch to workspace two-windows $([char]0xb7) Pinned")
    }
    $null = Wait-Until 'the renamed pin stays above the unpinned workspaces' {
        $pinned = Find-Here $manager $pinnedName
        $other = Find-Here $manager 'Switch to workspace broken-copy'
        $pinned -and $other -and $pinned.Current.BoundingRectangle.Top -lt $other.Current.BoundingRectangle.Top
    }
    Run-WindowCommand $manager ('Find workspace' + [char]0x2026)
    $pinnedResult = "$managedName    Pinned $([char]0xb7) 2 tabs $([char]0xb7) 3 panes"
    $null = Wait-Until 'the keyboard picker marks the renamed pin' { Find-Here $manager $pinnedResult }
    $window = $manager
    Press-Key 27
    $null = Wait-Until 'the keyboard workspace picker is dismissed' { !(Find-Here $manager $pinnedResult) }
    $saved = (Get-Content -Raw -LiteralPath $catalog | ConvertFrom-Json).workspaces
    if (!$saved.$managedName -or !$saved.'broken-copy' -or $saved.'two-windows') {
        throw 'Renaming did not preserve both saved layouts correctly'
    }
    $claim = (Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json).workspace_windows |
        Where-Object window_id -eq $ssh.window_id
    if (!$claim -or $claim.workspace -cne $originalClaim.workspace) {
        throw 'Renaming changed the identity of the live workspace'
    }
    Use-Window $manager
    Invoke-WorkspaceButton $manager $pinnedName
    Expect-Focus $origin $ssh.id 'Switching by the new name returns to the original SSH pane'
    if ([TabFixtureWindows]::OwnedBy($app.Id).Count -ne 2 -or @((Control @('list')).sessions).Count -ne 4) {
        throw 'Switching after rename reopened panes'
    }

    Run-WindowCommand $origin $workspaceCommand
    Invoke-Button (Wait-Until 'open management under the renamed workspace' {
        Find-Here $origin "Manage workspace $managedName"
    })
    Invoke-WorkspaceButton $origin 'Unpin workspace'
    $null = Wait-Until 'unpinning the renamed workspace persists' {
        (Find-Here $origin "Unpinned workspace $managedName") -and
            !(Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).pinned_workspaces
    }
    $review = 'Remove saved workspace' + [char]0x2026
    Invoke-Button (Wait-Until 'review removal' { Find-Here $origin $review })
    $null = Wait-Until 'separate workspace removal confirmation' {
        Find-Here $origin "Remove saved workspace ${managedName}?"
    }
    Invoke-Button (Find-Here $origin 'Cancel')
    Invoke-Button (Wait-Until 'the editor is restored after canceling' { Find-Here $origin $review })
    $saved = (Get-Content -Raw -LiteralPath $catalog | ConvertFrom-Json).workspaces
    if (!$saved.$managedName) { throw 'Canceling confirmation removed the workspace' }
    Invoke-Button (Wait-Until 'confirm removal of the saved layout' { Find-Here $origin 'Remove workspace' })
    $null = Wait-Until 'the removed name is absent from the list' {
        (Find-Here $origin "Removed saved workspace $managedName") -and
            !(Find-Here $origin "Switch to workspace $managedName") -and
            (Find-Here $origin 'Switch to workspace broken-copy')
    }
    $saved = (Get-Content -Raw -LiteralPath $catalog | ConvertFrom-Json).workspaces
    if ($saved.$managedName -or !$saved.'broken-copy') { throw 'Removing the saved layout changed the wrong entries' }
    $split = Find-Here $origin 'Cockpit tools'
    $split.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Expect-Focus $origin $ssh.id 'Removing the layout leaves the original terminal usable'
    Type-In $origin 'after-management/'
    Expect-Text $ssh.id 'after-management/'
    if ((Shell-State $moved.id 'mgmt') -ne $localIdentity) {
        throw 'Workspace management restarted the original PowerShell process'
    }
    Close-FixtureWindow $manager
    Close-FixtureWindow $origin
}

function Open-FixtureWorkspaceWindow([IntPtr]$Hwnd, [string]$Name) {
    # InvokePattern can click a background button. Only a foreground source
    # can pass focus to its child. Leave the actual handoff to the application.
    Use-Window $Hwnd
    Invoke-WorkspaceButton $Hwnd "Open workspace $Name in new window"
}

function Invoke-WorkspaceButton([IntPtr]$Hwnd, [string]$Name) {
    Invoke-Button (Wait-Until "enabled workspace action '$Name'" {
        $button = Find-Here $Hwnd $Name
        if ($button -and $button.Current.IsEnabled) { $button }
    })
}

function Test-ExplicitControlWindow {
    $window = $origin
    $field = Open-ProfileWindowPicker $origin -FromPalette
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Destination PowerShell')
    $null = Wait-Until 'local profile for the window target' {
        Find-Here $origin ('Destination PowerShell ' + [char]0x00b7 + ' Local')
    }
    Press-Key 13
    $child = Wait-DetachedWindow $origin
    $initialChild = Wait-Until 'the new window has a local terminal' {
        (Control @('list')).sessions | Where-Object label -eq 'Destination PowerShell'
    }
    $targetId = $initialChild.window_id
    Set-FixtureWindowName $child 'Automation helper'
    $null = Wait-Until 'the named child is published before opening Settings' {
        (Control @('list-windows')).windows |
            Where-Object { $_.window_id -eq $targetId -and $_.name -ceq 'Automation helper' }
    }
    Run-WindowCommand $child 'Settings'
    $null = Control @('close-pane','--pane',"$($initialChild.id)")
    try {
        $null = Wait-Until 'window discovery includes the named utility-only window' {
            $windows = @((Control @('list-windows')).windows)
            $target = $windows | Where-Object window_id -eq $targetId
            $windows.Count -eq 2 -and $target.name -ceq 'Automation helper' -and
                $target.active_tab_title -ceq 'Settings' -and $target.tab_count -eq 1 -and $target.pane_count -eq 0
        }
    } catch {
        throw "$_ Windows: $(Control @('list-windows') | ConvertTo-Json -Depth 4 -Compress)"
    }
    Expect-Focus $origin $ssh.id 'The source SSH pane is foreground for CLI tests' -PrepareWindow

    $local = Control @('open','--window','@Automation helper','--profile','Destination PowerShell')
    if ($local.window_id -ne $targetId -or $local.active) {
        throw 'The background open did not target the utility window without selecting the tab'
    }
    $null = Wait-Until 'the background open keeps Settings selected' {
        $windows = (Control @('list-windows')).windows
        $target = $windows | Where-Object window_id -eq $targetId
        $source = $windows | Where-Object window_id -eq $ssh.window_id
        $target.active_tab_title -ceq 'Settings' -and $target.tab_count -eq 2 -and
            $target.pane_count -eq 1 -and !$target.active -and $source.active
    }
    Expect-Text $local.pane 'PS '
    $null = Shell-State $local.pane 'explicitLocal' -Init
    Expect-Focus $origin $ssh.id 'The background open preserves foreground and SSH focus'

    $remote = Control @('open','--window',"$targetId",'--profile','window-ssh','--activate')
    if ($remote.window_id -ne $targetId -or !$remote.active) {
        throw 'Activate did not select the new SSH tab in its target window'
    }
    $null = Wait-Until 'the specified background window selects its new terminal' {
        $windows = (Control @('list-windows')).windows
        $target = $windows | Where-Object window_id -eq $targetId
        $pane = (Control @('list')).sessions | Where-Object id -eq $remote.pane
        $target.active_tab_title -ceq 'window-ssh' -and $target.tab_count -eq 3 -and
            $target.pane_count -eq 2 -and !$target.active -and
            $pane.window_id -eq $targetId -and $pane.visible -and !$pane.active
    }
    Expect-Text $remote.pane 'ready'
    $null = Control @('send-text','--pane',"$($remote.pane)",'--no-paste','targeted-ssh/')
    Expect-Text $remote.pane 'targeted-ssh/'
    Expect-Focus $origin $ssh.id 'Target-local activation preserves desktop focus'
    Type-In $origin 'original-ssh/'
    Expect-Text $ssh.id 'original-ssh/'

    Close-FixtureWindow $child
    $null = Wait-Until 'the closed target disappears from window discovery' {
        $windows = @((Control @('list-windows')).windows)
        $windows.Count -eq 1 -and $windows[0].window_id -eq $ssh.window_id
    }
    $failed = & $Cli --pid $app.Id open --window "$targetId" --profile 'Destination PowerShell' | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -cne "unknown window $targetId") {
        throw 'An explicit open against a closed window did not return the expected error'
    }
    if (@((Control @('list')).sessions).Count -ne 3) { throw 'A closed-window request fell back to the original window' }
    Close-FixtureWindow $origin
}

function Test-ControlResizeSplit {
    function Assert-ArrangementRejected([string]$Reason) {
        $failed = & $Cli --pid $app.Id arrange-panes --pane "$($ssh.id)" --layout grid | ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*Select and unzoom*') {
            throw "Unexpected arrangement response for a $Reason tab: $($failed | ConvertTo-Json -Compress)"
        }
    }
    function Invoke-Arrangement([long]$PaneId, [string]$Mode, $Owner, [bool]$Changed) {
        $reply = Control @('arrange-panes','--pane',"$PaneId",'--layout',$Mode)
        if ($reply.pane -ne $PaneId -or $reply.window_id -ne $Owner.window_id -or $reply.tab_id -ne $Owner.tab_id -or
            $reply.layout -cne $Mode -or $reply.changed -isnot [bool] -or $reply.changed -ne $Changed) {
            throw "Unexpected arrange-panes reply: $($reply | ConvertTo-Json -Compress)"
        }
    }

    Expect-Focus $origin $ssh.id 'SSH is focused before resizing its split' -PrepareWindow
    $originalRows = ((Control @('list')).sessions | Where-Object id -eq $ssh.id).rows
    $below = Control @('split-pane','--pane',"$($ssh.id)",'--profile','Destination PowerShell','--axis','rows')
    $null = Wait-Until 'the new nested split has measured both rows' {
        $sessions = (Control @('list')).sessions
        $top = $sessions | Where-Object id -eq $ssh.id
        $bottom = $sessions | Where-Object id -eq $below.pane
        $top.rows -lt $originalRows -and $bottom.visible -and [Math]::Abs($bottom.rows - $top.rows) -le 1
    }

    $columns = @('resize-split','--pane',"$($moved.id)",'--target-pane',"$($ssh.id)",'--percent','40')
    $resize = Control $columns
    if (!$resize.changed -or $resize.axis -cne 'columns' -or $resize.percent -ne 40 -or
        $resize.ratio -ne 0.6 -or $resize.tab_id -ne $ssh.tab_id -or $resize.window_id -ne $ssh.window_id) {
        throw 'The left and right branches did not receive the intended weights'
    }
    if ((Control $columns).changed) { throw 'An identical percentage reported a change' }
    $rows = @('resize-split','--pane',"$($below.pane)",'--target-pane',"$($ssh.id)",'--percent','62.5')
    $resize = Control $rows
    if (!$resize.changed -or $resize.axis -cne 'rows' -or $resize.ratio -ne 0.375) {
        throw 'The nested row split did not apply its second-side percentage'
    }
    $null = Wait-Until 'both native dividers resize their terminal grids' {
        $sessions = (Control @('list')).sessions
        $top = $sessions | Where-Object id -eq $ssh.id
        $bottom = $sessions | Where-Object id -eq $below.pane
        $right = $sessions | Where-Object id -eq $moved.id
        $top.cols -gt $right.cols -and $bottom.cols -eq $top.cols -and $bottom.rows -gt $top.rows
    }

    $failed = & $Cli --pid $app.Id resize-split --pane "$($ssh.id)" --target-pane "$($anchor.id)" --percent 50 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -cne 'Both panes must belong to the same tab') {
        throw 'The command tried to resize panes in distinct tabs'
    }
    $failed = & $Cli --pid $app.Id resize-split --pane "$($ssh.id)" --target-pane "$($below.pane)" --percent 0.01 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*does not leave room for a cell*') {
        throw 'The command accepted a percentage that leaves a terminal too little room'
    }
    $null = Control @('zoom-pane','--pane',"$($ssh.id)",'--on')
    $failed = & $Cli --pid $app.Id @columns | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*unzoom*') { throw 'The command tried to resize a zoomed split' }
    Assert-ArrangementRejected 'zoomed'
    $null = Control @('zoom-pane','--pane',"$($ssh.id)",'--off')
    $null = Control @('focus-pane','--pane',"$($anchor.id)")
    $failed = & $Cli --pid $app.Id @columns | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*Select and unzoom*') { throw 'The command tried to resize a hidden tab' }
    Assert-ArrangementRejected 'hidden'
    $layout = Control @('get-tab-layout','--pane',"$($ssh.id)")
    if ($layout.selected -or $layout.zoomed -or $layout.layout[0].ratio -ne 0.6 -or $layout.layout[$layout.layout[0].first].ratio -ne 0.375) {
        throw 'A rejected operation changed the selection or a divider'
    }
    $null = Control @('focus-pane','--pane',"$($ssh.id)")

    $child = Control @('open','--profile','Destination PowerShell','--new-window')
    $childHwnd = Wait-DetachedWindow $origin
    Expect-Text $child.pane 'PS '
    $childCols = ((Control @('list')).sessions | Where-Object id -eq $child.pane).cols
    $sibling = Control @('split-pane','--pane',"$($child.pane)",'--profile','Destination PowerShell','--axis','columns')
    $null = Wait-Until 'sibling window split has measured its columns' {
        $sessions = (Control @('list')).sessions
        $left = $sessions | Where-Object id -eq $child.pane
        $right = $sessions | Where-Object id -eq $sibling.pane
        $left.cols -lt $childCols -and $right.visible -and [Math]::Abs($right.cols - $left.cols) -le 1
    }
    $resize = Control @('resize-split','--pane',"$($child.pane)",'--target-pane',"$($sibling.pane)",'--percent','65')
    if (!$resize.changed -or $resize.window_id -ne $child.window_id) { throw 'The divider was not resized in the correct window' }
    $null = Wait-Until 'the background resize updates both PowerShell grids' {
        $sessions = (Control @('list')).sessions
        $left = $sessions | Where-Object id -eq $child.pane
        $right = $sessions | Where-Object id -eq $sibling.pane
        $left.cols -gt $right.cols -and !$left.active -and !$right.active
    }
    Expect-Focus $origin $ssh.id 'Resizing both windows keeps the original keyboard focus'

    # The sibling window owns its selected tab even while the original window has keyboard focus.
    $owner = Control @('get-tab-layout','--pane',"$($child.pane)")
    Invoke-Arrangement $sibling.pane 'balance' $owner $true
    $null = Wait-Until 'both background PTYs are balanced without activation' {
        $sessions = (Control @('list')).sessions
        $left = $sessions | Where-Object id -eq $child.pane
        $right = $sessions | Where-Object id -eq $sibling.pane
        $left.visible -and $right.visible -and !$left.active -and !$right.active -and [Math]::Abs($left.cols - $right.cols) -le 1
    }
    Invoke-Arrangement $sibling.pane 'balance' $owner $false
    $balanced = Control @('get-tab-layout','--pane',"$($sibling.pane)")
    if (!$balanced.selected -or $balanced.focused_pane -ne $owner.focused_pane -or
        $balanced.layout[0].axis -cne 'columns' -or [Math]::Abs($balanced.layout[0].ratio - 0.5) -gt 0.01) {
        throw 'Balancing the sibling split changed its owner focus or layout'
    }
    Expect-Focus $origin $ssh.id 'Balancing an inactive window preserves keyboard focus'

    # Both tabs have an undo available. A request using the other window's
    # revision must fail without consuming either entry.
    $primary = Control @('get-tab-layout','--pane',"$($ssh.id)")
    if (!$primary.can_undo -or !$balanced.can_undo) { throw 'Missing divider history in one of the windows' }
    $wrong = & $Cli --pid $app.Id undo-pane-layout --pane $sibling.pane --layout-revision $primary.layout_revision | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $wrong.ok -or $wrong.error -notlike '*revision*') { throw 'Undo accepted the wrong window revision' }
    $undo = Control @('undo-pane-layout','--pane',"$($sibling.pane)",'--layout-revision',"$($balanced.layout_revision)")
    $restored = Wait-Until 'the background split is measured and ready for redo' {
        $tab = Control @('get-tab-layout','--pane',"$($sibling.pane)")
        if ($tab.can_redo) { $tab }
    }
    if ($undo.window_id -ne $owner.window_id -or $restored.focused_pane -ne $owner.focused_pane -or
        $restored.layout[0].ratio -ne $owner.layout[0].ratio -or
        (Control @('get-tab-layout','--pane',"$($ssh.id)")).layout_revision -ne $primary.layout_revision) {
        throw 'Undo changed the wrong layout or selection'
    }
    $null = Control @('redo-pane-layout','--pane',"$($child.pane)",'--layout-revision',"$($restored.layout_revision)")
    Expect-Focus $origin $ssh.id 'Background undo and redo preserve keyboard focus'

    # The full PID and nonce can wrap on the now-narrower PowerShell pane.
    Send-Line $moved.id ('"same-shell=" + (("$PID/" + $global:WindowNonce) -ceq "' + $localIdentity + '")')
    Expect-Text $moved.id 'same-shell=True'
    Type-In $origin 'resized-layout/'
    Expect-Text $ssh.id 'resized-layout/'

    # Address an unfocused leaf. A retry after the PTYs settle must report no change.
    $cost = Wait-Until 'cell dimensions for the active split' { Get-PaneSplitCost $ssh.id }
    foreach ($mode in @('grid','rows','columns')) {
        Invoke-Arrangement $moved.id $mode $ssh $true
        $null = Wait-Until "measured live grids after arrange-panes $mode" {
            $sessions = (Control @('list')).sessions
            $a = $sessions | Where-Object id -eq $ssh.id
            $b = $sessions | Where-Object id -eq $below.pane
            $c = $sessions | Where-Object id -eq $moved.id
            if (!$a.active -or !$a.visible -or !$b.visible -or !$c.visible) { return $false }
            $width = @($a.cols,$b.cols,$c.cols) | Measure-Object -Minimum -Maximum
            $height = @($a.rows,$b.rows,$c.rows) | Measure-Object -Minimum -Maximum
            switch ($mode) {
                'grid' {
                    $height.Maximum - $height.Minimum -le 1 -and [Math]::Abs($a.rows + $c.rows + $cost.Rows - $originalRows) -le 2 -and
                        [Math]::Abs($a.cols - $b.cols) -le 1 -and
                        [Math]::Abs($a.cols + $b.cols + $cost.Columns - $c.cols) -le 2
                }
                'rows' {
                    $width.Maximum -eq $width.Minimum -and $height.Maximum - $height.Minimum -le 1 -and
                        [Math]::Abs($a.rows + $b.rows + $c.rows + 2 * $cost.Rows - $originalRows) -le 3
                }
                'columns' {
                    $height.Maximum -eq $originalRows -and $height.Minimum -eq $originalRows -and
                        $width.Maximum - $width.Minimum -le 1
                }
            }
        }
        Invoke-Arrangement $moved.id $mode $ssh $false
        $current = Control @('get-tab-layout','--pane',"$($moved.id)")
        $nodes = $current.layout
        $root = $nodes[0]
        if ($mode -eq 'grid') {
            $pair = $nodes[$root.first]
            $axes = $root.axis -ceq 'rows' -and $pair.axis -ceq 'columns'
            $order = @($nodes[$pair.first].pane, $nodes[$pair.second].pane, $nodes[$root.second].pane)
        } else {
            $pair = $nodes[$root.second]
            $axes = $root.axis -ceq $mode -and $pair.axis -ceq $mode
            $order = @($nodes[$root.first].pane, $nodes[$pair.first].pane, $nodes[$pair.second].pane)
        }
        if (!$current.selected -or $current.zoomed -or $current.focused_pane -ne $ssh.id -or !$axes -or
            ($order -join ',') -ne "$($ssh.id),$($below.pane),$($moved.id)") {
            throw "The $mode arrangement changed pane order, split axes or the focused SSH pane"
        }
        Expect-Focus $origin $ssh.id "Arranging in $mode preserves the foreground SSH session"
    }
    Close-FixtureWindow $childHwnd
    Close-FixtureWindow $origin
}

function Test-ControlTabLayout {
    Expect-Focus $origin $ssh.id 'SSH is selected before reading tab layouts' -PrepareWindow
    $below = Control @('split-pane','--pane',"$($ssh.id)",'--profile','Destination PowerShell','--axis','rows')
    $source = Control @('get-tab-layout','--pane',"$($ssh.id)")
    $nodes = $source.layout
    $root = $nodes[0]
    $left = $nodes[$root.first]
    if ($source.window_id -ne $ssh.window_id -or $source.tab_id -ne $ssh.tab_id -or
        !$source.selected -or $source.zoomed -or $source.focused_pane -ne $ssh.id -or
        $nodes.Count -ne 5 -or $root.kind -cne 'split' -or $root.axis -cne 'columns' -or $root.ratio -ne 0.375 -or
        $left.kind -cne 'split' -or $left.axis -cne 'rows' -or $left.ratio -ne 0.5 -or
        $nodes[$root.second].pane -ne $moved.id -or $nodes[$left.first].pane -ne $ssh.id -or
        $nodes[$left.second].pane -ne $below.pane -or @($nodes | Where-Object kind -ceq 'pane').Count -ne 3) {
        throw "Unexpected nested live layout: $($source | ConvertTo-Json -Depth 8 -Compress)"
    }
    $same = Control @('get-tab-layout','--pane',"$($below.pane)")
    if (($same | ConvertTo-Json -Depth 8 -Compress) -cne ($source | ConvertTo-Json -Depth 8 -Compress)) {
        throw 'Querying a sibling returned a different tab snapshot'
    }

    $anchorLayout = Control @('get-tab-layout','--pane',"$($anchor.id)")
    if ($anchorLayout.tab_id -ne $anchor.tab_id -or $anchorLayout.selected -or $anchorLayout.zoomed -or
        $anchorLayout.focused_pane -ne $anchor.id -or $anchorLayout.layout.Count -ne 1 -or
        $anchorLayout.layout[0].kind -cne 'pane' -or $anchorLayout.layout[0].pane -ne $anchor.id) {
        throw 'The hidden single-pane tab did not have its own layout and selection'
    }
    Expect-Focus $origin $ssh.id 'Reading a hidden tab does not select it'

    $null = Control @('zoom-pane','--pane',"$($moved.id)",'--on')
    $null = Control @('focus-pane','--pane',"$($anchor.id)")
    $hidden = Control @('get-tab-layout','--pane',"$($ssh.id)")
    if ($hidden.selected -or !$hidden.zoomed -or $hidden.focused_pane -ne $moved.id -or
        ($hidden.layout | ConvertTo-Json -Depth 8 -Compress) -cne ($nodes | ConvertTo-Json -Depth 8 -Compress)) {
        throw 'A hidden and zoomed tab lost its original tree or remembered pane'
    }
    Expect-Focus $origin $anchor.id 'Reading the zoomed tab leaves the anchor pane selected'
    $null = Control @('zoom-pane','--pane',"$($ssh.id)",'--off')
    $null = Control @('focus-pane','--pane',"$($ssh.id)")

    $child = Control @('open','--profile','Destination PowerShell','--new-window')
    $childHwnd = Wait-DetachedWindow $origin
    $null = Control @('move-pane','--pane',"$($moved.id)",'--target-pane',"$($child.pane)",'--direction','down')
    $destination = Control @('get-tab-layout','--pane',"$($moved.id)")
    $childRoot = $destination.layout[0]
    if ($destination.window_id -ne $child.window_id -or !$destination.selected -or
        $destination.focused_pane -ne $child.pane -or $destination.tab_id -eq $source.tab_id -or
        $destination.layout.Count -ne 3 -or $childRoot.axis -cne 'rows' -or
        $destination.layout[$childRoot.first].pane -ne $child.pane -or
        $destination.layout[$childRoot.second].pane -ne $moved.id) {
        throw 'The live pane layout was not read from its new window after the move'
    }
    $remaining = Control @('get-tab-layout','--pane',"$($ssh.id)")
    if ($remaining.tab_id -ne $source.tab_id -or $remaining.focused_pane -ne $ssh.id -or
        $remaining.layout.Count -ne 3 -or $remaining.layout[0].axis -cne 'rows' -or
        $remaining.layout[$remaining.layout[0].second].pane -ne $below.pane -or
        (Shell-State $moved.id 'layoutShell') -ne $localIdentity) {
        throw 'Moving the shell did not preserve the surviving tree and session'
    }
    $missing = & $Cli --pid $app.Id get-tab-layout --pane 999999 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $missing.ok -or $missing.error -cne 'unknown pane 999999') {
        throw 'Reading a missing pane did not fail cleanly'
    }
    Expect-Focus $origin $ssh.id 'Reading the sibling window layout preserves desktop focus'
    Type-In $origin 'layout-ssh/'
    Expect-Text $ssh.id 'layout-ssh/'
    Close-FixtureWindow $childHwnd
    Close-FixtureWindow $origin
}

function Test-ControlPaneView {
    Expect-Focus $origin $ssh.id 'SSH starts as the foreground pane' -PrepareWindow
    $invalid = & $Cli --pid $app.Id zoom-pane --pane "$($anchor.id)" --on | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $invalid.ok -or $invalid.error -cne 'Only split tabs can be zoomed') {
        throw 'Zooming a single-pane tab did not fail cleanly'
    }
    Expect-Focus $origin $ssh.id 'A failed zoom leaves the foreground selection in place'

    $focus = Control @('focus-pane','--pane',"$($moved.id)")
    if (!$focus.active -or $focus.zoomed -or $focus.tab_id -ne $ssh.tab_id -or $focus.window_id -ne $ssh.window_id) {
        throw 'Focus did not select the exact PowerShell pane'
    }
    Expect-Focus $origin $moved.id 'Keyboard input is routed to the focused PowerShell pane'
    if ((Shell-State $moved.id 'cliFocusedShell' $origin) -ne $localIdentity) { throw 'Pane focus restarted PowerShell' }

    for ($attempt = 0; $attempt -lt 2; $attempt++) {
        $zoomed = Control @('zoom-pane','--pane',"$($ssh.id)",'--on')
        $visible = @((Control @('list')).sessions | Where-Object { $_.window_id -eq $ssh.window_id -and $_.visible })
        if (!$zoomed.active -or !$zoomed.zoomed -or $visible.Count -ne 1 -or $visible[0].id -ne $ssh.id) {
            throw 'Applying zoom on repeatedly failed to keep the requested SSH pane enlarged'
        }
    }
    Type-In $origin 'origin-zoom/'
    Expect-Text $ssh.id 'origin-zoom/'

    $focus = Control @('focus-pane','--pane',"$($moved.id)")
    $visible = @((Control @('list')).sessions | Where-Object { $_.window_id -eq $ssh.window_id -and $_.visible })
    if (!$focus.active -or !$focus.zoomed -or $visible.Count -ne 1 -or $visible[0].id -ne $moved.id) {
        throw 'Focusing a hidden sibling did not move the zoom to it'
    }
    $null = Control @('focus-pane','--pane',"$($anchor.id)")
    Expect-Focus $origin $anchor.id 'A hidden tab can be selected by its pane ID'
    $restored = Control @('zoom-pane','--pane',"$($ssh.id)",'--off')
    if ($restored.active -or $restored.zoomed) { throw 'Unzoom selected a hidden tab or left it zoomed' }
    Expect-Focus $origin $anchor.id 'Restoring a hidden split keeps the current tab selected'
    $focus = Control @('focus-pane','--pane',"$($ssh.id)")
    $visible = @((Control @('list')).sessions | Where-Object { $_.window_id -eq $ssh.window_id -and $_.visible })
    if (!$focus.active -or $focus.zoomed -or $visible.Count -ne 2 -or $moved.id -notin $visible.id) {
        throw 'Returning to the restored tab did not reveal both panes'
    }

    $child = Control @('open','--profile','Destination PowerShell','--new-window')
    $hwnd = Wait-DetachedWindow $origin
    $remote = Control @('split-pane','--pane',"$($child.pane)",'--profile','window-ssh','--axis','rows')
    $zoomed = Control @('zoom-pane','--pane',"$($remote.pane)",'--on')
    $visible = @((Control @('list')).sessions | Where-Object { $_.window_id -eq $child.window_id -and $_.visible })
    if (!$zoomed.active -or !$zoomed.zoomed -or $zoomed.window_id -ne $child.window_id -or
        $visible.Count -ne 1 -or $visible[0].id -ne $remote.pane -or $visible[0].active) {
        throw 'The sibling window did not zoom locally in the background'
    }
    Expect-Text $remote.pane 'ready'
    $null = Control @('send-text','--pane',"$($remote.pane)",'--no-paste','child-zoom/')
    Expect-Text $remote.pane 'child-zoom/'
    $focus = Control @('focus-pane','--pane',"$($child.pane)")
    if (!$focus.active -or !$focus.zoomed -or $focus.window_id -ne $child.window_id) {
        throw 'Window-local focus did not select the sibling PowerShell pane'
    }
    $restored = Control @('zoom-pane','--pane',"$($remote.pane)",'--off')
    $visible = @((Control @('list')).sessions | Where-Object { $_.window_id -eq $child.window_id -and $_.visible })
    if ($restored.active -or $restored.zoomed -or $visible.Count -ne 2) {
        throw 'Restoring the sibling layout did not keep PowerShell selected and reveal SSH'
    }
    Expect-Focus $origin $ssh.id 'Selection and zoom in the sibling window preserve desktop focus'
    Close-FixtureWindow $hwnd
    Close-FixtureWindow $origin
}

function Test-ControlTabAppearance {
    Expect-Focus $origin $ssh.id 'SSH starts selected before applying tab settings' -PrepareWindow
    $windowId = "$($ssh.window_id)"
    $tabId = "$($ssh.tab_id)"
    $first = (Control @('list-tabs','--window',$windowId)).tabs | Where-Object tab_id -eq $ssh.tab_id
    if ($first.color -cne 'orange' -or $null -ne $first.color_override -or $first.pinned) {
        throw 'The SSH tab did not start with its profile color and no pin'
    }
    $other = Control @('open','--profile','Destination PowerShell','--new-window')
    $otherWindow = Wait-DetachedWindow $origin
    Expect-Focus $otherWindow $other.pane 'The sibling window has desktop focus before the pin and color commands' -PrepareWindow

    $pinArgs = @('pin-tab','--window',$windowId,'--tab',"$($anchor.tab_id)",'--on')
    $pin = Control $pinArgs
    if (!$pin.changed -or !$pin.pinned -or $pin.tab_id -ne $anchor.tab_id -or (Control $pinArgs).changed) {
        throw 'Pinning the hidden PowerShell tab was not exact or idempotent'
    }
    $close = & $Cli --pid $app.Id close-pane --pane "$($anchor.id)" | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $close.ok -or $close.error -notlike '*tab is pinned*') {
        throw 'The new pin did not protect its single-pane tab'
    }
    $null = Control @('pin-tab','--window',$windowId,'--tab',$tabId,'--on')
    $blueArgs = @('set-tab-color','--window',$windowId,'--tab',$tabId,'--color','Blue')
    $blue = Control $blueArgs
    if (!$blue.changed -or !$blue.pinned -or $blue.color -cne 'blue' -or $blue.color_override -cne 'blue' -or (Control $blueArgs).changed) {
        throw 'The fixed tab color did not apply idempotently'
    }
    $tabs = (Control @('list-tabs','--window',$windowId)).tabs
    if (($tabs.tab_id -join ',') -cne "$($anchor.tab_id),$tabId" -or !$tabs[1].selected -or
        $tabs[1].focused_pane -ne $ssh.id -or $tabs[1].color -cne 'blue' -or $tabs[1].color_override -cne 'blue') {
        throw 'Pinning or coloring changed pane selection or the pinned order'
    }
    $savedName = 'CLI tab appearance'
    $null = Control @('save-workspace','--window',$windowId,'--name',$savedName)
    $catalog = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
    $saved = (Get-Content -Raw -LiteralPath $catalog | ConvertFrom-Json).workspaces.$savedName
    if ($saved.tabs.Count -ne 2 -or !$saved.tabs[0].pinned -or !$saved.tabs[1].pinned -or
        $saved.tabs[1].tab_color -cne 'blue' -or $saved.active_tab -ne 1) {
        throw 'The workspace did not save pin order and tab color'
    }

    $foreignTab = (Control @('list-tabs','--window',"$($other.window_id)")).tabs[0].tab_id
    $failed = & $Cli --pid $app.Id pin-tab --window $windowId --tab "$foreignTab" --on | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike 'unknown tab *') {
        throw 'A tab in another window was accepted with the wrong window ID'
    }
    $hidden = Control @('set-tab-color','--window',$windowId,'--tab',$tabId,'--color','none')
    if (!$hidden.changed -or $hidden.color -cne 'none' -or $hidden.color_override -cne 'none') {
        throw 'An explicit hidden marker fell back to the profile color'
    }
    $reset = Control @('set-tab-color','--window',$windowId,'--tab',$tabId,'--reset')
    if (!$reset.changed -or $reset.color -cne 'orange' -or $null -ne $reset.color_override) {
        throw 'Resetting the marker did not restore the profile color'
    }
    $unpin = Control @('pin-tab','--window',$windowId,'--tab',"$($anchor.tab_id)",'--off')
    $tabs = (Control @('list-tabs','--window',$windowId)).tabs
    if (!$unpin.changed -or $unpin.pinned -or ($tabs.tab_id -join ',') -cne "$tabId,$($anchor.tab_id)" -or !$tabs[0].selected) {
        throw 'Unpinning did not move just the target back into the unpinned section'
    }
    Expect-Focus $otherWindow $other.pane 'Tab pin and color operations preserve desktop focus'
    Expect-Focus $origin $ssh.id 'The same terminal remains selected after tab updates' -PrepareWindow
    $null = Wait-Until 'the native header shows the pin and restored profile color' {
        Find-Here $origin 'Pinned: Cockpit tools (Orange tab)' ([System.Windows.Automation.ControlType]::TabItem)
    }
    Type-In $origin 'after-style/'
    Expect-Text $ssh.id 'after-style/'
    Close-FixtureWindow $otherWindow
    Close-FixtureWindow $origin
}

function Test-ControlTerminalNames {
    Expect-Focus $origin $ssh.id 'SSH is selected before assigning tab and pane names' -PrepareWindow
    $name = 'Fleet ' + [char]0x0394
    $tabArgs = @('rename-tab','--window',"$($ssh.window_id)",'--tab',"$($ssh.tab_id)",'--name',$name)
    $renamed = Control $tabArgs
    if (!$renamed.changed -or $renamed.window_id -ne $ssh.window_id -or $renamed.tab_id -ne $ssh.tab_id -or
        $renamed.name -cne $name -or (Control $tabArgs).changed) { throw 'Renaming the tab was not exact or idempotent' }
    $hidden = Control @('rename-tab','--window',"$($ssh.window_id)",'--tab',"$($anchor.tab_id)",'--name','Local Scratch')
    $paneName = Control @('rename-pane','--pane',"$($moved.id)",'--name','Build Logs')
    $null = Wait-Until 'the native tab header reflects the CLI title' {
        Find-Here $origin $name ([System.Windows.Automation.ControlType]::TabItem)
    }
    $tabs = (Control @('list-tabs','--window',"$($ssh.window_id)")).tabs
    $panes = (Control @('list')).sessions
    $local = $panes | Where-Object id -eq $moved.id
    $remote = $panes | Where-Object id -eq $ssh.id
    if (!$hidden.changed -or !$paneName.changed -or $paneName.pane -ne $moved.id -or
        ($tabs | Where-Object tab_id -eq $anchor.tab_id).title -cne 'Local Scratch' -or
        $local.pane_name -cne 'Build Logs' -or $local.tab_title -cne $name -or
        $remote.tab_title -cne $name -or $null -ne $remote.pane_name) {
        throw 'Renaming one pane did not keep its name independent of the tab and other pane'
    }
    Expect-Focus $origin $ssh.id 'Naming the hidden tab and inactive pane preserves desktop focus'
    Type-In $origin 'named/'
    Expect-Text $ssh.id 'named/'

    $other = Control @('open','--profile','Destination PowerShell','--new-window')
    $otherWindow = Wait-DetachedWindow $origin
    $null = Control @('move-tab','--pane',"$($ssh.id)",'--window',"$($other.window_id)")
    $stale = & $Cli --pid $app.Id @tabArgs | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $stale.ok -or $stale.error -notlike 'unknown tab *') {
        throw 'A stale source window renamed a tab after it moved'
    }
    $paneName = Control @('rename-pane','--pane',"$($moved.id)",'--name','Build Local')
    $tabs = (Control @('list-tabs','--window',"$($other.window_id)")).tabs
    $movedTab = $tabs | Where-Object tab_id -eq $ssh.tab_id
    if ($paneName.window_id -ne $other.window_id -or $paneName.tab_id -ne $ssh.tab_id -or
        $movedTab.title -cne $name -or $movedTab.selected) { throw 'The moved tab lost its name or became selected' }
    $savedName = 'CLI terminal names'
    $null = Control @('save-workspace','--window',"$($other.window_id)",'--name',$savedName)
    $catalog = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
    $saved = ([IO.File]::ReadAllText($catalog, [Text.Encoding]::UTF8) | ConvertFrom-Json).workspaces.$savedName
    $savedTab = $saved.tabs | Where-Object title -ceq $name
    if (!$savedTab -or $savedTab.layout.second.pane_name -cne 'Build Local' -or $null -ne $savedTab.layout.first.pane_name) {
        throw 'The saved workspace did not retain the split title and its exact pane name'
    }
    $null = Control @('focus-pane','--pane',"$($moved.id)")
    $tabReset = Control @('rename-tab','--window',"$($other.window_id)",'--tab',"$($ssh.tab_id)",'--reset')
    $fallback = (Control @('list-tabs','--window',"$($other.window_id)")).tabs | Where-Object tab_id -eq $ssh.tab_id
    if (!$tabReset.changed -or $null -ne $tabReset.name -or $fallback.title -cne 'Build Local') {
        throw 'Resetting the tab did not fall back to the focused pane name'
    }
    $resetArgs = @('rename-pane','--pane',"$($moved.id)",'--reset')
    $reset = Control $resetArgs
    $local = (Control @('list')).sessions | Where-Object id -eq $moved.id
    if (!$reset.changed -or $null -ne $reset.name -or (Control $resetArgs).changed -or
        $null -ne $local.pane_name -or $null -ne $local.tab_title) { throw 'Reset did not clear both explicit names' }
    Expect-Focus $origin $anchor.id 'Renaming and resetting another window keep the original window focused'
    $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','renamed/')
    Expect-Text $ssh.id 'renamed/'
    Close-FixtureWindow $otherWindow
    Close-FixtureWindow $origin
}

function Test-ControlTabOrder {
    Expect-Focus $origin $ssh.id 'The original split is selected before pinning it' -PrepareWindow
    Run-WindowCommand $origin 'Pin tab'
    Run-WindowCommand $origin 'Settings'
    $null = Wait-Until 'Settings has opened beside the two terminal tabs' {
        Find-Here $origin 'Settings' ([System.Windows.Automation.ControlType]::TabItem)
    }
    $sourceId = "$($ssh.window_id)"
    $spare = Control @('open','--window',$sourceId,'--profile','Destination PowerShell')
    $listing = Control @('list-tabs','--window',$sourceId)
    $original = $listing.tabs
    $settings = $original | Where-Object title -ceq 'Settings'
    $split = $original | Where-Object tab_id -eq $ssh.tab_id
    $spareTab = $original | Where-Object focused_pane -eq $spare.pane
    if ($listing.window_id -ne $ssh.window_id -or $original.Count -ne 4 -or
        ($original.tab_id -join ',') -cne "$($ssh.tab_id),$($anchor.tab_id),$($settings.tab_id),$($spareTab.tab_id)" -or
        !$split.pinned -or $split.pane_count -ne 2 -or $split.focused_pane -ne $ssh.id -or
        !$settings.selected -or $settings.pane_count -ne 0 -or $null -ne $settings.focused_pane) {
        throw "Unexpected native strip before reorder: $($listing | ConvertTo-Json -Depth 6 -Compress)"
    }

    $null = Control @('focus-pane','--pane',"$($anchor.id)")
    $other = Control @('open','--profile','Destination PowerShell','--new-window')
    $otherWindow = Wait-DetachedWindow $origin
    Expect-Focus $otherWindow $other.pane 'The sibling window has desktop focus before reordering' -PrepareWindow
    $otherTab = (Control @('list-tabs','--window',"$($other.window_id)")).tabs[0]
    $expected = @($ssh.tab_id,$spareTab.tab_id,$settings.tab_id,$anchor.tab_id)
    $arguments = @('reorder-tabs','--window',$sourceId)
    foreach ($id in $expected) { $arguments += @('--tab',"$id") }
    $order = Control $arguments
    if (!$order.changed -or $order.window_id -ne $ssh.window_id -or
        ($order.tab_ids -join ',') -cne ($expected -join ',') -or (Control $arguments).changed) {
        throw 'The absolute order was not applied idempotently'
    }
    $null = Control @('rename-window','--window',$sourceId,'--name','Tab strip')
    $before = (Control @('list-tabs','--window',$sourceId)).tabs
    $savedPosition = ($before | Where-Object tab_id -eq $settings.tab_id).position
    if (($before.position -join ',') -cne '1,2,3,4' -or $savedPosition -ne 3) {
        throw 'list-tabs did not return one-based positions across the pin boundary'
    }
    $moveSettings = @('set-tab-position','--window','@Tab strip','--tab',"$($settings.tab_id)",'--position')
    $first = Control ($moveSettings + 'first')
    $again = Control ($moveSettings + 'first')
    $after = (Control @('list-tabs','--window',$sourceId)).tabs
    if (!$first.changed -or $first.window_id -ne $ssh.window_id -or $first.tab_id -ne $settings.tab_id -or
        $first.previous_position -ne 3 -or $first.position -ne 2 -or $again.changed -or
        $again.previous_position -ne 2 -or $after[1].tab_id -ne $settings.tab_id -or !$after[3].selected) {
        throw 'Moving Settings to the first unpinned slot changed the pin or selection'
    }
    $last = Control ($moveSettings + 'last')
    $after = (Control @('list-tabs','--window',$sourceId)).tabs
    if ($last.position -ne 4 -or $after[3].tab_id -ne $settings.tab_id -or !$after[2].selected) {
        throw 'Moving Settings past the selected terminal lost its focus'
    }
    $restore = Control ($moveSettings + "$savedPosition")
    if ($restore.previous_position -ne 4 -or $restore.position -ne 3 -or !$restore.changed) {
        throw 'Moving one tab back to its numbered slot failed'
    }
    foreach ($invalid in @(
        @{ tab = $settings.tab_id; position = 1; error = '*positions 2 through 4*' },
        @{ tab = $ssh.tab_id; position = 2; error = '*only valid position for pinned tab*is 1' },
        @{ tab = $anchor.tab_id; position = 5; error = '*positions 2 through 4*' },
        @{ tab = $otherTab.tab_id; position = 2; error = '*unknown tab*' }
    )) {
        $failed = & $Cli --pid $app.Id set-tab-position --window $sourceId --tab $invalid.tab --position $invalid.position | ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike $invalid.error) {
            throw "Accepted the wrong position for tab $($invalid.tab) or returned the wrong error"
        }
    }
    Expect-Focus $otherWindow $other.pane 'Moving a background tab preserves desktop focus'
    $null = Control @('rename-window','--window',$sourceId,'--reset')
    foreach ($invalid in @(
        @{ tabs = @($anchor.tab_id,$ssh.tab_id,$spareTab.tab_id,$settings.tab_id); error = '*Pinned tabs*' },
        @{ tabs = @($ssh.tab_id,$spareTab.tab_id,$spareTab.tab_id,$anchor.tab_id); error = '*exactly once*' },
        @{ tabs = @($ssh.tab_id,$spareTab.tab_id,$anchor.tab_id); error = '*exactly once*' },
        @{ tabs = @($ssh.tab_id,$spareTab.tab_id,$settings.tab_id,$otherTab.tab_id); error = '*exactly once*' }
    )) {
        $badArgs = @('reorder-tabs','--window',$sourceId)
        foreach ($id in $invalid.tabs) { $badArgs += @('--tab',"$id") }
        $failed = & $Cli --pid $app.Id @badArgs | ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike $invalid.error) {
            throw "An invalid tab permutation was not rejected: $($invalid.tabs -join ',')"
        }
    }
    $actual = (Control @('list-tabs','--window',$sourceId)).tabs
    $selected = $actual | Where-Object selected
    if (($actual.tab_id -join ',') -cne ($expected -join ',') -or $selected.tab_id -ne $anchor.tab_id -or
        $selected.focused_pane -ne $anchor.id -or (Control @('list-tabs','--window',"$($other.window_id)")).tabs.Count -ne 1) {
        throw 'Reordering changed the wrong window, changed the selection, or accepted an invalid order'
    }
    Expect-Focus $otherWindow $other.pane 'Reordering another window leaves desktop focus in place'

    $savedName = 'CLI tab order'
    $null = Control @('save-workspace','--window',$sourceId,'--name',$savedName)
    $saved = (Get-Content -Raw -LiteralPath (Join-Path $env:W11TERM_DATA_DIR 'workspaces.json') | ConvertFrom-Json).workspaces.$savedName
    if ($saved.tabs.Count -ne 3 -or $saved.active_tab -ne 2 -or !$saved.tabs[0].pinned -or
        $saved.tabs[1].layout.source.value.name -cne 'Destination PowerShell' -or
        $saved.tabs[2].layout.source.value.name -cne 'Source PowerShell') {
        throw 'The saved workspace did not inherit the live terminal order and selection'
    }
    Expect-Focus $origin $anchor.id 'The original window still selects the same pane after reordering' -PrepareWindow
    $null = Wait-Until 'the native tab items appear in the new left-to-right order' {
        $type = [System.Windows.Automation.ControlType]::TabItem
        $labels = @('Pinned: Cockpit tools','Destination PowerShell','Settings','Source PowerShell')
        $items = @($labels | ForEach-Object { Find-Here $origin $_ $type } | Where-Object { $_ })
        if ($items.Count -ne 4 -or @($items | Where-Object { $_.Current.BoundingRectangle.Width -le 0 }).Count) { return }
        $x = @($items | ForEach-Object { $_.Current.BoundingRectangle.X })
        $x[0] -lt $x[1] -and $x[1] -lt $x[2] -and $x[2] -lt $x[3]
    }
    $null = Control @('focus-pane','--pane',"$($ssh.id)")
    Expect-Focus $origin $ssh.id 'The SSH tab still accepts keyboard input after reordering'
    Type-In $origin 'after-order/'
    Expect-Text $ssh.id 'after-order/'
    Close-FixtureWindow $otherWindow
    Close-FixtureWindow $origin
}

function Assert-WindowNameAtLaunch([long]$Id, [string]$Expected) {
    # The first lookup after the command returns must already have the new name.
    $windows = @((Control @('list-windows')).windows)
    $named = @($windows | Where-Object name -ceq $Expected)
    if ($named.Count -ne 1 -or $named[0].window_id -ne $Id -or $named[0].active) {
        throw "Expected a background window $Id named '$Expected'. Saw $($windows | ConvertTo-Json -Compress)"
    }
}

function Test-ControlMoveTab {
    Expect-Focus $origin $ssh.id 'The original SSH pane has desktop focus before moving its tab' -PrepareWindow
    Type-In $origin 'before-tab/'
    Expect-Text $ssh.id 'before-tab/'
    $other = Control @('open','--profile','Destination PowerShell','--new-window','--window-name','Split host')
    $otherWindow = Wait-DetachedWindow $origin
    $null = Control @('zoom-pane','--pane',"$($moved.id)",'--on')
    Expect-Focus $origin $moved.id 'PowerShell is the zoomed pane before transferring its tab'
    $before = Control @('get-tab-layout','--pane',"$($moved.id)")
    $tree = $before.layout | ConvertTo-Json -Depth 8 -Compress

    $failed = & $Cli --pid $app.Id move-tab --pane "$($ssh.id)" --window "$($ssh.window_id)" | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -cne 'Choose a different destination window') {
        throw 'A move to the source window did not fail cleanly'
    }
    $move = Control @('move-tab','--pane',"$($ssh.id)",'--window','@Split host')
    if ($move.tab_id -ne $ssh.tab_id -or $move.window_id -ne $other.window_id -or $move.active -or
        ($move.panes -join ',') -cne "$($ssh.id),$($moved.id)") { throw 'The tab moved without its exact pane IDs and order' }
    $background = Control @('get-tab-layout','--pane',"$($ssh.id)")
    if ($background.selected -or !$background.zoomed -or $background.focused_pane -ne $moved.id -or
        ($background.layout | ConvertTo-Json -Depth 8 -Compress) -cne $tree -or
        !(Control @('get-tab-layout','--pane',"$($other.pane)")).selected) {
        throw 'The background move lost the layout or changed the destination selection'
    }
    Expect-Focus $origin $anchor.id 'The first move keeps desktop focus in the source window'
    Expect-Text $ssh.id 'before-tab/'
    $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','existing-tab/')
    Expect-Text $ssh.id 'existing-tab/'

    $back = Control @('move-tab','--pane',"$($moved.id)",'--window',"$($ssh.window_id)",'--activate')
    if (!$back.active -or $back.window_id -ne $ssh.window_id -or $back.tab_id -ne $ssh.tab_id) {
        throw 'The returning tab did not become selected in its destination'
    }
    Expect-Focus $origin $moved.id 'The returned tab keeps its remembered zoomed pane'
    Close-FixtureWindow $otherWindow
    $null = Wait-Until 'only the source window remains before opening another' {
        @((Control @('list-windows')).windows).Count -eq 1
    }
    $move = Control @('move-tab','--pane',"$($moved.id)",'--new-window','--window-name','Live split')
    Assert-WindowNameAtLaunch $move.window_id 'Live split'
    $newWindow = Wait-DetachedWindow $origin
    $fresh = Control @('get-tab-layout','--pane',"$($moved.id)")
    if (!$move.active -or $move.window_id -eq $ssh.window_id -or $move.tab_id -ne $ssh.tab_id -or
        $fresh.window_id -ne $move.window_id -or !$fresh.selected -or !$fresh.zoomed -or
        $fresh.focused_pane -ne $moved.id -or ($fresh.layout | ConvertTo-Json -Depth 8 -Compress) -cne $tree) {
        throw 'Moving to a new window lost its layout, selection, or zoom'
    }
    Expect-Focus $origin $anchor.id 'The new tab window opens without stealing desktop focus'
    Expect-Text $ssh.id 'existing-tab/'
    $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','new-tab/')
    Expect-Text $ssh.id 'new-tab/'
    Send-Line $moved.id ('"same-shell=" + (("$PID/" + $global:WindowNonce) -ceq "' + $localIdentity + '")')
    Expect-Text $moved.id 'same-shell=True'

    $last = & $Cli --pid $app.Id move-tab --pane "$($ssh.id)" --window "$($ssh.window_id)" | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $last.ok -or $last.error -cne 'Moving the last tab would close its window' -or
        (Control @('get-tab-layout','--pane',"$($ssh.id)")).window_id -ne $move.window_id) {
        throw 'A last-tab move changed the location or closed the source window'
    }
    Close-FixtureWindow $newWindow
    Close-FixtureWindow $origin
}

function Test-ControlMove {
    Use-Window $origin
    Expect-Focus $origin $ssh.id 'SSH is foreground before moving any pane'
    Type-In $origin 'before-cli-move/'
    Expect-Text $ssh.id 'before-cli-move/'
    $initialSsh = (Control @('list')).sessions | Where-Object id -eq $ssh.id
    $local = Control @('open','--profile','Destination PowerShell','--new-window')
    $child = Wait-DetachedWindow $origin
    Expect-Text $local.pane 'PS '
    $same = & $Cli --pid $app.Id move-pane --pane "$($moved.id)" --target-pane "$($ssh.id)" --direction left | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $same.ok -or $same.error -notlike '*another tab*') {
        throw 'The command accepted a destination in the same tab'
    }
    $missing = & $Cli --pid $app.Id move-pane --pane "$($moved.id)" --target-pane 2147483647 --direction left | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $missing.ok -or $missing.error -cne 'unknown pane 2147483647') {
        throw 'The command redirected a missing destination'
    }
    $last = & $Cli --pid $app.Id move-pane --pane "$($local.pane)" --target-pane "$($ssh.id)" --direction left | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $last.ok -or $last.error -notlike '*last pane*') {
        throw 'The command let the last pane close its source window'
    }

    $inWindow = Control @('move-pane','--pane',"$($anchor.id)",'--target-pane',"$($moved.id)",'--direction','down')
    if ($inWindow.active -or $inWindow.pane -ne $anchor.id -or $inWindow.target_pane -ne $moved.id -or
        $inWindow.window_id -ne $ssh.window_id -or $inWindow.tab_id -ne $ssh.tab_id -or $inWindow.direction -cne 'down') {
        throw "Unexpected same-window move reply: $($inWindow | ConvertTo-Json -Compress)"
    }
    $null = Wait-Until 'the two PowerShell sessions share the right side of the SSH tab' {
        $panes = (Control @('list')).sessions
        $upper = $panes | Where-Object id -eq $moved.id
        $lower = $panes | Where-Object id -eq $anchor.id
        $lower.tab_id -eq $inWindow.tab_id -and $upper.visible -and $lower.visible -and
            $upper.cols -eq $lower.cols -and $upper.rows -lt $initialSsh.rows -and $lower.rows -lt $initialSsh.rows
    }
    if ((Shell-State $moved.id 'upperMove') -ne $localIdentity -or
        (Shell-State $anchor.id 'lowerMove') -ne $anchorIdentity) { throw 'The same-window move restarted PowerShell' }
    Expect-Focus $origin $ssh.id 'The same-window move keeps the active SSH pane'

    $across = Control @('move-pane','--pane',"$($ssh.id)",'--target-pane',"$($local.pane)",'--direction','right','--activate')
    $panes = (Control @('list')).sessions
    $result = $panes | Where-Object id -eq $ssh.id
    $target = $panes | Where-Object id -eq $local.pane
    if (!$across.active -or $across.pane -ne $ssh.id -or $across.window_id -ne $local.window_id -or
        $result.window_id -ne $local.window_id -or $result.tab_id -ne $target.tab_id -or
        $result.connection_generation -ne $initialSsh.connection_generation -or
        $result.ssh_transport_id -ne $initialSsh.ssh_transport_id) {
        throw 'The move reply did not preserve the live SSH connection in its target tab'
    }
    try {
        $null = Wait-Until 'the sibling selects the moved pane while the source window keeps desktop focus' {
            $windows = (Control @('list-windows')).windows
            $dest = $windows | Where-Object window_id -eq $local.window_id
            $source = $windows | Where-Object window_id -eq $ssh.window_id
            $dest.active_tab_title -ceq 'window-ssh' -and !$dest.active -and $source.active -and
                [FixtureMessages]::HasForegroundInput($origin)
        }
    } catch {
        $foreground = [TabFixtureWindows]::Describe([TabFixtureWindows]::GetForegroundWindow())
        $focus = [TabFixtureWindows]::Describe([FixtureMessages]::ForegroundFocus())
        $windows = (Control @('list-windows')).windows | ConvertTo-Json -Compress
        throw "$_ Source HWND $origin, destination HWND $child. Foreground $foreground. Keyboard focus $focus. Windows $windows"
    }
    Expect-Text $ssh.id 'before-cli-move/'
    $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','after-cli-move/')
    Expect-Text $ssh.id 'after-cli-move/'

    $back = Control @('move-pane','--pane',"$($ssh.id)",'--target-pane',"$($moved.id)",'--direction','left')
    $result = (Control @('list')).sessions | Where-Object id -eq $ssh.id
    if ($back.active -or $back.window_id -ne $ssh.window_id -or $back.tab_id -ne $ssh.tab_id -or
        $result.active -or $result.id -ne $ssh.id -or $result.connection_generation -ne $initialSsh.connection_generation) {
        throw 'The returned pane did not keep its original session and owner'
    }
    Expect-Text $ssh.id 'after-cli-move/'
    $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','returned-cli-move/')
    Expect-Text $ssh.id 'returned-cli-move/'
    Close-FixtureWindow $child
    Close-FixtureWindow $origin
}

function Test-ControlSplit {
    Expect-Focus $origin $ssh.id 'SSH is focused before the CLI splits any pane' -PrepareWindow
    $invalid = & $Cli --pid $app.Id split-pane --pane "$($moved.id)" --profile 'missing profile' --axis rows | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $invalid.ok -or $invalid.error -cne 'unknown profile missing profile' -or
        @((Control @('list')).sessions).Count -ne 3) {
        throw 'An unknown profile did not fail before changing the layout'
    }

    $beforeRows = (Control @('inspect','--pane',"$($moved.id)")).rows
    $below = Control @('split-pane','--pane',"$($moved.id)",'--profile','Destination PowerShell','--axis','rows')
    if ($below.active -or $below.window_id -ne $ssh.window_id -or $below.tab_id -ne $ssh.tab_id -or
        $below.source_pane -ne $moved.id -or $below.axis -cne 'rows') {
        throw "Unexpected row split reply: $($below | ConvertTo-Json -Compress)"
    }
    $null = Wait-Until 'the exact PowerShell half is split into rows with dimensions applied to both panes' {
        $panes = (Control @('list')).sessions
        $top = $panes | Where-Object id -eq $moved.id
        $bottom = $panes | Where-Object id -eq $below.pane
        $top.visible -and $bottom.visible -and !$bottom.active -and $top.cols -eq $bottom.cols -and
            $top.rows -lt $beforeRows -and $bottom.rows -lt $beforeRows
    }
    Expect-Text $below.pane 'PS '
    if ((Shell-State $moved.id 'splitOriginal') -ne $localIdentity -or
        (Shell-State $below.pane 'splitNew' -Init) -eq $localIdentity) { throw 'The split reused or restarted PowerShell' }

    $hidden = Control @('split-pane','--pane',"$($anchor.id)",'--profile','window-ssh','--axis','columns')
    $entries = @((Control @('list')).sessions | Where-Object tab_id -eq $anchor.tab_id)
    if ($hidden.active -or $hidden.source_pane -ne $anchor.id -or $hidden.tab_id -ne $anchor.tab_id -or
        $hidden.axis -cne 'columns' -or $entries.Count -ne 2 -or $hidden.pane -notin $entries.id -or
        @($entries | Where-Object visible).Count -ne 0) { throw 'A split in a hidden tab changed the window selection' }

    $child = Control @('open','--profile','Destination PowerShell','--new-window')
    $hwnd = Wait-DetachedWindow $origin
    $active = Control @('split-pane','--pane',"$($child.pane)",'--profile','Split PowerShell','--axis','rows','--activate')
    $childGroup = @((Control @('list')).sessions | Where-Object window_id -eq $child.window_id)
    if (!$active.active -or $active.window_id -ne $child.window_id -or
        $childGroup.Count -ne 2 -or $active.pane -notin $childGroup.id -or
        @($childGroup | Where-Object { $_.tab_id -ne $active.tab_id -or !$_.visible }).Count -ne 0) {
        throw 'The activated split did not appear in the sibling window'
    }
    $null = Wait-Until 'the sibling window selects the new pane while staying in the background' {
        $target = (Control @('list-windows')).windows | Where-Object window_id -eq $child.window_id
        $target.active_tab_title -ceq 'Split PowerShell' -and !$target.active
    }
    Expect-Focus $origin $ssh.id 'Splitting a hidden tab and activating a pane in another window preserve desktop focus'
    Type-In $origin 'source-split/'
    Expect-Text $ssh.id 'source-split/'

    $null = Control @('close-pane','--pane',"$($below.pane)")
    $stale = & $Cli --pid $app.Id split-pane --pane "$($below.pane)" --profile 'Destination PowerShell' --axis rows | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $stale.ok -or $stale.error -cne "unknown pane $($below.pane)") {
        throw 'A stale split target was redirected to a live pane'
    }

    $tab = Wait-Until 'the hidden tab retains its original header' { Find-Here $origin 'Source PowerShell' }
    $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Use-Window $origin
    Expect-Focus $origin $anchor.id 'Selecting the split tab restores its previously selected PowerShell pane'
    $null = Wait-Until 'both columns are visible with the same terminal height' {
        $panes = @((Control @('list')).sessions | Where-Object tab_id -eq $anchor.tab_id)
        $panes.Count -eq 2 -and @($panes | Where-Object visible).Count -eq 2 -and
            $panes[0].rows -eq $panes[1].rows -and [Math]::Abs($panes[0].cols - $panes[1].cols) -le 2
    }
    Expect-Text $hidden.pane 'ready'
    $null = Control @('send-text','--pane',"$($hidden.pane)",'--no-paste','split-remote/')
    Expect-Text $hidden.pane 'split-remote/'
    Close-FixtureWindow $hwnd
    Close-FixtureWindow $origin
}

function Test-ControlProfileWindows {
    Expect-Focus $origin $ssh.id 'The source SSH pane is foreground before profile discovery' -PrepareWindow
    $saved = Control @('list-profiles')
    $remoteEntry = $saved.profiles | Where-Object name -ceq 'window-ssh'
    $localEntry = $saved.profiles | Where-Object name -ceq 'Destination PowerShell'
    $wsl = $saved.profiles | Where-Object name -ceq 'Fixture WSL'
    $target = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'window-ssh'
    if ($saved.startup_profile -cne 'Destination PowerShell' -or
        ($saved.profiles[0..2].name -join ',') -cne 'Destination PowerShell,Fixture WSL,window-ssh' -or
        $remoteEntry.backend -cne 'ssh' -or !$remoteEntry.pinned -or
        $remoteEntry.host -cne $target.host -or $remoteEntry.user -cne $target.user -or $remoteEntry.port -ne $target.port -or
        $localEntry.backend -cne 'local' -or $null -ne $localEntry.wsl_distribution -or
        $wsl.backend -cne 'local' -or $wsl.wsl_distribution -cne 'Fixture') {
        throw "Unexpected saved profile listing: $($saved | ConvertTo-Json -Depth 5 -Compress)"
    }
    if ((($remoteEntry.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'backend,host,name,pinned,port,user' -or
        (($localEntry.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'backend,name,pinned,wsl_distribution') {
        throw 'Profile discovery returned fields beyond its public launch metadata'
    }
    $failed = & $Cli --pid $app.Id open --profile 'missing profile' --new-window | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -cne 'unknown profile missing profile') {
        throw 'Opening a missing profile did not report the profile name'
    }
    $invalidGrid = & $Cli --pid $app.Id open --profile 'window-ssh' --new-window --cols 0 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $invalidGrid.ok -or $invalidGrid.error -notlike '*columns*') {
        throw 'A new profile window accepted an invalid grid'
    }
    if (@((Control @('list-windows')).windows).Count -ne 1) { throw 'An invalid launch opened a window' }

    $local = Control @('open','--profile','Destination PowerShell','--new-window')
    $localWindow = Wait-DetachedWindow $origin
    $null = Wait-Until 'PowerShell restores its saved cell grid in a background window' {
        $grid = Control @('inspect','--pane',"$($local.pane)")
        $grid.cols -eq 96 -and $grid.rows -eq 28
    }
    Expect-Text $local.pane 'PS '
    $freshLocal = Shell-State $local.pane 'cliFreshLocal' -Init
    if (!$local.active -or $freshLocal -in $localIdentity,$anchorIdentity) {
        throw 'The new window did not create and select an independent PowerShell process'
    }
    Expect-Focus $origin $ssh.id 'Restoring saved profile geometry leaves desktop focus alone'
    $localId = "$($local.window_id)"
    $name = 'Background ' + [char]0x0394
    $rename = @('rename-window','--window',$localId,'--name',$name)
    $null = [TabFixtureWindows]::ShowWindowAsync($localWindow, 7)
    $null = Wait-Until 'the PowerShell window is minimized' { [TabFixtureWindows]::IsIconic($localWindow) }
    $beforeName = (Control @('list-windows')).windows | Where-Object window_id -eq $local.window_id
    $matchPath = Join-Path $State 'window-match.json'
    $waiter = Start-Process -FilePath $Cli -WindowStyle Hidden -PassThru -RedirectStandardOutput $matchPath -ArgumentList @(
        '--pid',"$($app.Id)",'find-window','--name',('"' + $name + '"'),'--timeout','8'
    )
    # Cover the delayed profile placement before testing changes sent over the pipe.
    Start-Sleep -Milliseconds 600
    if (![TabFixtureWindows]::IsIconic($localWindow)) { throw 'A delayed launch restored the window before the rename request' }
    $named = Control $rename
    if (!$waiter.WaitForExit(12000)) { throw 'find-window did not return after the rename' }
    $waiter.WaitForExit()
    $matchReply = Get-Content -Raw -Encoding UTF8 $matchPath | ConvertFrom-Json
    if (!$matchReply.ok -or $matchReply.result.window_id -ne $local.window_id -or
        !$matchReply.result.minimized -or $matchReply.result.active) {
        throw "Unexpected window match $(Get-Content -Raw $matchPath)"
    }
    if (!$named.changed -or $named.name -cne $name -or $named.window_id -ne $local.window_id -or
        (Control $rename).changed) { throw 'The background window rename was not exact and idempotent' }
    $listing = (Control @('list-windows')).windows | Where-Object name -ceq $name
    if (!$listing.minimized -or $listing.active -or $listing.window_id -ne $local.window_id -or
        $listing.active_tab_title -cne $beforeName.active_tab_title) {
        throw "Unexpected change to minimized PowerShell. Before $($beforeName | ConvertTo-Json -Compress) after $($listing | ConvertTo-Json -Compress)"
    }
    $null = Wait-Until 'the renamed native caption includes the existing active tab' {
        [TabFixtureWindows]::Title($localWindow).Contains($name)
    }
    $reset = Control @('rename-window','--window',('@' + $name),'--reset')
    if (!$reset.changed -or $null -ne $reset.name -or ![TabFixtureWindows]::IsIconic($localWindow)) {
        throw 'Resetting a name should leave the target minimized'
    }
    Expect-Focus $origin $ssh.id 'Naming a background window keeps keyboard focus in the source'
    $missing = & $Cli --pid $app.Id find-window --name $name | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $missing.error -notlike '*no window named*') {
        throw 'find-window should forget a cleared name immediately'
    }

    $consoleName = 'Build ' + [char]0x0394
    $remote = Control @('open','--profile','window-ssh','--new-window','--window-name',$consoleName,'--cols','88','--rows','27')
    Assert-WindowNameAtLaunch $remote.window_id $consoleName
    $null = Control @('rename-window','--window',$localId,'--name',$consoleName)
    $duplicate = & $Cli --pid $app.Id find-window --name $consoleName --timeout 3 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $duplicate.error -notlike '*multiple windows*') {
        throw 'find-window should reject duplicate names even with a timeout'
    }
    $ambiguous = & $Cli --pid $app.Id rename-window --window ('@' + $consoleName) --reset | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $ambiguous.error -notlike '*multiple windows*' -or
        @((Control @('list-windows')).windows | Where-Object name -ceq $consoleName).Count -ne 2) {
        throw 'An ambiguous name must never dispatch a rename'
    }
    $null = Control @('rename-window','--window',$localId,'--reset')
    $resolved = Control @('find-window','--name',$consoleName)
    if ($resolved.window_id -ne $remote.window_id -or $resolved.name -cne $consoleName) {
        throw 'find-window should resolve the unique SSH window after clearing the duplicate'
    }
    $remoteWindow = Wait-Until 'a third same-process HWND for SSH' {
        [TabFixtureWindows]::OwnedBy($app.Id) | Where-Object { $_ -notin @($origin,$localWindow) }
    }
    $null = Wait-Until 'the new SSH window title includes the requested name' {
        [TabFixtureWindows]::Title($remoteWindow).Contains($consoleName)
    }
    if ($remote.window_id -in @($ssh.window_id,$local.window_id) -or
        !$remote.active -or $remote.cols -ne 88 -or $remote.rows -ne 27) {
        throw "Unexpected SSH open reply: $($remote | ConvertTo-Json -Compress)"
    }
    $windowDetails = (Control @('list-windows')).windows | Where-Object window_id -eq $remote.window_id
    if ($windowDetails.pane_count -ne 1 -or $windowDetails.active -or
        $windowDetails.active_tab_title -cne 'window-ssh') {
        throw 'The SSH window was not ready with the named profile when the CLI returned'
    }
    $null = Wait-Until 'the SSH canvas keeps the requested grid' {
        $grid = Control @('inspect','--pane',"$($remote.pane)")
        $grid.cols -eq 88 -and $grid.rows -eq 27
    }
    Expect-Text $remote.pane 'ready'
    $null = Control @('send-text','--pane',"$($remote.pane)",'--no-paste','fresh-profile/')
    Expect-Text $remote.pane 'fresh-profile/'
    Expect-Focus $origin $ssh.id 'Creating both new profile windows preserves the original keyboard focus'
    Type-In $origin 'source-profile/'
    Expect-Text $ssh.id 'source-profile/'

    Close-FixtureWindow $origin
    $null = Wait-Until 'both new profile windows retain the same pipe after closing the source' {
        $panes = @((Control @('list')).sessions)
        $panes.Count -eq 2 -and $remote.pane -in $panes.id -and $local.pane -in $panes.id
    }
    Close-FixtureWindow $localWindow
    $null = Wait-Until 'the remaining SSH window still owns the control pipe' {
        $windows = @((Control @('list-windows')).windows)
        $windows.Count -eq 1 -and $windows[0].window_id -eq $remote.window_id
    }
    $failed = & $Cli --pid $app.Id rename-window --window $localId --name Stale | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike "*unknown window $localId*" -or
        (Control @('list-windows')).windows.name -eq 'Stale') { throw 'A closed window ID changed a different window' }
    Close-FixtureWindow $remoteWindow
}

function Test-ControlRepairWorkspace {
    Expect-Focus $origin $ssh.id 'The source has focus before repairing a recipe' -PrepareWindow
    $other = Control @('open','--profile','Destination PowerShell','--new-window')
    $otherWindow = Wait-DetachedWindow $origin
    $targetId = "$($other.window_id)"
    $missing = 'missing-window-profile'
    $before = Control @('get-workspace','--name','broken-copy','--window',$targetId)
    if (($before.profile_check.missing_ssh_profiles -join ',') -cne $missing) {
        throw 'The broken fixture did not show the missing profile'
    }
    $catalog = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
    $original = [IO.File]::ReadAllText($catalog)
    $failed = & $Cli --pid $app.Id repair-workspace --window $targetId --name 'broken-copy' --replace $missing 'Destination PowerShell' | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*Destination PowerShell*') {
        throw 'The repair accepted a local profile as an SSH replacement'
    }
    $failed = & $Cli --pid $app.Id repair-workspace --window $targetId --name 'broken-copy' --replace $missing 'window-ssh' --replace 'unused-name' 'window-ssh' | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*no longer in the layout*' -or
        [IO.File]::ReadAllText($catalog) -cne $original) {
        throw 'An invalid replacement list changed the saved layout'
    }
    $failed = & $Cli --pid $app.Id repair-workspace --window $targetId --name 'two-windows' --replace 'window-ssh' 'no-such-profile' | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*available again*' -or
        [IO.File]::ReadAllText($catalog) -cne $original) {
        throw 'Repair changed an SSH profile that still exists'
    }

    $repair = Control @('repair-workspace','--window',$targetId,'--name','broken-copy','--replace',$missing,'window-ssh')
    if ($repair.name -cne 'broken-copy' -or $repair.window_id -ne $other.window_id -or $repair.updated_panes -ne 1 -or
        $repair.replacements.$missing -cne 'window-ssh') {
        throw 'The repair did not report the exact saved mapping and pane count'
    }
    $after = Control @('get-workspace','--name','broken-copy','--window',$targetId)
    $nodes = $before.tabs[0].layout
    $nodes[$nodes[0].first].source.profile = 'window-ssh'
    if ($after.profile_check.missing_ssh_profiles.Count -ne 0 -or $after.active_tab -ne $before.active_tab -or
        ($after.tabs | ConvertTo-Json -Depth 8 -Compress) -cne ($before.tabs | ConvertTo-Json -Depth 8 -Compress) -or
        @((Control @('list')).sessions).Count -ne 4) {
        throw 'Repair changed the geometry, selection or live session count'
    }
    Expect-Focus $origin $ssh.id 'Repair leaves the source window focused'
    $open = Control @('open-workspace','--window',$targetId,'--name','broken-copy','--activate')
    $remote = $open.tabs[0].panes[0]
    if (!$open.active -or $open.workspace_active_pane -ne $remote -or $remote -eq $ssh.id) {
        throw 'The repaired saved split did not restore its own selected SSH pane'
    }
    Expect-Text $remote 'ready'
    Expect-Text $open.tabs[0].panes[1] 'PS '
    $null = Control @('send-text','--pane',"$remote",'--no-paste','cli-repaired/')
    Expect-Text $remote 'cli-repaired/'
    Expect-Focus $origin $ssh.id 'Restoring the repaired recipe keeps the original SSH pane focused'
    Type-In $origin 'repair-source/'
    Expect-Text $ssh.id 'repair-source/'
    Close-FixtureWindow $otherWindow
    Close-FixtureWindow $origin
}

function Test-ControlSaveWorkspace {
    Expect-Focus $origin $ssh.id 'SSH is selected before building the workspace' -PrepareWindow
    $name = 'CLI saved Ops'
    $catalog = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
    $null = Control @('resize-split','--pane',"$($ssh.id)",'--target-pane',"$($moved.id)",'--percent','62.5')
    $null = Control @('focus-pane','--pane',"$($moved.id)")
    Run-WindowCommand $origin ('Workspaces' + [char]0x2026)
    $null = Wait-Until 'workspace manager is selected in the source window' {
        Find-Here $origin 'Workspace name'
    }

    $other = Control @('open','--profile','Destination PowerShell','--new-window')
    $otherWindow = Wait-DetachedWindow $origin
    Expect-Focus $otherWindow $other.pane 'The other window has focus before saving' -PrepareWindow
    $beforeSave = @((Control @('list')).sessions).Count
    $save = Control @('save-workspace','--window',"$($ssh.window_id)",'--name',$name)
    if ($save.name -cne $name -or $save.window_id -ne $ssh.window_id -or $save.tab_count -ne 2 -or
        $save.pane_count -ne 3 -or @((Control @('list')).sessions).Count -ne $beforeSave) {
        throw 'Saving did not capture only the source terminal tabs and leave the sessions live'
    }
    $null = Wait-Until 'the open workspace manager sees the new CLI save' {
        Find-Here $origin "Switch to workspace $name"
    }
    Expect-Focus $otherWindow $other.pane 'Saving in a background window preserves desktop focus'
    $claims = (Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json).workspace_windows
    $claim = $claims | Where-Object window_id -eq $ssh.window_id
    if (!$claim.workspace -or ($claims | Where-Object window_id -eq $other.window_id)) {
        throw 'Save did not register the explicitly targeted window'
    }
    $saved = (Control @('list-workspaces')).workspaces | Where-Object name -ceq $name
    if ($saved.tab_count -ne 2 -or $saved.pane_count -ne 3) { throw 'The saved workspace is missing from the catalog' }

    $beforeFailure = [IO.File]::ReadAllText($catalog)
    $failed = & $Cli --pid $app.Id save-workspace --window "$($other.window_id)" --name $name | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*already exists*') {
        throw 'Saving a second layout to the same name did not fail cleanly'
    }
    $failed = & $Cli --pid $app.Id save-workspace --window 999999 --name 'Invalid target' | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -cne 'unknown window 999999' -or
        [IO.File]::ReadAllText($catalog) -cne $beforeFailure) {
        throw 'A failed save changed the workspace catalog'
    }
    $renamed = 'CLI Production Ops'
    $failed = & $Cli --pid $app.Id rename-workspace --name $name --to 'two-windows' | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*already exists*') {
        throw 'Rename did not reject an existing workspace name'
    }
    $failed = & $Cli --pid $app.Id rename-workspace --name $renamed --to $name | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*Unknown workspace*' -or
        [IO.File]::ReadAllText($catalog) -cne $beforeFailure) {
        throw 'A failed rename changed the workspace catalog'
    }
    $preview = Control @('get-workspace','--name',$name)
    $rename = Control @('rename-workspace','--name',$name,'--to',$renamed)
    $names = (Control @('list-workspaces')).workspaces.name
    if ($rename.old_name -cne $name -or $rename.name -cne $renamed -or $names -ccontains $name -or
        $names -cnotcontains $renamed -or @((Control @('list')).sessions).Count -ne $beforeSave) {
        throw 'Rename did not update the catalog in place'
    }
    $preview.name = $renamed
    $afterRename = Control @('get-workspace','--name',$renamed)
    if ((ConvertTo-Json -InputObject $afterRename -Depth 12 -Compress) -cne
        (ConvertTo-Json -InputObject $preview -Depth 12 -Compress)) {
        throw 'Rename changed the workspace layout'
    }
    $afterClaim = (Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json).workspace_windows |
        Where-Object window_id -eq $ssh.window_id
    if ($afterClaim.workspace -cne $claim.workspace) { throw 'Rename changed the open workspace registration' }
    Expect-Focus $otherWindow $other.pane 'Renaming a saved workspace leaves the foreground window focused'
    Close-FixtureWindow $otherWindow
    $null = Wait-Until 'the temporary foreground window has closed' {
        @((Control @('list-windows')).windows).Count -eq 1
    }
    $null = Control @('focus-pane','--pane',"$($ssh.id)")
    Expect-Focus $origin $ssh.id 'The original SSH pane remains live after saving' -PrepareWindow
    Type-In $origin 'source-saved/'
    Expect-Text $ssh.id 'source-saved/'

    $reopened = Control @('open-workspace','--new-window','--name',$renamed)
    $copy = Wait-DetachedWindow $origin
    $freshSsh = $reopened.tabs[0].panes[0]
    $freshShell = $reopened.tabs[0].panes[1]
    $layout = Control @('get-tab-layout','--pane',"$freshSsh")
    if ($reopened.tabs.Count -ne 2 -or $reopened.tabs[1].panes.Count -ne 1 -or
        $reopened.workspace_active_pane -ne $freshShell -or $freshSsh -eq $ssh.id -or $freshShell -eq $moved.id -or
        !$layout.selected -or $layout.focused_pane -ne $freshShell -or $layout.layout[0].ratio -ne 0.625) {
        throw 'Reopening did not restore the saved ratio and remembered pane with fresh sessions'
    }
    $copyClaim = (Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json).workspace_windows |
        Where-Object window_id -eq $reopened.window_id
    if ($copyClaim.workspace -cne $claim.workspace) { throw 'The reopened window has a different workspace identity' }
    Expect-Focus $origin $ssh.id 'Reopening the saved workspace leaves the original window focused'
    Expect-Text $freshSsh 'ready'
    Expect-Text $freshShell 'PS '
    $null = Control @('send-text','--pane',"$freshSsh",'--no-paste','restored-save/')
    Expect-Text $freshSsh 'restored-save/'
    Close-FixtureWindow $copy
    Close-FixtureWindow $origin
}

function Test-ControlCommandReference {
    $before = Control @('list-tabs','--window',"$($ssh.window_id)")
    $local = Control @('open','--profile','Destination PowerShell','--new-window')
    $child = Wait-DetachedWindow $origin
    Expect-Text $local.pane 'PS '
    Expect-Focus $child $local.pane 'PowerShell has focus before opening the SSH manual' -PrepareWindow

    $remote = Control @('open-command-reference','fleet route','--window',"$($ssh.window_id)")
    if ($remote.window_id -ne $ssh.window_id -or $remote.command -cne 'fleet-route' -or
        $remote.platform -cne 'linux') {
        throw "The background lookup picked the wrong manual: $($remote | ConvertTo-Json -Compress)"
    }
    $null = Wait-Until 'the private Linux manual is visible in the background window' {
        Find-Here $origin 'Linux fleet runbook'
    }
    Expect-Focus $child $local.pane 'The background manual leaves the PowerShell window focused'
    $after = Control @('list-tabs','--window',"$($ssh.window_id)")
    if ((ConvertTo-Json -InputObject $after -Depth 12 -Compress) -cne
        (ConvertTo-Json -InputObject $before -Depth 12 -Compress)) {
        throw 'Opening the manual changed the selected SSH tab or its layout'
    }

    $default = Control @('open-command-reference','Get-ChildItem')
    if ($default.window_id -ne $local.window_id -or $default.command -cne 'get-childitem' -or
        $default.platform -cne 'windows') {
        throw 'The default window lookup did not use the active PowerShell pane'
    }
    $field = Wait-Until 'the foreground manual search box' { Find-Here $child 'Search command reference' }
    if ($field.Current.HasKeyboardFocus) { throw 'Opening the foreground manual focused the search box' }

    $portable = Control @('open-command-reference','git checkout','--window',"$($local.window_id)",'--platform','linux')
    if ($portable.window_id -ne $local.window_id -or $portable.command -cne 'git-checkout' -or
        $portable.platform -cne 'common') {
        throw 'The explicit Linux lookup did not fall back to the Common manual'
    }
    $missing = & $Cli --pid $app.Id open-command-reference 'no fixture manual' --window "$($local.window_id)" | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $missing.ok -or $missing.error -notlike 'No offline manual*') {
        throw 'A missing manual did not return a failed JSON reply'
    }
    $badWindow = & $Cli --pid $app.Id open-command-reference 'git checkout' --window 999999 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $badWindow.ok -or $badWindow.error -cne 'unknown window 999999') {
        throw 'An unknown window did not return a failed JSON reply'
    }
    $null = Wait-Until 'the last successful lookup remains open' {
        $field = Find-Here $child 'Search command reference'
        $field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'git-checkout'
    }
    Expect-Focus $child $local.pane 'The PowerShell pane keeps focus after opening the manual'
    $null = Shell-State $local.pane 'manualKeyboard' $child -Init
    Close-FixtureWindow $child
    Close-FixtureWindow $origin
}

function Test-ControlWorkspace {
    $window = $origin
    $field = Open-ProfileWindowPicker $origin -FromPalette
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Destination PowerShell')
    $null = Wait-Until 'local profile to open in the destination window' {
        Find-Here $origin ('Destination PowerShell ' + [char]0x00b7 + ' Local')
    }
    Press-Key 13
    $child = Wait-DetachedWindow $origin
    $initialChild = Wait-Until 'the destination window has a local terminal' {
        (Control @('list')).sessions | Where-Object label -eq 'Destination PowerShell'
    }
    $targetId = $initialChild.window_id
    # ChildActivation::advance can reclaim focus from the opener for 600 ms.
    # Let the interactive handoff settle before establishing the CLI baseline.
    Expect-Focus $child $initialChild.id 'The interactive profile launch activates the destination window' -StableMilliseconds 600
    Expect-Focus $origin $ssh.id 'The source SSH pane is foreground before workspace restore' -PrepareWindow

    $catalog = @((Control @('list-workspaces')).workspaces)
    $mixed = $catalog | Where-Object name -ceq 'two-windows'
    if ($catalog.Count -ne 3 -or $mixed.tab_count -ne 2 -or $mixed.pane_count -ne 3) {
        throw "Unexpected workspace catalog: $($catalog | ConvertTo-Json -Compress)"
    }
    $preview = Control @('get-workspace','--name','two-windows')
    $split = $preview.tabs[0]
    $nodes = $split.layout
    if ($preview.name -cne 'two-windows' -or $preview.active_tab -ne 0 -or $preview.tabs.Count -ne 2 -or
        $preview.required_ssh_profiles.Count -ne 1 -or $preview.required_ssh_profiles[0] -cne 'window-ssh' -or
        $null -ne $preview.profile_check -or $split.title -cne 'Cockpit tools' -or $split.focused_slot -ne 1 -or
        $nodes.Count -ne 3 -or $nodes[0].axis -cne 'columns' -or $nodes[0].ratio -ne 0.375 -or
        $nodes[$nodes[0].first].slot -ne $split.focused_slot -or $nodes[$nodes[0].first].source.kind -cne 'ssh_profile' -or
        $nodes[$nodes[0].second].source.kind -cne 'local' -or $nodes[$nodes[0].second].source.profile -cne 'Moved PowerShell') {
        throw "Unexpected saved workspace preview: $($preview | ConvertTo-Json -Depth 8 -Compress)"
    }
    $check = (Control @('get-workspace','--name','two-windows','--window',"$targetId")).profile_check
    $broken = Control @('get-workspace','--name','broken-copy','--window',"$targetId")
    if ($check.window_id -ne $targetId -or $check.missing_ssh_profiles.Count -ne 0 -or
        $broken.profile_check.window_id -ne $targetId -or
        ($broken.profile_check.missing_ssh_profiles -join ',') -cne 'missing-window-profile') {
        throw 'The destination profile check did not distinguish present and missing SSH profiles'
    }
    $localPreview = Control @('get-workspace','--name','Local Ops','--window',"$targetId")
    if ($localPreview.required_ssh_profiles.Count -ne 0 -or $localPreview.profile_check.missing_ssh_profiles.Count -ne 0) {
        throw 'An embedded local shell was incorrectly treated as a required SSH profile'
    }
    $unknown = & $Cli --pid $app.Id get-workspace --name 'unlisted recipe' | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $unknown.ok -or $unknown.error -cne 'Unknown workspace unlisted recipe') {
        throw 'Previewing an unknown workspace did not return a lookup error'
    }
    $target = (Control @('list-windows')).windows | Where-Object window_id -eq $targetId
    if ($target.tab_count -ne 1 -or $target.pane_count -ne 1) { throw 'Preview opened tabs in the destination' }
    Expect-Focus $origin $ssh.id 'Workspace previews leave desktop focus alone'

    $failed = & $Cli --pid $app.Id open-workspace --window "$targetId" --name 'broken-copy' | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*missing-window-profile*') {
        throw 'Opening a workspace with a missing profile did not report the profile'
    }
    $target = (Control @('list-windows')).windows | Where-Object window_id -eq $targetId
    if ($target.tab_count -ne 1 -or $target.pane_count -ne 1) {
        throw 'The failed restore appended a partial layout'
    }

    $null = Control @('rename-window','--window',"$targetId",'--name','Workspace target')
    $restored = Control @('open-workspace','--window','@Workspace target','--name','two-windows')
    $remote = $restored.tabs[0].panes[0]
    $local = $restored.tabs[0].panes[1]
    if ($restored.name -cne 'two-windows' -or $restored.window_id -ne $targetId -or $restored.active -or
        @($restored.tabs).Count -ne 2 -or @($restored.tabs[0].panes).Count -ne 2 -or
        @($restored.tabs[1].panes).Count -ne 1 -or $restored.workspace_active_pane -ne $remote) {
        throw "Unexpected workspace restore reply: $($restored | ConvertTo-Json -Depth 5 -Compress)"
    }
    $null = Wait-Until 'the destination keeps its selection while restoring the workspace' {
        $target = (Control @('list-windows')).windows | Where-Object window_id -eq $targetId
        $target.active_tab_title -ceq 'Destination PowerShell' -and $target.tab_count -eq 3 -and $target.pane_count -eq 4
    }
    $panes = @((Control @('list')).sessions | Where-Object {
        $_.window_id -eq $targetId -and $_.tab_id -eq $restored.tabs[0].tab_id
    })
    if ($panes.Count -ne 2 -or $remote -notin $panes.id -or $local -notin $panes.id) {
        throw 'The returned split pane IDs do not belong to the restored tab in the destination'
    }
    Expect-Text $remote 'ready'
    Expect-Text $local 'PS '
    $null = Shell-State $local 'workspaceCliLocal' -Init
    $null = Control @('send-text','--pane',"$remote",'--no-paste','targeted-workspace/')
    Expect-Text $remote 'targeted-workspace/'

    $selected = Control @('open-workspace','--window',"$targetId",'--name','Local Ops','--activate')
    if (!$selected.active -or $selected.workspace_active_pane -ne $selected.tabs[0].panes[0]) {
        throw 'Activation did not return the saved active pane'
    }
    $null = Wait-Until 'the restored local tab is selected in the background window' {
        $target = (Control @('list-windows')).windows | Where-Object window_id -eq $targetId
        $selectedPane = (Control @('list')).sessions | Where-Object id -eq $selected.workspace_active_pane
        $target.active_tab_title -ceq 'Local Ops shell' -and !$target.active -and $selectedPane.visible
    }
    Expect-Focus $origin $ssh.id 'Restoring and activating a workspace leaves desktop focus alone'
    Type-In $origin 'original-workspace/'
    Expect-Text $ssh.id 'original-workspace/'
    Close-FixtureWindow $child
    Close-FixtureWindow $origin
}

function Test-ControlWorkspaceWindow {
    Use-Window $origin
    $sourceSplit = Wait-Until 'original SSH split' { Find-Here $origin 'Cockpit tools' }
    $sourceSplit.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Expect-Focus $origin $ssh.id 'The source SSH pane is foreground before the CLI opens a window' -PrepareWindow

    $background = Control @('open-workspace','--new-window','--name','Background local')
    $backgroundWindow = Wait-DetachedWindow $origin
    Expect-Text $background.workspace_active_pane 'PS '
    Expect-Focus $origin $ssh.id 'The local workspace opens without activation'
    Close-FixtureWindow $backgroundWindow
    $null = Wait-Until 'closing an unactivated window leaves the original pipe running' {
        $handles = [TabFixtureWindows]::OwnedBy($app.Id)
        $handles.Count -eq 1 -and $handles -contains $origin -and @((Control @('list')).sessions).Count -eq 3
    }

    $failed = & $Cli --pid $app.Id open-workspace --new-window --name 'broken-copy' | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*missing-window-profile*') {
        throw 'Opening an invalid workspace in a new window did not name the missing profile'
    }
    if (@((Control @('list-windows')).windows).Count -ne 1 -or @((Control @('list')).sessions).Count -ne 3) {
        throw 'An invalid workspace added a window or panes'
    }

    $restored = Control @('open-workspace','--new-window','--name','two-windows','--window-name','Fleet review')
    Assert-WindowNameAtLaunch $restored.window_id 'Fleet review'
    $id = $restored.window_id
    $remote = $restored.tabs[0].panes[0]
    $shell = $restored.tabs[0].panes[1]
    $selected = $restored.tabs[1].panes[0]
    if ($id -eq $ssh.window_id -or !$restored.active -or $restored.workspace_active_pane -ne $selected -or
        @($restored.tabs).Count -ne 2 -or @($restored.tabs[0].panes).Count -ne 2 -or
        @($restored.tabs[1].panes).Count -ne 1) {
        throw "Unexpected new workspace reply: $($restored | ConvertTo-Json -Depth 5 -Compress)"
    }
    $child = Wait-DetachedWindow $origin
    $null = Wait-Until 'the background window lays out its native tabs without activation' {
        $tab = Find-Here $child 'Source PowerShell' ([System.Windows.Automation.ControlType]::TabItem)
        $tab -and $tab.Current.BoundingRectangle.Width -gt 0
    }
    Expect-Focus $origin $ssh.id 'The new workspace leaves keyboard focus on the source SSH pane'
    $windows = @((Control @('list-windows')).windows)
    $copy = $windows | Where-Object window_id -eq $id
    if ($windows.Count -ne 2 -or $copy.tab_count -ne 2 -or $copy.pane_count -ne 3 -or
        $copy.active -or $copy.active_tab_title -cne 'Source PowerShell') {
        throw 'The new window was not ready with the saved selection when the CLI returned'
    }
    $claims = @((Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json).workspace_windows |
        Where-Object window_id -in @($ssh.window_id,$id))
    if ($claims.Count -ne 2 -or @($claims.workspace | Select-Object -Unique).Count -ne 1 -or !$claims[0].workspace) {
        throw 'The new window did not register its workspace identity'
    }
    Expect-Text $selected 'PS '
    Expect-Text $shell 'PS '
    if ((Shell-State $selected 'workspaceWindowCli' -Init) -eq $anchorIdentity) {
        throw 'The CLI workspace reused the original PowerShell process'
    }
    Type-In $origin 'source-stays-focused/'
    Expect-Text $ssh.id 'source-stays-focused/'

    Close-FixtureWindow $origin
    $null = Wait-Until 'the new workspace retains all sessions and the shared control pipe' {
        $panes = @((Control @('list')).sessions)
        $panes.Count -eq 3 -and $remote -in $panes.id -and $shell -in $panes.id -and
            $selected -in $panes.id -and @($panes | Where-Object window_id -ne $id).Count -eq 0
    }
    Use-Window $child
    $childSplit = Wait-Until 'native split tab in the window opened from the CLI' { Find-Here $child 'Cockpit tools' }
    $childSplit.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'the restored SSH split is active and its window can take focus' {
        $pane = (Control @('list')).sessions | Where-Object id -eq $remote
        if ($pane.active -and $pane.visible) {
            Use-Window $child
            [FixtureMessages]::HasForegroundInput($child)
        }
    }
    Expect-Text $remote 'ready'
    Type-In $child 'new-window/'
    Expect-Text $remote 'new-window/'
    Close-FixtureWindow $child
}

function Test-RepairWorkspace {
    $window = $origin
    Run-WindowCommand $origin ('Workspaces' + [char]0x2026)
    Invoke-WorkspaceButton $origin 'Open workspace broken-copy in new window'
    $null = Wait-Until 'the saved layout is initially unable to resolve its profile' {
        Find-Here $origin 'Unknown workspace profile missing-window-profile'
    }
    Invoke-WorkspaceButton $origin 'Manage workspace broken-copy'
    Invoke-WorkspaceButton $origin ('Repair SSH profiles' + [char]0x2026)
    $selector = 'Replacement for missing-window-profile'
    $null = Wait-Until 'replacement is shown for the missing profile' {
        Find-Here $origin $selector
    }
    if ((Find-Here $origin 'Save replacements').Current.IsEnabled) {
        throw 'The repair offers to save before a replacement is selected'
    }
    $options = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).profiles.'window-ssh'
    $option = 'window-ssh ' + [char]0x00b7 + " $($options.user)@$($options.host):$($options.port)"
    Select-NativeComboItem $selector $option -Close
    $null = Wait-Until 'the repair is enabled after selection' {
        (Find-Here $origin 'Save replacements').Current.IsEnabled
    }
    Invoke-WorkspaceButton $origin 'Save replacements'
    $null = Wait-Until 'the repaired layout is saved' { Find-Here $origin 'Saved repaired layout broken-copy' }
    $catalog = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
    $saved = (Get-Content -LiteralPath $catalog -Raw | ConvertFrom-Json).workspaces
    $restored = $saved.'broken-copy'
    $original = $saved.'two-windows'
    if (!$restored -or ($restored | ConvertTo-Json -Depth 12 -Compress) -cne
        ($original | ConvertTo-Json -Depth 12 -Compress) -or
        @((Control @('list')).sessions).Count -ne 3 -or [TabFixtureWindows]::OwnedBy($app.Id).Count -ne 1) {
        throw 'Repair changed the saved layout or opened sessions'
    }

    Open-FixtureWorkspaceWindow $origin 'broken-copy'
    $child = Wait-DetachedWindow $origin
    $opened = @(Wait-Until 'the repaired layout opens both tabs and all three panes' {
        $new = @((Control @('list')).sessions | Where-Object window_id -ne $ssh.window_id)
        if ($new.Count -eq 3 -and @($new.tab_id | Sort-Object -Unique).Count -eq 2) { $new }
    })
    $repairedSsh = $opened | Where-Object label -eq 'window-ssh'
    $repairedLocal = $opened | Where-Object label -eq 'Moved PowerShell'
    if ($repairedSsh.tab_id -ne $repairedLocal.tab_id -or $repairedSsh.tab_title -cne 'Cockpit tools') {
        throw 'The repaired SSH pane lost its split or tab title'
    }
    Expect-Focus $child $repairedSsh.id 'The repaired SSH pane receives the saved focus' -RecoverExternalFocus
    Expect-Text $repairedSsh.id 'ready'
    Expect-Text $repairedLocal.id 'PS '
    Type-In $child 'repaired-ssh/'
    Expect-Text $repairedSsh.id 'repaired-ssh/'
    Close-FixtureWindow $child
    Use-Window $origin
    $select = [System.Windows.Automation.SelectionItemPattern]::Pattern
    (Find-Here $origin 'Cockpit tools').GetCurrentPattern($select).Select()
    Expect-Focus $origin $ssh.id 'The original SSH pane is still usable'
    Type-In $origin 'original-ssh/'
    Expect-Text $ssh.id 'original-ssh/'
    Close-FixtureWindow $origin
}

function Test-CopySavedWorkspace {
    $workspaceCommand = 'Workspaces' + [char]0x2026
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $select = [System.Windows.Automation.SelectionItemPattern]::Pattern
    $catalog = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
    $original = (Get-Content -Raw -LiteralPath $catalog | ConvertFrom-Json).workspaces.'two-windows'
    $originalClaim = Wait-Until 'the original saved workspace claim' {
        (Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json).workspace_windows |
            Where-Object { $_.window_id -eq $ssh.window_id -and $_.workspace }
    }
    Run-WindowCommand $origin $workspaceCommand
    Invoke-WorkspaceButton $origin 'Manage workspace two-windows'
    Invoke-WorkspaceButton $origin 'Duplicate saved workspace'
    $field = Wait-Until 'the unused name is suggested for the saved copy' {
        $entry = Find-Here $origin 'Workspace copy name'
        if ($entry -and $entry.GetCurrentPattern($value).Current.Value -ceq 'two-windows copy 2') { $entry }
    }
    Invoke-WorkspaceButton $origin 'Cancel'
    Invoke-WorkspaceButton $origin 'Duplicate saved workspace'
    $field = Wait-Until 'the copy name field reopens' { Find-Here $origin 'Workspace copy name' }
    $field.GetCurrentPattern($value).SetValue('two-windows')
    $null = Wait-Until 'copying onto the original name is disabled' {
        $save = Find-Here $origin 'Save workspace copy'
        $save -and !$save.Current.IsEnabled
    }
    $field = Find-Here $origin 'Workspace copy name'
    $field.GetCurrentPattern($value).SetValue('two-windows copy')
    Invoke-WorkspaceButton $origin 'Save workspace copy'
    $null = Wait-Until 'an occupied destination name is refused' {
        Find-Here $origin 'Workspace two-windows copy already exists'
    }
    $copyName = 'Cockpit sandbox'
    $field = Find-Here $origin 'Workspace copy name'
    $field.GetCurrentPattern($value).SetValue($copyName)
    Invoke-WorkspaceButton $origin 'Save workspace copy'
    $null = Wait-Until 'the copy and original appear in the saved list' {
        (Find-Here $origin "Duplicated two-windows as $copyName") -and
            (Find-Here $origin "Switch to workspace $copyName") -and (Find-Here $origin 'Switch to workspace two-windows')
    }
    $stored = (Get-Content -Raw -LiteralPath $catalog | ConvertFrom-Json).workspaces
    $sourceAfter = $stored.'two-windows'
    if (($stored.$copyName | ConvertTo-Json -Depth 12 -Compress) -cne
            ($sourceAfter | ConvertTo-Json -Depth 12 -Compress) -or
        $sourceAfter.active_tab -ne $original.active_tab -or
        $sourceAfter.tabs[0].layout.ratio -ne $original.tabs[0].layout.ratio -or
        $stored.'two-windows copy'.tabs[0].layout.source.kind -cne 'demo' -or $stored.'two-windows copy 2') {
        throw 'The copied recipe, source recipe or existing destination changed unexpectedly'
    }
    $claims = @((Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json).workspace_windows)
    if ($claims.Count -ne 1 -or $claims[0].workspace -cne $originalClaim.workspace -or
        @((Control @('list')).sessions).Count -ne 3 -or [TabFixtureWindows]::OwnedBy($app.Id).Count -ne 1) {
        throw 'Saving a workspace copy opened panes or changed the original window registration'
    }

    Open-FixtureWorkspaceWindow $origin $copyName
    $copied = Wait-DetachedWindow $origin
    $panes = @(Wait-Until 'all panes of the duplicate are open' {
        $new = @((Control @('list')).sessions | Where-Object window_id -ne $ssh.window_id)
        if ($new.Count -eq 3) { $new }
    })
    $copySsh = $panes | Where-Object label -eq 'window-ssh'
    $copyAnchor = $panes | Where-Object label -eq 'Source PowerShell'
    Expect-Focus $copied $copyAnchor.id 'The copy restores the saved active tab' -RecoverExternalFocus
    $claims = @(Wait-Until 'both saved workspace windows are registered' {
        $records = @((Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json).workspace_windows)
        if ($records.Count -eq 2) { $records }
    })
    $copyClaim = $claims | Where-Object window_id -eq $copySsh.window_id
    $sourceClaim = $claims | Where-Object window_id -eq $ssh.window_id
    if (!$copyClaim.workspace -or $copyClaim.workspace -ceq $originalClaim.workspace -or
        $sourceClaim.workspace -cne $originalClaim.workspace) {
        throw 'The copy shares the original workspace identity'
    }
    $null = Wait-Until 'the copied split is selected after the WinUI tab collection settles' {
        if ((Control @('list')).sessions | Where-Object { $_.id -eq $copySsh.id -and $_.active }) {
            return $true
        }
        $tab = Find-Here $copied 'Cockpit tools'
        if ($tab) { $tab.GetCurrentPattern($select).Select() }
    }
    Expect-Focus $copied $copySsh.id 'The copied split has its own SSH pane'
    Expect-Text $copySsh.id 'ready'
    Type-In $copied 'copy-recipe/'
    Expect-Text $copySsh.id 'copy-recipe/'
    Use-Window $origin
    (Find-Here $origin 'Cockpit tools').GetCurrentPattern($select).Select()
    # UI Automation selection and posted keys can leave the new window's
    # startup activation pending. This manual return is fixture setup.
    # The actual Switch to workspace action below must restore focus unaided.
    Expect-Focus $origin $ssh.id 'The original remains available after duplication' -PrepareWindow
    Run-WindowCommand $copied $workspaceCommand
    Invoke-WorkspaceButton $copied 'Switch to workspace two-windows'
    Expect-Focus $origin $ssh.id 'Switching from the copy reaches the original window'
    Type-In $origin 'original-recipe/'
    Expect-Text $ssh.id 'original-recipe/'
    Close-FixtureWindow $copied
    Close-FixtureWindow $origin
}

function Test-WorkspaceReplacement {
    $window = $origin
    $workspaceCommand = 'Workspaces' + [char]0x2026
    $name = 'Shared desk'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $catalog = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
    $separator = " $([char]0x00b7) "
    $null = Control @('open','--profile','Destination PowerShell','--new-window')
    $other = Wait-DetachedWindow $origin

    Run-WindowCommand $origin $workspaceCommand
    (Wait-Until 'source workspace name field' { Find-Here $origin 'Workspace name' }).
        GetCurrentPattern($value).SetValue($name)
    Run-WindowCommand $other $workspaceCommand
    (Wait-Until 'second window workspace name field' { Find-Here $other 'Workspace name' }).
        GetCurrentPattern($value).SetValue($name)
    Invoke-WorkspaceButton $other 'Save workspace'
    $null = Wait-Until 'the other window saves the name first' { Find-Here $other "Saved $name" }
    $saved = (Get-Content -Raw -LiteralPath $catalog | ConvertFrom-Json).workspaces.$name |
        ConvertTo-Json -Depth 12 -Compress

    Invoke-WorkspaceButton $origin 'Save workspace'
    $null = Wait-Until 'stale Save is refused' {
        Find-Here $origin "Workspace $name already exists. Review it before replacing it."
    }
    Invoke-WorkspaceButton $origin 'Update saved workspace'
    $null = Wait-Until 'existing and proposed layouts are presented separately' {
        (Find-Here $origin "Saved layout${separator}1 tab, 1 pane") -and
            (Find-Here $origin "Replacement layout${separator}2 tabs, 3 panes")
    }
    $window = $origin
    $null = Wait-Until 'the replacement identifies changed and added tab positions' {
        Get-NativeTextLabels | Where-Object {
            $_.Contains("Tab position 1${separator}changed") -and $_.Contains("Tab position 2${separator}added")
        }
    }
    Set-NativeExpansion 'Saved layout details' $true
    $null = Wait-Until 'the saved layout exposes its local launch recipe' {
        Get-NativeTextLabels | Where-Object {
            $_.Contains("Destination PowerShell${separator}Run ") -and $_.Contains('-NoProfile')
        }
    }
    Set-NativeExpansion 'Saved layout details' $false
    Set-NativeExpansion 'Replacement layout details' $true
    $null = Wait-Until 'the replacement exposes the split and saved SSH profile' {
        Get-NativeTextLabels | Where-Object {
            $_.Contains("Side by side${separator}37.5% left") -and $_.Contains('SSH profile window-ssh')
        }
    }
    Set-NativeExpansion 'Replacement layout details' $false
    Invoke-WorkspaceButton $origin 'Cancel'
    $null = Wait-Until 'cancel returns to the workspace list' {
        (Find-Here $origin 'Update saved workspace') -and !(Find-Here $origin 'Replace saved workspace')
    }
    $afterCancel = (Get-Content -Raw -LiteralPath $catalog | ConvertFrom-Json).workspaces.$name |
        ConvertTo-Json -Depth 12 -Compress
    if ($afterCancel -cne $saved) { throw 'Creating an occupied name or canceling review changed the saved layout' }

    Invoke-WorkspaceButton $origin 'Update saved workspace'
    $null = Wait-Until 'the original window starts a second review' {
        Find-Here $origin 'Replace saved workspace'
    }
    Run-WindowCommand $other "New tab with Destination PowerShell${separator}Local"
    Run-WindowCommand $other $workspaceCommand
    Invoke-WorkspaceButton $other 'Update saved workspace'
    $null = Wait-Until 'the other window reviews a different layout' {
        Find-Here $other "Replacement layout${separator}2 tabs, 2 panes"
    }
    Invoke-WorkspaceButton $other 'Replace saved workspace'
    $null = Wait-Until 'the other window updates the catalog' { Find-Here $other "Updated $name" }

    Invoke-WorkspaceButton $origin 'Replace saved workspace'
    $null = Wait-Until 'stale confirmation is refused' {
        Find-Here $origin "Workspace $name changed in another window. Review it again."
    }
    Invoke-WorkspaceButton $origin 'Update saved workspace'
    $null = Wait-Until 'the current saved layout is shown before replacing it' {
        (Find-Here $origin "Saved layout${separator}2 tabs, 2 panes") -and
            (Find-Here $origin "Replacement layout${separator}2 tabs, 3 panes")
    }
    Run-WindowCommand $origin "New tab with Destination PowerShell${separator}Local"
    $null = Wait-Until 'an unreviewed shell opens in the source window' {
        (Control @('list')).sessions |
            Where-Object { $_.window_id -eq $ssh.window_id -and $_.label -eq 'Destination PowerShell' }
    }
    $workspaceTab = Find-Here $origin 'Workspaces'
    $workspaceTab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Invoke-WorkspaceButton $origin 'Replace saved workspace'
    $null = Wait-Until 'a reviewed replacement is saved' { Find-Here $origin "Updated $name" }
    $result = (Get-Content -Raw -LiteralPath $catalog | ConvertFrom-Json).workspaces.$name
    if ($result.tabs.Count -ne 2 -or $result.tabs[0].title -cne 'Cockpit tools' -or
        $result.tabs[0].layout.type -cne 'split' -or $result.tabs[1].layout.type -cne 'leaf') {
        throw 'The reviewed replacement did not preserve the expected split'
    }

    Use-Window $origin
    $sourceTab = Find-Here $origin 'Cockpit tools'
    $sourceTab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Expect-Focus $origin $ssh.id 'The replacement leaves the original SSH session running'
    Type-In $origin 'after-review/'
    Expect-Text $ssh.id 'after-review/'
    if ((Shell-State $moved.id 'review') -ne $localIdentity) {
        throw 'Updating the workspace restarted the PowerShell session'
    }
    Close-FixtureWindow $other
    Close-FixtureWindow $origin
}

function Test-MoveAllTerminalTabs {
    $window = $origin
    Expect-Focus $origin $ssh.id 'The SSH pane is focused before moving tabs' -PrepareWindow
    Type-In $origin 'before-bulk/'
    Expect-Text $ssh.id 'before-bulk/'
    Run-WindowCommand $origin 'Pin tab'
    Run-WindowCommand $origin 'Settings'
    $select = [System.Windows.Automation.SelectionItemPattern]::Pattern
    $sourceTab = Wait-Until 'the original pinned split tab' { Find-Here $origin 'Pinned: Cockpit tools' }
    $sourceTab.GetCurrentPattern($select).Select()
    Expect-Focus $origin $ssh.id 'The terminal tab is selected again'

    $field = Open-ProfileWindowPicker $origin -FromPalette
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Destination PowerShell')
    $null = Wait-Until 'the PowerShell destination profile' {
        Find-Here $origin ('Destination PowerShell ' + [char]0x00b7 + ' Local')
    }
    Press-Key 13
    $destination = Wait-DetachedWindow $origin
    $local = Wait-Until 'the existing destination shell' {
        (Control @('list')).sessions | Where-Object label -eq 'Destination PowerShell'
    }
    Expect-Focus $destination $local.id 'The new destination window owns its shell'
    Expect-Text $local.id 'PS '
    $destinationIdentity = Shell-State $local.id 'dest1' -Init
    # Rename the destination to prove the palette keeps targeting its numeric window ID.
    Set-FixtureWindowName $destination 'Consolidated tools'
    $separator = " $([char]0x00b7) "
    $destinationTitle = "Consolidated tools${separator}Destination PowerShell"
    $null = Wait-Until 'the named destination is published' {
        [TabFixtureWindows]::Title($destination) -ceq "w11term${separator}$destinationTitle"
    }

    Run-WindowCommand $origin "Move all terminal tabs to Window $($local.window_id)${separator}$destinationTitle"
    Expect-Focus $destination $ssh.id 'The moved split keeps its focused SSH pane'
    $null = Expect-Group 4 $ssh.window_id
    $null = Wait-Until 'all original pane IDs are in the destination with their original tabs' {
        $panes = @((Control @('list')).sessions)
        $currentAnchor = $panes | Where-Object id -eq $anchor.id
        $currentLocal = $panes | Where-Object id -eq $local.id
        $panes.Count -eq 4 -and @($panes | Where-Object window_id -ne $local.window_id).Count -eq 0 -and
            $currentAnchor.tab_id -eq $anchor.tab_id -and $currentLocal.tab_id -eq $local.tab_id
    }
    $null = Wait-Until 'Settings remains open in the original window' {
        (Find-Here $origin 'Settings') -and !(Find-Here $origin 'Pinned: Cockpit tools') -and
            !(Find-Here $origin 'Source PowerShell')
    }
    Expect-Text $ssh.id 'before-bulk/'
    Type-In $destination 'after-bulk/'
    Expect-Text $ssh.id 'after-bulk/'
    if ((Shell-State $moved.id 'moved2') -ne $localIdentity -or
        (Shell-State $anchor.id 'anchor2') -ne $anchorIdentity -or
        (Shell-State $local.id 'dest2') -ne $destinationIdentity) {
        throw 'Moving tabs restarted a PowerShell process'
    }
    $split = Find-Here $destination 'Pinned: Cockpit tools'
    $preexisting = Find-Here $destination 'Destination PowerShell'
    $single = Find-Here $destination 'Source PowerShell'
    if (!($split.Current.BoundingRectangle.Left -lt $preexisting.Current.BoundingRectangle.Left -and
          $preexisting.Current.BoundingRectangle.Left -lt $single.Current.BoundingRectangle.Left)) {
        throw 'The pinned split or existing tab order changed incorrectly'
    }

    $prefix = "w11term$separator"
    $title = Wait-Until 'the original window title' {
        $native = [TabFixtureWindows]::Title($origin)
        if ($native.StartsWith($prefix)) { $native.Substring($prefix.Length) }
    }
    $window = $destination
    $action = "Move all terminal tabs to Window $($ssh.window_id)${separator}$title"
    Invoke-Button (Get-NativeMenuAction 'Tab menu' $action -Submenu 'Move all terminal tabs to another window')
    Expect-Focus $origin $ssh.id 'Moving back preserves the focused split'
    $null = Wait-Until 'an emptied window closes after all four panes are reclaimed' {
        $panes = @((Control @('list')).sessions)
        $panes.Count -eq 4 -and @($panes | Where-Object window_id -ne $ssh.window_id).Count -eq 0 -and
            [TabFixtureWindows]::OwnedBy($app.Id) -notcontains $destination
    }
    Type-In $origin 'after-return/'
    Expect-Text $ssh.id 'after-return/'
    if ((Shell-State $local.id 'dest3') -ne $destinationIdentity) {
        throw 'The destination shell did not survive its old window closing'
    }
}

function Test-DuplicateInNewWindow {
    $window = $origin
    Expect-Focus $origin $ssh.id 'The source SSH pane starts selected' -PrepareWindow
    Type-In $origin 'source-layout/'
    Expect-Text $ssh.id 'source-layout/'
    Press-Key 0x77 # F8 focuses the right split before capturing the layout.
    Expect-Focus $origin $moved.id 'PowerShell is the source layout focus'
    Run-WindowCommand $origin 'Set tab color to Blue'
    Run-WindowCommand $origin 'Pin tab'
    Run-WindowCommand $origin 'Enable read-only pane input'
    Press-Key 0x73 # F4 zooms the source PowerShell pane.
    $null = Wait-Until 'the source pane has the requested input lock and zoom' {
        $rows = (Control @('list')).sessions
        $local = $rows | Where-Object id -eq $moved.id
        $remote = $rows | Where-Object id -eq $ssh.id
        $local.active -and $local.read_only -and !$remote.visible
    }
    $anchorTab = Wait-Until 'the other tab in the source window' { Find-Here $origin 'Source PowerShell' }
    $anchorTab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Expect-Focus $origin $anchor.id 'The duplicate action targets a background tab'
    Invoke-Button (Open-Context 'Pinned: Cockpit tools (Blue tab)' 'Duplicate tab layout in new window')

    $child = Wait-DetachedWindow $origin
    $copied = Wait-Until 'the new window has two fresh panes in its only tab' {
        $all = @((Control @('list')).sessions)
        $new = @($all | Where-Object window_id -ne $ssh.window_id)
        if ($all.Count -eq 5 -and $new.Count -eq 2 -and
            @($new.window_id | Sort-Object -Unique).Count -eq 1 -and
            @($new.tab_id | Sort-Object -Unique).Count -eq 1 -and
            @($new | Where-Object { $_.tab_title -cne 'Cockpit tools' -or $_.tab_id -eq $ssh.tab_id }).Count -eq 0) { $new }
    }
    $copySsh = $copied | Where-Object label -eq 'window-ssh'
    $copyShell = $copied | Where-Object id -ne $copySsh.id
    if (!$copyShell -or !$copySsh -or !$copyShell.read_only -or $copySsh.visible) {
        throw 'The copy lost its SSH and PowerShell layouts, input lock, or zoom'
    }
    Expect-Focus $child $copyShell.id 'The copy selects the remembered PowerShell pane'
    $null = Wait-Until 'the duplicate keeps its color and starts unpinned' {
        Find-Here $child 'Cockpit tools (Blue tab)'
    }
    Expect-Text $copySsh.id 'ready'
    Expect-Text $copyShell.id 'PS '
    if ((Control @('get-text','--pane',"$($copySsh.id)")).text.Contains('source-layout/')) {
        throw 'The duplicate inherited source scrollback'
    }

    Run-WindowCommand $child 'Disable read-only pane input'
    if ((Shell-State $copyShell.id 'duplicateLocal' -Init) -eq $localIdentity) {
        throw 'The copy reused the source PowerShell process'
    }
    $window = $child
    Press-Key 0x73 # Restore the copied split and confirm its asymmetric divider.
    $null = Wait-Until 'the copied split keeps its proportions' {
        $rows = (Control @('list')).sessions
        $local = $rows | Where-Object id -eq $copyShell.id
        $remote = $rows | Where-Object id -eq $copySsh.id
        $local.visible -and $remote.visible -and $local.cols -gt $remote.cols -and
            [Math]::Abs($remote.cols / ($local.cols + $remote.cols) - 0.375) -lt 0.04
    }
    Press-Key 0x78
    Expect-Focus $child $copySsh.id 'The left copy pane is its own SSH session'
    Type-In $child 'copy-window/'
    Expect-Text $copySsh.id 'copy-window/'
    Close-FixtureWindow $child
    $null = Wait-Until 'closing the copy leaves the three original panes' {
        @((Control @('list')).sessions).Count -eq 3
    }
    Use-Window $origin
    Expect-Focus $origin $anchor.id 'The source window keeps its original selection'
    $original = (Control @('list')).sessions | Where-Object id -eq $ssh.id
    if ($original.window_id -ne $ssh.window_id -or $original.tab_id -ne $ssh.tab_id -or
        $original.connection_generation -ne $ssh.connection_generation) {
        throw 'The source SSH connection changed after duplication'
    }
    Expect-Text $ssh.id 'source-layout/'
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--workspace', 'two-windows') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    # Retain the process handle before any native close so Windows PowerShell can read its exit code.
    $processHandle = $app.Handle
    $origin = Wait-Until 'the original terminal HWND' {
        $handles = [TabFixtureWindows]::OwnedBy($app.Id)
        if ($handles.Count -eq 1) { $handles[0] }
    }
    $manifest = Get-ControlManifestPath $app.Id
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath $manifest }
    $initial = Wait-Until 'three initial pane registrations' {
        $panes = @((Control @('list')).sessions)
        if ($panes.Count -eq 3) { $panes }
    }
    $ssh = $initial | Where-Object label -eq 'window-ssh'
    $moved = $initial | Where-Object label -eq 'Moved PowerShell'
    $anchor = $initial | Where-Object label -eq 'Source PowerShell'
    if (!$ssh -or !$moved -or !$anchor -or !$ssh.window_id -or
        $ssh.window_id -ne $moved.window_id -or $ssh.window_id -ne $anchor.window_id -or
        $ssh.tab_id -ne $moved.tab_id -or $anchor.tab_id -eq $ssh.tab_id) { throw 'Unexpected initial split/tabs' }
    Expect-Text $ssh.id 'ready'
    # Connection generation is published independently of the initial layout.
    $ssh = Wait-Until 'connected SSH pane' {
        (Control @('list')).sessions | Where-Object { $_.id -eq $ssh.id -and $_.connection_generation -gt 0 }
    }
    Expect-Text $moved.id 'PS '
    Expect-Text $anchor.id 'PS '
    $localIdentity = Shell-State $moved.id 'movedBefore' -Init
    $anchorIdentity = Shell-State $anchor.id 'anchorBefore' -Init
    if ($localIdentity -eq $anchorIdentity) { throw 'Expected independent PowerShell children' }
    if ($FirstClose -eq 'PaneWindow') {
        Test-PaneInNewWindow
        return
    }
    if ($FirstClose -eq 'ProfileWindow') {
        Test-ProfileInNewWindow
        if (!$app.WaitForExit(10000) -or (Test-Path -LiteralPath $manifest)) {
            throw 'Closing the last profile window did not release the process and its control pipe'
        }
        return
    }
    if ($FirstClose -eq 'DuplicateWindow') {
        Test-DuplicateInNewWindow
        Close-FixtureWindow $origin
        if (!$app.WaitForExit(10000) -or (Test-Path -LiteralPath $manifest)) {
            throw 'Closing the source did not release the process and its control pipe'
        }
        return
    }
    if ($FirstClose -eq 'WorkspaceWindow') {
        Test-WorkspaceInNewWindow
        Close-FixtureWindow $origin
        if (!$app.WaitForExit(10000) -or (Test-Path -LiteralPath $manifest)) {
            throw 'Closing the last workspace window did not release the process and control pipe'
        }
        return
    }
    if ($FirstClose -eq 'ManageWorkspace') {
        Test-ManageWorkspace
        if (!$app.WaitForExit(10000) -or (Test-Path -LiteralPath $manifest)) {
            throw 'Workspace management did not leave the windows able to close normally'
        }
        return
    }
    if ($FirstClose -eq 'ReplaceWorkspace') {
        Test-WorkspaceReplacement
        if (!$app.WaitForExit(10000) -or (Test-Path -LiteralPath $manifest)) {
            throw 'The workspace review windows did not close normally'
        }
        return
    }
    if ($FirstClose -eq 'CopyWorkspace') {
        Test-CopySavedWorkspace
        if (!$app.WaitForExit(10000) -or (Test-Path -LiteralPath $manifest)) {
            throw 'The original and duplicated workspace windows did not close normally'
        }
        return
    }
    if ($FirstClose -eq 'RepairWorkspace') {
        Test-RepairWorkspace
        if (!$app.WaitForExit(10000) -or (Test-Path -LiteralPath $manifest)) {
            throw 'The workspace repair windows did not close normally'
        }
        return
    }
    if ($FirstClose -in @('CliWindows','CliCommandReference','CliWorkspace','CliWorkspaceWindow','CliProfiles','CliSplit','CliMove','CliPaneView','CliLayout','CliResizeSplit','CliSaveWorkspace','CliMoveTab','CliTabOrder','CliTerminalNames','CliTabAppearance','CliRepairWorkspace')) {
        switch ($FirstClose) {
            'CliWindows' { Test-ExplicitControlWindow }
            'CliCommandReference' { Test-ControlCommandReference }
            'CliWorkspace' { Test-ControlWorkspace }
            'CliWorkspaceWindow' { Test-ControlWorkspaceWindow }
            'CliProfiles' { Test-ControlProfileWindows }
            'CliSplit' { Test-ControlSplit }
            'CliMove' { Test-ControlMove }
            'CliPaneView' { Test-ControlPaneView }
            'CliLayout' { Test-ControlTabLayout }
            'CliResizeSplit' { Test-ControlResizeSplit }
            'CliSaveWorkspace' { Test-ControlSaveWorkspace }
            'CliMoveTab' { Test-ControlMoveTab }
            'CliTabOrder' { Test-ControlTabOrder }
            'CliTerminalNames' { Test-ControlTerminalNames }
            'CliTabAppearance' { Test-ControlTabAppearance }
            'CliRepairWorkspace' { Test-ControlRepairWorkspace }
        }
        if (!$app.WaitForExit(10000)) {
            throw "The CLI window fixture process did not exit. Remaining HWNDs: $([TabFixtureWindows]::OwnedBy($app.Id) -join ', ')"
        }
        [uint32]$code = 0
        if (![TabFixtureWindows]::GetExitCodeProcess($processHandle, [ref]$code) -or $code -ne 0) {
            throw "The CLI window fixture exited with code $code"
        }
        if (Test-Path -LiteralPath $manifest) {
            throw 'The CLI window fixture left a stale control manifest'
        }
        return
    }
    if ($FirstClose -eq 'AllTabs') {
        Test-MoveAllTerminalTabs
        Close-FixtureWindow $origin
        if (!$app.WaitForExit(10000) -or (Test-Path -LiteralPath $manifest)) {
            throw 'The last window did not release the process and control pipe'
        }
        return
    }
    Write-Output "Moving split from source $origin"
    $openedThroughControl = $FirstClose -in 'Search','WindowName','WindowSearch'
    if ($openedThroughControl) {
        $null = Control @('move-tab','--pane',"$($ssh.id)",'--new-window')
    } elseif ($FirstClose -eq 'Context') {
        $window = $origin
        Expect-Focus $origin $anchor.id 'The source shell is active before opening the background tab menu' -PrepareWindow
        Press-Key 0x79 # F10 enters copy mode on the source shell.
        $null = Wait-Until 'copy mode in the source shell before moving the background tab' { Copy-ModeOpen }
        Invoke-Button (Open-Context 'Cockpit tools' 'Move tab to new window')
    } else {
        Run-WindowCommand $origin 'Move tab to new window'
    }
    $destination = Wait-DetachedWindow $origin
    Write-Output "Source $origin and destination $destination are both live"
    $newOwner = Expect-Group 3 $ssh.window_id
    $sourceAfter = (Control @('list')).sessions | Where-Object id -eq $anchor.id
    if ($sourceAfter.window_id -ne $anchor.window_id -or $sourceAfter.tab_id -ne $anchor.tab_id) {
        throw 'The source tab identity changed'
    }
    Expect-Focus $destination $ssh.id 'Destination initially keeps the SSH pane focused' -PrepareWindow:$openedThroughControl
    Type-In $destination 'ssh-probe/'
    Expect-Text $ssh.id 'ssh-probe/'
    $window = $destination
    Press-Key 0x77 # F8 focuses the right PowerShell pane
    Expect-Focus $destination $moved.id 'F8 selects the destination PowerShell pane'
    if ((Shell-State $moved.id 'movedAfter' $destination) -ne $localIdentity) { throw 'Moved PowerShell restarted' }
    Use-Window $origin
    Expect-Focus $origin $anchor.id 'Returning to the source selects its PowerShell pane'
    if ($FirstClose -eq 'Context') {
        $window = $origin
        $null = Wait-Until 'the source shell is still in copy mode' { Copy-ModeOpen }
        Press-Key 27
        $null = Wait-Until 'copy mode closes on Escape' { !(Copy-ModeOpen) }
    }
    if ((Shell-State $anchor.id 'sourceAfter' $origin) -ne $anchorIdentity) { throw 'Source PowerShell restarted' }
    Use-Window $destination
    Expect-Focus $destination $moved.id 'Returning to the destination restores its PowerShell focus'
    $window = $destination
    Press-Key 0x78 # F9 focuses the left SSH pane
    Expect-Focus $destination $ssh.id 'F9 selects the destination SSH pane'

    if ($FirstClose -in 'Search','PaneSearch','TextSearch') {
        Run-WindowCommand $destination ('New tab with Destination PowerShell ' + [char]0x00b7 + ' Local')
        $helper = Wait-Until 'the detached split to become a background tab' {
            (Control @('list')).sessions | Where-Object {
                $_.label -eq 'Destination PowerShell' -and $_.window_id -eq $newOwner -and $_.active
            }
        }
        Expect-Text $helper.id 'PS '
        $null = [TabFixtureWindows]::ShowWindowAsync($destination, 7) # SW_SHOWMINNOACTIVE
        $null = Wait-Until 'the detached window to minimize' { [TabFixtureWindows]::IsIconic($destination) }
    }
    if ($FirstClose -eq 'PaneMove') {
        Run-WindowCommand $origin ('New tab with Destination PowerShell ' + [char]0x00b7 + ' Local')
        $temporary = Wait-Until 'the temporary destination pane' {
            (Control @('list')).sessions | Where-Object { $_.label -eq 'Destination PowerShell' -and $_.window_id -eq $anchor.window_id }
        }
        Use-Window $destination
        $window = $destination
        Press-Key 0x77 # F8 focuses PowerShell in the split.
        Expect-Focus $destination $moved.id 'PowerShell is the source of the transfer'
        Choose-WindowPanePlacement $destination $anchor.window_id 'Destination PowerShell'
        $null = Control @('close-pane','--pane',"$($temporary.id)")
        Press-Key 39
        $null = Wait-Until 'the stale destination is rejected' {
            Find-Here $destination "The pane could not move. It is still available in this window.  $([char]0x00b7)  Dismiss"
        }
        Expect-Focus $destination $moved.id 'Rejecting the move keeps the source pane'
        $stillSplit = @((Control @('list')).sessions | Where-Object { $_.id -in $ssh.id,$moved.id })
        if ($stillSplit.Count -ne 2 -or @($stillSplit | Where-Object { $_.window_id -eq $newOwner -and $_.tab_id -eq $ssh.tab_id }).Count -ne 2) {
            throw 'Rejecting the destination changed the original split'
        }

        Choose-WindowPanePlacement $destination $anchor.window_id 'Source PowerShell'
        Press-Key 39 # Right of the original window's anchor pane.
        Expect-Focus $origin $moved.id 'PowerShell appears beside the original shell and receives focus'
        $null = Wait-Until 'the moved pane joins the target tab while SSH remains in the other window' {
            $all = @((Control @('list')).sessions)
            $newLocal = $all | Where-Object id -eq $moved.id
            $remote = $all | Where-Object id -eq $ssh.id
            $newLocal.window_id -eq $anchor.window_id -and $newLocal.tab_id -eq $anchor.tab_id -and
                $remote.window_id -eq $newOwner -and $remote.tab_id -eq $ssh.tab_id -and
                $remote.connection_generation -eq $ssh.connection_generation
        }
        if ((Shell-State $moved.id 'MV' $origin) -ne $localIdentity -or
            (Shell-State $anchor.id 'AN') -ne $anchorIdentity) { throw 'The pane move restarted a local shell' }
        Type-In $destination 'split-stays/'
        Expect-Text $ssh.id 'split-stays/'

        Choose-WindowPanePlacement $destination $anchor.window_id 'Moved PowerShell'
        Press-Key 38 # Above the previously moved PowerShell pane.
        $null = Wait-Until 'the empty source HWND closes after the last pane is claimed' {
            $handles = [TabFixtureWindows]::OwnedBy($app.Id)
            $handles.Count -eq 1 -and $handles[0] -eq $origin
        }
        Expect-Focus $origin $ssh.id 'The original SSH channel has focus in the destination tab'
        $all = @((Control @('list')).sessions)
        if ($all.Count -ne 3 -or @($all | Where-Object { $_.window_id -eq $anchor.window_id -and $_.tab_id -eq $anchor.tab_id }).Count -ne 3) {
            throw 'The last pane did not join the selected tab'
        }
        # The previous probes are on this same logical line. The narrower
        # destination can wrap the echo, and wait-for-text joins rows with LF.
        # The fixture separately checks the complete SSH input byte for byte.
        $marker = 'only-pane-moved/'
        Type-In $origin $marker
        $pattern = $marker.ToCharArray() -join '\n?'
        $null = Control @('wait-for-text','--pane',"$($ssh.id)",'--timeout','15','--regex',$pattern)
        $last = $origin
    } elseif ($FirstClose -eq 'TextSearch') {
        $lineBreak = [string][char]13 + [char]10
        $lines = @('', 'old fleet needle') + @(1..70 | ForEach-Object { "scrollback row $_" }) + @('ssh latest', '')
        $wire = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes($lines -join $lineBreak))
        $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','--base64',$wire)
        Expect-Text $ssh.id 'ssh latest'
        Send-Line $anchor.id 'Write-Output ("local fleet" + " needle")'
        Expect-Text $anchor.id 'local fleet needle'
        $before = (Control @('get-text','--pane',"$($ssh.id)")).text
        if ($before.Contains('old fleet needle')) { throw 'SSH match must start outside the viewport' }

        Open-WindowTextSearch $origin $anchor.id $ssh.id $newOwner
        Expect-Focus $origin $anchor.id 'Previewing a remote match leaves the source pane focused'
        $window = $origin
        Press-Key 0x76 # F7 limits the same query to This window.
        $null = Wait-Until 'window scope excludes the minimized sibling SSH history' {
            $rows = @(Get-PickerRows)
            $rows.Count -eq 1 -and $rows[0] -like "Pane $($anchor.id) *local fleet needle*"
        }
        Expect-Focus $origin $anchor.id 'Changing search scope leaves the source pane focused'
        Press-Key 27
        $null = Wait-Until 'Escape closes the cross-window text search' { !(Find-Here $origin 'Find in all panes') }
        Expect-Focus $origin $anchor.id 'Escape keeps the original pane'
        if ((Control @('get-text','--pane',"$($ssh.id)")).text -cne $before -or
            ![TabFixtureWindows]::IsIconic($destination)) { throw 'Preview changed the sibling view' }

        Open-WindowTextSearch $origin $anchor.id $ssh.id $newOwner
        Press-Key 40
        Send-Line $anchor.id 'Write-Output ("updated fleet" + " needle")'
        Expect-Text $anchor.id 'updated fleet needle'
        Press-Key 0x74 # F5, then repeat before the debounced search completes.
        Press-Key 0x74
        $null = Wait-Until 'refresh includes later local output alongside the selected sibling' {
            $rows = @(Get-PickerRows)
            $rows.Count -eq 2 -and $rows[0] -like "Pane $($anchor.id) *2 matches*" -and
                $rows[1] -like "Pane $($ssh.id) *old fleet needle*"
        }
        if (![TabFixtureWindows]::IsIconic($destination)) { throw 'Refresh activated the sibling' }
        Press-Key 13
        Expect-Focus $destination $ssh.id 'Reveal restores the other window and selects the SSH pane'
        $window = $destination
        $find = Wait-PickerEditor 'Find in scrollback' 'revealing the remote historical match'
        if ($find.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne 'fleet needle') {
            throw 'The destination Find bar lost the query'
        }
        $status = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'find-status')
        $null = Wait-Until 'the destination Find bar shows the selected occurrence' {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($destination)
            $node = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $status)
            $node -and $node.Current.Name -eq '1 / 1'
        }
        Press-Key 27
        $null = Wait-Until 'the destination reveals the historical line in the viewport' {
            $document = Find-Here $destination ("Terminal $([char]0x00b7) window-ssh")
            if ($document) {
                $document.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).
                    DocumentRange.GetText(-1).Contains('old fleet needle')
            }
        }

        Open-WindowTextSearch $origin $anchor.id $ssh.id $newOwner -LocalHits 2
        $window = $origin
        Press-Key 0x77 # F8, newest first
        Wait-WindowTextMatch $anchor.id $ssh.id '1 of 2 matches *updated fleet needle'
        Send-Line $anchor.id 'Write-Output ("third fleet" + " needle")'
        Expect-Text $anchor.id 'third fleet needle'
        Press-Key 0x74
        Wait-WindowTextMatch $anchor.id $ssh.id '2 of 3 matches *updated fleet needle'
        Press-Key 0x77 # Restore the original order for the stale sibling check.
        Wait-WindowTextMatch $anchor.id $ssh.id '1 of 3 matches *local fleet needle'
        Close-FixtureWindow $destination
        $null = Wait-Until 'the matched sibling window closes' { [TabFixtureWindows]::OwnedBy($app.Id) -notcontains $destination }
        $window = $origin
        Press-Key 40
        Press-Key 13
        $null = Wait-Until 'the stale match reports that it is unavailable' {
            Find-Here $origin 'The match changed or the pane is unavailable. Refresh to search again.'
        }
        Expect-Focus $origin $anchor.id 'A stale sibling match keeps the source focus'
        Press-Key 27
        $last = $origin
    } elseif ($FirstClose -eq 'PaneSearch') {
        $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','preview-before')
        Expect-Text $ssh.id 'preview-before'
        $grid = Control @('get-text','--pane',"$($ssh.id)")
        $sshQuery = ('Window {0} ^pane\ 1$ ''test@127.0.0.1 !powershell' -f $newOwner)
        Open-CrossWindowPaneSearch $origin $sshQuery "Window $newOwner"
        Wait-RemotePreview $origin 'preview-before' $newOwner
        $window = $origin
        $target = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'window-ssh'
        $address = "$($target.user)@$($target.host):$($target.port)"
        $copy = 'Copy selected pane address'
        $button = [System.Windows.Automation.ControlType]::Button
        Invoke-Button (Wait-Until 'copy the address of an SSH pane in a minimized window' {
            $entry = Find-Here $origin $copy $button
            if ($entry -and $entry.Current.IsEnabled) { $entry }
        })
        $null = Wait-Until 'copy keeps the original query and keyboard focus' {
            $field = Find-Here $origin 'Find pane' ([System.Windows.Automation.ControlType]::Edit)
            $field -and $field.Current.HasKeyboardFocus -and
                $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $sshQuery -and
                (Read-ClipboardFixture) -ceq $address
        }
        if (![TabFixtureWindows]::IsIconic($destination)) { throw 'Copy restored the target window' }
        Press-Key 0x70 # F1 shows syntax help alongside the pane preview.
        $null = Wait-Until 'Open pane search shows syntax without dropping its result' {
            (Find-Here $origin 'Pane search syntax') -and @(Get-PickerRows).Count -eq 1
        }
        Wait-RemotePreview $origin 'preview-before' $newOwner
        Press-Key 0x70
        $null = Wait-Until 'F1 closes the pane search guide' { !(Find-Here $origin 'Pane search syntax') }
        Expect-Focus $origin $anchor.id 'Preview leaves focus on the original PowerShell pane'
        $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','-live/')
        Wait-RemotePreview $origin 'preview-before-live/' $newOwner
        Invoke-Button (Wait-Until 'compare with the minimized SSH window' {
            $entry = Find-Here $origin 'Compare selected pane with active pane' $button
            if ($entry -and $entry.Current.IsEnabled) { $entry }
        })
        $null = Wait-Until 'the sibling preview appears in the original window comparison' {
            $item = Find-Here $origin 'Text differences'
            $item -and $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains('preview-before-live/')
        }
        $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','refresh/')
        Expect-Text $ssh.id 'preview-before-live/refresh/'
        Invoke-Button (Wait-Until 'refresh without restoring the sibling window' {
            $entry = Find-Here $origin 'Refresh both panes' $button
            if ($entry -and $entry.Current.IsEnabled) { $entry }
        })
        $null = Wait-Until 'the sibling comparison now includes newer output' {
            $item = Find-Here $origin 'Text differences'
            $item -and $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains('preview-before-live/refresh/')
        }
        if (![TabFixtureWindows]::IsIconic($destination)) { throw 'Comparing restored the target window' }
        if ((Read-ClipboardFixture) -cne $address) { throw 'Comparing changed the copied address' }
        Invoke-Button (Wait-Until 'close the pane comparison' { Find-Here $origin 'Close comparison' $button })
        $null = Wait-Until 'return from the pane comparison' { !(Find-Here $origin 'Close comparison') }
        Expect-Focus $origin $anchor.id 'Comparing kept focus on the source PowerShell pane'
        Open-CrossWindowPaneSearch $origin $sshQuery "Window $newOwner" -AfterDialog
        $filter = (Wait-PickerEditor 'Find pane' 'progress search in sibling window').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
        $filter.SetValue("is:paused Window $newOwner")
        $null = Wait-Until 'no progress yet in the minimized sibling' {
            @(Get-PickerRows).Count -eq 0 -and (Find-Here $origin 'No matching panes')
        }
        $report = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$([char]27)]9;4;4;17$([char]7)"))
        $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','--base64',$report)
        $null = Wait-Until 'the sibling progress report reaches the original window' {
            $rows = @(Get-PickerRows)
            $rows.Count -eq 1 -and $rows[0].Contains('Paused 17%') -and $rows[0].Contains("Window $newOwner")
        }
        $clear = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$([char]27)]9;4;0$([char]7)"))
        $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','--base64',$clear)
        $null = Wait-Until 'the sibling clearing its progress removes the match' {
            @(Get-PickerRows).Count -eq 0 -and (Find-Here $origin 'No matching panes')
        }
        $filter.SetValue("is:unread Window $newOwner")
        $null = Wait-Until 'no unread pane before a notice arrives' {
            @(Get-PickerRows).Count -eq 0 -and (Find-Here $origin 'No matching panes')
        }
        foreach ($n in 1,2) {
            $notice = "$([char]27)]99;i=test$n;Ping$([char]27)\"
            $encoded = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes($notice))
            $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','--base64',$encoded)
            $null = Wait-Until "live unread count reaches $n in the background window" {
                $hits = @(Get-PickerRows)
                $hits.Count -eq 1 -and $hits[0].Contains("$n unread alert") -and $hits[0].Contains("Window $newOwner")
            }
            $peer = (Control @('list-windows')).windows | Where-Object window_id -eq $newOwner
            if ($peer.unread_alerts -ne $n) { throw "Window $newOwner should report $n unread alerts" }
            $alerts = (Control @('list-alerts','--window',"$newOwner",'--pane',"$($ssh.id)",'--unread','--include-text')).alerts
            if ($alerts.Count -ne $n -or $alerts[0].message -cne 'Ping') {
                throw 'The unread alert listing disagrees with the minimized window'
            }
            if ($n -eq 1) {
                $firstArrival = $alerts[0].arrival_id
                $alertPath = Join-Path $State 'next-alert.json'
                $arrivalWait = Start-Process -FilePath $Cli -WindowStyle Hidden -PassThru -RedirectStandardOutput $alertPath -ArgumentList @(
                    '--pid',"$($app.Id)",'list-alerts','--window',"$newOwner",'--unread',
                    '--filter','"type:notification Ping"','--after-arrival',"$firstArrival",'--timeout','10'
                )
                # The command pipe remains usable while the other client waits.
                $snapshot = Control @('list-alerts','--window',"$newOwner",'--unread')
                if ($snapshot.alerts.Count -ne 1 -or $arrivalWait.HasExited) {
                    throw 'The alert wait should stay pending through an unrelated snapshot'
                }
            }
        }
        if (!$arrivalWait.WaitForExit(12000)) { throw 'Waiting for the newer SSH notification did not finish' }
        $arrivalWait.WaitForExit()
        $waited = Get-Content -Raw -Encoding UTF8 $alertPath | ConvertFrom-Json
        if (!$waited.ok -or $waited.result.window_id -ne $newOwner -or $waited.result.alerts.Count -ne 1 -or
            $waited.result.alerts[0].arrival_id -ne $alerts[0].arrival_id) {
            throw "Unexpected background alert result $(Get-Content -Raw $alertPath)"
        }
        $next = (Control @('list-alerts','--window',"$newOwner",'--unread','--filter','type:notification Ping','--after-arrival',"$firstArrival")).alerts
        if ($next.Count -ne 1 -or $next[0].arrival_id -ne $alerts[0].arrival_id) {
            throw 'Expected only the newer of two identical notifications in the minimized window'
        }
        $ack = Control @('mark-alerts-read','--window',"$newOwner",'--arrival',"$firstArrival")
        if ($ack.marked -ne 1) { throw 'Failed to acknowledge the first background alert' }
        $null = Wait-Until 'the sibling search still shows the later notice' {
            $hits = @(Get-PickerRows)
            $hits.Count -eq 1 -and $hits[0].Contains('1 unread alert') -and $hits[0].Contains("Window $newOwner")
        }
        $unread = (Control @('list-alerts','--window',"$newOwner",'--unread')).alerts
        if ($unread.Count -ne 1 -or $unread[0].arrival_id -ne $alerts[0].arrival_id) {
            throw 'Acknowledging an old snapshot changed the new notice'
        }
        $current = Control @('get-text','--pane',"$($ssh.id)")
        if ($current.cols -ne $grid.cols -or $current.rows -ne $grid.rows -or
            ![TabFixtureWindows]::IsIconic($destination)) { throw 'Preview changed the hidden pane or its window' }
        Press-Key 27
        $null = Wait-Until 'Escape closes Find pane' { !(Find-Here $origin 'Find pane') }
        Expect-Focus $origin $anchor.id 'Escape keeps the original focus'
        $newLine = [Convert]::ToBase64String([byte[]]@(13,10))
        $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','--base64',$newLine)

        Open-CrossWindowPaneSearch $origin ('Window {0} Tab 1 Pane 2 MvdPSh !window-ssh' -f $newOwner) 'Tab 1 / pane 2'
        $null = Wait-Until 'PowerShell has no SSH address to copy' {
            $entry = Find-Here $origin $copy $button
            $entry -and !$entry.Current.IsEnabled
        }
        Press-Key 13
        Expect-Focus $destination $moved.id 'Enter restores the other window and selects the exact split pane'
        if ((Shell-State $moved.id 'afterPaneSearch' $destination) -ne $localIdentity) {
            throw 'The pane search did not reach the original PowerShell process'
        }
        Open-CrossWindowPaneSearch $destination 'window-ssh' 'Tab 1 / pane 1'
        $window = $destination
        Press-Key 13
        Expect-Focus $destination $ssh.id 'Searching locally still selects the original SSH pane'
        $null = Wait-Until 'the local picker is dismissed before typing' { !(Find-Here $destination 'Find pane') }
        Type-In $destination 'focused-remote/'
        Expect-Text $ssh.id 'focused-remote/'

        Open-CrossWindowPaneSearch $origin "Window $newOwner Destination PowerShell" 'Tab 2 / pane 1'
        $null = Control @('close-pane','--pane',"$($helper.id)")
        $null = Wait-Until 'the closed sibling pane is removed with the destination window still open' {
            (Find-Here $origin 'No matching panes') -and
                ([TabFixtureWindows]::OwnedBy($app.Id) -contains $destination)
        }
        $window = $origin
        Press-Key 27
        Expect-Focus $origin $anchor.id 'Source stays focused when the sibling result is removed'
        Close-FixtureWindow $destination
        $null = Wait-Until 'the sibling HWND closes' { [TabFixtureWindows]::OwnedBy($app.Id) -notcontains $destination }
        $last = $origin
    } elseif ($FirstClose -eq 'WindowSearch') {
        $separator = " $([char]0xb7) "
        Set-FixtureWindowName $destination 'Production Fleet'
        $null = Wait-Until 'the name dialog closes after saving' {
            [TabFixtureWindows]::Title($destination) -ceq "w11term${separator}Production Fleet${separator}Cockpit tools"
        }
        Run-WindowCommand $destination ('New tab with Destination PowerShell' + $separator + 'Local')
        $helper = Wait-Until 'the destination has a separate active PowerShell tab' {
            (Control @('list')).sessions | Where-Object {
                $_.label -eq 'Destination PowerShell' -and $_.window_id -eq $newOwner -and $_.active
            }
        }
        Expect-Text $helper.id 'PS '
        $background = (Control @('list')).sessions | Where-Object id -eq $ssh.id
        Use-Window $origin
        $null = [TabFixtureWindows]::ShowWindowAsync($destination, 7)
        $null = Wait-Until 'inactive destination window minimizes' { [TabFixtureWindows]::IsIconic($destination) }
        $restoredResult = "Window ${newOwner}${separator}Production Fleet    Destination PowerShell"
        $result = "Window ${newOwner}${separator}Production Fleet    Minimized${separator}Destination PowerShell"
        Open-WindowSearch $origin '^production\ fleet$ DstPS !cockpit' $result
        $window = $origin
        Press-Key 0x70 # F1 shows syntax help once Find window is open.
        $null = Wait-Until 'window search help keeps the filtered result visible' {
            (Find-Here $origin 'Window search syntax') -and (Find-Here $origin $result)
        }
        $tabLabel = "Window $newOwner$($separator)Production Fleet$($separator)Tab"
        $cockpitResult = "Cockpit tools    $tabLabel 1"
        $foregroundResult = "Destination PowerShell    $tabLabel 2"
        $valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
        Press-Key 0x73 # F4 on the minimized window
        $null = Wait-PickerEditor 'Search tabs' 'F4 on a minimized window'
        $null = Wait-Until 'both tabs from the selected window appear' {
            (Find-Here $origin $cockpitResult) -and (Find-Here $origin $foregroundResult)
        }
        Press-Key 0x73
        $null = Wait-PickerEditor 'Find pane' 'F4 on the active tab'
        $null = Wait-Until 'the second tab was selected initially' {
            $rows = @(Get-PickerRows)
            $rows.Count -eq 1 -and $rows[0].Contains('Tab 2 / pane 1')
        }
        Press-Key 27
        $field = Wait-PickerEditor 'Search tabs' 'back from the active tab preview'
        $field.GetCurrentPattern($valuePattern).SetValue('^source')
        $null = Wait-Until 'the source window is outside this search' { Find-Here $origin 'No matching tabs' }
        $field.GetCurrentPattern($valuePattern).SetValue('ckpttls')
        $null = Wait-Until 'the scoped search finds the SSH split' { Find-Here $origin $cockpitResult }
        Press-Key 0x73
        $null = Wait-PickerEditor 'Find pane' 'F4 on the background tab'
        $null = Wait-Until 'the background SSH and PowerShell splits are available' {
            $rows = @(Get-PickerRows)
            $rows.Count -eq 2 -and $rows[0].Contains('Tab 1 / pane 1') -and $rows[1].Contains('Tab 1 / pane 2')
        }
        Press-Key 27
        $field = Wait-PickerEditor 'Search tabs' 'back from the background split'
        $null = Wait-Until 'the tab filter survives the pane preview' {
            $field.GetCurrentPattern($valuePattern).Current.Value -ceq 'ckpttls' -and (Find-Here $origin $cockpitResult)
        }
        Invoke-Button (Wait-Until 'the back arrow for the window results' { Find-Here $origin 'Back to window search' })
        $field = Wait-PickerEditor 'Search windows' 'return to the window results'
        $null = Wait-Until 'the window query, help and result are restored together' {
            $field.GetCurrentPattern($valuePattern).Current.Value -ceq '^production\ fleet$ DstPS !cockpit' -and
                (Find-Here $origin 'Window search syntax') -and (Find-Here $origin $result)
        }
        if (![TabFixtureWindows]::IsIconic($destination)) { throw 'Previewing nested results restored the destination' }
        Press-Key 0x70
        $null = Wait-Until 'F1 closes the window search guide' { !(Find-Here $origin 'Window search syntax') }
        Press-Key 27
        $null = Wait-Until 'Escape dismisses Find window' { !(Find-Here $origin 'Search windows') }
        Expect-Focus $origin $anchor.id 'Escape leaves the original window active'
        if (![TabFixtureWindows]::IsIconic($destination)) { throw 'Escape restored the destination window' }

        Open-WindowSearch $origin ("Window {0} ^minimized$ 'powershell' !source" -f $newOwner) $result
        $search = Wait-PickerEditor 'Search windows' 'switch to a background title'
        $backgroundQuery = "Window $newOwner minimized Tab 1 ckpttls is:split"
        $backgroundMatch = "Window ${newOwner}${separator}Production Fleet    Minimized${separator}Tab 1${separator}Split${separator}Cockpit tools${separator}Active${separator}Destination PowerShell"
        $search.GetCurrentPattern($valuePattern).SetValue($backgroundQuery)
        $null = Wait-Until 'a background title and split match in the minimized window' {
            Find-Here $origin $backgroundMatch
        }
        $search.GetCurrentPattern($valuePattern).SetValue("Window $newOwner is:paused 17%")
        $null = Wait-Until 'a window with no activity does not match' { Find-Here $origin 'No matching windows' }
        $report = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$([char]27)]9;4;4;17$([char]7)"))
        $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','--base64',$report)
        $null = Wait-Until 'progress on a hidden SSH split updates Find window' {
            Find-Here $origin ($backgroundMatch.Replace('Split', 'Paused 17%'))
        }
        Press-Key 0x73
        $child = Wait-PickerEditor 'Search tabs' 'inspect statuses inside the minimized window'
        $child.GetCurrentPattern($valuePattern).SetValue('has:status')
        $null = Wait-Until 'Find tab shows only the split with reported activity' {
            (Find-Here $origin ("${cockpitResult}${separator}Paused 17%")) -and !(Find-Here $origin $foregroundResult)
        }
        $clear = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$([char]27)]9;4;0$([char]7)"))
        $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','--base64',$clear)
        $null = Wait-Until 'Find tab drops a cleared status' { Find-Here $origin 'No matching tabs' }
        if (![TabFixtureWindows]::IsIconic($destination)) { throw 'Filtering activity restored the other window' }
        Press-Key 27
        $search = Wait-PickerEditor 'Search windows' 'return to filtered windows'
        $search.GetCurrentPattern($valuePattern).SetValue($backgroundQuery)
        $null = Wait-Until 'the original split still matches' { Find-Here $origin $backgroundMatch }
        Press-Key 0x73
        $null = Wait-PickerEditor 'Search tabs' 'browse a window by its hidden tab'
        $null = Wait-Until 'both tabs stay available after matching a background tab' {
            (Find-Here $origin $cockpitResult) -and (Find-Here $origin $foregroundResult)
        }
        Press-Key 0x73
        $null = Wait-PickerEditor 'Find pane' 'the matching background tab is selected'
        $null = Wait-Until 'preview opens directly on the matching split' {
            $hits = @(Get-PickerRows)
            $hits.Count -eq 2 -and $hits[0].Contains('Tab 1 / pane 1') -and $hits[1].Contains('Tab 1 / pane 2')
        }
        Press-Key 27
        $null = Wait-PickerEditor 'Search tabs' 'return from the matched pane preview'
        Press-Key 27
        $search = Wait-PickerEditor 'Search windows' 'return from the matched tab preview'
        $null = Wait-Until 'the background query survives both previews without activating the window' {
            $search.GetCurrentPattern($valuePattern).Current.Value -ceq $backgroundQuery -and
            (Find-Here $origin $backgroundMatch) -and [TabFixtureWindows]::IsIconic($destination)
        }
        Press-Key 13
        Expect-Focus $destination $helper.id 'Find window restores the last active PowerShell tab'
        if ([TabFixtureWindows]::IsIconic($destination)) { throw 'The destination did not restore' }
        $hidden = (Control @('list')).sessions | Where-Object id -eq $ssh.id
        if ($hidden.visible -or $hidden.tab_id -ne $background.tab_id -or
            $hidden.connection_generation -ne $background.connection_generation) {
            throw 'Window activation switched to or changed the background SSH tab'
        }

        Use-Window $origin
        $null = [TabFixtureWindows]::ShowWindowAsync($destination, 7)
        $null = Wait-Until 'minimize again for the direct tab jump' { [TabFixtureWindows]::IsIconic($destination) }
        Open-WindowSearch $origin $backgroundQuery $backgroundMatch
        Invoke-Button (Wait-Until 'jump straight to the hidden SSH tab from window search' {
            Find-Here $origin 'Focus matching tab'
        })
        Expect-Focus $destination $ssh.id 'The direct action restored the remembered split on the matched tab'
        $resumed = (Control @('list')).sessions | Where-Object id -eq $ssh.id
        if ($resumed.tab_id -ne $background.tab_id -or $resumed.connection_generation -ne $background.connection_generation) {
            throw 'Direct navigation replaced the SSH session'
        }
        $localResult = "Window ${newOwner}${separator}Production Fleet    Tab 2${separator}Destination PowerShell${separator}Active${separator}Cockpit tools${separator}Current"
        Open-WindowSearch $destination 'Tab 2 ^destination' $localResult
        Invoke-Button (Wait-Until 'jump to the matching local PowerShell tab' {
            Find-Here $destination 'Focus matching tab'
        })
        Expect-Focus $destination $helper.id 'The same-window jump selected the existing PowerShell tab'

        Open-WindowSearch $origin ('Window {0} ^production\ fleet$ !minimized' -f $newOwner) $restoredResult
        if (Find-Here $origin 'Focus matching tab') { throw 'A window-only match offered a tab jump' }
        $null = Control @('close-pane','--pane',"$($helper.id)")
        $null = Wait-Until 'the open window picker shows the new active tab' {
            Find-Here $origin "Window ${newOwner}${separator}Production Fleet    Cockpit tools"
        }
        $window = $origin
        Invoke-Button (Wait-Until 'the window count updates to one tab' {
            Find-Here $origin "Find 1 tab in Window $newOwner$($separator)Production Fleet    Cockpit tools"
        })
        $null = Wait-PickerEditor 'Search tabs' 'clicking the window tab count'
        $null = Wait-Until 'the edited window contains the remaining split' { Find-Here $origin $cockpitResult }
        Close-FixtureWindow $destination
        $null = Wait-Until 'a closed window leaves no scoped tabs' { Find-Here $origin 'No matching tabs' }
        Press-Key 27
        $null = Wait-Until 'closed windows disappear from the existing picker' {
            Find-Here $origin 'No matching windows'
        }
        $window = $origin
        Press-Key 27
        Expect-Focus $origin $anchor.id 'Closing a listed window leaves source focus intact'
        $last = $origin
    } elseif ($FirstClose -eq 'WindowName') {
        $separator = " $([char]0xb7) "
        $name = 'Production Fleet'
        $rename = 'Rename window' + [char]0x2026
        $defaultTitle = "w11term${separator}Cockpit tools"
        $valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
        Set-FixtureWindowName $destination $name
        $null = Wait-Until 'native window title includes name and active tab' {
            [TabFixtureWindows]::Title($destination) -ceq "w11term${separator}${name}${separator}Cockpit tools"
        }
        if ([TabFixtureWindows]::Title($origin) -cne "w11term${separator}Source PowerShell") {
            throw 'Renaming the detached window changed the source window title'
        }
        $tabResult = "Cockpit tools    Window ${newOwner}${separator}${name}${separator}Tab 1"
        Open-TabSearch $origin '^production\ fleet$ CkptTls !powershell' $tabResult
        $window = $origin
        Press-Key 27
        $null = Wait-Until 'tab search closes before finding a pane by window name' {
            !(Find-Here $origin 'Search tabs')
        }
        Press-Key 0x75 # F6, fixture Find pane shortcut
        $search = Wait-PickerEditor 'Find pane' 'search by window name'
        $search.GetCurrentPattern($valuePattern).SetValue('production fleet')
        $null = Wait-Until 'both live panes match the window name' {
            $rows = @(Get-PickerRows)
            $matching = @($rows | Where-Object { $_.Contains("Window ${newOwner}${separator}${name}") })
            $rows.Count -eq 2 -and $matching.Count -eq 2
        }
        Press-Key 13
        Expect-Focus $destination $ssh.id 'A named pane result focuses the original live SSH channel'

        Use-Window $origin
        $window = $origin
        Press-Key 0x76 # F7, fixture command palette
        $search = Wait-PickerEditor 'Search commands' 'the named move destination'
        $search.GetCurrentPattern($valuePattern).SetValue($name)
        $null = Wait-Until 'the move command shows the named destination and active tab' {
            $entry = Find-Here $origin "Move tab to existing window ${newOwner}${separator}${name}${separator}Cockpit tools"
            $entry -and $entry.Current.IsEnabled
        }
        Press-Key 27
        $null = Wait-Until 'the move destination preview closes' { !(Find-Here $origin 'Search commands') }

        Run-WindowCommand $destination $rename
        $field = Wait-Until 'existing window name loads in the editor' {
            $entry = Find-Here $destination 'Window name'
            if ($entry -and $entry.GetCurrentPattern($valuePattern).Current.Value -ceq $name) { $entry }
        }
        $field.GetCurrentPattern($valuePattern).SetValue('In progress')
        $blocked = & $Cli --pid $app.Id rename-window --window "$newOwner" --name Conflict | ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -or $blocked.ok -or $blocked.error -notlike '*window name edit*' -or
            (Find-Here $destination 'Window name').GetCurrentPattern($valuePattern).Current.Value -cne 'In progress') {
            throw 'The pipe replaced the in-progress window name edit'
        }
        Invoke-Button (Wait-Until 'Use default window name' { Find-Here $destination 'Use default' })
        $null = Wait-Until 'native title returns to the active tab title' {
            [TabFixtureWindows]::Title($destination) -ceq $defaultTitle
        }
        Open-TabSearch $origin "Window $newOwner cockpit" "Cockpit tools    Window ${newOwner}${separator}Tab 1"
        $window = $origin
        Press-Key 13
        Expect-Focus $destination $ssh.id 'Clearing the name preserves numeric window routing'
        Close-FixtureWindow $destination
        $last = $origin
    } elseif ($FirstClose -eq 'Search') {
        $join = [char]0x00b7
        $window = $origin
        $peer = (Control @('list')).sessions | Where-Object id -eq $ssh.id
        $targetTab = @('--window',"$newOwner",'--tab',"$($peer.tab_id)")
        $null = Control (@('pin-tab') + $targetTab + @('--on'))
        $null = Control (@('set-tab-color') + $targetTab + @('--color','blue'))
        $colored = "Cockpit tools    Window $newOwner $join Tab 1 $join Pinned $join Split $join Blue"
        Open-TabSearch $origin "Window $newOwner is:pinned is:split color:blue cockpit" $colored
        $null = Control (@('set-tab-color') + $targetTab + @('--color','none'))
        $null = Wait-Until 'changing a color in a minimized sibling refreshes the open picker' {
            (Find-Here $origin 'No matching tabs') -and !(Find-Here $origin $colored)
        }
        $null = Control (@('set-tab-color') + $targetTab + @('--reset'))
        $null = Control (@('pin-tab') + $targetTab + @('--off'))
        Press-Key 27
        $null = Wait-Until 'close the filtered tab search' { !(Find-Here $origin 'Search tabs') }
        Expect-Focus $origin $anchor.id 'Inspecting the pinned split leaves the source selected'
        if (![TabFixtureWindows]::IsIconic($destination)) { throw 'Tab filters restored the destination' }
        $splitQuery = 'Window {0} ^cockpit CkptTls ^tab\ 1$ !powershell' -f $newOwner
        $splitResult = "Cockpit tools    Window $newOwner $join Tab 1"
        Open-TabSearch $origin $splitQuery $splitResult
        $window = $origin
        Press-Key 0x70 # F1, tab search syntax
        $null = Wait-Until 'tab search help keeps the filtered match visible' {
            (Find-Here $origin 'Tab search syntax') -and (Find-Here $origin $splitResult)
        }
        Press-Key 0x73 # F4 browses the tab without switching windows
        $field = Wait-PickerEditor 'Find pane' 'F4 on the selected tab'
        $null = Wait-Until 'only the two splits in the selected tab' {
            $rows = @(Get-PickerRows)
            $rows.Count -eq 2 -and $rows[0].Contains("Window $newOwner") -and
                $rows[0].Contains('Tab 1 / pane 1') -and $rows[1].Contains('Tab 1 / pane 2')
        }
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Destination')
        $null = Wait-Until 'a sibling tab is excluded even when its profile matches' {
            Find-Here $origin 'No matching panes in this tab. Press Escape to return.'
        }
        Press-Key 27
        $field = Wait-PickerEditor 'Search tabs' 'return to the tab query'
        $null = Wait-Until 'Escape restores the tab query, result and help' {
            $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $splitQuery -and
                (Find-Here $origin 'Tab search syntax') -and (Find-Here $origin $splitResult)
        }
        if (![TabFixtureWindows]::IsIconic($destination)) { throw 'Browsing panes restored the minimized tab' }
        Press-Key 0x70
        $null = Wait-Until 'F1 closes the tab search guide' { !(Find-Here $origin 'Tab search syntax') }
        Press-Key 27
        $null = Wait-Until 'Escape closes Find tab' { !(Find-Here $origin 'Search tabs') }
        Expect-Focus $origin $anchor.id 'Escape leaves the source tab and window focused'
        if (![TabFixtureWindows]::IsIconic($destination)) { throw 'Escape restored the destination' }

        $target = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'window-ssh'
        $address = "$($target.user)@$($target.host):$($target.port)"
        $report = [Text.Encoding]::UTF8.GetBytes("$([char]27)]7;file:///srv/Window%20Search$([char]7)folder-ready/")
        $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','--base64',[Convert]::ToBase64String($report))
        Expect-Text $ssh.id 'folder-ready/'
        $byHost = "Cockpit tools $join window-ssh $join $address    Window $newOwner $join Tab 1"
        Open-TabSearch $origin "Window $newOwner window-ssh $address" $byHost
        Press-Key 27
        $null = Wait-Until 'connection-only lookup closes without a folder in the label' { !(Find-Here $origin 'Search tabs') }
        $byFolder = "Cockpit tools $join window-ssh $join $address $join /srv/Window Search    Window $newOwner $join Tab 1"
        Open-TabSearch $origin "Window $newOwner $address ^/srv/ Search$" $byFolder
        Invoke-Button (Wait-Until 'copy the SSH folder match from a minimized tab' {
            $copy = Find-Here $origin 'Copy selected tab address'
            if ($copy -and $copy.Current.IsEnabled) { $copy }
        })
        $null = Wait-Until 'the tab address is copied without leaving the filtered search' {
            $field = Find-Here $origin 'Search tabs'
            $field -and $field.Current.HasKeyboardFocus -and
                (Find-Here $origin $byFolder) -and (Read-ClipboardFixture) -ceq $address
        }
        if (![TabFixtureWindows]::IsIconic($destination)) { throw 'Directory search restored the other window before Enter' }
        Press-Key 13
        Expect-Focus $destination $ssh.id 'Enter restores the renamed background split by SSH address and directory'
        if ([TabFixtureWindows]::IsIconic($destination)) { throw 'Destination still minimized after search' }
        Type-In $destination 'searched-window/'
        Expect-Text $ssh.id 'searched-window/'

        $sourceNumber = $anchor.window_id
        Open-TabSearch $destination "Window $sourceNumber source" "Source PowerShell    Window $sourceNumber $join Tab 1"
        $window = $destination
        Press-Key 13
        Expect-Focus $origin $anchor.id 'Find tab also brings the original HWND forward'

        $byShell = "Cockpit tools $join Moved PowerShell $join powershell.exe    Window $newOwner $join Tab 1"
        Open-TabSearch $origin "Window $newOwner MvdPSh" $byShell
        $window = $origin
        $null = Wait-Until 'a local split match cannot copy the other SSH pane address' {
            $copy = Find-Here $origin 'Copy selected tab address'
            $copy -and !$copy.Current.IsEnabled
        }
        Invoke-Button (Wait-Until 'the split count opens the pane picker' {
            Find-Here $origin "Find 2 panes in $byShell"
        })
        $null = Wait-PickerEditor 'Find pane' 'the split count'
        $null = Wait-Until 'the matching local pane is selected while both splits remain available' {
            $copy = Find-Here $origin 'Copy selected pane address'
            @(Get-PickerRows).Count -eq 2 -and $copy -and !$copy.Current.IsEnabled
        }
        Press-Key 13
        Expect-Focus $destination $moved.id 'Enter in the nested picker selects the exact pane'
        if ((Shell-State $moved.id 'viaTabSearch' $destination) -ne $localIdentity) {
            throw 'Browsing the split replaced the PowerShell process'
        }

        Open-TabSearch $origin "Window $newOwner cockpit" $splitResult
        $window = $origin
        Press-Key 0x73
        $null = Wait-PickerEditor 'Find pane' 'the last used split for a title-only match'
        $null = Wait-Until 'a title match remembers the PowerShell split' {
            $copy = Find-Here $origin 'Copy selected pane address'
            @(Get-PickerRows).Count -eq 2 -and $copy -and !$copy.Current.IsEnabled
        }
        Press-Key 27
        $field = Wait-PickerEditor 'Search tabs' 'return to search by folder'
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue("Window $newOwner $address ^/srv/ Search$")
        $null = Wait-Until 'the SSH folder wins over the remembered pane' { Find-Here $origin $byFolder }
        [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'unchanged')
        Invoke-Button (Wait-Until 'both copy and direct focus are available for the other split' {
            $copy = Find-Here $origin 'Copy selected tab address'
            if ($copy -and $copy.Current.IsEnabled -and (Find-Here $origin 'Focus matching pane')) { $copy }
        })
        $null = Wait-Until 'the copy follows the query instead of the last focused local pane' {
            (Read-ClipboardFixture) -ceq $address -and (Find-Here $origin 'Search tabs').Current.HasKeyboardFocus
        }
        Press-Key 0x73
        $null = Wait-PickerEditor 'Find pane' 'the matching SSH folder'
        $null = Wait-Until 'the SSH split is selected while both panes remain available' {
            $copy = Find-Here $origin 'Copy selected pane address'
            @(Get-PickerRows).Count -eq 2 -and $copy -and $copy.Current.IsEnabled
        }
        Press-Key 13
        Expect-Focus $destination $ssh.id 'Enter selects the split that supplied the folder match'

        # Plain Enter still restores the last focused pane even when the
        # selected result was found through its other split.
        Open-TabSearch $origin "Window $newOwner MvdPSh" $byShell
        $window = $origin
        $null = Wait-Until 'a nonfocused match offers a direct shortcut' { Find-Here $origin 'Focus matching pane' }
        Press-Key 13
        Expect-Focus $destination $ssh.id 'plain Enter preserves the last active SSH pane'
        Open-TabSearch $origin "Window $newOwner MvdPSh" $byShell
        Invoke-Button (Wait-Until 'focus the matching PowerShell pane directly' {
            Find-Here $origin 'Focus matching pane'
        })
        Expect-Focus $destination $moved.id 'a direct match selects the original local split across windows'
        if ((Shell-State $moved.id 'directSplit' $destination) -ne $localIdentity) {
            throw 'Focusing a matched split replaced its shell'
        }
        Open-TabSearch $destination "$address ^/srv/ Search$" "Cockpit tools $join window-ssh $join $address $join /srv/Window Search    Tab 1 $join Current"
        Invoke-Button (Wait-Until 'focus the matching SSH pane in the same window' {
            Find-Here $destination 'Focus matching pane'
        })
        Expect-Focus $destination $ssh.id 'a direct folder match selects the local SSH split'

        $helperResult = "Destination PowerShell    Window $newOwner $join Tab 2"
        Open-TabSearch $origin "Window $newOwner destination" $helperResult
        $null = Control @('close-pane','--pane',"$($helper.id)")
        $null = Wait-Until 'a closed tab disappears while its window stays open' {
            (Find-Here $origin 'No matching tabs') -and
                ([TabFixtureWindows]::OwnedBy($app.Id) -contains $destination)
        }
        $window = $origin
        Press-Key 27
        $null = Wait-Until 'the picker closes after the result disappears' { !(Find-Here $origin 'Search tabs') }

        Open-TabSearch $origin $splitQuery $splitResult
        $window = $origin
        Press-Key 0x73
        $null = Wait-PickerEditor 'Find pane' 'the closing sibling'
        Close-FixtureWindow $destination
        Invoke-Button (Wait-Until 'a closed sibling leaves the nested picker empty' {
            if (Find-Here $origin 'No matching panes in this tab. Press Escape to return.') {
                Find-Here $origin 'Back to tab search'
            }
        })
        $null = Wait-Until 'closed sibling tabs disappear from the open search' {
            Find-Here $origin 'No matching tabs'
        }
        if (Find-Here $origin $splitResult) { throw 'The closed tab remained actionable in Find tab' }
        $window = $origin
        Press-Key 27
        Expect-Focus $origin $anchor.id 'Source remains focused after the sibling closes'
        if ((Shell-State $anchor.id 'afterSearch') -ne $anchorIdentity) { throw 'Search restarted the source shell' }
        $last = $origin
    } elseif ($FirstClose -in 'Existing','Context') {
        $baselineHeight = Wait-Until 'SSH cells before pane zoom' { Get-PaneCellHeight $ssh.id }
        Run-WindowCommand $destination 'Increase pane text size'
        $zoomedHeight = Wait-Until 'SSH cells enlarged before moving to the existing window' {
            $height = Get-PaneCellHeight $ssh.id
            if ($height -gt $baselineHeight) { $height }
        }
        Write-Output "Moving the live split back into existing window $origin"
        $target = "$($anchor.window_id) $([char]0x00b7) Source PowerShell"
        if ($FirstClose -eq 'Context') {
            Run-WindowCommand $destination ('New tab with Destination PowerShell ' + [char]0x00b7 + ' Local')
            $helper = Wait-Until 'a separate selected shell in the detached window' {
                (Control @('list')).sessions | Where-Object {
                    $_.label -eq 'Destination PowerShell' -and $_.window_id -eq $newOwner -and $_.active
                }
            }
            Expect-Text $helper.id 'PS '
            $helperIdentity = Shell-State $helper.id 'helperBefore' -Init
            $window = $destination
            $submenu = Open-Context 'Cockpit tools' 'Move tab to existing window'
            $submenu.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
            Invoke-Button (Wait-Until 'original window in the tab context menu' {
                Find-Element "Window $target" ([System.Windows.Automation.ControlType]::MenuItem) -Visible
            })
            $returned = Expect-Group 4 $newOwner
            Use-Window $destination
            Expect-Focus $destination $helper.id 'The detached window keeps its selected shell'
            if ((Shell-State $helper.id 'helperAfter' $destination) -ne $helperIdentity) {
                throw 'Moving the background split restarted the selected shell'
            }
            Close-FixtureWindow $destination
        } else {
            Run-WindowCommand $destination "Move tab to existing window $target"
            $returned = Expect-Group 3 $newOwner
        }
        if ($returned -ne $anchor.window_id) { throw 'Split moved to a different window ID' }
        $last = $origin
        $null = Wait-Until 'the original HWND to remain after the empty source closes' {
            $handles = [TabFixtureWindows]::OwnedBy($app.Id)
            $handles.Count -eq 1 -and $handles[0] -eq $origin
        }
        if ($FirstClose -eq 'Context') { Use-Window $origin }
        Expect-Focus $origin $ssh.id 'Existing destination receives the moved tab and keyboard focus'
        $null = Wait-Until 'the moved pane still renders at its enlarged text size' {
            $grid = Control @('inspect','--pane',"$($ssh.id)")
            if ($grid.rows -gt 0 -and $grid.pixel_height / $grid.rows -eq $zoomedHeight) {
                $png = Control @('screenshot','--pane',"$($ssh.id)",(Join-Path $State 'moved-zoom.png'))
                $png.height -eq $grid.pixel_height
            }
        }
        Expect-Text $ssh.id 'ssh-probe/'
        Type-In $origin 'existing-window/'
        Expect-Text $ssh.id 'existing-window/'
        $kept = (Control @('list')).sessions | Where-Object id -eq $anchor.id
        if ($kept.tab_id -ne $anchor.tab_id -or $kept.window_id -ne $anchor.window_id -or $kept.visible) {
            throw 'The destination changed or lost its former tab'
        }
        if ((Shell-State $anchor.id 'existingAnchor') -ne $anchorIdentity) { throw 'Destination PowerShell restarted' }
        $window = $origin
        Press-Key 0x77 # F8 follows the moved split to its new window
        Expect-Focus $origin $moved.id 'Existing destination can focus the moved PowerShell'
        if ((Shell-State $moved.id 'existingMoved' $origin) -ne $localIdentity) { throw 'Moved PowerShell restarted' }
    } elseif ($FirstClose -eq 'Origin') {
        Write-Output "Closing original window $origin first"
        Close-FixtureWindow $origin
        $null = Wait-Until 'only the destination and its two panes to remain' {
            $handles = [TabFixtureWindows]::OwnedBy($app.Id)
            $panes = @((Control @('list')).sessions)
            $handles.Count -eq 1 -and $handles[0] -eq $destination -and $panes.Count -eq 2 -and
                !($panes | Where-Object id -eq $anchor.id)
        }
        Type-In $destination 'origin-survived/'
        Expect-Text $ssh.id 'origin-survived/'
        # Move the only remaining tab too. The empty source HWND must close only after handoff.
        Run-WindowCommand $destination 'Move tab to new window'
        $last = Wait-Until 'only the replacement HWND to remain' {
            $handles = [TabFixtureWindows]::OwnedBy($app.Id)
            if ($handles.Count -eq 1 -and $handles[0] -ne $destination) { $handles[0] }
        }
        $null = Expect-Group 2 $newOwner
        if ((Shell-State $moved.id 'secondMove') -ne $localIdentity) { throw 'Last-tab transfer restarted PowerShell' }
        Type-In $last 'only-tab/'
        Expect-Text $ssh.id 'only-tab/'
    } else {
        Close-FixtureWindow $destination
        $last = $origin
        $null = Wait-Until 'only the source and its own pane to remain' {
            $handles = [TabFixtureWindows]::OwnedBy($app.Id)
            $panes = @((Control @('list')).sessions)
            $handles.Count -eq 1 -and $handles[0] -eq $origin -and $panes.Count -eq 1 -and $panes[0].id -eq $anchor.id
        }
        if ((Shell-State $anchor.id 'dstClosed' $origin) -ne $anchorIdentity) { throw 'Source shell did not survive' }
    }
    Close-FixtureWindow $last
    if (!$app.WaitForExit(10000)) { throw "Final HWND closed but GUI PID $($app.Id) remained alive" }
    [uint32]$code = 0
    if (![TabFixtureWindows]::GetExitCodeProcess($processHandle, [ref]$code)) { throw 'Could not read final GUI exit code' }
    if ($code -ne 0) { throw "Final window closed with exit code $code for PID $($app.Id)" }
    if (Test-Path -LiteralPath $manifest) { throw 'Discovery record survived final window close' }
} finally {
    if (!$app.HasExited) {
        foreach ($handle in [TabFixtureWindows]::OwnedBy($app.Id)) { $null = [FixtureMessages]::PostMessage($handle, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero) }
        if (!$app.WaitForExit(5000)) { $app.Kill(); $app.WaitForExit() }
    }
    $app.Dispose()
}
